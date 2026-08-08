#!/usr/bin/env bash
# Drive a throughput sweep with celld and the load generator on separate hosts.
#
# The single-host charts have one confound above all others: the generator
# competes for the cores it is measuring. This runs celld on TARGET and the
# driver on DRIVER, talking over the tailnet, so the only thing being measured
# is celld.
#
# Usage: remote.sh <target-ssh> <target-overlay-ip> <driver-ssh> <sweep> [env...]
#   sweep is `knee` or `scaling`.
set -euo pipefail

TARGET_SSH=$1
TARGET_IP=$2
DRIVER_SSH=$3
SWEEP=$4
shift 4

PORT=${PORT:-8080}
SSH_OPTS=(-o StrictHostKeyChecking=accept-new -o ConnectTimeout=10)
ROOT=$(cd "$(dirname "$0")" && pwd)

start_celld() {
  # Kill any previous run, then start with this step's environment. The data
  # directory is fresh every time so a sweep never measures a warm cell map it
  # did not create.
  # Bind to the overlay address, not 0.0.0.0: celld requires --advertise for an
  # unspecified address, and binding the tailnet IP keeps the listener off the
  # public interface entirely.
  ssh "${SSH_OPTS[@]}" "root@$TARGET_SSH" "
    pkill -x celld 2>/dev/null || true
    sleep 0.5
    rm -rf /root/celld-data && mkdir -p /root/celld-data
    $* CELLD_ADDR=$TARGET_IP:$PORT \
      CELLD_TEST_SCRIPT_PATH=/root/knee-worker.js \
      CELLD_TEST_DO_CLASSES=Cell \
      CELLD_TEST_DO_BINDINGS=CELL=Cell \
      CELLD_TEST_DATA_DIR=/root/celld-data \
      CELLD_TTL_MS=600000 \
      RUST_LOG=error \
      nohup /usr/local/bin/celld >/root/celld.log 2>&1 &
    for _ in \$(seq 1 100); do
      curl -sf -o /dev/null http://$TARGET_IP:$PORT/health && exit 0
      sleep 0.2
    done
    echo 'celld did not come up' >&2
    tail -5 /root/celld.log >&2
    exit 1
  "
}

stop_celld() {
  ssh "${SSH_OPTS[@]}" "root@$TARGET_SSH" 'pkill -x celld 2>/dev/null || true'
}

# Ship the driver. Only the two files it needs, so the driver host never holds
# a copy of the engine source.
ssh "${SSH_OPTS[@]}" "root@$DRIVER_SSH" 'mkdir -p /root/chart'
scp -q "${SSH_OPTS[@]}" "$ROOT/load.ts" "$ROOT/drive-remote.ts" \
  "root@$DRIVER_SSH:/root/chart/"

trap stop_celld EXIT

case "$SWEEP" in
  knee)
    start_celld "CELLD_WORKERS=16"
    ssh "${SSH_OPTS[@]}" "root@$DRIVER_SSH" \
      "/root/.deno/bin/deno run -A /root/chart/drive-remote.ts knee http://$TARGET_IP:$PORT"
    ;;
  scaling)
    # Each step needs its own celld, because the isolate ceiling is read once
    # at startup. The driver is told one step at a time.
    for isolates in 1 2 4 8 12 16 24; do
      start_celld "CELLD_WORKERS=32 CELLD_MAX_STATELESS_ISOLATES=$isolates"
      ssh "${SSH_OPTS[@]}" "root@$DRIVER_SSH" \
        "/root/.deno/bin/deno run -A /root/chart/drive-remote.ts scaling http://$TARGET_IP:$PORT $isolates"
    done
    ;;
  *)
    echo "unknown sweep: $SWEEP" >&2
    exit 2
    ;;
esac
