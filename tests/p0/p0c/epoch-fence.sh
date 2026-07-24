#!/usr/bin/env bash
# Does epoch-in-prefix fencing actually work? Node A owns cell at epoch 1 and
# writes to .../e1/. Ownership moves; node B takes over at epoch 2, restores
# from e1, and writes to .../e2/. A is a zombie and keeps writing to e1.
# Correct outcome: B's chain is clean, A's zombie writes are orphaned in a dead
# prefix and cannot corrupt B.
set -uo pipefail
export AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin AWS_REGION=us-east-1
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
RUN=$ROOT/work/epoch; rm -rf "$RUN"; mkdir -p "$RUN/A" "$RUN/B"
"$BIN/mc" rm --recursive --force local/cells/epoch >/dev/null 2>&1
S3() { echo "s3://cells/epoch/cell1/e$1?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true"; }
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
      url: $(S3 $2)
      sync-interval: 2s
EOF
}
sqlite3 "$RUN/A/cell.db" "PRAGMA journal_mode=WAL;CREATE TABLE t(k INTEGER PRIMARY KEY,who TEXT);" >/dev/null
cfg A 1
echo "== epoch 1: node A owns, writes committed1..10 =="
setsid nohup "$BIN/litestream" replicate -config "$RUN/A.yml" > "$RUN/A.log" 2>&1 </dev/null &
sleep 4
for i in $(seq 1 10); do sqlite3 "$RUN/A/cell.db" "INSERT INTO t(who) VALUES('committed$i');"; done
sleep 6
echo "   e1 objects: $("$BIN/mc" ls --recursive local/cells/epoch/cell1/e1 2>/dev/null | wc -l)"

echo "== takeover: B restores from e1 =="
"$BIN/litestream" restore -o "$RUN/B/cell.db" "$(S3 1)" 2>&1 | tail -1
echo "   B restored rows: $(sqlite3 "$RUN/B/cell.db" 'SELECT count(*) FROM t;' 2>&1)"

echo "== B resumes at epoch 2; A is now a ZOMBIE still writing to e1 =="
cfg B 2
setsid nohup "$BIN/litestream" replicate -config "$RUN/B.yml" > "$RUN/B.log" 2>&1 </dev/null &
sleep 4
for i in $(seq 11 20); do
  sqlite3 "$RUN/B/cell.db" "INSERT INTO t(who) VALUES('newowner$i');"
  sqlite3 "$RUN/A/cell.db" "INSERT INTO t(who) VALUES('ZOMBIE$i');"
done
sleep 8

echo "== bucket layout =="
"$BIN/mc" ls --recursive local/cells/epoch/cell1 2>/dev/null | awk '{print $NF}' | sed -E 's|/[0-9]+-[0-9]+\.ltx|/*.ltx|' | sort | uniq -c
echo "== restore the CURRENT epoch (e2) =="
rm -f /tmp/e2.db; "$BIN/litestream" restore -o /tmp/e2.db "$(S3 2)" 2>&1 | tail -1
echo "   rows=$(sqlite3 /tmp/e2.db 'SELECT count(*) FROM t;' 2>&1)"
echo "   committed(pre-takeover)=$(sqlite3 /tmp/e2.db "SELECT count(*) FROM t WHERE who LIKE 'committed%';" 2>&1)"
echo "   newowner(post-takeover)=$(sqlite3 /tmp/e2.db "SELECT count(*) FROM t WHERE who LIKE 'newowner%';" 2>&1)"
echo "   ZOMBIE leakage=$(sqlite3 /tmp/e2.db "SELECT count(*) FROM t WHERE who LIKE 'ZOMBIE%';" 2>&1)  <-- MUST BE 0"
echo "   integrity=$(sqlite3 /tmp/e2.db 'PRAGMA integrity_check;' 2>&1|head -1)"
pkill -9 -x litestream


