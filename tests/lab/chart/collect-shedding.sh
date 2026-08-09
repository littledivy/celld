#!/usr/bin/env bash
# The shedding run at fleet scale: wrk2 steps an open-loop offered rate
# from well under the admission bound to deep overload, while a low-rate
# sidecar measures the served set's latency with per-status accounting —
# wrk2's percentiles mix 200s with 503s, so latency truth needs a probe
# that tells them apart.
#
# Usage: collect-shedding.sh <target-ssh> <target-vpc-ip> <driver-ssh>
#          [plan] [output.json]
# The target needs /usr/local/bin/celld; the driver needs wrk2 and deno.
set -euo pipefail

TARGET_SSH=$1
TARGET_IP=$2
DRIVER_SSH=$3
PLAN=${4:-}
OUT=${5:-"$(dirname "$0")/data/shedding.json"}

PORT=8080
MAX_REQUESTS=1024
SLOW_MS=5
STEP_S=20
RATES=($(seq 20000 20000 320000))
CONNS=3072
SIDECAR_RPS=300
# Optional: WAIT_MS sets CELLD_ADMISSION_WAIT_MS on the server, so the
# bounded-wait middle gear can be A/B'd against refuse-at-once (0).
WAIT_MS=${WAIT_MS:-}
SSH=(ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes)

scp -q -o StrictHostKeyChecking=accept-new \
  "$(dirname "$0")/fixtures/knee-worker.js" "root@$TARGET_SSH:/root/knee-worker.js"
scp -q -o StrictHostKeyChecking=accept-new \
  "$(dirname "$0")/drive-shed.ts" "root@$DRIVER_SSH:/root/drive-shed.ts"

"${SSH[@]}" "root@$TARGET_SSH" "
  pkill -x celld 2>/dev/null; sleep 1
  rm -rf /root/celld-data; mkdir -p /root/celld-data
  setsid sh -c 'ulimit -n 65536; exec env \
    ${WAIT_MS:+CELLD_ADMISSION_WAIT_MS=$WAIT_MS} CELLD_ADDR=$TARGET_IP:$PORT \
    CELLD_TEST_SCRIPT_PATH=/root/knee-worker.js \
    CELLD_TEST_DO_CLASSES=Cell CELLD_TEST_DO_BINDINGS=CELL=Cell \
    CELLD_TEST_DATA_DIR=/root/celld-data CELLD_TTL_MS=600000 \
    RUST_LOG=error CELLD_MAX_REQUESTS=$MAX_REQUESTS \
    CELLD_MAX_STATELESS_ISOLATES=16 CELLD_WORKERS=16 \
    /usr/local/bin/celld' >/root/celld.log 2>&1 </dev/null &
  for _ in \$(seq 1 100); do
    curl -sf -m 1 -o /dev/null http://$TARGET_IP:$PORT/health && exit 0
    sleep 0.2
  done
  echo 'celld did not come up' >&2; tail -5 /root/celld.log >&2; exit 1
" </dev/null
trap '"${SSH[@]}" "root@$TARGET_SSH" "pkill -x celld" </dev/null || true' EXIT

"${SSH[@]}" "root@$TARGET_SSH" 'cat > /root/cpubusy.sh <<"EOF"
#!/bin/bash
read -r _ a b c d rest < /proc/stat; i1=$d; t1=$((a+b+c+d))
sleep "${1:-4}"
read -r _ a b c d rest < /proc/stat; i2=$d; t2=$((a+b+c+d))
echo "$(( 100 - (100 * (i2-i1) / (t2-t1)) ))"
EOF
chmod +x /root/cpubusy.sh' </dev/null

