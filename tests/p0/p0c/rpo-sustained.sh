#!/usr/bin/env bash
# RPO at STEADY STATE: write at a controlled sustained rate long enough for
# replication to reach equilibrium, then hard-kill. The answer is expressed in
# SECONDS OF WRITES LOST, which is the number an engine nameplate must state.
set -uo pipefail
export AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin AWS_REGION=us-east-1
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
ROWS_PER_TICK=${1:-100}; SECONDS_RUN=${2:-40}; SYNC=${3:-2s}
RUN=$ROOT/work/rposus; rm -rf "$RUN"; mkdir -p "$RUN"
"$BIN/mc" rm --recursive --force local/cells/rposus >/dev/null 2>&1
URL="s3://cells/rposus/cell?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true"
sqlite3 "$RUN/cell.db" "PRAGMA journal_mode=WAL;CREATE TABLE t(seq INTEGER PRIMARY KEY, ts REAL, pad TEXT);" >/dev/null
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
# sustained: ROWS_PER_TICK rows every 100ms, each tagged with its commit time
( seq=0; END=$(( $(date +%s) + SECONDS_RUN ))
  while [ "$(date +%s)" -lt "$END" ]; do
    S=$((seq+1)); seq=$((seq+ROWS_PER_TICK))
    sqlite3 "$RUN/cell.db" "WITH RECURSIVE s(i) AS (SELECT $S UNION ALL SELECT i+1 FROM s WHERE i<$seq) INSERT INTO t(seq,ts,pad) SELECT i, julianday('now')*86400.0, hex(randomblob(200)) FROM s;" 2>/dev/null || break
    sleep 0.1
  done ) &
W=$!
sleep "$SECONDS_RUN"; kill -9 $W 2>/dev/null; sleep 0.3
COMMITTED=$(sqlite3 "$RUN/cell.db" "SELECT max(seq) FROM t;")
LAST_TS=$(sqlite3 "$RUN/cell.db" "SELECT max(ts) FROM t;")
BYTES=$(du -k "$RUN/cell.db"|cut -f1)
pkill -9 -x litestream; sleep 1
rm -f /tmp/rs.db
"$BIN/litestream" restore -o /tmp/rs.db "$URL" >/dev/null 2>&1
R=$(sqlite3 /tmp/rs.db "SELECT COALESCE(max(seq),0) FROM t;" 2>/dev/null||echo 0)
RTS=$(sqlite3 /tmp/rs.db "SELECT COALESCE(max(ts),0) FROM t;" 2>/dev/null||echo 0)
INTEG=$(sqlite3 /tmp/rs.db "PRAGMA integrity_check;" 2>&1|head -1)
RATE=$(echo "scale=0;$COMMITTED/$SECONDS_RUN"|bc)
LAGS=$(echo "scale=2;$LAST_TS-$RTS"|bc 2>/dev/null||echo "?")
printf '{"sustained_rows_s":%s,"db_kb":%s,"run_s":%s,"committed":%s,"restored":%s,"rows_lost":%s,"RPO_SECONDS":%s,"integrity":"%s"}\n' \
  "$RATE" "$BYTES" "$SECONDS_RUN" "$COMMITTED" "$R" "$((COMMITTED-R))" "$LAGS" "$INTEG"


