#!/usr/bin/env bash
# P0-C: does anything stop two writers replicating the same cell to the same
# bucket prefix? This is the split-brain case the whole single-writer promise
# depends on. Tests whether litestream's native lease protects us, or whether
# fencing must be entirely ours.
set -uo pipefail
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
RUN=$ROOT/work/split; rm -rf "$RUN"; mkdir -p "$RUN/nodeA" "$RUN/nodeB"
PREFIX="split/cell1"
"$BIN/mc" rm --recursive --force "local/cells/$PREFIX" >/dev/null 2>&1

mkdb() { sqlite3 "$1" "PRAGMA journal_mode=WAL;CREATE TABLE t(k INTEGER PRIMARY KEY,who TEXT);" >/dev/null; }
cfg() { # $1=dir $2=node
cat > "$RUN/$2.yml" <<EOF
access-key-id: minioadmin
secret-access-key: minioadmin
l0-retention: 24h
l0-retention-check-interval: 24h
levels:
  - interval: 24h
snapshot:
  interval: 168h
dbs:
  - path: $RUN/$2/cell.db
    replica:
      url: s3://cells/$PREFIX?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true
      sync-interval: 2s
EOF
}

mkdb "$RUN/nodeA/cell.db"; cfg "$RUN/nodeA" nodeA
echo "== node A starts, writes 10 rows =="
setsid nohup "$BIN/litestream" replicate -config "$RUN/nodeA.yml" > "$RUN/A.log" 2>&1 </dev/null &
sleep 5
for i in $(seq 1 10); do sqlite3 "$RUN/nodeA/cell.db" "INSERT INTO t(who) VALUES('A$i');"; done
sleep 6
echo "   A rows: $(sqlite3 "$RUN/nodeA/cell.db" 'SELECT count(*) FROM t;')"

echo "== node B restores the SAME cell and starts replicating to the SAME prefix =="
"$BIN/litestream" restore -config "$RUN/nodeB.yml" -o "$RUN/nodeB/cell.db" \
  "s3://cells/$PREFIX?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true" 2>&1 | tail -2 || true
[ -f "$RUN/nodeB/cell.db" ] || { echo "   (restore by URL failed; seeding B from A's file)"; cp "$RUN/nodeA/cell.db" "$RUN/nodeB/cell.db"; }
cfg "$RUN/nodeB" nodeB
setsid nohup "$BIN/litestream" replicate -config "$RUN/nodeB.yml" > "$RUN/B.log" 2>&1 </dev/null &
sleep 5

echo "== BOTH now write concurrently =="
for i in $(seq 11 20); do
  sqlite3 "$RUN/nodeA/cell.db" "INSERT INTO t(who) VALUES('A$i');"
  sqlite3 "$RUN/nodeB/cell.db" "INSERT INTO t(who) VALUES('B$i');"
done
sleep 8

echo "== did either process refuse? =="
echo "   A errors: $(grep -ciE 'lease|fenced|conflict|error' "$RUN/A.log")"
echo "   B errors: $(grep -ciE 'lease|fenced|conflict|error' "$RUN/B.log")"
grep -hiE "lease|fenced|conflict|error" "$RUN/A.log" "$RUN/B.log" | tail -4
echo "== local divergence =="
echo "   A rows: $(sqlite3 "$RUN/nodeA/cell.db" 'SELECT count(*) FROM t;')  B rows: $(sqlite3 "$RUN/nodeB/cell.db" 'SELECT count(*) FROM t;')"
echo "== what is actually in the bucket? =="
"$BIN/mc" ls --recursive "local/cells/$PREFIX" 2>/dev/null | tail -6
echo "== restore the bucket state and see whose writes survived =="
rm -f /tmp/final.db
"$BIN/litestream" restore -config "$RUN/nodeA.yml" -o /tmp/final.db "$RUN/nodeA/cell.db" 2>&1 | tail -2
echo "   restored rows: $(sqlite3 /tmp/final.db 'SELECT count(*) FROM t;' 2>&1)"
echo "   A-writes: $(sqlite3 /tmp/final.db "SELECT count(*) FROM t WHERE who LIKE 'A%';" 2>&1)  B-writes: $(sqlite3 /tmp/final.db "SELECT count(*) FROM t WHERE who LIKE 'B%';" 2>&1)"
echo "   integrity: $(sqlite3 /tmp/final.db 'PRAGMA integrity_check;' 2>&1 | head -1)"
pkill -9 -x litestream


