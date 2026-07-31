#!/usr/bin/env bash
# Build one exact celld commit as a local linux/amd64 image and install it on
# the release-lab fleet. This is an ungated red/green loop, not a release artifact.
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
  echo "usage: ./fast-candidate.sh [--build-only] [COMMITISH]" >&2
  exit 2
fi
COMMITISH=${1:-HEAD}

cd "$REPO"
commit=$(git rev-parse "$COMMITISH^{commit}")
git cat-file -e "$commit:celld/crates/celld/Cargo.toml"
artifact_dir="$STATE/dev-artifacts/$commit"
mkdir -p "$artifact_dir"
image="celld-release-lab:$commit"
archive="$artifact_dir/celld-release-lab.tar.zst"

if ! command -v docker >/dev/null || ! docker info >/dev/null 2>&1; then
  echo "Docker is required and its daemon must be running" >&2
  exit 1
fi
command -v zstd >/dev/null || {
  echo "zstd is required" >&2
  exit 1
}

cargo_toml=$(git show "$commit:celld/crates/celld/Cargo.toml")
LITESTREAM_VERSION=$(sed -n \
  's/^litestream-version = "\(.*\)"$/\1/p' <<<"$cargo_toml")
LITESTREAM_SHA=$(sed -n \
  's/^litestream-commit = "\(.*\)"$/\1/p' <<<"$cargo_toml")
CELLD_VERSION=$(sed -n \
  's/^version = "\(.*\)"$/\1/p' <<<"$cargo_toml" | head -1)
: "${LITESTREAM_VERSION:?missing LITESTREAM_VERSION}"
: "${LITESTREAM_SHA:?missing LITESTREAM_SHA}"
config_example=$(git show "$commit:tests/release-lab/config.env.example")
ESBUILD_VERSION=$(sed -n \
  's/^LAB_ESBUILD_VERSION=//p' <<<"$config_example")
: "${ESBUILD_VERSION:?missing LAB_ESBUILD_VERSION}"
: "${CELLD_VERSION:?missing CELLD_VERSION}"

if ! docker image inspect "$image" >/dev/null 2>&1; then
  echo "building $image locally for linux/amd64"
  context=$(mktemp -d)
  trap 'rm -rf "$context"' EXIT
  git archive "$commit:celld" | tar -xf - -C "$context"
  docker buildx build \
    --platform linux/amd64 \
    --load \
    --file "$context/Dockerfile" \
    --build-arg "CELLD_COMMIT=$commit" \
    --build-arg "CELLD_VERSION=$CELLD_VERSION" \
    --build-arg "ESBUILD_VERSION=$ESBUILD_VERSION" \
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
actual_version=$(docker image inspect \
  --format '{{ index .Config.Labels "org.opencontainers.image.version" }}' \
  "$image")
if [[ "$actual_version" != "$CELLD_VERSION" ]]; then
  echo "image version mismatch: expected $CELLD_VERSION, got $actual_version" >&2
  exit 1
fi

if [[ ! -f "$archive" ]]; then
  echo "packing $image"
  docker image save "$image" | zstd -T0 -3 -o "$archive"
fi

image_id=$(docker image inspect --format '{{.Id}}' "$image")
archive_sha256=$(shasum -a 256 "$archive" | cut -d' ' -f1)
jq -n \
  --arg commit "$commit" \
  --arg built_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg image "$image" \
  --arg image_id "$image_id" \
  --arg archive_sha256 "$archive_sha256" \
  --arg litestream_version "$LITESTREAM_VERSION" \
  --arg litestream_commit "$LITESTREAM_SHA" \
  --arg esbuild_version "$ESBUILD_VERSION" \
  --arg celld_version "$CELLD_VERSION" \
  '{
    schema: 1,
    mode: "ungated-fast-loop",
    candidate_commit: $commit,
    built_at: $built_at,
    build_host: "local-docker",
    target: "x86_64-unknown-linux-gnu",
    celld_version: $celld_version,
    image: {
      reference: $image,
      id: $image_id,
      archive_sha256: $archive_sha256
    },
    litestream: {
      version: $litestream_version,
      commit: $litestream_commit
    },
    esbuild: {
      version: $esbuild_version
    }
  }' >"$artifact_dir/inventory.json"

if ((upload)); then
  "$ROOT/fleet.sh" upload-image "$archive" "$image" "$commit"
else
  echo "built without uploading; rerun without --build-only after provisioning"
fi
echo "$artifact_dir"
