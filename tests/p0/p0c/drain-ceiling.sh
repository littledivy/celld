#!/usr/bin/env bash
# Bracket the drain ceiling from ABOVE: the write rate at which replication
# starts falling behind and RPO stops being zero. This is the durability cliff
# and it is the missing error bar on the nameplate.
set -uo pipefail
export AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin AWS_REGION=us-east-1
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
KBPS=${1:-1000}; RUNTIME=${2:-30}
RUN=$ROOT/work/drain; rm -rf "$RUN"; mkdir -p "$RUN"
"$BIN/mc" rm --recursive --force local/cells/drain >/dev/null 2>&1
URL="s3://cells/drain/cell?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true"
sqlite3 "$RUN/cell.db" "PRAGMA journal_mode=WAL;CREATE TABLE t(seq INTEGER PRIMARY KEY, pad BLOB);" >/dev/null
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
      sync-interval: 1s
EOF
setsid nohup "$BIN/litestream" replicate -config "$RUN/ls.yml" > "$RUN/ls.log" 2>&1 </dev/null &
sleep 3
# write KBPS kilobytes/sec in 10 ticks/sec, 4KB rows
ROWS_PER_TICK=$(( KBPS / 10 / 4 )); [ "$ROWS_PER_TICK" -lt 1 ] && ROWS_PER_TICK=1
( seq=0; END=$(( $(date +%s) + RUNTIME ))
  while [ "$(date +%s)" -lt "$END" ]; do
    S=$((seq+1)); seq=$((seq+ROWS_PER_TICK))
    sqlite3 "$RUN/cell.db" "WITH RECURSIVE s(i) AS (SELECT $S UNION ALL SELECT i+1 FROM s WHERE i<$seq) INSERT INTO t(seq,pad) SELECT i, randomblob(4096) FROM s;" 2>/dev/null || break
    sleep 0.1
  done ) &
W=$!
sleep "$RUNTIME"; kill -9 $W 2>/dev/null; sleep 0.3
COMMITTED=$(sqlite3 "$RUN/cell.db" "SELECT COALESCE(max(seq),0) FROM t;")
DBKB=$(du -k "$RUN/cell.db"|cut -f1)
pkill -9 -x litestream; sleep 1
rm -f /tmp/dr.db
"$BIN/litestream" restore -o /tmp/dr.db "$URL" >/dev/null 2>&1
R=$(sqlite3 /tmp/dr.db "SELECT COALESCE(max(seq),0) FROM t;" 2>/dev/null||echo 0)
ACTUAL_KBPS=$(echo "scale=0;$COMMITTED*4/$RUNTIME"|bc)
LOST=$(( COMMITTED - R ))
printf '{"target_kb_s":%s,"actual_kb_s":%s,"db_kb":%s,"committed":%s,"restored":%s,"rows_lost":%s,"seconds_lost":%.2f,"RPO_ZERO":%s}\n' \
  "$KBPS" "$ACTUAL_KBPS" "$DBKB" "$COMMITTED" "$R" "$LOST" \
  "$(echo "scale=2;$LOST*4/($ACTUAL_KBPS+1)"|bc)" "$([ "$LOST" -eq 0 ] && echo true || echo false)"


