#!/usr/bin/env bash
# Isolate-scaling sweep with celld and wrk on separate fleet nodes: the
# compute workload and hello world, each at every isolate ceiling 1..16.
#
# This replaces the Deno-driver scaling arm of remote.sh: one Deno process
# caps near 20k rps and the public network costs another 20%, so that
# harness measured itself (wiki/designs/isolate-scaling-harness-bound.md).
#
# Usage: collect-scaling-fleet.sh <target-ssh> <target-vpc-ip> <driver-ssh>
#          [plan] [output.json]
# The target needs /usr/local/bin/celld (release build) and
# /root/knee-worker.js; the driver needs wrk.
set -euo pipefail

TARGET_SSH=$1
TARGET_IP=$2
DRIVER_SSH=$3
PLAN=${4:-}
OUT=${5:-"$(dirname "$0")/data/scaling.json"}

PORT=8080
# Optional: PRELOAD=/path/to/alloc.so runs celld under LD_PRELOAD, and the
# library's name is recorded in the output so the chart cannot silently
# claim a stock build.
PRELOAD=${PRELOAD:-}
ITERATIONS=60000
DURATION=12
CONNS=768
THREADS=16
CAPS=($(seq 1 16))
SSH=(ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes)

start_celld() {
  "${SSH[@]}" "root@$TARGET_SSH" "
    pkill -x celld 2>/dev/null; sleep 1
    rm -rf /root/celld-data; mkdir -p /root/celld-data
    setsid env ${PRELOAD:+LD_PRELOAD=$PRELOAD} CELLD_ADDR=$TARGET_IP:$PORT \
      CELLD_TEST_SCRIPT_PATH=/root/knee-worker.js \
      CELLD_TEST_DO_CLASSES=Cell CELLD_TEST_DO_BINDINGS=CELL=Cell \
      CELLD_TEST_DATA_DIR=/root/celld-data CELLD_TTL_MS=600000 \
      RUST_LOG=error CELLD_MAX_STATELESS_ISOLATES=$1 CELLD_WORKERS=16 \
      /usr/local/bin/celld >/root/celld.log 2>&1 </dev/null &
    for _ in \$(seq 1 100); do
      curl -sf -m 1 -o /dev/null http://$TARGET_IP:$PORT/health && exit 0
      sleep 0.2
    done
    echo 'celld did not come up' >&2; tail -5 /root/celld.log >&2; exit 1
  " </dev/null
}
trap '"${SSH[@]}" "root@$TARGET_SSH" "pkill -x celld" </dev/null || true' EXIT

# Busy percentage from /proc/stat deltas: top's first sample averages since
# boot, which reads as idle no matter the load. Installed on both nodes —
# the generator's busy% is recorded so a flat step can be told apart from a
# generator that ran out of steam.
for node in "$TARGET_SSH" "$DRIVER_SSH"; do
  "${SSH[@]}" "root@$node" 'cat > /root/cpubusy.sh <<"EOF"
#!/bin/bash
read -r _ a b c d rest < /proc/stat; i1=$d; t1=$((a+b+c+d))
sleep "${1:-4}"
read -r _ a b c d rest < /proc/stat; i2=$d; t2=$((a+b+c+d))
echo "$(( 100 - (100 * (i2-i1) / (t2-t1)) ))"
EOF
chmod +x /root/cpubusy.sh' </dev/null
done

