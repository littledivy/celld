#!/usr/bin/env bash
# The fault-chart capacity sweep: closed-loop verified steps from a driver
# VM through the front door, then one direct-node run to price the LB hop.
# The knee is the last step whose verified rps gain over the previous step
# is at least 10% (wiki/designs/fault-chart-protocol.md).
#
# Usage: capacity-sweep.sh <driver-ssh> <lb-url> <direct-url> <path-template>
#          [out.json]
set -euo pipefail

DRIVER_SSH=$1
LB_URL=$2
DIRECT_URL=$3
TEMPLATE=$4
OUT=${5:-"$(dirname "$0")/chart/data/fault-capacity.json"}
STEPS=${STEPS:-256,512,1024,2048}
STEP_S=${STEP_S:-20}

SSH=(ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes)
HERE=$(cd "$(dirname "$0")" && pwd)

"${SSH[@]}" "$DRIVER_SSH" "mkdir -p /root/sweep && ulimit -n 65536"
scp -q "$HERE/chart/load.ts" "$HERE/chart/sweep-runner.ts" "$DRIVER_SSH:/root/sweep/"

lb=$("${SSH[@]}" "$DRIVER_SSH" \
  "cd /root/sweep && ulimit -n 65536 && deno run -A sweep-runner.ts '$LB_URL' '$STEPS' $STEP_S '$TEMPLATE'")
direct=$("${SSH[@]}" "$DRIVER_SSH" \
  "cd /root/sweep && ulimit -n 65536 && deno run -A sweep-runner.ts '$DIRECT_URL' '${STEPS%%,*}' $STEP_S '$TEMPLATE'")

mkdir -p "$(dirname "$OUT")"
jq -n --argjson lb "$lb" --argjson direct "$direct" \
  '{collected: (now | todate), lb: $lb, direct: $direct,
    knee: ($lb.samples | to_entries |
      reduce .[] as $e (null;
        if $e.key == 0 or ($e.value.rps > 1.10 * $lb.samples[$e.key - 1].rps)
        then $e.value.concurrency else . end))}' > "$OUT"
jq '{knee, steps: [.lb.samples[] | {concurrency, rps, p99}],
     direct: [.direct.samples[] | {concurrency, rps, p99}]}' "$OUT"
