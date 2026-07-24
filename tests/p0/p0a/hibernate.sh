#!/usr/bin/env bash
# Does litestream's ~1 MB/database cost apply to REGISTERED databases only?
# i.e. can a hibernating cell be unregistered and its memory returned?
set -uo pipefail
N=${1:-200}
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
RUN=$ROOT/work/hib; rm -rf "$RUN"; mkdir -p "$RUN/dbs"
SOCK=$RUN/ls.sock

for i in $(seq 1 "$N"); do
  sqlite3 "$RUN/dbs/c$i.db" "PRAGMA journal_mode=WAL;CREATE TABLE t(k INTEGER PRIMARY KEY,v TEXT);INSERT INTO t(v) VALUES('s');" >/dev/null
done

cat > "$RUN/ls.yml" <<EOF
access-key-id: minioadmin
secret-access-key: minioadmin
l0-retention: 24h
l0-retention-check-interval: 24h
levels:
  - interval: 24h
snapshot:
  interval: 168h
socket:
  enabled: true
  path: $SOCK
EOF

setsid nohup "$BIN/litestream" replicate -config "$RUN/ls.yml" > "$RUN/ls.log" 2>&1 < /dev/null &
sleep 4
PID=$(pgrep -x litestream | head -1)
rss() { awk '/VmRSS/{print $2}' /proc/$PID/status; }
fds() { ls /proc/$PID/fd 2>/dev/null | wc -l; }

BASE=$(rss); BASEFD=$(fds)
echo "{\"phase\":\"baseline\",\"registered\":0,\"rss_kb\":$BASE,\"fds\":$BASEFD}"

for i in $(seq 1 "$N"); do
  "$BIN/litestream" register -socket "$SOCK" \
    -replica "s3://cells/hib/c$i?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true" \
    "$RUN/dbs/c$i.db" >/dev/null 2>&1
done
sleep 5
FULL=$(rss); FULLFD=$(fds)
echo "{\"phase\":\"all_registered\",\"registered\":$N,\"rss_kb\":$FULL,\"kb_per_db\":$(( (FULL-BASE)/N )),\"fds\":$FULLFD}"

# hibernate half of them
for i in $(seq 1 $((N/2))); do
  "$BIN/litestream" unregister -socket "$SOCK" "$RUN/dbs/c$i.db" >/dev/null 2>&1
done
sleep 5
HALF=$(rss); HALFFD=$(fds)
echo "{\"phase\":\"half_unregistered\",\"registered\":$((N/2)),\"rss_kb\":$HALF,\"freed_kb\":$((FULL-HALF)),\"kb_returned_per_db\":$(( (FULL-HALF)/(N/2) )),\"fds\":$HALFFD}"

for i in $(seq $((N/2+1)) "$N"); do
  "$BIN/litestream" unregister -socket "$SOCK" "$RUN/dbs/c$i.db" >/dev/null 2>&1
done
sleep 5
NONE=$(rss); NONEFD=$(fds)
echo "{\"phase\":\"all_unregistered\",\"registered\":0,\"rss_kb\":$NONE,\"pct_of_baseline\":$(( NONE*100/BASE )),\"fds\":$NONEFD}"
kill $PID 2>/dev/null