# The host block is measured, not transcribed. The plan name is provisioning
# metadata, so it is the one argument the box cannot answer.
host_json=$("${SSH[@]}" "root@$TARGET_SSH" '
  cpu=$(lscpu | sed -n "s/^Model name: *//p")
  ghz=$(awk -F: "/cpu MHz/ {printf \"%.1f\", \$2/1000; exit}" /proc/cpuinfo)
  printf "{\"cpu\":\"%s\",\"ghz\":%s,\"cores\":%s,\"memGb\":%s,\"platform\":\"%s\"}" \
    "$cpu" "$ghz" "$(nproc)" "$(free -g | awk "NR==2{print \$2+1}")" \
    "$(uname -m)-$(uname -s | tr A-Z a-z)"' </dev/null)

# measure <name> <url> — one full 1..16 sweep, samples into $samples.
measure() {
  local name=$1 url=$2
  samples=()
  for cap in "${CAPS[@]}"; do
    start_celld "$cap"
    # /proc/stat busy% over the middle of the wrk window, on both nodes, so
    # ramp-up and teardown are not in the sample.
    "${SSH[@]}" "root@$TARGET_SSH" \
      'sleep 2; /root/cpubusy.sh 8 > /root/busy.out' </dev/null &
    local srvpid=$!
    "${SSH[@]}" "root@$DRIVER_SSH" \
      'sleep 2; /root/cpubusy.sh 8 > /root/busy.out' </dev/null &
    local genpid=$!
    local out
    out=$("${SSH[@]}" "root@$DRIVER_SSH" \
      "wrk -t$THREADS -c$CONNS -d${DURATION}s --latency '$url' 2>&1" </dev/null)
    wait "$srvpid" "$genpid"
    local rps p50 bad busy genbusy body_ok
    rps=$(awk '/^Requests\/sec:/ {print $2}' <<<"$out")
    p50=$(awk '/^ *50%/ {sub(/ms$/,"",$2); print $2}' <<<"$out")
    bad=$(awk '/Non-2xx/ {print $NF}' <<<"$out")
    busy=$("${SSH[@]}" "root@$TARGET_SSH" 'cat /root/busy.out' </dev/null)
    genbusy=$("${SSH[@]}" "root@$DRIVER_SSH" 'cat /root/busy.out' </dev/null)
    # wrk gates on status alone, so verify the body once per step: a wall of
    # 200s with the wrong payload must not count as a measurement.
    body_ok=$("${SSH[@]}" "root@$DRIVER_SSH" \
      "curl -sf -m 2 '$url' | grep -c '\"ok\":true'" </dev/null)
    if [[ -n "$bad" || "$body_ok" != 1 ]]; then
      echo "$name $cap not clean: non2xx=${bad:-0} body_ok=$body_ok" >&2
      exit 1
    fi
    echo "$name isolates=$cap rps=$rps p50=${p50}ms" \
      "busy=${busy}% gen=${genbusy}%" >&2
    samples+=("{\"isolates\":$cap,\"rps\":$rps,\"p50\":$p50,
      \"serverBusyPct\":$busy,\"generatorBusyPct\":$genbusy}")
  done
}

measure cpu "http://$TARGET_IP:$PORT/w/cpu?iterations=$ITERATIONS&seed=1"
cpu_samples=$(printf '%s\n' "${samples[@]}" | jq -s .)
measure noop "http://$TARGET_IP:$PORT/w/noop?seed=1"
noop_samples=$(printf '%s\n' "${samples[@]}" | jq -s .)

commit=$(git -C "$(dirname "$0")" rev-parse --short HEAD)
jq -n \
  --arg collected "$(date -u +%FT%TZ)" \
  --arg generator "wrk -t$THREADS -c$CONNS" \
  --arg network "private VPC addresses" \
  --arg plan "$PLAN" \
  --arg commit "$commit" \
  --arg preload "$(basename "$PRELOAD" 2>/dev/null || true)" \
  --argjson host "$host_json" \
  --argjson iterations "$ITERATIONS" \
  --argjson durationMs "$((DURATION * 1000))" \
  --argjson concurrency "$CONNS" \
  --argjson cpu "$cpu_samples" \
  --argjson noop "$noop_samples" \
  '{collected: $collected, commit: $commit, generator: $generator,
    preload: (if $preload == "" then null else $preload end),
    network: $network, concurrency: $concurrency, iterations: $iterations,
    durationMs: $durationMs, host: ($host + {plan: $plan}),
    workloads: [
      {name: "cpu", iterations: $iterations, samples: $cpu},
      {name: "noop", samples: $noop}
    ]}' > "$OUT"
echo "wrote $OUT" >&2
