#!/usr/bin/env bash
# P0-A: litestream at N databases.
# Gates (wiki/spec-sheet.md, PLAN.md Stage 0):
#   G0.1 idle bucket ops per DB per hour == 0
#   G0.2 RSS per DB <= 500 KB
#   G0.3 startup to steady <= 300 s
set -uo pipefail
N=${1:-100}
IDLE=${2:-120}          # idle observation window, seconds
ROOT=${ROOT:-$HOME/p0}
RUN=$ROOT/work/p0a-$N
BIN=$ROOT/bin
PROXY=http://127.0.0.1:9501
S3=http://127.0.0.1:9500

ulimit -n 1048576 2>/dev/null || ulimit -n 65535 2>/dev/null || true
echo "ulimit -n = $(ulimit -n)"

rm -rf "$RUN"; mkdir -p "$RUN/dbs"
"$BIN/mc" rm --recursive --force local/cells/p0a-$N >/dev/null 2>&1

echo "[1/5] creating $N databases"
t0=$(date +%s.%N)
for i in $(seq 1 "$N"); do
  sqlite3 "$RUN/dbs/cell$i.db" \
    "PRAGMA journal_mode=WAL; CREATE TABLE t(k INTEGER PRIMARY KEY, v TEXT); INSERT INTO t(v) VALUES('seed');" >/dev/null
done
t1=$(date +%s.%N)
echo "    created in $(echo "$t1-$t0"|bc)s"

echo "[2/5] writing config"
{
  echo "access-key-id: minioadmin"
  echo "secret-access-key: minioadmin"
  echo "dbs:"
  for i in $(seq 1 "$N"); do
    echo "  - path: $RUN/dbs/cell$i.db"
    echo "    replica:"
    echo "      url: s3://cells/p0a-$N/cell$i?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true"
  done
} > "$RUN/litestream.yml"

echo "[3/5] starting litestream, waiting for steady state"
curl -s "$PROXY/reset" >/dev/null
tstart=$(date +%s.%N)
setsid nohup "$BIN/litestream" replicate -config "$RUN/litestream.yml" \
  > "$RUN/litestream.log" 2>&1 < /dev/null &
sleep 1
LSPID=$(pgrep -f "litestream replicate -config $RUN/litestream.yml" | head -1)
[ -z "$LSPID" ] && { echo "FATAL: litestream did not start"; tail -20 "$RUN/litestream.log"; exit 1; }

# steady state = ops delta over a 10s window drops below N/10 (or 5, whichever bigger)
prev=0; steady=0; waited=0
thresh=$(( N/10 )); [ "$thresh" -lt 5 ] && thresh=5
while [ "$waited" -lt 300 ]; do
  sleep 10; waited=$((waited+10))
  cur=$(curl -s "$PROXY/stats" | jq '[.ops[]]|add // 0')
  d=$(( cur - prev )); prev=$cur
  echo "    t=${waited}s total_ops=$cur delta=$d"
  if [ "$d" -le "$thresh" ]; then steady=1; break; fi
done
tsteady=$(date +%s.%N)
STARTUP=$(echo "$tsteady-$tstart"|bc)
echo "    steady=$steady after ${STARTUP}s"

echo "[4/5] measuring idle for ${IDLE}s (ZERO writes)"
RSS_KB=$(awk '/VmRSS/{print $2}' /proc/$LSPID/status)
FDS=$(ls /proc/$LSPID/fd 2>/dev/null | wc -l)
THREADS=$(awk '/Threads/{print $2}' /proc/$LSPID/status)
curl -s "$PROXY/reset" >/dev/null
sleep "$IDLE"
IDLE_JSON=$(curl -s "$PROXY/stats")
IDLE_OPS=$(echo "$IDLE_JSON" | jq '[.ops[]]|add // 0')
RSS_KB2=$(awk '/VmRSS/{print $2}' /proc/$LSPID/status)

echo "[5/5] results"
python3 - "$N" "$IDLE" "$IDLE_OPS" "$RSS_KB" "$RSS_KB2" "$FDS" "$THREADS" "$STARTUP" "$IDLE_JSON" <<'PY' | tee "$ROOT/results/p0a-$N.json"
import json,sys
n,idle,ops,rss,rss2,fds,thr,startup,detail = sys.argv[1:10]
n=int(n); idle=int(idle); ops=int(ops); rss=int(rss); rss2=int(rss2)
ops_per_db_hr = (ops/idle*3600)/n if n else 0
print(json.dumps({
 "n_dbs":n,
 "idle_window_s":idle,
 "idle_ops_total":ops,
 "idle_ops_per_db_per_hour":round(ops_per_db_hr,4),
 "G0_1_pass": ops==0,
 "rss_kb":rss, "rss_kb_after_idle":rss2,
 "rss_kb_per_db":round(rss/n,2) if n else 0,
 "G0_2_pass": (rss/n)<=500 if n else None,
 "fds":int(fds), "fds_per_db":round(int(fds)/n,2) if n else 0,
 "threads":int(thr),
 "startup_s":round(float(startup),1),
 "G0_3_pass": float(startup)<=300,
 "idle_ops_detail": json.loads(detail)["ops"],
}, indent=2))
PY
kill "$LSPID" 2>/dev/null


