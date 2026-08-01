#!/usr/bin/env bash
# Alarm wake end to end (wiki/alarms.md Phase 2 gate), real minio + litestream.
#
# Proves the two cycles fake replication cannot:
#   1. arm -> hibernate (pin lifted, entry durable) -> tier-2 wake -> fire
#   2. arm -> hibernate -> SIGKILL -> restart -> boot scan -> fire
# and that consumed alarms leave no wake/ entries behind — including after a
# revival by a process that never hibernated the cell, which owns no flusher
# record of the entry and used to orphan it forever.
#
# usage: wake-e2e.sh /path/to/celld
set -euo pipefail
BIN=${1:?usage: wake-e2e.sh /path/to/celld}
RUN=$(mktemp -d "${TMPDIR:-/tmp}/cells-alarm-e2e.XXXXXX")
S3_PORT=9711
CELLD_PORT=9712
S3=http://127.0.0.1:$S3_PORT
BUCKET=cells-alarm
export MC_HOST_alarm=http://minioadmin:minioadmin@127.0.0.1:$S3_PORT

fail() { echo "FAIL: $1"; tail -30 "$RUN/celld.log" 2>/dev/null; exit 1; }
# Negative assertions must distinguish "the bucket has no entries" from "the
# bucket could not be listed". `mc ls | grep -q` silently reports the former
# when mc is missing, minio has died, or the bucket was never created.
wake_entries() {
  mc ls --recursive alarm/$BUCKET/wake/ || fail "could not list wake entries"
}
no_wake_entries() { # message
  local listing
  listing=$(wake_entries)
  if printf '%s' "$listing" | grep -q Agent; then fail "$1"; fi
}
read_fires() { # never fails the script: the process may be restarting
  curl -sf "http://127.0.0.1:$CELLD_PORT/" 2>/dev/null \
    | sed 's/.*"fires":\([0-9]*\).*/\1/' || true
}
expect_fires() { # count label
  local want=$1 label=$2 got=""
  for _ in $(seq 1 150); do
    got=$(read_fires)
    if [ "$got" = "$want" ]; then break; fi
    sleep 0.2
  done
  [ "$got" = "$want" ] || fail "$label (fires=$got want=$want)"
  # hold: reaching the count is not the claim, STAYING there is. Breaking the
  # instant the counter arrives cannot see a double fire one tick later.
  sleep 2
  got=$(read_fires)
  [ "$got" = "$want" ] || fail "$label fired again (fires=$got want=$want)"
}
cleanup() {
  kill "${CELLD_PID:-}" 2>/dev/null || true
  kill "${MINIO_PID:-}" 2>/dev/null || true
  wait 2>/dev/null || true; [ -n "${KEEP:-}" ] && echo "RUN=$RUN" || rm -rf "$RUN"
}
trap cleanup EXIT

# A leftover minio or celld from a killed run would answer on these ports and
# the whole test would silently exercise the wrong process against the wrong
# bucket. Refuse to start rather than produce a confident wrong result.
for port in $S3_PORT $CELLD_PORT; do
  if curl -sf -o /dev/null --max-time 2 "http://127.0.0.1:$port/" \
     || nc -z 127.0.0.1 "$port" 2>/dev/null; then
    echo "FAIL: port $port is already in use; kill the stale run first" >&2
    exit 1
  fi
done

MINIO_ROOT_USER=minioadmin MINIO_ROOT_PASSWORD=minioadmin \
  minio server "$RUN/minio" --address "127.0.0.1:$S3_PORT" --quiet \
  >"$RUN/minio.log" 2>&1 &
MINIO_PID=$!
for _ in $(seq 1 50); do
  if curl -sf "$S3/minio/health/ready" >/dev/null; then break; fi; sleep 0.2
done
mc mb --quiet alarm/$BUCKET >/dev/null || fail "bucket create"

# Seed the deployment: the workerd alarm fixture behind a DO binding.
cat > "$RUN/index.js" <<'EOF'
export class Agent {
  constructor(state) { this.state = state; }
  async fetch(request) {
    if (new URL(request.url).pathname.startsWith("/arm/")) {
      const delay = Number(new URL(request.url).pathname.split("/")[2]);
      const due = Date.now() + delay;
      await this.state.storage.setAlarm(due);
      return new Response(String(due));
    }
    const fires = (await this.state.storage.get("fires")) ?? 0;
    return new Response(JSON.stringify({
      fires, pending: await this.state.storage.getAlarm(),
    }));
  }
  async alarm() {
    const fires = (await this.state.storage.get("fires")) ?? 0;
    await this.state.storage.put("fires", fires + 1);
  }
}
export default {
  fetch(request, env) { return env.AGENT.getByName("e2e").fetch(request); }
};
EOF
BYTES=$(wc -c < "$RUN/index.js" | tr -d ' ')
cat > "$RUN/manifest.json" <<EOF
{"version":"v1","script_name":"hello","main_module":"index.js",
 "do_classes":["Agent"],"sqlite_classes":["Agent"],
 "modules":[{"name":"index.js","bytes":$BYTES,"sha256":"e2e-fixture"}],
 "raw_metadata":{"bindings":[
   {"type":"durable_object_namespace","name":"AGENT","class_name":"Agent"}]}}
EOF
echo '{"version":"v1","prefix":"deploy/hello/v1","rollout":{"percent":100}}' \
  > "$RUN/current.json"
mc cp --quiet "$RUN/index.js" alarm/$BUCKET/deploy/hello/v1/index.js >/dev/null
mc cp --quiet "$RUN/manifest.json" alarm/$BUCKET/deploy/hello/v1/manifest.json >/dev/null
mc cp --quiet "$RUN/current.json" alarm/$BUCKET/deploy/current.json >/dev/null