host_json=$("${SSH[@]}" "root@$TARGET_SSH" '
  cpu=$(lscpu | sed -n "s/^Model name: *//p")
  ghz=$(awk -F: "/cpu MHz/ {printf \"%.1f\", \$2/1000; exit}" /proc/cpuinfo)
  printf "{\"cpu\":\"%s\",\"ghz\":%s,\"cores\":%s,\"memGb\":%s}" \
    "$cpu" "$ghz" "$(nproc)" "$(free -g | awk "NR==2{print \$2+1}")"' </dev/null)

# The bound is slots over hold time, and the hold is measured, not the
# nominal timer: a "5 ms" handler holds its slot for ~6.5 ms once dispatch
# is included, and pretending otherwise misstates the theoretical line.
hold_ms=$("${SSH[@]}" "root@$DRIVER_SSH" "
  for _ in 1 2 3 4 5 6 7 8; do
    curl -sf -m 2 -o /dev/null -w '%{time_total}\n' \
      'http://$TARGET_IP:$PORT/w/slow?ms=$SLOW_MS'
  done | sort -n | awk 'NR==4 {printf \"%.1f\", \$1 * 1000}'" </dev/null)

# measure <name> <url> — one full stepped sweep, steps into $steps.
measure() {
  local name=$1 url=$2
  steps=()
  for R in "${RATES[@]}"; do
  "${SSH[@]}" "root@$TARGET_SSH" \
    'sleep 5; /root/cpubusy.sh 10 > /root/busy.out' </dev/null &
  busypid=$!
  "${SSH[@]}" "root@$DRIVER_SSH" \
    "deno run --allow-net /root/drive-shed.ts http://$TARGET_IP:$PORT \
      $STEP_S $SIDECAR_RPS $SIDECAR_RPS '$side_path' $STEP_S \
      2>/dev/null > /root/sidecar.json" </dev/null &
  sidepid=$!
  wrk_out=$("${SSH[@]}" "root@$DRIVER_SSH" \
    "ulimit -n 65536; wrk2 -t16 -c$CONNS -R $R -d${STEP_S}s \
      '$url' 2>&1" </dev/null)
  wait "$busypid" "$sidepid"
  requests=$(awk '/requests in/ {print $1}' <<<"$wrk_out")
  non2xx=$(awk '/Non-2xx/ {print $NF}' <<<"$wrk_out")
  sockerr=$(awk -F'connect |, read |, write |, timeout ' \
    '/Socket errors/ {print $2 + $3 + $4 + $5}' <<<"$wrk_out")
  busy=$("${SSH[@]}" "root@$TARGET_SSH" 'cat /root/busy.out' </dev/null)
  side=$("${SSH[@]}" "root@$DRIVER_SSH" 'cat /root/sidecar.json' </dev/null)
  step=$(jq -n \
    --argjson rate "$R" \
    --argjson requests "$requests" \
    --argjson non2xx "${non2xx:-0}" \
    --argjson sockerr "${sockerr:-0}" \
    --argjson busy "$busy" \
    --argjson side "$side" \
    '{rate: $rate, requests: $requests, non2xx: $non2xx,
      sockErrors: $sockerr, serverBusyPct: $busy,
      sidecar: ($side.buckets[0])}')
  steps+=("$step")
  echo "$name R=$R served=$(( (requests - ${non2xx:-0}) / STEP_S ))/s" \
    "shed=$(( ${non2xx:-0} / STEP_S ))/s busy=${busy}%" >&2
  done
}

# The sidecar probes the same route as the bulk load, so its latencies
# and bodies describe the traffic being charted.
side_path="/w/slow?ms=$SLOW_MS"
measure slow "http://$TARGET_IP:$PORT/w/slow?ms=$SLOW_MS"
slow_steps=$(printf '%s\n' "${steps[@]}" | jq -s .)
side_path="/w/noop?seed=1"
measure noop "http://$TARGET_IP:$PORT/w/noop?seed=1"
noop_steps=$(printf '%s\n' "${steps[@]}" | jq -s .)

commit=$(git -C "$(dirname "$0")" rev-parse --short HEAD)
jq -n \
  --arg collected "$(date -u +%FT%TZ)" \
  --arg commit "$commit" \
  --arg plan "$PLAN" \
  --argjson host "$host_json" \
  --argjson maxRequests "$MAX_REQUESTS" \
  --argjson ms "$SLOW_MS" \
  --argjson holdMs "$hold_ms" \
  --argjson stepS "$STEP_S" \
  --argjson sidecarRps "$SIDECAR_RPS" \
  --argjson slow "$slow_steps" \
  --argjson noop "$noop_steps" \
  '{collected: $collected, commit: $commit, maxRequests: $maxRequests,
    ms: $ms, holdMs: $holdMs, stepS: $stepS, sidecarRps: $sidecarRps,
    generator: "wrk2, stepped constant-rate, plus a deno sidecar",
    network: "private VPC addresses", host: ($host + {plan: $plan}),
    workloads: [
      {name: "slow", steps: $slow},
      {name: "noop", steps: $noop}
    ]}' > "$OUT"
echo "wrote $OUT" >&2
