#!/usr/bin/env bash
# Crash DURING epoch rotation. Rotation is:
#   1. CAS own.json to epoch N+1   (you are now owner of record)
#   2. restore the cell from .../e{N}/
#   3. start replicating to .../e{N+1}/
#   4. serve
# Crashing between 1 and 3 leaves an owner of record with NO durable data at its
# own epoch. The question this asks: can the NEXT owner still find the data?
set -uo pipefail
export AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin AWS_REGION=us-east-1
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
CRASH_AT=${1:-during_restore}
RUN=$ROOT/work/rot; rm -rf "$RUN"; mkdir -p "$RUN/a" "$RUN/b" "$RUN/c"
"$BIN/mc" rm --recursive --force local/cells/rot >/dev/null 2>&1
U() { echo "s3://cells/rot/cell/e$1?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true"; }
cfg() { cat > "$RUN/$1.yml" <<EOF
access-key-id: minioadmin
secret-access-key: minioadmin
l0-retention: 24h
l0-retention-check-interval: 24h
levels:
  - interval: 24h
snapshot:
  interval: 168h
dbs:
  - path: $RUN/$1/cell.db
    replica:
      url: $(U $2)
      sync-interval: 1s
EOF
}

# --- epoch 1: node A commits 200 rows ---
sqlite3 "$RUN/a/cell.db" "PRAGMA journal_mode=WAL;CREATE TABLE t(seq INTEGER PRIMARY KEY);" >/dev/null
cfg a 1
setsid nohup "$BIN/litestream" replicate -config "$RUN/a.yml" > "$RUN/a.log" 2>&1 </dev/null &
sleep 3
sqlite3 "$RUN/a/cell.db" "WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM s WHERE i<200) INSERT INTO t SELECT i FROM s;"
sleep 4
COMMITTED=$(sqlite3 "$RUN/a/cell.db" "SELECT max(seq) FROM t;")
pkill -9 -x litestream; sleep 1     # A dies hard

# --- epoch 2: node B rotates, and crashes at the chosen point ---
cfg b 2
case "$CRASH_AT" in
  after_cas)        : ;;                                   # nothing restored, nothing written
  during_restore)   timeout 0.25 "$BIN/litestream" restore -o "$RUN/b/cell.db" "$(U 1)" >/dev/null 2>&1 || true ;;
  after_restore)    "$BIN/litestream" restore -o "$RUN/b/cell.db" "$(U 1)" >/dev/null 2>&1 ;;
  after_first_write)
      "$BIN/litestream" restore -o "$RUN/b/cell.db" "$(U 1)" >/dev/null 2>&1
      setsid nohup "$BIN/litestream" replicate -config "$RUN/b.yml" > "$RUN/b.log" 2>&1 </dev/null &
      sleep 3; sqlite3 "$RUN/b/cell.db" "INSERT INTO t(seq) VALUES(201);"; sleep 3
      pkill -9 -x litestream; sleep 1 ;;
esac

E1=$("$BIN/mc" ls --recursive local/cells/rot/cell/e1 2>/dev/null | wc -l)
E2=$("$BIN/mc" ls --recursive local/cells/rot/cell/e2 2>/dev/null | wc -l)

# --- epoch 3: node C takes over. Which prefix does it restore from? ---
# naive strategy: "restore from my epoch minus one" == e2
rm -f "$RUN/c/naive.db"
"$BIN/litestream" restore -o "$RUN/c/naive.db" "$(U 2)" >/dev/null 2>&1
NAIVE=$(sqlite3 "$RUN/c/naive.db" "SELECT COALESCE(max(seq),0) FROM t;" 2>/dev/null || echo "RESTORE_FAILED")
# correct strategy: highest epoch prefix that actually HAS objects
LATEST=$("$BIN/mc" ls local/cells/rot/cell/ 2>/dev/null | awk '{print $NF}' | tr -d '/' | sed 's/^e//' | sort -n | while read e; do
  [ "$("$BIN/mc" ls --recursive local/cells/rot/cell/e$e 2>/dev/null | wc -l)" -gt 0 ] && echo "$e"; done | tail -1)
rm -f "$RUN/c/smart.db"
"$BIN/litestream" restore -o "$RUN/c/smart.db" "$(U ${LATEST:-1})" >/dev/null 2>&1
SMART=$(sqlite3 "$RUN/c/smart.db" "SELECT COALESCE(max(seq),0) FROM t;" 2>/dev/null || echo "RESTORE_FAILED")

printf '{"crash_at":"%s","committed_at_e1":%s,"e1_objects":%s,"e2_objects":%s,"naive_restore_from_e2":"%s","latest_nonempty_epoch":%s,"smart_restore":"%s"}\n' \
  "$CRASH_AT" "$COMMITTED" "$E1" "$E2" "$NAIVE" "${LATEST:-1}" "$SMART"


