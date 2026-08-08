#!/usr/bin/env bash
# Build one exact celld commit for linux/amd64 and feed it into the lab's
# existing fast-loop binary lane. The lab still installs and invokes it as
# /usr/local/bin/celld, preserving every workload and deployment contract.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
upload=1
prebuilt_binary=
commitish=
usage() {
  echo "usage: ./fast-binary-candidate.sh [--build-only] [--from-binaries CELLD] [COMMITISH]" >&2
  exit 2
}
while (($#)); do
  case "$1" in
    --build-only)
      upload=0
      shift
      ;;
    --from-binaries)
      (($# >= 2)) || usage
      prebuilt_binary=$2
      shift 2
      ;;
    -*) usage ;;
    *)
      [[ -z "$commitish" ]] || usage
      commitish=$1
      shift
      ;;
  esac
done
COMMITISH=${commitish:-HEAD}

cd "$REPO"
commit=$(git rev-parse "$COMMITISH^{commit}")
git cat-file -e "$commit:celld/crates/celld/Cargo.toml"
artifact_dir="$STATE/celld-binary-artifacts/$commit"
# The fast loop builds the `lab` cargo profile (thin LTO,
# incremental); the tag carries the profile so a release-profile image
# for the same commit is never mistaken for it.
image="celld-binary-release-lab:$commit-lab"
mkdir -p "$artifact_dir"
artifact_dir=$(cd "$artifact_dir" && pwd)
binary="$artifact_dir/celld"
mode=celld-binary-ungated-fast-loop

if [[ -n "$prebuilt_binary" ]]; then
  if ! command -v file >/dev/null; then
    echo "file(1) is required to validate prebuilt artifacts" >&2
    exit 1
  fi
  for file in "$prebuilt_binary"; do
    if [[ ! -f "$file" || ! -x "$file" ]]; then
      echo "--from-binaries requires an executable celld file" >&2
      exit 2
    fi
    format=$(file -b "$file")
    if [[ ! "$format" =~ ^ELF\ 64-bit.*x86-64 ]]; then
      echo "--from-binaries requires Linux x86_64 executables; got: $format" >&2
      exit 2
    fi
  done
  prebuilt_binary=$(cd "$(dirname "$prebuilt_binary")" && pwd)/$(basename "$prebuilt_binary")
  [[ "$prebuilt_binary" == "$binary" ]] || install -m 755 "$prebuilt_binary" "$binary"
  image=
  mode=celld-prebuilt-fast-loop
else
  if ! command -v docker >/dev/null || ! docker info >/dev/null 2>&1; then
    echo "Docker is required and its daemon must be running; use --from-binaries for a remote build" >&2
    exit 1
  fi
  if ! docker image inspect "$image" >/dev/null 2>&1; then
    echo "building $image locally for linux/amd64"
    context=$(mktemp -d)
    trap 'rm -rf "$context"' EXIT
    git archive "$commit:celld" | tar -xf - -C "$context"
    # `git archive <tree-ish>` stamps every file with the archive time, so
    # each build hands cargo an all-new set of source mtimes and every
    # workspace crate refingerprints as dirty. Restamp each file with the
    # time of the last commit that touched it: unchanged files then keep a
    # stable mtime across builds and only truly-changed crates rebuild.
    git log --format=$'\x01%ct' --name-only "$commit" -- celld |
      CTX="$context" perl -ne '
        chomp;
        if (/^\x01(\d+)$/) { $t = $1 }
        elsif (length && !$seen{$_}++) {
          my $p = $_; $p =~ s|^celld/||;
          utime $t, $t, "$ENV{CTX}/$p" if -f "$ENV{CTX}/$p";
        }'
    docker buildx build \
      --platform linux/amd64 \
      --build-arg CELLD_PROFILE=lab \
      --load \
      --file "$context/Dockerfile" \
      --build-arg "CELLD_COMMIT=$commit" \
      --tag "$image" \
      "$context"
    rm -rf "$context"
    trap - EXIT
  fi

  actual_commit=$(docker image inspect \
    --format '{{ index .Config.Labels "org.opencontainers.image.revision" }}' \
    "$image")
  if [[ "$actual_commit" != "$commit" ]]; then
    echo "image revision mismatch: expected $commit, got $actual_commit" >&2
    exit 1
  fi

  if [[ ! -x "$binary" ]]; then
    container=$(docker create --entrypoint /bin/true "$image")
    trap 'docker rm -f "$container" >/dev/null 2>&1 || true' EXIT
    docker cp "$container:/usr/local/bin/celld" "$binary"
    chmod 755 "$binary"
    docker rm "$container" >/dev/null
    trap - EXIT
  fi
fi

jq -n \
  --arg schema "1" \
  --arg commit "$commit" \
  --arg built_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg mode "$mode" \
  --arg image "$image" \
  --arg binary_sha256 "$(shasum -a 256 "$binary" | cut -d' ' -f1)" \
  '{
    schema: ($schema | tonumber),
    mode: $mode,
    candidate_commit: $commit,
    built_at: $built_at,
    target: "x86_64-unknown-linux-gnu",
    image: (if $image == "" then null else $image end),
    celld: {binary_sha256: $binary_sha256}
  }' >"$artifact_dir/inventory.json"

if ((upload)); then
  "$ROOT/fleet.sh" upload-celld "$binary" "$commit"
else
  echo "built without uploading; rerun without --build-only after provisioning"
fi
echo "$artifact_dir"
