#!/usr/bin/env bash
# After the output gate reports a write as FAILED, is that write still visible
# to subsequent reads on the same live node? Cloudflare resets the DO on a
# failed write precisely so it is not.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
CELLD=/mnt/jfs/celld-upstream/target/debug/celld
export AWS_ACCESS_KEY_ID=test AWS_SECRET_ACCESS_KEY=test AWS_REGION=us-east-1
export S3_ENDPOINT=http://127.0.0.1:9111
cleanup(){ pkill -f "[c]elld --bucket" 2>/dev/null; pkill -f "[m]ocks3.py" 2>/dev/null; pkill -f "[s]ink.py" 2>/dev/null; }
trap cleanup EXIT; cleanup; sleep 1
rm -rf "$HERE/.run/readback"; mkdir -p "$HERE/.run/readback"
(setsid python3 "$HERE/mocks3.py" 9111 >"$HERE/.run/m2.log" 2>&1 &)
(setsid python3 "$HERE/sink.py" 9222 >"$HERE/.run/s2.log" 2>&1 &)
sleep 2
"$CELLD" deploy "$HERE/extconsist" --bucket s3://bucket --endpoint "$S3_ENDPOINT" --region us-east-1 >/dev/null 2>&1
CELLD_WATCH="$HERE/.run/readback" setsid "$CELLD" --bucket s3://bucket --endpoint "$S3_ENDPOINT" \
  --region us-east-1 --listen 127.0.0.1:9444 >"$HERE/.run/celld3.log" 2>&1 &
for i in $(seq 1 60); do curl -sf --max-time 2 -o /dev/null http://127.0.0.1:9444/read && break; sleep 1; done
curl -sf --max-time 5 -X POST --data '/ltx/' http://127.0.0.1:9111/__control/stall_match >/dev/null
echo "write (durability impossible):"
curl -s --max-time 25 -o /dev/null -w "  http_code=%{http_code}\n" \
  "http://127.0.0.1:9444/?sink=http://127.0.0.1:9222"
echo "read back from the SAME live node, no restart:"
echo "  $(curl -s --max-time 10 'http://127.0.0.1:9444/read')"
