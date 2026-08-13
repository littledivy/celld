#!/usr/bin/env bash
# Alarm wake end to end (wiki/alarms.md Phase 2 gate), real S3-compatible
# storage + in-process ltx replication.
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
INTERNAL_PORT=9713
S3_ENDPOINT=http://127.0.0.1:$S3_PORT
INTERNAL=http://127.0.0.1:$INTERNAL_PORT
BUCKET=cells-alarm
# VersityGW v1.7.0, executable-pinned by its multi-platform OCI index digest.
S3_IMAGE=ghcr.io/versity/versitygw@sha256:c4cbd9d9cb8dedbb055ac788dbd02635651b9b1cebac95b095b3217231aa87ad
S3_CONTAINER=celld-alarm-e2e-${RUN##*.}
export AWS_ACCESS_KEY_ID=celld-alarm-access-key
export AWS_SECRET_ACCESS_KEY=celld-alarm-secret-key-for-e2e
export AWS_REGION=us-east-1
export AWS_EC2_METADATA_DISABLED=true
export AWS_MAX_ATTEMPTS=1
export AWS_RETRY_MODE=standard
export AWS_PAGER=""

s3_cli() {
  aws --endpoint-url "$S3_ENDPOINT" \
    --cli-connect-timeout 2 --cli-read-timeout 2 "$@"
}
capture_s3_logs() {
  docker logs "$S3_CONTAINER" >"$RUN/versitygw.log" 2>&1 || true
}
fail() {
  echo "FAIL: $1"
  capture_s3_logs
  tail -30 "$RUN/celld.log" 2>/dev/null || true
  tail -30 "$RUN/s3-readiness.log" 2>/dev/null || true
  tail -30 "$RUN/versitygw.log" 2>/dev/null || true
  exit 1
}
# Negative assertions must distinguish "the bucket has no entries" from "the
# bucket could not be listed". The AWS CLI status is checked before its output,
# so an unavailable endpoint or rejected credential cannot look like no keys.
wake_entries() {
  local listing
  listing=$(s3_cli s3api list-objects-v2 \
    --bucket "$BUCKET" --prefix wake/ \
    --query 'Contents[].Key' --output text) || return 1
  if [ "$listing" != "None" ]; then
    printf '%s\n' "$listing" | tr '\t' '\n'
  fi
}
has_wake_entry() {
  local listing
  listing=$(wake_entries) || fail "could not list wake entries"
  printf '%s\n' "$listing" | grep -q Agent
}
no_wake_entries() { # message
  if has_wake_entry; then fail "$1"; fi
}
read_fires() { # never fails the script: the process may be restarting
  curl -sf "http://127.0.0.1:$CELLD_PORT/" 2>/dev/null \
    | sed 's/.*"fires":\([0-9]*\).*/\1/' || true
}
# The internal state surface observes residency without routing a Worker
# request, because that request could itself activate the cell under test.
read_occupied() {
  local state occupied
  state=$(curl -fsS --connect-timeout 0.2 --max-time 1 \
    "$INTERNAL/state" 2>/dev/null) || return 1
  occupied=$(printf '%s\n' "$state" \
    | sed -n 's/.*"occupied":\([0-9][0-9]*\).*/\1/p')
  case "$occupied" in
    ""|*[!0-9]*) return 1 ;;
  esac
  printf '%s\n' "$occupied"
}
wait_occupied() { # count timeout_s
  local want=$1 deadline=$((SECONDS + $2)) got=""
  while [ "$SECONDS" -lt "$deadline" ]; do
    got=$(read_occupied || true)
    if [ "$got" = "$want" ]; then return 0; fi
    sleep 0.1
  done
  return 1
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
  docker stop --time 1 "$S3_CONTAINER" >/dev/null 2>&1 || true
  docker container rm "$S3_CONTAINER" >/dev/null 2>&1 || true
  wait 2>/dev/null || true
  [ -n "${KEEP:-}" ] && echo "RUN=$RUN" || rm -rf "$RUN"
}
trap cleanup EXIT

# A leftover S3 fixture or celld from a killed run would answer on these ports
# and the whole test would silently exercise the wrong process against the
# wrong bucket. Refuse to start rather than produce a confident wrong result.
command -v docker >/dev/null || fail "docker is required"
command -v aws >/dev/null || fail "the AWS CLI is required"
for port in $S3_PORT $CELLD_PORT $INTERNAL_PORT; do
  if curl -sf -o /dev/null --max-time 2 "http://127.0.0.1:$port/" \
     || nc -z 127.0.0.1 "$port" 2>/dev/null; then
    echo "FAIL: port $port is already in use; kill the stale run first" >&2
    exit 1
  fi
