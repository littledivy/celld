#!/usr/bin/env bash
# Download the exact Linux runtime pair produced by the private release gate.
# A dirty checkout is refused because the inventory must identify all harness
# and candidate source used in the run.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$ROOT/.state"}
RUN_ID=${1:-}

cd "$REPO"
if [[ -n "$(git status --porcelain)" ]]; then
  echo "refusing to prepare a candidate from a dirty checkout" >&2
  exit 1
fi
commit=$(git rev-parse HEAD)
if [[ -z "$RUN_ID" ]]; then
  RUN_ID=$(gh run list \
    --workflow release-edge.yml \
    --commit "$commit" \
    --status success \
    --limit 20 \
    --json databaseId,headSha,conclusion \
    --jq "map(select(.headSha == \"$commit\" and .conclusion == \"success\"))[0].databaseId")
fi
if [[ -z "$RUN_ID" || "$RUN_ID" == null ]]; then
  echo "no successful private release gate found for $commit" >&2
  echo "dispatch one with: gh workflow run release-edge.yml -f sha=$commit" >&2
  exit 1
fi

run_commit=$(gh run view "$RUN_ID" --json headSha,conclusion --jq '.headSha + " " + .conclusion')
if [[ "$run_commit" != "$commit success" ]]; then
  echo "run $RUN_ID is not a successful gate for $commit: $run_commit" >&2
  exit 1
fi

artifact_dir="$STATE/artifacts/$commit"
if [[ -e "$artifact_dir" ]]; then
  echo "artifact directory already exists: $artifact_dir" >&2
  exit 1
fi

mkdir -p "$STATE/artifacts"
tmp=$(mktemp -d "$STATE/artifacts/download.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
gh run download "$RUN_ID" \
  --name celld-x86_64-unknown-linux-gnu \
  --dir "$tmp"

for component in celld litestream; do
  archive="$tmp/$component-x86_64-unknown-linux-gnu.gz"
  if [[ ! -f "$archive" ]]; then
    echo "release artifact is missing $archive" >&2
    exit 1
  fi
  gzip -t "$archive"
  gzip -dc "$archive" >"$tmp/$component"
  chmod 755 "$tmp/$component"
done

# shellcheck disable=SC1091
LITESTREAM_VERSION=$(sed -n \
  's/^litestream-version = "\(.*\)"$/\1/p' celld/crates/celld/Cargo.toml)
LITESTREAM_SHA=$(sed -n \
  's/^litestream-commit = "\(.*\)"$/\1/p' celld/crates/celld/Cargo.toml)
jq -n \
  --arg schema "1" \
  --arg commit "$commit" \
  --arg run_id "$RUN_ID" \
  --arg prepared_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg celld_archive_sha256 "$(shasum -a 256 "$tmp/celld-x86_64-unknown-linux-gnu.gz" | cut -d' ' -f1)" \
  --arg celld_binary_sha256 "$(shasum -a 256 "$tmp/celld" | cut -d' ' -f1)" \
  --arg litestream_version "$LITESTREAM_VERSION" \
  --arg litestream_commit "$LITESTREAM_SHA" \
  --arg litestream_archive_sha256 "$(shasum -a 256 "$tmp/litestream-x86_64-unknown-linux-gnu.gz" | cut -d' ' -f1)" \
  --arg litestream_binary_sha256 "$(shasum -a 256 "$tmp/litestream" | cut -d' ' -f1)" \
  '{
    schema: ($schema | tonumber),
    candidate_commit: $commit,
    github_actions_run_id: ($run_id | tonumber),
    prepared_at: $prepared_at,
    target: "x86_64-unknown-linux-gnu",
    celld: {
      archive_sha256: $celld_archive_sha256,
      binary_sha256: $celld_binary_sha256
    },
    litestream: {
      version: $litestream_version,
      commit: $litestream_commit,
      archive_sha256: $litestream_archive_sha256,
      binary_sha256: $litestream_binary_sha256
    }
  }' >"$tmp/inventory.json"

mv "$tmp" "$artifact_dir"
trap - EXIT
echo "$artifact_dir"
