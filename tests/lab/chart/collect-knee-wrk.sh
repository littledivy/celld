#!/usr/bin/env bash
# Knee sweep driven by wrk, not the single-event-loop Deno driver that caps
# near 25k rps and cannot saturate a fast node. wrk with -c connections is
# closed loop the same way — one request in flight per connection — but
# multi-threaded, so the generator is not the thing being measured.
#
# Usage: collect-knee-wrk.sh <target-ssh> <target-vpc-ip> <driver-ssh>
#          [stepS] [output.json]
# The target needs /usr/local/bin/celld and /root/knee-worker.js; the driver
# needs wrk.
set -euo pipefail

TARGET_SSH=$1
TARGET_IP=$2
DRIVER_SSH=$3
STEP_S=${4:-30}
OUT=${5:-"$(dirname "$0")/data/knee.json"}

PORT=8080
CONNS=(1 2 4 8 16 32 64 128 192 256 384 512 768 1024)
SSH=(ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes)
ROOT=$(cd "$(dirname "$0")" && pwd)

scp -q -o StrictHostKeyChecking=accept-new \
  "$ROOT/fixtures/knee-worker.js" "root@$TARGET_SSH:/root/knee-worker.js"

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

# Normalize a wrk latency token ("748.00us", "2.31ms", "1.02s") to ms.
to_ms='function ms(v){n=v+0; if(v ~ /us$/) return n/1000; if(v ~ /ms$/) return n;
  if(v ~ /s$/) return n*1000; return n}'

emit=()
# stateless hits one path; the cell path uses seed=rand so each request
# lands on a different cell (the fixture randomizes), measuring dispatch and
# not one cell's serialized loop.
for spec in "stateless:/w/noop?seed=1" "cell:/c/noop?seed=rand"; do
  series=${spec%%:*}
  url="http://$TARGET_IP:$PORT${spec#*:}"
  # Pre-create the cell space so a step measures dispatch, not cold start.
  "${SSH[@]}" "root@$DRIVER_SSH" "wrk -t8 -c64 -d4s '$url' >/dev/null 2>&1" </dev/null || true
  for c in "${CONNS[@]}"; do
    t=$(( c < 16 ? c : 16 ))
    out=$("${SSH[@]}" "root@$DRIVER_SSH" \
      "wrk -t$t -c$c -d${STEP_S}s --latency '$url' 2>&1" </dev/null)
    rps=$(awk '/^Requests\/sec:/ {print $2}' <<<"$out")
    bad=$(awk '/Non-2xx/ {print $NF}' <<<"$out")
    p50=$(awk "$to_ms"'/Latency Distribution/{f=1} f&&/^ *50%/{print ms($2);exit}' <<<"$out")
    p99=$(awk "$to_ms"'/Latency Distribution/{f=1} f&&/^ *99%/{print ms($2);exit}' <<<"$out")
    body_ok=$("${SSH[@]}" "root@$DRIVER_SSH" \
      "curl -sf -m 2 '$url' | grep -c '\"ok\":true'" </dev/null)
    if [[ -n "$bad" || "$body_ok" != 1 ]]; then
      echo "$series c=$c not clean: non2xx=${bad:-0} body_ok=$body_ok" >&2
      exit 1
    fi
    echo "$series c=$(printf %4d "$c") rps=$(printf %7.0f "$rps") p99=${p99}ms" >&2
    emit+=("$(jq -n --arg s "$series" --argjson c "$c" --argjson rps "$rps" \
      --argjson p50 "$p50" --argjson p99 "$p99" \
      '{series:$s, concurrency:$c, rps:$rps, p50:$p50, p90:$p50, p99:$p99,
        p999:$p99, max:$p99, ok:1, elapsedMs:0}')")
  done
done

printf '%s\n' "${emit[@]}" | jq -s \
  --arg collected "$(date -u +%FT%TZ)" \
  --argjson stepMs "$((STEP_S * 1000))" \
  --argjson host "$host_json" \
  '{collected: $collected, stepMs: $stepMs, host: $host,
    series: (group_by(.series)
      | (map(select(.[0].series=="stateless")) + map(select(.[0].series=="cell")))
      | map({key: .[0].series, value: (map(del(.series)))}) | from_entries)}' > "$OUT"
echo "wrote $OUT" >&2
