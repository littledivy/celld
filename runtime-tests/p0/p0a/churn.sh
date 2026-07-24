#!/usr/bin/env bash
# Does register/unregister churn — the hibernate/wake cycle — leak in litestream?
set -uo pipefail
CYCLES=${1:-500}; POOL=${2:-50}
ROOT=${ROOT:-$HOME/p0}; BIN=$ROOT/bin
RUN=$ROOT/work/churn; rm -rf "$RUN"; mkdir -p "$RUN/dbs"; SOCK=$RUN/ls.sock
for i in $(seq 1 "$POOL"); do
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
R() { "$BIN/litestream" register -socket "$SOCK" -replica "s3://cells/churn/c$1?endpoint=127.0.0.1:9500&region=us-east-1&force-path-style=true" "$RUN/dbs/c$1.db" >/dev/null 2>&1; }
U() { "$BIN/litestream" unregister -socket "$SOCK" "$RUN/dbs/c$1.db" >/dev/null 2>&1; }

for i in $(seq 1 "$POOL"); do R "$i"; done
sleep 3
BASE=$(rss)
echo "{\"phase\":\"pool_registered\",\"pool\":$POOL,\"rss_kb\":$BASE,\"fds\":$(fds)}"
for c in $(seq 1 "$CYCLES"); do
  s=$(( c % POOL + 1 )); U "$s"; R "$s"
  if [ $(( c % (CYCLES/5) )) -eq 0 ]; then
    echo "{\"cycle\":$c,\"rss_kb\":$(rss),\"pct_of_start\":$(( $(rss)*100/BASE )),\"fds\":$(fds)}"
  fi
done
END=$(rss)
echo "{\"phase\":\"result\",\"cycles\":$CYCLES,\"rss_kb\":$END,\"pct_of_start\":$(( END*100/BASE )),\"growth_kb_per_cycle\":$(( (END-BASE)*100/CYCLES ))e-2,\"fds\":$(fds)}"
kill $PID 2>/dev/null


