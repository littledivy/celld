#!/usr/bin/env bash
# Resident-cell density: marginal RSS per trivial cell, one isolate + one
# thread each. Activates cells on demand against the `density` fixture and
# samples celld + litestream RSS at checkpoints, so the slope — not the
# intercept — is the reported number.
#
# usage: density.sh BINARY [CHECKPOINTS...]   (default 100 250 500 1000)
set -uo pipefail

BIN=${1:?usage: density.sh BINARY [checkpoints...]}
shift
CHECKPOINTS=("$@")
[ ${#CHECKPOINTS[@]} -eq 0 ] && CHECKPOINTS=(100 250 500 1000)

MC=${MC:-$HOME/bin/mc}
BUCKET=${CELLS_BUCKET:-cells}
S3_ENDPOINT=${S3_ENDPOINT:-http://127.0.0.1:9000}
LITESTREAM_BIN=${LITESTREAM_BIN:-$HOME/bin/litestream}
PORT=${PORT:-8080}
FIXTURE=${FIXTURE:-$(cd "$(dirname "$0")/density" && pwd)}
RUN=${RUN:-/tmp/density}
SETTLE=${SETTLE:-15}

# A resident cell holds several descriptors (SQLite db/wal/shm plus its
# replication registration). The stock 1024 soft limit caps a node at ~250
# cells and the rest fail with "unable to open database file", so raise it
# before measuring — `sudo prlimit --nofile=1048576 -- su $USER -c ...` if the
# hard limit is in the way.
ulimit -n 1048576 2>/dev/null || ulimit -n "$(ulimit -Hn)" 2>/dev/null || true
echo "{\"ulimit_n\":$(ulimit -n)}"

# -x, not -f: an -f pattern also matches this script's own argv and kills it.
pkill -9 -x celld 2>/dev/null; pkill -9 -x litestream-head 2>/dev/null
sleep 1
rm -rf "$RUN"; mkdir -p "$RUN"
"$MC" rm --recursive --force "local/$BUCKET/cells" "local/$BUCKET/nodes" \
  "local/$BUCKET/deploy" >/dev/null 2>&1
"$MC" cp -q "$FIXTURE/index.js" "$FIXTURE/manifest.json" \
  "local/$BUCKET/deploy/density/v1/" >/dev/null
"$MC" cp -q "$FIXTURE/current.json" "local/$BUCKET/deploy/" >/dev/null

env AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin \
  AWS_REGION=us-east-1 AWS_EC2_METADATA_DISABLED=true CELLD_CLOUD=off \
  S3_ENDPOINT="$S3_ENDPOINT" CELLS_BUCKET="$BUCKET" CELLS_CELLS="" \
  CELLS_NODE=dens CELLS_TTL_MS=600000 CELLS_IDLE_EVICT_S=100000 \
  CELLS_WORKERS=2 CELLD_ADDR="127.0.0.1:$PORT" \
  CELLS_ADVERTISE="127.0.0.1:$PORT" CELLS_WATCH="$RUN/watch" \
  LITESTREAM_BIN="$LITESTREAM_BIN" RUST_LOG=warn \
  setsid "$BIN" >"$RUN/celld.log" 2>&1 </dev/null &
P=$!

for _ in $(seq 1 120); do
  curl -fsS -o /dev/null -m 2 "http://127.0.0.1:$PORT/warm" 2>/dev/null && break
  sleep 0.5
done
sleep "$SETTLE"
LS=$(pgrep -P "$P" | head -1)

rss() { awk '/VmRSS/{print $2}' "/proc/$1/status" 2>/dev/null || echo 0; }
thr() { awk '/Threads/{print $2}' "/proc/$1/status" 2>/dev/null || echo 0; }
disk() { du -sk "$RUN/watch" 2>/dev/null | cut -f1; }
fds() { ls "/proc/$1/fd" 2>/dev/null | wc -l; }

sample() { # label n
  echo "{\"n\":$2,\"label\":\"$1\",\"celld_kb\":$(rss "$P"),\"litestream_kb\":$(rss "$LS")\
,\"threads\":$(thr "$P"),\"ls_threads\":$(thr "$LS"),\"celld_fds\":$(fds "$P")\
,\"ls_fds\":$(fds "$LS"),\"disk_kb\":$(disk),\"rss_free_mb\":$(free -m|awk '/Mem:/{print $7}')}"
}

# The `/warm` request above already activated one cell; baseline is measured
# after it, so the reported slope never includes worker-tier startup.
sample baseline 1

done_n=1
for target in "${CHECKPOINTS[@]}"; do
  for i in $(seq "$done_n" $((target - 1))); do
    echo "http://127.0.0.1:$PORT/c$i"
  done | xargs -P 4 -n 50 curl -fsS -m 30 --retry 2 >/dev/null
  done_n=$target
  sleep "$SETTLE"
  sample active "$target"
done

# Replication settles after activation; watch the tail so the reported slope is
# a steady-state number rather than a snapshot of in-flight LTX buffers.
for t in 1 2 3 4; do
  sleep 60
  sample "settle+${t}m" "$done_n"
done

echo "--- smaps_rollup celld ---"; cat "/proc/$P/smaps_rollup" 2>/dev/null
echo "--- status celld ---"
grep -E 'VmRSS|VmSize|VmData|Threads|RssAnon|RssFile|RssShmem' "/proc/$P/status"
echo "--- errors ---"
grep -icE 'panic|error' "$RUN/celld.log"
kill -9 "$P" 2>/dev/null; pkill -9 litestream-head 2>/dev/null
echo DONE
