#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 4 ]]; then
  echo "usage: $0 LABEL BINARY SERVER_SCRIPT PORT" >&2
  exit 2
fi

LABEL=$1
BINARY=$2
SERVER_SCRIPT=$3
PORT=$4
BOMBARDIER=${BOMBARDIER:-bombardier}
BENCH_DURATION=${BENCH_DURATION:-15s}
BENCH_CONNECTIONS=${BENCH_CONNECTIONS:-50}
RUN_DIR=$(mktemp -d "/tmp/reference-perf.${LABEL}.XXXXXX")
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
if [[ "$LABEL" == deno* ]]; then
  PORT=$PORT setsid "$BINARY" run --allow-net --allow-env "$SERVER_SCRIPT" \
    >server.log 2>&1 < /dev/null &
else
  PORT=$PORT setsid "$BINARY" run "$SERVER_SCRIPT" \
    >server.log 2>&1 < /dev/null &
fi
PID=$!
URL="http://127.0.0.1:$PORT/"
for _ in $(seq 1 100); do
  curl -fsS -o /dev/null "$URL" 2>/dev/null && break
  kill -0 "$PID" 2>/dev/null || {
    cat server.log >&2
    exit 1
  }
  sleep 0.1
done

IDLE_RSS_KB=$(awk '/VmRSS/{print $2}' "/proc/$PID/status")
(
  while [[ -d "/proc/$PID" ]]; do
    awk '/VmRSS/{print $2}' "/proc/$PID/status" 2>/dev/null || true
    sleep 0.1
  done
) >rss &
SAMPLER=$!
"$BOMBARDIER" -c "$BENCH_CONNECTIONS" -d "$BENCH_DURATION" -l --print r \
  "$URL" >bombardier.txt
kill "$SAMPLER" 2>/dev/null || true
SAMPLER=

jq -cn \
  --arg benchmark_label "$LABEL" \
  --arg rps "$(awk '/Reqs\/sec/{print $2}' bombardier.txt)" \
  --arg p50 "$(awk '$1 == "50%" {print $2}' bombardier.txt)" \
  --arg p99 "$(awk '$1 == "99%" {print $2}' bombardier.txt)" \
  --arg max "$(awk '$1 == "Latency" && NF == 4 {print $4}' bombardier.txt)" \
  --argjson idle_rss_kb "$IDLE_RSS_KB" \
  --argjson peak_rss_kb "$(sort -n rss | tail -1)" \
  '{
    label: $benchmark_label,
    rps: ($rps | tonumber),
    p50: $p50,
    p99: $p99,
    max: $max,
    idle_rss_mb: ($idle_rss_kb / 1024),
    peak_rss_mb: ($peak_rss_kb / 1024)
  }'
