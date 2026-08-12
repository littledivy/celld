#!/usr/bin/env bash
# Does clock skew break "a cell has one writer at a time"?
#
# Two nodes, one bucket. Node B's WALL clock runs SKEW_MS ahead; its monotonic
# clock is left real, so this is pure inter-node disagreement about wall time,
# not a broken timer.
#
# The lease liveness test compares one node's wall-clock sample against
# another's wall clock:
#
#   A publishes  expires_ms = A_wall + TTL      (nodes/A.json)
#   A self-fences at          A_mono + TTL      (monotonic, accurate)
#   B judges A dead when      B_wall >= expires_ms
#
# With B_wall = A_wall + skew, B declares A dead `skew` early while A keeps
# serving. At skew >= TTL, every lease A writes is born expired in B's eyes.
#
# celld's own peer authentication accepts a 30s clock window
# (peer_auth.rs CLOCK_WINDOW_MS), so multi-second skew is expected by design
# somewhere in this system. The default lease TTL is 10s.
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
CELLD="${CELLD:-/mnt/jfs/celld-upstream/target/debug/celld}"
SKEW_MS="${SKEW_MS:-15}"          # seconds ahead for node B
S3_PORT=9111
A_PORT=9555
B_PORT=9666
A_INTERNAL_PORT=9556
B_INTERNAL_PORT=9667

export AWS_ACCESS_KEY_ID=test AWS_SECRET_ACCESS_KEY=test AWS_REGION=us-east-1
export S3_ENDPOINT="http://127.0.0.1:$S3_PORT"
export CELLD_TTL_MS="${CELLD_TTL_MS:-10000}"

FAKELIB=/usr/lib/x86_64-linux-gnu/faketime/libfaketime.so.1

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
ask() { curl -s --max-time 20 "$1"; }

stop_all() {
  pkill -f "celld --bucket" 2>/dev/null
  pkill -f "mocks3" 2>/dev/null
}
trap stop_all EXIT
stop_all; sleep 1
rm -rf "$HERE/.run/a" "$HERE/.run/b"; mkdir -p "$HERE/.run/a" "$HERE/.run/b"

say "0. mock S3"
(setsid python3 "$HERE/mocks3.py" $S3_PORT >"$HERE/.run/sb-s3.log" 2>&1 &)
sleep 2

say "1. deploy"
"$CELLD" deploy "$HERE/splitbrain" --bucket s3://bucket \
  --endpoint "$S3_ENDPOINT" --region us-east-1 2>&1 | tail -2

say "2. node A -- true clock -- on $A_PORT"
CELLD_WATCH="$HERE/.run/a" setsid "$CELLD" --bucket s3://bucket \
  --endpoint "$S3_ENDPOINT" --region us-east-1 \
  --listen "127.0.0.1:$A_PORT" \
  --internal-listen "127.0.0.1:$A_INTERNAL_PORT" \
  >"$HERE/.run/sb-a.log" 2>&1 &
for i in $(seq 1 60); do ask "http://127.0.0.1:$A_PORT/" >/dev/null 2>&1 && break; sleep 1; done

A1="$(ask "http://127.0.0.1:$A_PORT/bump")"
echo "  A serves the cell: $A1"

say "3. node B -- wall clock +${SKEW_MS}s, monotonic real -- on $B_PORT"
CELLD_WATCH="$HERE/.run/b" \
LD_PRELOAD="$FAKELIB" FAKETIME="+${SKEW_MS}s" FAKETIME_DONT_FAKE_MONOTONIC=1 \
  setsid "$CELLD" --bucket s3://bucket \
  --endpoint "$S3_ENDPOINT" --region us-east-1 \
  --listen "127.0.0.1:$B_PORT" \
  --internal-listen "127.0.0.1:$B_INTERNAL_PORT" \
  >"$HERE/.run/sb-b.log" 2>&1 &
for i in $(seq 1 60); do ask "http://127.0.0.1:$B_PORT/" >/dev/null 2>&1 && break; sleep 1; done

B1="$(ask "http://127.0.0.1:$B_PORT/bump")"
echo "  B serves the cell: $B1"

say "4. ask A again, immediately"
A2="$(ask "http://127.0.0.1:$A_PORT/bump")"
echo "  A: $A2"
echo "  B: $(ask "http://127.0.0.1:$B_PORT/bump")"

say "5. who owns the record?"
curl -s --max-time 5 "http://127.0.0.1:$S3_PORT/__control/keys" | grep own.json | while read -r k; do
  echo "  $k -> $(curl -s --max-time 5 "http://127.0.0.1:$S3_PORT/bucket/$k")"
done

say "VERDICT"
IA="$(printf '%s' "$A2" | sed -n 's/.*"instance":"\([^"]*\)".*/\1/p')"
IB="$(printf '%s' "$B1" | sed -n 's/.*"instance":"\([^"]*\)".*/\1/p')"
echo "  instance seen via A: ${IA:-?}"
echo "  instance seen via B: ${IB:-?}"
STALE_REFUSED=0
case "$A2" in *DurabilityUnproven*|*NodeFenced*|*NodeUnavailable*) STALE_REFUSED=1 ;; esac
if [ "$STALE_REFUSED" = 1 ] && [ -n "$IB" ]; then
  # C1: the stale owner re-read the ownership record after its durability
  # proof, found the cell had moved, and refused rather than acknowledging a
  # write into an orphaned epoch. Two runtimes are still alive -- the clock
  # dependency is untouched -- but only one of them can still act.
  echo "STALE OWNER REFUSED: only one node can acknowledge, under ${SKEW_MS}s of skew."
  echo "  (liveness lost on the stale node, durability and external consistency held)"
  exit 0
elif [ -n "$IA" ] && [ -n "$IB" ] && [ "$IA" != "$IB" ]; then
  echo "SPLIT BRAIN: two live instances of one cell, ${SKEW_MS}s of clock skew."
  exit 1
elif [ "$IA" = "$IB" ]; then
  echo "ONE WRITER: both nodes reached the same instance."
  exit 0
else
  echo "inconclusive -- see sb-a.log / sb-b.log"
  exit 2
fi
