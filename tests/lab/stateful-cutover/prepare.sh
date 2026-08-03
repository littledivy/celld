#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
variant=${1:-}
if [[ "$variant" != A && "$variant" != B ]]; then
  echo "usage: ./prepare.sh A|B" >&2
  exit 2
fi

printf 'export const VERSION = "%s";\n' "$variant" >"$ROOT/version.js"
echo "prepared stateful cutover version $variant"