start_celld() {
  AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin \
  AWS_REGION=us-east-1 AWS_EC2_METADATA_DISABLED=true \
  CELLD_ALARM_RESIDENT_MS=2000 \
  CELLD_IDLE_EVICT_S=3 CELLD_WORKERS=1 CELLD_TTL_MS=5000 \
  CELLD_WAKER_TICK_MS=5000 \
  TMPDIR="$RUN/runtime" RUST_LOG=info LITESTREAM_BIN="${LITESTREAM_BIN:-litestream}" \
  "$BIN" --bucket "s3://$BUCKET" --endpoint "$S3" \
    --listen "127.0.0.1:$CELLD_PORT" \
    >>"$RUN/celld.log" 2>&1 &
  CELLD_PID=$!
}
wait_log() { # pattern timeout_s
  for _ in $(seq 1 $(($2 * 10))); do
    if grep -q "$1" "$RUN/celld.log"; then return 0; fi; sleep 0.1
  done
  return 1
}
mkdir -p "$RUN/runtime"
start_celld
for _ in $(seq 1 100); do
  if curl -sf "http://127.0.0.1:$CELLD_PORT/" >/dev/null; then break; fi; sleep 0.2
done

echo "[1/3] hibernate with armed alarm, tier-2 wake, fire"
DUE=$(curl -sf "http://127.0.0.1:$CELLD_PORT/arm/18000") || fail "arm"
wait_log "hibernated (idle)" 14 || fail "armed cell did not hibernate"
wake_entries | grep -q Agent || fail "no wake entry while hibernated"
wait_log "alarm wake activated hibernated cell" 20 \
  || fail "no tier-2 wake at due time"
expect_fires 1 "alarm did not fire exactly once"

echo "[2/3] consumed alarm leaves no wake entries"
sleep 6  # one sweep tick for the flusher delete
no_wake_entries "stale wake entry after consume"

echo "[3/4] kill mid-hibernation, restart, boot scan fires"
curl -sf "http://127.0.0.1:$CELLD_PORT/arm/35000" >/dev/null || fail "re-arm"
ARM_AT=$(date +%s)
wait_log_after() { # pattern timeout_s
  for _ in $(seq 1 $(($2 * 10))); do
    if tail -n "+$((LOG_MARK + 1))" "$RUN/celld.log" | grep -q "$1"; then return 0; fi
    sleep 0.1
  done
  return 1
}
# the kill must land AFTER the new alarm's entry is durable — killing inside
# the flush window is the declared crash exception, not this test's subject
for _ in $(seq 1 100); do
  if wake_entries | grep -q Agent; then break; fi
  sleep 0.2
done
wake_entries | grep -q Agent || fail "no wake entry after re-arm"
LOG_MARK=$(wc -l < "$RUN/celld.log")
wait_log_after "hibernated (idle)" 14 || fail "re-armed cell did not hibernate"
kill -9 "$CELLD_PID"
wait "$CELLD_PID" 2>/dev/null || true # SIGKILL exits 137; that is the point
# restart strictly after the due time, so the alarm came due with no process
# running. Computed from the arm, not a fixed sleep: hibernation latency
# varies and a guessed delay silently tested the wrong scenario.
while [ "$(date +%s)" -lt "$((ARM_AT + 37))" ]; do sleep 0.5; done
LOG_MARK=$(wc -l < "$RUN/celld.log")
start_celld
wait_log_after "boot scan woke cell with due alarm" 30 \
  || fail "boot scan did not revive the due alarm"
expect_fires 2 "boot-scan alarm did not fire exactly once"

# The restarted process never hibernated this cell, so it holds no flusher
# record for the entry that woke it. It must adopt that entry from the alarm
# the cell restored with and delete it on consume; otherwise the entry is
# re-LISTed by every waker tick and revives the cell on every lease lapse.
echo "[4/4] entry adopted across restart is deleted after the consume"
for _ in $(seq 1 40); do
  if ! wake_entries | grep -q Agent; then break; fi
  sleep 0.5
done
no_wake_entries "wake entry orphaned after cross-restart revival"

# The hole arm-time durability closes: an owner used to be able to die
# between arming an alarm and its next reconcile sweep, leaving durable
# truth with NO wake entry — recoverable only by activating every dead
# node's cell. The output gate now holds the arming request's response
# until the entry PUT lands, so an arm the CLIENT observed acknowledged is
# covered even by an immediate SIGKILL. Dead-node reconciliation is marker
# GC and never needs to find the alarm.
echo "[5/5] SIGKILL immediately after an acked arm; the entry must already be durable"
FIRES_BEFORE=$(read_fires)
# arm far enough out that the cell stays resident (no hibernation, so the
# entry can only come from the arm-time gate), then kill instantly
curl -sf "http://127.0.0.1:$CELLD_PORT/arm/12000" >/dev/null || fail "arm for kill race"
ARM2_AT=$(date +%s)
kill -9 "$CELLD_PID"
wait "$CELLD_PID" 2>/dev/null || true
# The tooth: deleting the arm-time gate (or reverting to flush-tick lag)
# makes this entry absent and the alarm unrecoverable without a sweep.
wake_entries | grep -q Agent \
  || fail "acked arm left no durable wake entry at SIGKILL"
while [ "$(date +%s)" -lt "$((ARM2_AT + 14))" ]; do sleep 0.5; done
LOG_MARK=0
start_celld
# The dead generation must still be garbage-collected and retired, with no
# per-cell activation required to recover the alarm.
wait_log_after "dead-node marker GC complete" 40 \
  || fail "dead-node marker GC did not run after the owner death"
expect_fires "$((FIRES_BEFORE + 1))" "alarm armed before owner death did not fire"

echo "alarm wake e2e passed"
