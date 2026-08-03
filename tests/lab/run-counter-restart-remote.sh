#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
STATE="$ROOT/.state"

transition=restart
if [[ "${1:-}" == --kill ]]; then
  transition=kill
  shift
fi
if [[ $# -lt 1 || $# -gt 3 ]]; then
  echo "usage: ./run-counter-restart-remote.sh [--kill] LABEL [REQUESTS] [CONCURRENCY]" >&2
  exit 2
fi
label=$1
requests=${2:-200}
concurrency=${3:-32}
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
if [[ ! "$requests" =~ ^[1-9][0-9]*$ || ! "$concurrency" =~ ^[1-9][0-9]*$ ]]; then
  echo "requests and concurrency must be positive integers" >&2
  exit 2
fi

out="$STATE/results/$label"
before_label="$label-before"
after_label="$label-after"
for path in "$out" "$STATE/results/$before_label" "$STATE/results/$after_label"; do
  if [[ -e "$path" ]]; then
    echo "result path already exists: $path" >&2
    exit 2
  fi
done
mkdir -p "$out"

"$ROOT/run-example-probe-remote.sh" "$before_label" counter "$requests" "$concurrency" 1
"$ROOT/fleet.sh" "$transition-loaded" | tee "$out/transition.log"
EXAMPLE_PROBE_REUSE_DEPLOYMENT=1 \
  "$ROOT/run-example-probe-remote.sh" "$after_label" counter "$requests" "$concurrency" 1

proof=$(deno run --quiet --allow-read "$ROOT/counter-restart.ts" \
  "$STATE/results/$before_label/summary.json" \
  "$STATE/results/$after_label/summary.json")
jq --arg transition "$transition" '. + {transition:$transition}' \
  <<<"$proof" >"$out/summary.json"
echo "results=$out"
