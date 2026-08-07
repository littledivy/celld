#!/usr/bin/env bash
# The egress gate now holds frames from sockets the isolate opened itself, and
# from any inbound socket the capture path does not cover. That path must not
# break ordinary WebSocket traffic.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
CELLD=/mnt/jfs/celld-upstream/target/debug/celld
EX=/mnt/jfs/celld-upstream/examples/wsecho
export AWS_ACCESS_KEY_ID=test AWS_SECRET_ACCESS_KEY=test AWS_REGION=us-east-1
export S3_ENDPOINT=http://127.0.0.1:9111
cleanup(){ pkill -f "celld --bucket" 2>/dev/null; pkill -f "mocks3.py" 2>/dev/null; }
trap cleanup EXIT; cleanup; sleep 1
rm -rf "$HERE/.run/wssmoke"; mkdir -p "$HERE/.run/wssmoke"
(setsid python3 "$HERE/mocks3.py" 9111 >"$HERE/.run/ws-s3.log" 2>&1 &)
sleep 2
"$CELLD" deploy "$EX" --bucket s3://bucket --endpoint "$S3_ENDPOINT" --region us-east-1 >/dev/null 2>&1 || {
  echo "deploy failed"; exit 1; }
CELLD_WATCH="$HERE/.run/wssmoke" setsid "$CELLD" --bucket s3://bucket --endpoint "$S3_ENDPOINT" \
  --region us-east-1 --listen 127.0.0.1:9888 >"$HERE/.run/ws-celld.log" 2>&1 &
for i in $(seq 1 60); do curl -sf --max-time 2 -o /dev/null http://127.0.0.1:9888/ && break; sleep 1; done

node -e '
const ws = new WebSocket("ws://127.0.0.1:9888/");
const seen = [];
const done = (code) => { try { ws.close(); } catch {} process.exit(code); };
setTimeout(() => { console.log("TIMEOUT, saw:", JSON.stringify(seen)); done(1); }, 15000);
ws.onopen = () => { ws.send("ping-1"); };
ws.onmessage = (e) => {
  seen.push(String(e.data));
  if (seen.length === 1) { ws.send("ping-2"); return; }
  console.log("frames:", JSON.stringify(seen));
  done(seen.length >= 2 ? 0 : 1);
};
ws.onerror = (e) => { console.log("WS ERROR", e.message ?? e); done(1); };
'
RC=$?
echo
[ $RC -eq 0 ] && echo "WEBSOCKET SMOKE OK" || echo "WEBSOCKET SMOKE BROKEN"
exit $RC
