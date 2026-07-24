#!/usr/bin/env bash
# RPO as a function of WRITE RATE. The earlier per-row test lost nothing even at
# a 10s sync interval, but a bulk-insert test lost 50k rows — so the variable is
# how fast the WAL grows versus how fast litestream drains it. This finds where
# replication falls behind, which is the real durability error bar.
set -uo pipefail
export AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin AWS_REGION=us-east-1
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
BATCH=${1:-1000}; BATCHES=${2:-20}; SYNC=${3:-2s}
RUN=$ROOT/work/rporate; rm -rf "$RUN"; mkdir -p "$RUN"
"$BIN/mc" rm --recursive --force local/cells/rporate >/dev/null 2>&1
URL="s3://cells/rporate/cell?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true"
sqlite3 "$RUN/cell.db" "PRAGMA journal_mode=WAL;CREATE TABLE t(seq INTEGER PRIMARY KEY, pad TEXT);" >/dev/null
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
T0=$(date +%s.%N)
for b in $(seq 1 "$BATCHES"); do
  START=$(( (b-1)*BATCH + 1 )); END=$(( b*BATCH ))
  sqlite3 "$RUN/cell.db" "WITH RECURSIVE s(i) AS (SELECT $START UNION ALL SELECT i+1 FROM s WHERE i<$END) INSERT INTO t(seq,pad) SELECT i, hex(randomblob(256)) FROM s;"
done
T1=$(date +%s.%N)
COMMITTED=$(sqlite3 "$RUN/cell.db" "SELECT max(seq) FROM t;")
ELAPSED=$(echo "$T1-$T0"|bc)
RATE=$(echo "scale=0;$COMMITTED/$ELAPSED"|bc)
pkill -9 -x litestream; sleep 1     # hard kill, no final sync
rm -f /tmp/rr.db
"$BIN/litestream" restore -o /tmp/rr.db "$URL" >/dev/null 2>&1
R=$(sqlite3 /tmp/rr.db "SELECT COALESCE(max(seq),0) FROM t;" 2>/dev/null || echo 0)
INTEG=$(sqlite3 /tmp/rr.db "PRAGMA integrity_check;" 2>&1|head -1)
LOST=$(( COMMITTED - R ))
printf '{"write_rate_rows_s":%s,"row_bytes":~280,"committed":%s,"restored":%s,"rows_lost":%s,"pct_lost":%.2f,"seconds_of_writes_lost":%.1f,"integrity":"%s"}\n' \
  "$RATE" "$COMMITTED" "$R" "$LOST" \
  "$(echo "scale=4;$LOST*100/$COMMITTED"|bc)" \
  "$(echo "scale=2;$LOST/($RATE+1)"|bc)" "$INTEG"


