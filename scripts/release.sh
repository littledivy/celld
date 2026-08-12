#!/usr/bin/env bash
# Stage and promote a public celld release through the candidate-ref flow
# (wiki/github-releases-plan.md, wiki/releases.md).
#
#   release.sh stage             export HEAD:celld as a candidate commit,
#                                draft its release notes, and push it to the
#                                public candidate ref for review; the public
#                                "Build release" workflow then builds,
#                                attests, and uploads a DRAFT release.
#                                CELLD_RELEASE_BODY=file supplies the notes
#                                instead of drafting them.
#   release.sh promote           download the draft's exact assets, verify
#                                them against the black-box suites, publish
#                                the release, fast-forward public main, and
#                                delete the candidate ref
#   release.sh abandon           delete the draft release and candidate ref
#
# Requires: gh authenticated with push access to the public repository.
set -euo pipefail

# shellcheck source=release-common.sh
. "$(dirname "$0")/release-common.sh"

# Until the public announcement, releases refresh v0.0.1 in place: the
# candidate is a root commit, promote force-pushes it over main, and a
# published release for the tag is replaced. Flip to 0 at the
# announcement to get the append-only chain and fast-forward-only main
# (then enable release immutability in the repo settings).
PRE_ANNOUNCEMENT=0

repo_root=$(git rev-parse --show-toplevel)
cd "$repo_root"

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' celld/crates/celld/Cargo.toml | head -1)
tag="v$version"

author_name="Ryan Dahl"
author_email="ry@tinyclouds.org"

# SSH-sign the release commit so GitHub marks it Verified. Defaults to
# ~/.ssh/id_rsa.pub, whose public half must be registered as a *signing*
# key on the account owning $author_email (and that email must be
# verified). Override with CELLD_RELEASE_SIGNING_KEY; set it empty to skip
# signing (the commit still publishes, just Unverified).
signing_key="${CELLD_RELEASE_SIGNING_KEY-$HOME/.ssh/id_rsa.pub}"
config_args=()
sign_flag=()
if [ -n "$signing_key" ] && [ -f "$signing_key" ]; then
  config_args=(-c "gpg.format=ssh" -c "user.signingkey=$signing_key")
  sign_flag=(-S)
fi

usage() {
  sed -n '2,16p' "$0" >&2
  exit 2
}

