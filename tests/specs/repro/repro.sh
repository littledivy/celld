#!/usr/bin/env bash
# External-consistency reproduction against a real celld node and a mock S3.
#
# The Worker commits a durable write and then performs an outbound side effect
# (a POST to a third party). Cloudflare's output gate holds outgoing network
# messages until the write is durable, so the side effect must not be
# observable unless the write is.
#
# We make durability impossible -- the mock S3 hangs every PUT under the cell's
# LTX prefix -- and then ask: did the third party still see the effect?
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
CELLD="${CELLD:-/mnt/jfs/celld-upstream/target/debug/celld}"
S3_PORT=9111
SINK_PORT=9222
NODE_PORT=9333
WATCH="$HERE/.run/repro"

export AWS_ACCESS_KEY_ID=test
export AWS_SECRET_ACCESS_KEY=test
export AWS_REGION=us-east-1
export S3_ENDPOINT="http://127.0.0.1:$S3_PORT"

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

cleanup() {
  pkill -f "[c]elld --bucket" 2>/dev/null
  pkill -f "[m]ocks3.py" 2>/dev/null
  pkill -f "[s]ink.py" 2>/dev/null
}
trap cleanup EXIT
cleanup; sleep 1
rm -rf "$WATCH"; mkdir -p "$WATCH"

say "1. mock S3 (real conditional-write semantics) + third-party sink"
(setsid python3 "$HERE/mocks3.py" $S3_PORT >"$HERE/.run/mocks3.log" 2>&1 &)
(setsid python3 "$HERE/sink.py" $SINK_PORT >"$HERE/.run/sink.log" 2>&1 &)
sleep 2
curl -sf --max-time 5 "http://127.0.0.1:$S3_PORT/__control/keys" >/dev/null \
  && echo "mock s3 up" || { echo "mock s3 DOWN"; exit 1; }

say "2. deploy the probe Worker"
"$CELLD" deploy "$HERE/extconsist" --bucket s3://bucket \
  --endpoint "$S3_ENDPOINT" --region "$AWS_REGION" 2>&1 | tail -5 || exit 1

say "3. start a celld node"
CELLD_WATCH="$WATCH" setsid "$CELLD" --bucket s3://bucket \
  --endpoint "$S3_ENDPOINT" --region "$AWS_REGION" \
  --listen "127.0.0.1:$NODE_PORT" >"$HERE/.run/celld.log" 2>&1 &
for i in $(seq 1 60); do
  curl -sf --max-time 2 -o /dev/null "http://127.0.0.1:$NODE_PORT/read" && break
  sleep 1
done
echo "node responding"

say "4. make durability IMPOSSIBLE: hang every PUT under the LTX prefix"
curl -sf --max-time 5 -X POST --data '/ltx/' \
  "http://127.0.0.1:$S3_PORT/__control/stall_match" && echo " <- stalling /ltx/"

say "5. one request: storage.put('charged') then fetch(sink)"
echo "response from celld:"
curl -s --max-time 25 -o /dev/null -w "  http_code=%{http_code} time=%{time_total}s\n" \
  "http://127.0.0.1:$NODE_PORT/?sink=http://127.0.0.1:$SINK_PORT"

say "6. did the third party observe the side effect?"
SIDE_EFFECTS="$(curl -s --max-time 5 "http://127.0.0.1:$SINK_PORT/")"
if [ -n "$SIDE_EFFECTS" ]; then
  echo "YES -- the outbound effect escaped:"; echo "$SIDE_EFFECTS" | sed 's/^/  /'
else
  echo "NO -- nothing escaped (the gate held it)"
fi

say "7. is the write durable? (LTX objects in the bucket)"
LTX="$(curl -s --max-time 5 "http://127.0.0.1:$S3_PORT/__control/keys" | grep '/ltx/' || true)"
if [ -n "$LTX" ]; then echo "$LTX" | sed 's/^/  /'; else echo "  (none -- nothing replicated)"; fi

say "8. kill the node, lift the stall, restart, and read the cell back"
pkill -9 -f "[c]elld --bucket"; sleep 2
curl -sf --max-time 5 -X POST "http://127.0.0.1:$S3_PORT/__control/clear" >/dev/null
rm -rf "$WATCH"          # the node's disk is gone; the bucket is the truth
mkdir -p "$WATCH"
CELLD_WATCH="$WATCH" setsid "$CELLD" --bucket s3://bucket \
  --endpoint "$S3_ENDPOINT" --region "$AWS_REGION" \
  --listen "127.0.0.1:$NODE_PORT" >"$HERE/.run/celld2.log" 2>&1 &
for i in $(seq 1 60); do
  curl -sf --max-time 2 -o /dev/null "http://127.0.0.1:$NODE_PORT/read" && break
  sleep 1
done
STATE="$(curl -s --max-time 10 "http://127.0.0.1:$NODE_PORT/read?sink=http://127.0.0.1:$SINK_PORT")"
echo "  cell state after recovery: $STATE"

say "VERDICT"
if [ -n "$SIDE_EFFECTS" ] && echo "$STATE" | grep -q 'null'; then
  echo "EXTERNAL CONSISTENCY VIOLATED"
  echo "  the third party was told the customer was charged,"
  echo "  and the cell has no record of it."
  exit 1
elif [ -z "$SIDE_EFFECTS" ]; then
  echo "HELD: no side effect escaped an undurable write."
  exit 0
else
  echo "side effect escaped AND the write survived: $STATE"
  exit 0
fi
