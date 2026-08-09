#!/usr/bin/env bash
# The shedding run: a linear overload ramp against a node with a hard
# admission bound, driven open-loop from a second fleet node.
#
# Usage: collect-shedding.sh <target-ssh> <target-vpc-ip> <driver-ssh>
#          [plan] [output.json]
# The target needs /usr/local/bin/celld and /root/knee-worker.js; the
# driver needs deno.
set -euo pipefail

TARGET_SSH=$1
TARGET_IP=$2
DRIVER_SSH=$3
PLAN=${4:-}
OUT=${5:-"$(dirname "$0")/data/shedding.json"}

PORT=8080
MAX_REQUESTS=32
SLOW_MS=50
DUR_S=600
RATE_FROM=100
RATE_TO=1300
SSH=(ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes)

# Ship the fixture: the run must measure this tree's worker, not whatever
# an earlier run left on the box.
scp -q -o StrictHostKeyChecking=accept-new \
  "$(dirname "$0")/fixtures/knee-worker.js" "root@$TARGET_SSH:/root/knee-worker.js"

"${SSH[@]}" "root@$TARGET_SSH" "
  pkill -x celld 2>/dev/null; sleep 1
  rm -rf /root/celld-data; mkdir -p /root/celld-data
  setsid env CELLD_ADDR=$TARGET_IP:$PORT \
    CELLD_TEST_SCRIPT_PATH=/root/knee-worker.js \
    CELLD_TEST_DO_CLASSES=Cell CELLD_TEST_DO_BINDINGS=CELL=Cell \
    CELLD_TEST_DATA_DIR=/root/celld-data CELLD_TTL_MS=600000 \
    RUST_LOG=error CELLD_MAX_REQUESTS=$MAX_REQUESTS CELLD_WORKERS=16 \
    /usr/local/bin/celld >/root/celld.log 2>&1 </dev/null &
  for _ in \$(seq 1 100); do
    curl -sf -m 1 -o /dev/null http://$TARGET_IP:$PORT/health && exit 0
    sleep 0.2
  done
  echo 'celld did not come up' >&2; tail -5 /root/celld.log >&2; exit 1
" </dev/null
trap '"${SSH[@]}" "root@$TARGET_SSH" "pkill -x celld" </dev/null || true' EXIT

host_json=$("${SSH[@]}" "root@$TARGET_SSH" '
  cpu=$(lscpu | sed -n "s/^Model name: *//p")
  ghz=$(awk -F: "/cpu MHz/ {printf \"%.1f\", \$2/1000; exit}" /proc/cpuinfo)
  printf "{\"cpu\":\"%s\",\"ghz\":%s,\"cores\":%s,\"memGb\":%s}" \
    "$cpu" "$ghz" "$(nproc)" "$(free -g | awk "NR==2{print \$2+1}")"' </dev/null)

scp -q -o StrictHostKeyChecking=accept-new \
  "$(dirname "$0")/drive-shed.ts" "root@$DRIVER_SSH:/root/drive-shed.ts"
run_json=$("${SSH[@]}" "root@$DRIVER_SSH" \
  "deno run --allow-net /root/drive-shed.ts \
    http://$TARGET_IP:$PORT $DUR_S $RATE_FROM $RATE_TO $SLOW_MS 10" </dev/null)

commit=$(git -C "$(dirname "$0")" rev-parse --short HEAD)
jq -n \
  --arg collected "$(date -u +%FT%TZ)" \
  --arg commit "$commit" \
  --arg plan "$PLAN" \
  --argjson host "$host_json" \
  --argjson maxRequests "$MAX_REQUESTS" \
  --argjson run "$run_json" \
  '{collected: $collected, commit: $commit, maxRequests: $maxRequests,
    host: ($host + {plan: $plan}), network: "private VPC addresses"}
   + $run' > "$OUT"
echo "wrote $OUT" >&2
