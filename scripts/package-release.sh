#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 3 && $# -ne 4 ]]; then
  echo "usage: package-release.sh <binary> <target> <output-directory> [celld|litestream]" >&2
  exit 2
fi

binary=$1
target=$2
output_directory=$3
component=${4:-celld}

case "$target" in
  aarch64-apple-darwin | x86_64-apple-darwin | \
    aarch64-unknown-linux-gnu | x86_64-unknown-linux-gnu) ;;
  *)
    echo "unsupported release target: $target" >&2
    exit 2
    ;;
esac

case "$component" in
  celld | litestream) ;;
  *)
    echo "unsupported release component: $component" >&2
    exit 2
    ;;
esac

if [[ ! -x "$binary" ]]; then
  echo "$component binary is not executable: $binary" >&2
  exit 1
fi

mkdir -p "$output_directory"
archive="$output_directory/$component-$target.gz"

# -n omits the source filename and timestamp, making the gzip envelope
# reproducible when the underlying binary is reproducible.
gzip -9 -n -c "$binary" > "$archive"
echo "$archive"
