#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}

transition=restart
case "${1:-}" in
  --kill) transition=kill; shift ;;
  --host-loss) transition=host-loss; shift ;;
esac
if [[ $# -lt 1 || $# -gt 3 ]]; then
  echo "usage: ./run-counter-restart-remote.sh [--kill|--host-loss] LABEL [REQUESTS] [CONCURRENCY]" >&2
  exit 2
fi
label=$1
requests=${2:-200}
concurrency=${3:-32}
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
if [[ "$transition" == host-loss && ! "$label" =~ ^[a-z0-9][a-z0-9-]{0,40}$ ]]; then
  echo "--host-loss LABEL must be a lowercase slug of at most 41 characters" >&2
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
if [[ "$transition" == host-loss ]]; then
  {
    "$ROOT/fleet.sh" sync-loaded
    "$ROOT/fleet.sh" stop-all
    "$ROOT/fleet.sh" fresh-local-state "$label-host-loss"
    "$ROOT/fleet.sh" start-loaded
    "$ROOT/fleet.sh" wait-ready 180
  } | tee "$out/transition.log"
else
  "$ROOT/fleet.sh" "$transition-loaded" | tee "$out/transition.log"
fi
EXAMPLE_PROBE_REUSE_DEPLOYMENT=1 \
  "$ROOT/run-example-probe-remote.sh" "$after_label" counter "$requests" "$concurrency" 1

proof=$(deno run --quiet --allow-read "$ROOT/counter-restart.ts" \
  "$STATE/results/$before_label/summary.json" \
  "$STATE/results/$after_label/summary.json")
jq --arg transition "$transition" '. + {transition:$transition}' \
  <<<"$proof" >"$out/summary.json"
echo "results=$out"
