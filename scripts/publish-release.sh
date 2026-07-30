#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat >&2 <<'EOF'
usage:
  publish-release.sh upload <commit-sha> <artifact-directory> [channel]
  publish-release.sh promote <commit-sha> <channel>

Required environment:
  R2_ENDPOINT
  R2_BUCKET
  AWS_ACCESS_KEY_ID
  AWS_SECRET_ACCESS_KEY
EOF
  exit 2
}

[[ $# -ge 1 ]] || usage
action=$1
shift

: "${R2_ENDPOINT:?R2_ENDPOINT is required}"
: "${R2_BUCKET:?R2_BUCKET is required}"
: "${AWS_ACCESS_KEY_ID:?AWS_ACCESS_KEY_ID is required}"
: "${AWS_SECRET_ACCESS_KEY:?AWS_SECRET_ACCESS_KEY is required}"
export AWS_REGION="${AWS_REGION:-auto}"
export AWS_EC2_METADATA_DISABLED=true
AWS_COMMAND="${AWS_COMMAND:-aws}"

aws_r2() {
  "$AWS_COMMAND" "$@" --endpoint-url "$R2_ENDPOINT"
}

validate_commit() {
  [[ "$1" =~ ^([0-9a-f]{40}|[0-9a-f]{64})$ ]] || {
    echo "invalid commit SHA: $1" >&2
    exit 2
  }
}

validate_channel() {
  [[ "$1" == "edge" || "$1" == "stable" ]] || {
    echo "invalid release channel: $1" >&2
    exit 2
  }
}

promote() {
  local commit=$1
  local channel=$2
  validate_commit "$commit"
  validate_channel "$channel"

  local release_prefix="public/releases/$commit"
  if ! aws_r2 s3api head-object \
    --bucket "$R2_BUCKET" \
    --key "$release_prefix/release.json" >/dev/null 2>&1; then
    echo "release $commit is not present in R2" >&2
    exit 1
  fi

  local pointer
  pointer=$(mktemp)
  printf '%s\n' "$commit" > "$pointer"
  if ! aws_r2 s3 cp "$pointer" \
    "s3://$R2_BUCKET/public/releases/channels/$channel" \
    --content-type "text/plain; charset=utf-8" \
    --cache-control "no-store" \
    --no-progress; then
    rm -f "$pointer"
    return 1
  fi
  rm -f "$pointer"
  echo "promoted $commit to $channel"
}

case "$action" in
  upload)
    [[ $# -eq 2 || $# -eq 3 ]] || usage
    commit=$1
    artifact_directory=$2
    channel=${3:-edge}
    validate_commit "$commit"
    validate_channel "$channel"

    for name in \
      celld-aarch64-apple-darwin.gz \
      celld-x86_64-apple-darwin.gz \
      celld-aarch64-unknown-linux-gnu.gz \
      celld-x86_64-unknown-linux-gnu.gz \
      litestream-aarch64-apple-darwin.gz \
      litestream-x86_64-apple-darwin.gz \
      litestream-aarch64-unknown-linux-gnu.gz \
      litestream-x86_64-unknown-linux-gnu.gz \
      LICENSE \
      LITESTREAM_LICENSE \
      third-party-notices.md \
      SECURITY.md \
      support.md \
      limitations.md \
      SHA256SUMS \
      release.json; do
      [[ -f "$artifact_directory/$name" ]] || {
        echo "missing release artifact: $artifact_directory/$name" >&2
        exit 1
      }
    done

    release_prefix="public/releases/$commit"
    if aws_r2 s3api head-object \
      --bucket "$R2_BUCKET" \
      --key "$release_prefix/release.json" >/dev/null 2>&1; then
      existing=$(mktemp)
      trap 'rm -f "$existing"' EXIT
      aws_r2 s3 cp \
        "s3://$R2_BUCKET/$release_prefix/SHA256SUMS" \
        "$existing" --no-progress
      if ! cmp -s "$existing" "$artifact_directory/SHA256SUMS"; then
        echo "R2 already contains different artifacts for $commit" >&2
        exit 1
      fi
      for name in \
        celld-aarch64-apple-darwin.gz \
        celld-x86_64-apple-darwin.gz \
        celld-aarch64-unknown-linux-gnu.gz \
        celld-x86_64-unknown-linux-gnu.gz \
        litestream-aarch64-apple-darwin.gz \
        litestream-x86_64-apple-darwin.gz \
        litestream-aarch64-unknown-linux-gnu.gz \
        litestream-x86_64-unknown-linux-gnu.gz \
        LICENSE \
        LITESTREAM_LICENSE \
        third-party-notices.md \
        SECURITY.md \
        support.md \
        limitations.md; do
        if ! aws_r2 s3api head-object \
          --bucket "$R2_BUCKET" \
          --key "$release_prefix/$name" >/dev/null 2>&1; then
          echo "R2 release $commit is missing $name" >&2
          exit 1
        fi
      done
      echo "release $commit already exists with matching checksums"
    else
      for archive in "$artifact_directory"/celld-*.gz "$artifact_directory"/litestream-*.gz; do
        aws_r2 s3 cp "$archive" \
          "s3://$R2_BUCKET/$release_prefix/$(basename "$archive")" \
          --content-type "application/gzip" \
          --cache-control "public, max-age=31536000, immutable" \
          --no-progress
      done
      for document in \
        LICENSE \
        LITESTREAM_LICENSE \
        third-party-notices.md \
        SECURITY.md \
        support.md \
        limitations.md; do
        aws_r2 s3 cp "$artifact_directory/$document" \
          "s3://$R2_BUCKET/$release_prefix/$document" \
          --content-type "text/plain; charset=utf-8" \
          --cache-control "public, max-age=31536000, immutable" \
          --no-progress
      done
      aws_r2 s3 cp "$artifact_directory/SHA256SUMS" \
        "s3://$R2_BUCKET/$release_prefix/SHA256SUMS" \
        --content-type "text/plain; charset=utf-8" \
        --cache-control "public, max-age=31536000, immutable" \
        --no-progress
      # release.json is the completeness marker and is deliberately uploaded last.
      aws_r2 s3 cp "$artifact_directory/release.json" \
        "s3://$R2_BUCKET/$release_prefix/release.json" \
        --content-type "application/json; charset=utf-8" \
        --cache-control "public, max-age=31536000, immutable" \
        --no-progress
      echo "uploaded release $commit"
    fi
    promote "$commit" "$channel"
    ;;
  promote)
    [[ $# -eq 2 ]] || usage
    promote "$1" "$2"
    ;;
  *)
    usage
    ;;
esac
