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
set -uo pipefail
BIN=${1:?usage: wake-e2e.sh /path/to/celld}
RUN=$(mktemp -d "${TMPDIR:-/tmp}/cells-alarm-e2e.XXXXXX")
S3_PORT=9711
CELLD_PORT=9712
S3=http://127.0.0.1:$S3_PORT
BUCKET=cells-alarm
export MC_HOST_alarm=http://minioadmin:minioadmin@127.0.0.1:$S3_PORT

fail() { echo "FAIL: $1"; cat "$RUN/celld.log" 2>/dev/null | tail -30; exit 1; }
cleanup() {
  kill "${CELLD_PID:-}" 2>/dev/null; kill "${MINIO_PID:-}" 2>/dev/null
  wait 2>/dev/null; [ -n "${KEEP:-}" ] && echo "RUN=$RUN" || rm -rf "$RUN"
}
trap cleanup EXIT

MINIO_ROOT_USER=minioadmin MINIO_ROOT_PASSWORD=minioadmin \
  minio server "$RUN/minio" --address "127.0.0.1:$S3_PORT" --quiet \
  >"$RUN/minio.log" 2>&1 &
MINIO_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$S3/minio/health/ready" >/dev/null && break; sleep 0.2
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
mc cp --quiet "$RUN/current.json" alarm/$BUCKET/deploy/hello/current.json >/dev/null

start_celld() {
  AWS_ACCESS_KEY_ID=minioadmin AWS_SECRET_ACCESS_KEY=minioadmin \
  AWS_REGION=us-east-1 AWS_EC2_METADATA_DISABLED=true \
  CELLS_ALARM_WAKE=on CELLS_ALARM_RESIDENT_MS=2000 \
  CELLS_IDLE_EVICT_S=3 CELLS_WORKERS=1 CELLS_TTL_MS=5000 \
  CELLS_WAKER_TICK_MS=5000 \
  TMPDIR="$RUN/runtime" RUST_LOG=info LITESTREAM_BIN="${LITESTREAM_BIN:-litestream}" \
  "$BIN" --no-control-plane --bucket "s3://$BUCKET" --endpoint "$S3" \
    --script hello --listen "127.0.0.1:$CELLD_PORT" \
    >>"$RUN/celld.log" 2>&1 &
  CELLD_PID=$!
}
wait_log() { # pattern timeout_s
  for _ in $(seq 1 $(($2 * 10))); do
    grep -q "$1" "$RUN/celld.log" && return 0; sleep 0.1
  done
  return 1
}
mkdir -p "$RUN/runtime"
start_celld
for _ in $(seq 1 100); do
  curl -sf "http://127.0.0.1:$CELLD_PORT/" >/dev/null && break; sleep 0.2
done

echo "[1/3] hibernate with armed alarm, tier-2 wake, fire"
DUE=$(curl -sf "http://127.0.0.1:$CELLD_PORT/arm/18000") || fail "arm"
wait_log "hibernated (idle)" 14 || fail "armed cell did not hibernate"
mc ls --recursive alarm/$BUCKET/wake/ | grep -q Agent \
  || fail "no wake entry while hibernated"
wait_log "alarm wake activated hibernated cell" 20 \
  || fail "no tier-2 wake at due time"
for _ in $(seq 1 100); do
  FIRES=$(curl -sf "http://127.0.0.1:$CELLD_PORT/" | sed 's/.*"fires":\([0-9]*\).*/\1/')
  [ "$FIRES" = "1" ] && break; sleep 0.2
done
[ "$FIRES" = "1" ] || fail "alarm did not fire exactly once (fires=$FIRES)"

echo "[2/3] consumed alarm leaves no wake entries"
sleep 6  # one sweep tick for the flusher delete
if mc ls --recursive alarm/$BUCKET/wake/ 2>/dev/null | grep -q Agent; then
  fail "stale wake entry after consume"
fi

echo "[3/4] kill mid-hibernation, restart, boot scan fires"
curl -sf "http://127.0.0.1:$CELLD_PORT/arm/35000" >/dev/null || fail "re-arm"
ARM_AT=$(date +%s)
wait_log_after() { # pattern timeout_s
  for _ in $(seq 1 $(($2 * 10))); do
    tail -n "+$((LOG_MARK + 1))" "$RUN/celld.log" | grep -q "$1" && return 0
    sleep 0.1
  done
  return 1
}
# the kill must land AFTER the new alarm's entry is durable — killing inside
# the flush window is the declared crash exception, not this test's subject
for _ in $(seq 1 100); do
  mc ls --recursive alarm/$BUCKET/wake/ 2>/dev/null | grep -q Agent && break
  sleep 0.2
done
mc ls --recursive alarm/$BUCKET/wake/ | grep -q Agent \
  || fail "no wake entry after re-arm"
LOG_MARK=$(wc -l < "$RUN/celld.log")
wait_log_after "hibernated (idle)" 14 || fail "re-armed cell did not hibernate"
kill -9 "$CELLD_PID"; wait "$CELLD_PID" 2>/dev/null
# restart strictly after the due time, so the alarm came due with no process
# running. Computed from the arm, not a fixed sleep: hibernation latency
# varies and a guessed delay silently tested the wrong scenario.
while [ "$(date +%s)" -lt "$((ARM_AT + 37))" ]; do sleep 0.5; done
LOG_MARK=$(wc -l < "$RUN/celld.log")
start_celld
wait_log_after "boot scan woke cell with due alarm" 30 \
  || fail "boot scan did not revive the due alarm"
for _ in $(seq 1 100); do
  FIRES=$(curl -sf "http://127.0.0.1:$CELLD_PORT/" | sed 's/.*"fires":\([0-9]*\).*/\1/')
  [ "$FIRES" = "2" ] && break; sleep 0.2
done
[ "$FIRES" = "2" ] || fail "boot-scan alarm did not fire (fires=$FIRES)"

# The restarted process never hibernated this cell, so it holds no flusher
# record for the entry that woke it. It must adopt that entry from the alarm
# the cell restored with and delete it on consume; otherwise the entry is
# re-LISTed by every waker tick and revives the cell on every lease lapse.
echo "[4/4] entry adopted across restart is deleted after the consume"
for _ in $(seq 1 40); do
  mc ls --recursive alarm/$BUCKET/wake/ 2>/dev/null | grep -q Agent || break
  sleep 0.5
done
if mc ls --recursive alarm/$BUCKET/wake/ 2>/dev/null | grep -q Agent; then
  fail "wake entry orphaned after cross-restart revival"
fi

echo "alarm wake e2e passed"
