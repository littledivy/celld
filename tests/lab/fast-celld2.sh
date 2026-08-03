#!/usr/bin/env bash
# Build one exact celld2 commit for linux/amd64 and feed it into the lab's
# existing fast-loop binary lane. The lab still installs and invokes it as
# /usr/local/bin/celld, preserving every workload and deployment contract.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$ROOT/.state"}
upload=1
if [[ "${1:-}" == --build-only ]]; then
  upload=0
  shift
fi
if (($# > 1)); then
  echo "usage: ./fast-celld2.sh [--build-only] [COMMITISH]" >&2
  exit 2
fi
COMMITISH=${1:-HEAD}

cd "$REPO"
commit=$(git rev-parse "$COMMITISH^{commit}")
git cat-file -e "$commit:celld2/crates/celld/Cargo.toml"
artifact_dir="$STATE/celld2-artifacts/$commit"
binary="$artifact_dir/celld"
litestream="$artifact_dir/litestream"
image="celld2-release-lab:$commit"
mkdir -p "$artifact_dir"

if ! command -v docker >/dev/null || ! docker info >/dev/null 2>&1; then
  echo "Docker is required and its daemon must be running" >&2
  exit 1
fi

if ! docker image inspect "$image" >/dev/null 2>&1; then
  echo "building $image locally for linux/amd64"
  context=$(mktemp -d)
  trap 'rm -rf "$context"' EXIT
  git archive "$commit:celld2" | tar -xf - -C "$context"
  docker buildx build \
    --platform linux/amd64 \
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

if [[ ! -x "$binary" || ! -x "$litestream" ]]; then
  container=$(docker create --entrypoint /bin/true "$image")
  trap 'docker rm -f "$container" >/dev/null 2>&1 || true' EXIT
  docker cp "$container:/usr/local/bin/celld" "$binary"
  docker cp "$container:/usr/local/bin/litestream" "$litestream"
  chmod 755 "$binary" "$litestream"
  docker rm "$container" >/dev/null
  trap - EXIT
fi

jq -n \
  --arg schema "1" \
  --arg commit "$commit" \
  --arg built_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg image "$image" \
  --arg binary_sha256 "$(shasum -a 256 "$binary" | cut -d' ' -f1)" \
  --arg litestream_sha256 "$(shasum -a 256 "$litestream" | cut -d' ' -f1)" \
  '{
    schema: ($schema | tonumber),
    mode: "celld2-ungated-fast-loop",
    candidate_commit: $commit,
    built_at: $built_at,
    target: "x86_64-unknown-linux-gnu",
    image: $image,
    celld: {binary_sha256: $binary_sha256},
    litestream: {binary_sha256: $litestream_sha256}
  }' >"$artifact_dir/inventory.json"

if ((upload)); then
  "$ROOT/fleet.sh" upload-celld "$binary" "$commit" "$litestream"
else
  echo "built without uploading; rerun without --build-only after provisioning"
fi
echo "$artifact_dir"
