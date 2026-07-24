#!/usr/bin/env bash
# Restore time vs database size. This IS the failover number: a node dies and
# another must reconstruct the cell before it can serve. spec-sheet §4 predicts
# failover = lease TTL + restore; this measures the restore term.
set -uo pipefail
export AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin AWS_REGION=us-east-1
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
RUN=$ROOT/work/restore; rm -rf "$RUN"; mkdir -p "$RUN"
"$BIN/mc" rm --recursive --force local/cells/restore >/dev/null 2>&1
S3() { echo "s3://cells/restore/db$1?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true"; }

for ROWS in 1000 10000 100000 500000; do
  D="$RUN/db$ROWS"; mkdir -p "$D"
  sqlite3 "$D/cell.db" "PRAGMA journal_mode=WAL;CREATE TABLE t(k INTEGER PRIMARY KEY, v TEXT);" >/dev/null
  cat > "$RUN/$ROWS.yml" <<EOF
access-key-id: minioadmin
secret-access-key: minioadmin
l0-retention: 24h
l0-retention-check-interval: 24h
levels:
  - interval: 24h
snapshot:
  interval: 168h
dbs:
  - path: $D/cell.db
    replica:
      url: $(S3 $ROWS)
      sync-interval: 2s
EOF
  setsid nohup "$BIN/litestream" replicate -config "$RUN/$ROWS.yml" > "$RUN/$ROWS.log" 2>&1 </dev/null &
  sleep 3
  # write in batches so the LTX chain has realistic depth
  for b in $(seq 1 10); do
    sqlite3 "$D/cell.db" "INSERT INTO t(v) SELECT hex(randomblob(64)) FROM generate_series(1,$((ROWS/10)));" 2>/dev/null \
      || sqlite3 "$D/cell.db" "WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM s WHERE i<$((ROWS/10))) INSERT INTO t(v) SELECT hex(randomblob(64)) FROM s;"
    sleep 0.3
  done
  sleep 6
  SIZE_KB=$(du -k "$D/cell.db" | cut -f1)
  OBJS=$("$BIN/mc" ls --recursive local/cells/restore/db$ROWS 2>/dev/null | wc -l)
  BYTES=$("$BIN/mc" du local/cells/restore/db$ROWS 2>/dev/null | awk '{print $1}')
  pkill -9 -x litestream; sleep 1
  rm -f /tmp/r.db
  T0=$(date +%s.%N)
  "$BIN/litestream" restore -o /tmp/r.db "$(S3 $ROWS)" >/dev/null 2>&1
  T1=$(date +%s.%N)
  OK=$(sqlite3 /tmp/r.db "SELECT count(*) FROM t;" 2>&1)
  INTEG=$(sqlite3 /tmp/r.db "PRAGMA integrity_check;" 2>&1 | head -1)
  printf '{"rows":%s,"db_kb":%s,"ltx_objects":%s,"bucket_size":"%s","restore_s":%.2f,"restored_rows":%s,"integrity":"%s"}\n' \
    "$ROWS" "$SIZE_KB" "$OBJS" "${BYTES:-?}" "$(echo "$T1-$T0"|bc)" "$OK" "$INTEG"
done