done

mkdir -p "$RUN/s3/data" "$RUN/s3/versioning" "$RUN/s3/iam"
docker run --detach --name "$S3_CONTAINER" \
  --user "$(id -u):$(id -g)" \
  --publish "127.0.0.1:$S3_PORT:7070" \
  --env ROOT_ACCESS_KEY="$AWS_ACCESS_KEY_ID" \
  --env ROOT_SECRET_KEY="$AWS_SECRET_ACCESS_KEY" \
  --volume "$RUN/s3:/data" \
  "$S3_IMAGE" \
  --port :7070 --iam-dir /data/iam \
  posix --versioning-dir /data/versioning /data/data \
  >"$RUN/versitygw.container-id" || fail "could not start VersityGW"

S3_READY=
S3_DEADLINE=$((SECONDS + 10))
while [ "$SECONDS" -lt "$S3_DEADLINE" ]; do
  if [ "$(docker inspect --format '{{.State.Running}}' "$S3_CONTAINER" 2>/dev/null || true)" != "true" ]; then
    fail "VersityGW exited during startup"
  fi
  if s3_cli s3api create-bucket \
    --bucket "$BUCKET" > /dev/null 2>"$RUN/s3-readiness.log"; then
    S3_READY=1
    break
  fi
  sleep 0.2
done
[ "$S3_READY" = 1 ] || fail "VersityGW did not accept the bucket create"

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
s3_cli s3api put-object \
  --bucket "$BUCKET" --key deploy/hello/v1/index.js \
  --body "$RUN/index.js" >/dev/null || fail "upload index.js"
s3_cli s3api put-object \
  --bucket "$BUCKET" --key deploy/hello/v1/manifest.json \
  --body "$RUN/manifest.json" >/dev/null || fail "upload manifest.json"
s3_cli s3api put-object \
  --bucket "$BUCKET" --key deploy/current.json \
  --body "$RUN/current.json" >/dev/null || fail "upload current.json"

start_celld() {
  CELLD_ALARM_RESIDENT_MS=2000 \
  CELLD_IDLE_EVICT_S=3 CELLD_TTL_MS=5000 \
  CELLD_WAKER_TICK_MS=5000 \
  TMPDIR="$RUN/runtime" RUST_LOG=info \
  "$BIN" --bucket "s3://$BUCKET" --endpoint "$S3_ENDPOINT" \
    --listen "127.0.0.1:$CELLD_PORT" \
    --internal-listen "127.0.0.1:$INTERNAL_PORT" \
    >>"$RUN/celld.log" 2>&1 &
  CELLD_PID=$!
}
mkdir -p "$RUN/runtime"
start_celld
for _ in $(seq 1 100); do
  if curl -sf "http://127.0.0.1:$CELLD_PORT/" >/dev/null; then break; fi; sleep 0.2
done

echo "[1/3] hibernate with armed alarm, tier-2 wake, fire"
DUE=$(curl -sf "http://127.0.0.1:$CELLD_PORT/arm/18000") || fail "arm"
wait_occupied 0 14 || fail "armed cell did not hibernate"
has_wake_entry || fail "no wake entry while hibernated"
wait_occupied 1 20 || fail "no tier-2 wake at due time"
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
  if has_wake_entry; then break; fi
  sleep 0.2
done
has_wake_entry || fail "no wake entry after re-arm"
wait_occupied 0 14 || fail "re-armed cell did not hibernate"
kill -9 "$CELLD_PID"
wait "$CELLD_PID" 2>/dev/null || true # SIGKILL exits 137; that is the point
# restart strictly after the due time, so the alarm came due with no process
# running. Computed from the arm, not a fixed sleep: hibernation latency
# varies and a guessed delay silently tested the wrong scenario.
while [ "$(date +%s)" -lt "$((ARM_AT + 37))" ]; do sleep 0.5; done
start_celld
wait_occupied 1 30 || fail "boot scan did not revive the due alarm"
expect_fires 2 "boot-scan alarm did not fire exactly once"

# The restarted process never hibernated this cell, so it holds no flusher
# record for the entry that woke it. It must adopt that entry from the alarm
# the cell restored with and delete it on consume; otherwise the entry is
# re-LISTed by every waker tick and revives the cell on every lease lapse.
echo "[4/4] entry adopted across restart is deleted after the consume"
for _ in $(seq 1 40); do
  if ! has_wake_entry; then break; fi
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
has_wake_entry \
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
