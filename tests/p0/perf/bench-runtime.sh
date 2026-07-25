#!/usr/bin/env bash
# Same-host celld request-path benchmark. The caller supplies exact binaries so
# a release candidate can be compared with its pre-change SHA without replacing
# either checkout or relying on a globally installed celld.
set -euo pipefail

if [[ $# -lt 4 || $# -gt 5 ]]; then
  echo "usage: $0 BINARY LABEL SCRIPT URL [PORT]" >&2
  exit 2
fi

BINARY=$1
LABEL=$2
SCRIPT=$3
URL_PATH=$4
PORT=${5:-18080}

BOMBARDIER=${BOMBARDIER:-bombardier}
S3_STATS_URL=${S3_STATS_URL:-http://127.0.0.1:9501/stats}
S3_ENDPOINT=${S3_ENDPOINT:-http://127.0.0.1:9500}
CELLS_BUCKET=${CELLS_BUCKET:-cells-perf}
LITESTREAM_BIN=${LITESTREAM_BIN:-litestream}
BENCH_DURATION=${BENCH_DURATION:-15s}
BENCH_CONNECTIONS=${BENCH_CONNECTIONS:-20}
# Parent/candidate pairs must present the same node identity. Otherwise the
# second process can observe the first process's still-live cell lease at the
# reused loopback address and proxy recursively to itself.
BENCH_NODE=${BENCH_NODE:-perf-${SCRIPT}}
RUN_DIR=$(mktemp -d "/tmp/celld-perf.${LABEL}.XXXXXX")
PID=
SAMPLER=

cleanup() {
  if [[ -n "${SAMPLER:-}" ]]; then
    kill "$SAMPLER" 2>/dev/null || true
  fi
  if [[ -n "${PID:-}" ]]; then
    kill -TERM -- "-$PID" 2>/dev/null || true
    for _ in $(seq 1 40); do
      kill -0 "$PID" 2>/dev/null || break
      sleep 0.1
    done
    kill -KILL -- "-$PID" 2>/dev/null || true
  fi
  rm -rf "$RUN_DIR"
}
trap cleanup EXIT

cd "$RUN_DIR"
mkdir -p watch
env \
  AWS_ACCESS_KEY_ID="${AWS_ACCESS_KEY_ID:-minioadmin}" \
  AWS_SECRET_ACCESS_KEY="${AWS_SECRET_ACCESS_KEY:-minioadmin}" \
  AWS_REGION="${AWS_REGION:-us-east-1}" \
  AWS_EC2_METADATA_DISABLED=true \
  CELLD_CLOUD=off \
  S3_ENDPOINT="$S3_ENDPOINT" \
  CELLS_BUCKET="$CELLS_BUCKET" \
  CELLS_SCRIPT="$SCRIPT" \
  CELLS_CELLS="" \
  CELLS_NODE="$BENCH_NODE" \
  CELLS_TTL_MS=600000 \
  CELLS_IDLE_EVICT_S=3600 \
  CELLS_WORKERS=2 \
  CELLD_ADDR="127.0.0.1:$PORT" \
  CELLS_ADVERTISE="127.0.0.1:$PORT" \
  CELLS_WATCH="$RUN_DIR/watch" \
  LITESTREAM_BIN="$LITESTREAM_BIN" \
  RUST_LOG=warn \
  setsid "$BINARY" >celld.log 2>&1 < /dev/null &
PID=$!

URL="http://127.0.0.1:${PORT}${URL_PATH}"
ready=false
for _ in $(seq 1 120); do
  if curl -fsS -o /dev/null "$URL" 2>/dev/null; then
    ready=true
    break
  fi
  if ! kill -0 "$PID" 2>/dev/null; then
    break
  fi
  sleep 0.25
done
if [[ "$ready" != true ]]; then
  echo "celld failed to become ready:" >&2
  tail -100 celld.log >&2
  exit 1
fi
sleep 2

IDLE_RSS_KB=$(awk '/VmRSS/{print $2}' "/proc/$PID/status")
OPS_BEFORE=$(curl -fsS "$S3_STATS_URL")
: >rss
(
  while [[ -d "/proc/$PID" ]]; do
    awk '/VmRSS/{print $2}' "/proc/$PID/status" 2>/dev/null || true
    sleep 0.1
  done
) >rss &
SAMPLER=$!

"$BOMBARDIER" \
  -c "$BENCH_CONNECTIONS" \
  -d "$BENCH_DURATION" \
  -l \
  --print r \
  "$URL" >bombardier.txt

kill "$SAMPLER" 2>/dev/null || true
SAMPLER=
OPS_AFTER=$(curl -fsS "$S3_STATS_URL")
PEAK_RSS_KB=$(sort -n rss | tail -1)
RPS=$(awk '/Reqs\/sec/{print $2}' bombardier.txt)
P50=$(awk '$1 == "50%" {print $2}' bombardier.txt)
P99=$(awk '$1 == "99%" {print $2}' bombardier.txt)
MAX=$(awk '$1 == "Latency" && NF == 4 {print $4}' bombardier.txt)
RESPONSES=$(awk '
  /2xx/ {
    for (i = 1; i <= NF; i++) {
      if ($i == "2xx") {
        value = $(i + 2)
        gsub(/,/, "", value)
        print value
      }
    }
  }
' bombardier.txt)
BUCKET_OPS=$(jq -cn \
  --argjson before "$OPS_BEFORE" \
  --argjson after "$OPS_AFTER" \
  '$after.ops
    | to_entries
    | map({key: .key, value: (.value - ($before.ops[.key] // 0))})
    | map(select(.value != 0))
    | from_entries')

jq -cn \
  --arg label "$LABEL" \
  --arg script "$SCRIPT" \
  --arg path "$URL_PATH" \
  --arg rps "$RPS" \
  --arg p50 "$P50" \
  --arg p99 "$P99" \
  --arg max "$MAX" \
  --arg responses "$RESPONSES" \
  --argjson idle_rss_kb "$IDLE_RSS_KB" \
  --argjson peak_rss_kb "$PEAK_RSS_KB" \
  --argjson bucket_ops "$BUCKET_OPS" \
  '{
    label: $label,
    script: $script,
    path: $path,
    rps: ($rps | tonumber),
    p50: $p50,
    p99: $p99,
    max: $max,
    responses_2xx: ($responses | tonumber),
    idle_rss_mb: ($idle_rss_kb / 1024),
    peak_rss_mb: ($peak_rss_kb / 1024),
    bucket_ops_during_load: $bucket_ops
  }'
