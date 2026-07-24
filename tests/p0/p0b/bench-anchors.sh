#!/usr/bin/env bash
# Reference throughput on THIS box, same session, same handler, same load gen.
# Absolute RPS is hardware-specific; the point is the ratio between runtimes.
set -uo pipefail
BIN=$HOME/p0/bin; BOMB=$HOME/go/bin/bombardier
DUR=${1:-10s}; CONN=${2:-50}
mkdir -p /tmp/anchors && cd /tmp/anchors

cat > deno_srv.ts <<'EOF'
Deno.serve({ port: 8101, onListen: () => {} }, () => new Response("ok"));
EOF
cat > bun_srv.js <<'EOF'
Bun.serve({ port: 8102, fetch: () => new Response("ok") });
EOF
cat > node_srv.js <<'EOF'
require("http").createServer((_, res) => { res.end("ok"); }).listen(8103);
EOF

run() { # name port cmd...
  local name=$1 port=$2; shift 2
  setsid nohup "$@" >/tmp/anchors/$name.log 2>&1 </dev/null &
  for i in $(seq 1 40); do curl -s -o /dev/null "http://127.0.0.1:$port/" && break; sleep 0.25; done
  local spid
  spid=$(ss -tlnp 2>/dev/null | awk -v p=":$port" '$4 ~ p {print $0}' | grep -oE "pid=[0-9]+" | head -1 | cut -d= -f2)
  local idle_rss=0 peak_rss=0
  [ -n "$spid" ] && idle_rss=$(awk '/VmRSS/{print $2}' /proc/$spid/status 2>/dev/null)
  # sample RSS throughout the load
  ( while [ -d /proc/$spid ]; do awk '/VmRSS/{print $2}' /proc/$spid/status 2>/dev/null; sleep 0.2; done > /tmp/anchors/$name.rss ) &
  local sampler=$!
  local out
  out=$("$BOMB" -c "$CONN" -d "$DUR" -l --print r "http://127.0.0.1:$port/" 2>/dev/null)
  kill $sampler 2>/dev/null
  peak_rss=$(sort -n /tmp/anchors/$name.rss 2>/dev/null | tail -1)
  echo "$out" | awk -v n="$name" -v ir="${idle_rss:-0}" -v pr="${peak_rss:-0}" '
      /Reqs\/sec/ {rps=$2}
      /^ *50%/ {p50=$2 $3}
      /^ *99%/ {p99=$2 $3}
      END {printf "{\"runtime\":\"%s\",\"rps\":%s,\"p50\":\"%s\",\"p99\":\"%s\",\"idle_rss_mb\":%.1f,\"peak_rss_mb\":%.1f}\n", n, rps, p50, p99, ir/1024, pr/1024}'
  [ -n "$spid" ] && kill -9 "$spid" 2>/dev/null
  sleep 1
}

run deno_srv  8101 "$BIN/deno/bin/deno" run -A /tmp/anchors/deno_srv.ts
run bun_srv   8102 "$BIN/bun/bin/bun"   run /tmp/anchors/bun_srv.js
run node_srv  8103 "$BIN/node/bin/node" /tmp/anchors/node_srv.js


