#!/usr/bin/env bash
# A held frame whose write cannot be proved must not simply vanish.
#
# A WebSocket is an ordered stream and a peer cannot see a hole in one: it
# would read the frames on either side of a dropped one as consecutive. So the
# connection has to close. A truncated stream is detectable and recoverable; a
# silently incomplete one is not.
#
# wsecho writes (`storage.put("count")`) and then echoes, so stalling
# replication mid-connection puts a frame behind a gate that can never open.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
CELLD=/mnt/jfs/celld-upstream/target/debug/celld
EX=/mnt/jfs/celld-upstream/examples/wsecho
export AWS_ACCESS_KEY_ID=test AWS_SECRET_ACCESS_KEY=test AWS_REGION=us-east-1
export S3_ENDPOINT=http://127.0.0.1:9111
cleanup(){ pkill -f "celld --bucket" 2>/dev/null; pkill -f "mocks3.py" 2>/dev/null; }
trap cleanup EXIT; cleanup; sleep 1
rm -rf "$HERE/.run/wsgate"; mkdir -p "$HERE/.run/wsgate"
(setsid python3 "$HERE/mocks3.py" 9111 >"$HERE/.run/wg-s3.log" 2>&1 &)
sleep 2
"$CELLD" deploy "$EX" --bucket s3://bucket --endpoint "$S3_ENDPOINT" --region us-east-1 >/dev/null 2>&1
CELLD_WATCH="$HERE/.run/wsgate" setsid "$CELLD" --bucket s3://bucket --endpoint "$S3_ENDPOINT" \
  --region us-east-1 --listen 127.0.0.1:9899 >"$HERE/.run/wg-celld.log" 2>&1 &
for i in $(seq 1 60); do curl -sf --max-time 2 -o /dev/null http://127.0.0.1:9899/ && break; sleep 1; done

node -e '
const stall = async () => {
  await fetch("http://127.0.0.1:9111/__control/stall_match",
              { method: "POST", body: "/ltx/" });
};
const ws = new WebSocket("ws://127.0.0.1:9899/");
let phase = 0;
const t = setTimeout(() => {
  console.log("RESULT: no close, no frame -- the peer is left hanging on a gap");
  process.exit(1);
}, 40000);
ws.onopen = () => ws.send("ping-1");
ws.onmessage = async (e) => {
  if (phase === 0) {
    phase = 1;
    console.log("first echo (durable):", String(e.data));
    await stall();
    console.log("replication stalled; sending a frame that can never be proved");
    ws.send("ping-2");
  } else {
    clearTimeout(t);
    console.log("RESULT: frame DELIVERED despite an unprovable write:", String(e.data));
    process.exit(1);
  }
};
ws.onclose = (e) => {
  clearTimeout(t);
  if (phase === 1) {
    console.log(`RESULT: connection closed, code=${e.code} reason=${e.reason || "(none)"}`);
    process.exit(0);
  }
  console.log("RESULT: closed before the test could run, code=" + e.code);
  process.exit(1);
};
ws.onerror = () => {};
'
RC=$?
echo
[ $RC -eq 0 ] && echo "STREAM INTEGRITY OK (closed rather than gapped)" \
              || echo "STREAM INTEGRITY BROKEN"
exit $RC
