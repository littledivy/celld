#!/usr/bin/env bash
# The gate must not break ordinary operation. With a healthy bucket, a write
# followed by an outbound effect must succeed: 200, the side effect observed,
# the write durable, and the state readable afterwards.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
CELLD=/mnt/jfs/celld-upstream/target/debug/celld
export AWS_ACCESS_KEY_ID=test AWS_SECRET_ACCESS_KEY=test AWS_REGION=us-east-1
export S3_ENDPOINT=http://127.0.0.1:9111
cleanup(){ pkill -f "celld --bucket" 2>/dev/null; pkill -f "mocks3.py" 2>/dev/null; pkill -f "sink.py" 2>/dev/null; }
trap cleanup EXIT; cleanup; sleep 1
rm -rf "$HERE/.run/happy"; mkdir -p "$HERE/.run/happy"
(setsid python3 "$HERE/mocks3.py" 9111 >"$HERE/.run/hp-s3.log" 2>&1 &)
(setsid python3 "$HERE/sink.py" 9222 >"$HERE/.run/hp-sink.log" 2>&1 &)
sleep 2
"$CELLD" deploy "$HERE/extconsist" --bucket s3://bucket --endpoint "$S3_ENDPOINT" --region us-east-1 >/dev/null 2>&1
CELLD_WATCH="$HERE/.run/happy" setsid "$CELLD" --bucket s3://bucket --endpoint "$S3_ENDPOINT" \
  --region us-east-1 --listen 127.0.0.1:9777 >"$HERE/.run/hp-celld.log" 2>&1 &
for i in $(seq 1 60); do curl -sf --max-time 2 -o /dev/null http://127.0.0.1:9777/read && break; sleep 1; done

echo "1. write + outbound effect, healthy bucket:"
CODE=$(curl -s --max-time 30 -o /dev/null -w "%{http_code}" \
  "http://127.0.0.1:9777/?sink=http://127.0.0.1:9222")
echo "   http_code=$CODE"

echo "2. third party saw the effect:"
SEEN=$(curl -s --max-time 5 http://127.0.0.1:9222/)
echo "   ${SEEN:-<nothing>}"

echo "3. LTX durable in the bucket:"
LTX=$(curl -s --max-time 5 http://127.0.0.1:9111/__control/keys | grep -c '/ltx/')
echo "   $LTX object(s)"

echo "4. state readable:"
echo "   $(curl -s --max-time 10 http://127.0.0.1:9777/read)"

echo
if [ "$CODE" = "200" ] && [ -n "$SEEN" ] && [ "$LTX" -gt 0 ]; then
  echo "HAPPY PATH OK"; exit 0
else
  echo "HAPPY PATH BROKEN"; exit 1
fi
