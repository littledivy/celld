#!/usr/bin/env bash
# How much committed data does a hard kill lose? Writers commit monotonic
# sequence numbers; we SIGKILL, restore, and find the highest CONTIGUOUS seq.
# The gap is the real RPO — the number an engine nameplate must state.
set -uo pipefail
export AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin AWS_REGION=us-east-1
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
SYNC=${1:-2s}; RUNTIME=${2:-25}
RUN=$ROOT/work/rpo; rm -rf "$RUN"; mkdir -p "$RUN"
"$BIN/mc" rm --recursive --force local/cells/rpo >/dev/null 2>&1
URL="s3://cells/rpo/cell?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true"
sqlite3 "$RUN/cell.db" "PRAGMA journal_mode=WAL;CREATE TABLE t(seq INTEGER PRIMARY KEY);" >/dev/null
cat > "$RUN/ls.yml" <<EOF
access-key-id: minioadmin
secret-access-key: minioadmin
l0-retention: 24h
l0-retention-check-interval: 24h
levels:
  - interval: 24h
snapshot:
  interval: 168h
dbs:
  - path: $RUN/cell.db
    replica:
      url: $URL
      sync-interval: $SYNC
EOF
setsid nohup "$BIN/litestream" replicate -config "$RUN/ls.yml" > "$RUN/ls.log" 2>&1 </dev/null &
sleep 3
# commit one row per transaction, as fast as possible, recording commit times
( i=0; while true; do i=$((i+1)); sqlite3 "$RUN/cell.db" "INSERT INTO t(seq) VALUES($i);" 2>/dev/null || break; done ) &
WRITER=$!
sleep "$RUNTIME"
LAST_COMMITTED=$(sqlite3 "$RUN/cell.db" "SELECT max(seq) FROM t;")
kill -9 $WRITER 2>/dev/null
pkill -9 -x litestream          # hard kill: no final sync, no graceful close
sleep 1
rm -f /tmp/rpo.db
"$BIN/litestream" restore -o /tmp/rpo.db "$URL" >/dev/null 2>&1
RESTORED=$(sqlite3 /tmp/rpo.db "SELECT max(seq) FROM t;" 2>&1)
COUNT=$(sqlite3 /tmp/rpo.db "SELECT count(*) FROM t;" 2>&1)
CONTIG=$(sqlite3 /tmp/rpo.db "SELECT count(*) FROM t WHERE seq <= (SELECT COALESCE(min(seq),0)-1 FROM (SELECT seq+1 AS seq FROM t WHERE seq+1 NOT IN (SELECT seq FROM t)));" 2>&1)
INTEG=$(sqlite3 /tmp/rpo.db "PRAGMA integrity_check;" 2>&1|head -1)
LOST=$(( LAST_COMMITTED - ${RESTORED:-0} ))
printf '{"sync_interval":"%s","committed":%s,"restored_max_seq":%s,"restored_count":%s,"rows_lost":%s,"pct_lost":%.2f,"integrity":"%s","gaps":%s}\n' \
  "$SYNC" "$LAST_COMMITTED" "$RESTORED" "$COUNT" "$LOST" \
  "$(echo "scale=4;$LOST*100/$LAST_COMMITTED"|bc)" "$INTEG" "$(( RESTORED - COUNT ))"