stage() {
  test -z "$(git status --porcelain)" ||
    { echo "release: commit or stash local changes first" >&2; exit 1; }

  local head tree parent
  head=$(git rev-parse HEAD)
  tree=$(git rev-parse "HEAD:celld")

  # Not `local`: the EXIT trap runs in global scope after stage() returns, so a
  # local would be unbound there (and `set -u` would abort the cleanup).
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  git archive "HEAD:celld" | tar -x -C "$tmp"
  leak_gate_dir "$tmp" || exit 1
  grep -q '^COPY --from=test /out/celld /usr/local/bin/celld$' "$tmp/Dockerfile" ||
    { echo "release: final image must copy the tested celld binary" >&2; exit 1; }

  if [ "$PRE_ANNOUNCEMENT" = 1 ]; then
    published=$(gh release view "$tag" --repo "$PUBLIC_REPO" \
      --json isDraft --jq .isDraft 2>/dev/null || echo absent)
    if [ "$published" = "false" ]; then
      echo "release: replacing published $tag (pre-announcement practice)"
      gh release delete "$tag" --repo "$PUBLIC_REPO" --yes --cleanup-tag
    fi
  fi

  # The candidate forks from public main. Without a parent it is a root
  # commit, so every file reads as added and the release shows no diff at
  # all -- a reviewer cannot see what changed. The first release has no
  # main to fork from; every one after it does.
  local parent_args=()
  parent=$(git ls-remote "$PUBLIC_URL" refs/heads/main | cut -f1)
  if [ -n "$parent" ]; then
    parent_args=(-p "$parent")
  else
    echo "release: no public main yet; staging a root commit" >&2
  fi

  # A commit for the tree, signed and authored as the releaser. It is
  # built twice: once with the subject alone so the notes agent has a
  # candidate ref to diff, and again with the notes it wrote. The tree and
  # parent are identical both times, so only the message ever changes.
  test ${#sign_flag[@]} -gt 0 ||
    echo "release: no signing key at $signing_key — commit will be Unverified" >&2
  local message="$tmp/message"
  commit_message() {
    GIT_AUTHOR_NAME="$author_name" GIT_AUTHOR_EMAIL="$author_email" \
      GIT_COMMITTER_NAME="$author_name" GIT_COMMITTER_EMAIL="$author_email" \
      git "${config_args[@]}" commit-tree "${sign_flag[@]}" \
      "$tree" "${parent_args[@]}" < "$message"
  }

  printf '%s\n' "$tag" > "$message"
  local candidate
  candidate=$(commit_message)
  git push --force --quiet "$PUBLIC_URL" "$candidate:$CANDIDATE_REF"

  # Notes. Supplied or drafted, never templated: the body is published as
  # the release notes, so it has to describe this release specifically.
  local body
  if [ -n "${CELLD_RELEASE_BODY:-}" ]; then
    body=$(cat "$CELLD_RELEASE_BODY")
  else
    echo "release: drafting release notes"
    body=$("$(dirname "$0")/release-notes.sh")
  fi
  leak_gate_text "$body" || exit 1

  printf '%s\n\n%s\n' "$tag" "$body" > "$message"
  candidate=$(commit_message)
  git push --force --quiet "$PUBLIC_URL" "$candidate:$CANDIDATE_REF"

  echo
  git log -1 --format='%B' "$candidate"
  echo "release: staged candidate $candidate (tree $tree) from private $head"
  echo "release: review https://github.com/$PUBLIC_REPO/compare/main...candidate"
  echo "release: the public Release workflow will draft $tag"
}

promote() {
  local assets="$repo_root/.release-assets/$tag"
  rm -rf "$assets"
  mkdir -p "$assets"

  local draft
  draft=$(gh release view "$tag" --repo "$PUBLIC_REPO" \
    --json isDraft --jq .isDraft)
  test "$draft" = "true" ||
    { echo "release: $tag is not a draft" >&2; exit 1; }

  echo "release: downloading draft assets for $tag"
  gh release download "$tag" --repo "$PUBLIC_REPO" --dir "$assets"

  local target
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) target="aarch64-apple-darwin" ;;
    Linux-x86_64) target="x86_64-unknown-linux-gnu" ;;
    Linux-aarch64 | Linux-arm64) target="aarch64-unknown-linux-gnu" ;;
    *) echo "release: unsupported verification host" >&2; exit 1 ;;
  esac
  gzip -dc "$assets/celld-$target.gz" > "$assets/celld"
  chmod 755 "$assets/celld"

  # Drive the suites exactly as tests/run.ts does, so a change there cannot
  # leave this verifying something else. The fake litestream is gone: the
  # suites run the production in-process replicator.
  echo "release: running black-box verification against the exact bytes"
  deno run -A tests/runtime/assets_runtime.ts "$assets/celld"
  deno run -A tests/runtime/runtime_modes.ts "$assets/celld"
  deno run -A tests/runtime/native_deploy.ts "$assets/celld"
  "$assets/celld" --version | grep -F "$version"

  local candidate
  candidate=$(git ls-remote "$PUBLIC_URL" "$CANDIDATE_REF" | cut -f1)
  test -n "$candidate" ||
    { echo "release: no candidate ref on the public repo" >&2; exit 1; }

  echo "release: publishing $tag and updating public main"
  gh release edit "$tag" --repo "$PUBLIC_REPO" --draft=false --latest
  if [ "$PRE_ANNOUNCEMENT" = 1 ]; then
    git push --force "$PUBLIC_URL" "$candidate:refs/heads/main"
  else
    git push "$PUBLIC_URL" "$candidate:refs/heads/main"
  fi
  git push "$PUBLIC_URL" ":$CANDIDATE_REF"

  # Tag the private commit too. The public tag alone says what shipped but
  # not what it was built from, and a mapping kept by hand in prose is one
  # forgotten edit from being wrong. Verify before claiming it: the tree
  # the release published must be this commit's `celld` subtree.
  local head
  head=$(git rev-parse HEAD)
  if [ "$(git rev-parse "HEAD:celld")" = "$(git rev-parse "$candidate^{tree}")" ]; then
    git tag -f -a "$tag" "$head" -m "celld $tag

Private commit this release was cut from. The public release commit is
$PUBLIC_REPO $candidate, whose tree is this commit's celld/ subtree."
    git push --force origin "refs/tags/$tag"
    echo "release: tagged private $head and public $candidate as $tag"
  else
    echo "release: HEAD:celld is not the published tree; tag the private" >&2
    echo "release: commit that produced $candidate by hand" >&2
  fi
  echo "release: $tag published from $candidate"
}

abandon() {
  gh release delete "$tag" --repo "$PUBLIC_REPO" --yes 2>/dev/null || true
  git push "$PUBLIC_URL" ":$CANDIDATE_REF" 2>/dev/null || true
  echo "release: abandoned candidate for $tag; public main is untouched"
}

case "${1:-}" in
  stage) stage ;;
  promote) promote ;;
  abandon) abandon ;;
  *) usage ;;
esac
