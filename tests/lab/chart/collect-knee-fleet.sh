#!/usr/bin/env bash
# Knee sweep with celld and the closed-loop Deno driver on separate fleet
# nodes: stateless and cell dispatch, swept over concurrency, with celld and
# the generator on different machines so the generator never competes for the
# cores it measures.
#
# Usage: collect-knee-fleet.sh <target-ssh> <target-vpc-ip> <driver-ssh>
#          [stepMs] [output.json]
# The target needs /usr/local/bin/celld and /root/knee-worker.js; the driver
# needs deno.
set -euo pipefail

TARGET_SSH=$1
TARGET_IP=$2
DRIVER_SSH=$3
STEP_MS=${4:-30000}
OUT=${5:-"$(dirname "$0")/data/knee.json"}

PORT=8080
SSH=(ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes)
ROOT=$(cd "$(dirname "$0")" && pwd)

scp -q -o StrictHostKeyChecking=accept-new \
  "$ROOT/fixtures/knee-worker.js" "root@$TARGET_SSH:/root/knee-worker.js"
"${SSH[@]}" "root@$DRIVER_SSH" 'mkdir -p /root/chart' </dev/null
scp -q -o StrictHostKeyChecking=accept-new "$ROOT/load.ts" \
  "$ROOT/drive-remote.ts" "root@$DRIVER_SSH:/root/chart/"

"${SSH[@]}" "root@$TARGET_SSH" "
  pkill -x celld 2>/dev/null; sleep 1
  rm -rf /root/celld-data; mkdir -p /root/celld-data
  setsid sh -c 'ulimit -n 65536; exec env CELLD_ADDR=$TARGET_IP:$PORT \
    CELLD_TEST_SCRIPT_PATH=/root/knee-worker.js \
    CELLD_TEST_DO_CLASSES=Cell CELLD_TEST_DO_BINDINGS=CELL=Cell \
    CELLD_TEST_DATA_DIR=/root/celld-data CELLD_TTL_MS=600000 \
    RUST_LOG=error CELLD_WORKERS=16 \
    /usr/local/bin/celld' >/root/celld.log 2>&1 </dev/null &
  for _ in \$(seq 1 100); do
    curl -sf -m 1 -o /dev/null http://$TARGET_IP:$PORT/health && exit 0
    sleep 0.2
  done
  echo 'celld did not come up' >&2; tail -5 /root/celld.log >&2; exit 1
" </dev/null
trap '"${SSH[@]}" "root@$TARGET_SSH" "pkill -x celld" </dev/null || true' EXIT

host_json=$("${SSH[@]}" "root@$TARGET_SSH" '
  printf "{\"platform\":\"%s-unknown-linux-gnu\",\"cores\":%s}" \
    "$(uname -m)" "$(nproc)"' </dev/null)

# The driver emits one JSON line per step, tagged with its series. Group them
# into {stateless: [...], cell: [...]} for the renderer.
lines=$("${SSH[@]}" "root@$DRIVER_SSH" \
  "deno run -A /root/chart/drive-remote.ts knee http://$TARGET_IP:$PORT $STEP_MS" \
  </dev/null)

echo "$lines" | jq -s \
  --arg collected "$(date -u +%FT%TZ)" \
  --argjson stepMs "$STEP_MS" \
  --argjson host "$host_json" \
  '{collected: $collected, stepMs: $stepMs, host: $host,
    series: (group_by(.series) | map({key: .[0].series,
      value: (map(del(.series)))}) | from_entries)}' > "$OUT"
echo "wrote $OUT" >&2
