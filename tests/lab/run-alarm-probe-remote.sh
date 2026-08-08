#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

if [[ $# -ne 2 ]]; then
  echo "usage: ./run-alarm-probe-remote.sh LABEL MANIFEST" >&2
  exit 2
fi
label=$1
manifest=$2
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
if [[ ! -f "$manifest" ]]; then
  echo "manifest does not exist: $manifest" >&2
  exit 2
fi
if [[ ! -f "$CONFIG" || ! -f "$STATE/overlay.json" || ! -f "$STATE/fleet-vms.json" ]]; then
  echo "missing fleet state; run fleet.sh init and overlay-status first" >&2
  exit 2
fi
# shellcheck disable=SC1090
source "$CONFIG"
if ((LAB_NODE_COUNT <= LAB_LOADED_NODE_COUNT)); then
  echo "a configured spare VM is required for the remote driver" >&2
  exit 2
fi

rooms=${ALARM_PROBE_ROOMS:-}
generations=${ALARM_PROBE_GENERATIONS:-3}
first_delay=${ALARM_PROBE_FIRST_DELAY_SECONDS:-120}
jitter_window=${ALARM_PROBE_JITTER_WINDOW_SECONDS:-60}
interval=${ALARM_PROBE_INTERVAL_SECONDS:-60}
completion_grace=${ALARM_PROBE_COMPLETION_GRACE_SECONDS:-90}
concurrency=${ALARM_PROBE_CONCURRENCY:-64}
request_timeout=${ALARM_PROBE_REQUEST_TIMEOUT_MS:-20000}
max_lateness_p99=${ALARM_PROBE_MAX_LATENESS_P99_MS:-90000}
run_id=${ALARM_PROBE_RUN_ID:-"$label"}

driver_name="${LAB_PREFIX}-n$((LAB_LOADED_NODE_COUNT + 1))"
driver_public_ip=$(
  jq -er --arg name "$driver_name" \
    '.[] | select(.vm_name == $name) | .ipv4' "$STATE/fleet-vms.json"
)
driver_overlay_ip=$(
  jq -er --arg node "$driver_name" \
    '.[] | select(.node == $node) | .ip' "$STATE/overlay.json"
)

commit=$(git -C "$REPO" rev-parse HEAD)
if [[ -n "$(git -C "$REPO" status --short --untracked-files=no)" ]]; then
  echo "tracked files are dirty; commit the exact harness before remote execution" >&2
  exit 2
fi
local_output="$STATE/results/$label"
remote_source="/opt/cells-lab/alarm-probe/$commit"
remote_output="/var/lib/cells-driver/results/$label"
remote_cache="/var/lib/cells-driver/deno-cache"
ssh_opts=(
  -o BatchMode=yes
  -o ConnectTimeout=10
  -o ServerAliveInterval=15
  -o ServerAliveCountMax=4
  -o StrictHostKeyChecking=accept-new
)
target="root@$driver_overlay_ip"

if [[ -e "$local_output" ]]; then
  echo "local result path already exists: $local_output" >&2
  exit 2
fi
mkdir -p "$STATE/results"
ssh "${ssh_opts[@]}" "$target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$REPO" archive --format=tar "$commit" \
  deno.json tests/lab/alarm-probe.ts |
  ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"
scp "${ssh_opts[@]}" "$manifest" "$target:$remote_output/manifest.json"

image_id=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect \
      --format '{{.Id}}' '$DENO_IMAGE'"
)
args=(
  run -A
  tests/lab/alarm-probe.ts
  --manifest /results/manifest.json
  --results /results/probe.jsonl
  --run-id "$run_id"
  --generations "$generations"
  --first-delay-seconds "$first_delay"
  --jitter-window-seconds "$jitter_window"
  --interval-seconds "$interval"
  --completion-grace-seconds "$completion_grace"
  --concurrency "$concurrency"
  --request-timeout-ms "$request_timeout"
  --max-lateness-p99-ms "$max_lateness_p99"
)
if [[ -n "$rooms" ]]; then
  args+=(--rooms "$rooms")
fi
printf -v command '%q ' "${args[@]}"

echo "driver=$driver_name public=$driver_public_ip overlay=$driver_overlay_ip"
echo "image=$DENO_IMAGE id=$image_id commit=$commit"
echo "rooms=${rooms:-all} generations=$generations interval_s=$interval"
echo "first_delay_s=$first_delay jitter_window_s=$jitter_window grace_s=$completion_grace"
echo "max_lateness_p99_ms=$max_lateness_p99"
set +e
ssh "${ssh_opts[@]}" "$target" \
  "docker run --rm --user root --network host \
    -e DENO_DIR=/deno-dir \
    -v '$remote_source:/workspace:ro' \
    -v '$remote_output:/results' \
    -v '$remote_cache:/deno-dir' \
    -w /workspace '$DENO_IMAGE' $command"
run_status=$?
set -e

mkdir -p "$local_output"
scp -r "${ssh_opts[@]}" "$target:$remote_output/." "$local_output/"
jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg driver "$driver_name" \
  --arg public_ip "$driver_public_ip" \
  --arg overlay_ip "$driver_overlay_ip" \
  --arg harness_commit "$commit" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --arg run_id "$run_id" \
  --arg rooms "$rooms" \
  --argjson generations "$generations" \
  --argjson first_delay_seconds "$first_delay" \
  --argjson jitter_window_seconds "$jitter_window" \
  --argjson interval_seconds "$interval" \
  --argjson completion_grace_seconds "$completion_grace" \
  --argjson concurrency "$concurrency" \
  --argjson request_timeout_ms "$request_timeout" \
  --argjson max_lateness_p99_ms "$max_lateness_p99" \
  --argjson exit_code "$run_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    driver:{name:$driver,public_ip:$public_ip,overlay_ip:$overlay_ip},
    harness_commit:$harness_commit,
    image:{reference:$image,id:$image_id},
    run_id:$run_id,
    rooms:(if $rooms == "" then null else ($rooms | tonumber) end),
    generations:$generations,
    first_delay_seconds:$first_delay_seconds,
    jitter_window_seconds:$jitter_window_seconds,
    interval_seconds:$interval_seconds,
    completion_grace_seconds:$completion_grace_seconds,
    concurrency:$concurrency,
    request_timeout_ms:$request_timeout_ms,
    max_lateness_p99_ms:$max_lateness_p99_ms,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

echo "results=$local_output exit=$run_status"
exit "$run_status"
