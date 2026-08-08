#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

usage() {
  cat <<'EOF'
Usage: ./run-fault-probe-remote.sh LABEL MANIFEST

Runs the committed ledger fault probe from the first configured spare VM.
The probe snapshots every manifest room, prints fault_probe_ready, sustains
read traffic for FAULT_PROBE_DURATION_SECONDS (default 300), and requires
every exact ledger to recover before it exits.
EOF
}

if [[ $# -ne 2 ]]; then
  usage >&2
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

duration=${FAULT_PROBE_DURATION_SECONDS:-300}
request_rate=${FAULT_PROBE_REQUEST_RATE:-200}
concurrency=${FAULT_PROBE_CONCURRENCY:-64}
request_timeout=${FAULT_PROBE_REQUEST_TIMEOUT_MS:-20000}
recovery_timeout=${FAULT_PROBE_RECOVERY_TIMEOUT_SECONDS:-120}
max_recovery_p99=${FAULT_PROBE_MAX_RECOVERY_P99_MS:-30000}
excluded_ingresses=${FAULT_PROBE_EXCLUDE_INGRESSES:-}
if [[ -n "$excluded_ingresses" &&
      ! "$excluded_ingresses" =~ ^[0-9]+(,[0-9]+)*$ ]]; then
  echo "FAULT_PROBE_EXCLUDE_INGRESSES must be comma-separated zero-based indices" >&2
  exit 2
fi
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
remote_source="/opt/cells-lab/fault-probe/$commit"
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
  deno.json tests/lab/fault-probe.ts |
  ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"
scp "${ssh_opts[@]}" "$manifest" "$target:$remote_output/manifest.json"

image_id=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect \
      --format '{{.Id}}' '$DENO_IMAGE'"
)
args=(
  run -A
  tests/lab/fault-probe.ts
  --manifest /results/manifest.json
  --results /results/probe.jsonl
  --duration-seconds "$duration"
  --request-rate "$request_rate"
  --concurrency "$concurrency"
  --request-timeout-ms "$request_timeout"
  --recovery-timeout-seconds "$recovery_timeout"
  --max-recovery-p99-ms "$max_recovery_p99"
)
if [[ -n "$excluded_ingresses" ]]; then
  IFS=, read -r -a excluded_ingress_array <<<"$excluded_ingresses"
  for excluded_ingress in "${excluded_ingress_array[@]}"; do
    args+=(--exclude-ingress "$excluded_ingress")
  done
fi
printf -v command '%q ' "${args[@]}"

echo "driver=$driver_name public=$driver_public_ip overlay=$driver_overlay_ip"
echo "image=$DENO_IMAGE id=$image_id commit=$commit"
echo "duration_s=$duration request_rate=$request_rate concurrency=$concurrency"
echo "max_recovery_p99_ms=$max_recovery_p99"
echo "excluded_ingresses=${excluded_ingresses:-none}"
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
  --argjson duration_seconds "$duration" \
  --argjson request_rate "$request_rate" \
  --argjson concurrency "$concurrency" \
  --argjson request_timeout_ms "$request_timeout" \
  --argjson recovery_timeout_seconds "$recovery_timeout" \
  --argjson max_recovery_p99_ms "$max_recovery_p99" \
  --arg excluded_ingresses "$excluded_ingresses" \
  --argjson exit_code "$run_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    driver:{name:$driver,public_ip:$public_ip,overlay_ip:$overlay_ip},
    harness_commit:$harness_commit,
    image:{reference:$image,id:$image_id},
    duration_seconds:$duration_seconds,
    request_rate:$request_rate,
    concurrency:$concurrency,
    request_timeout_ms:$request_timeout_ms,
    recovery_timeout_seconds:$recovery_timeout_seconds,
    max_recovery_p99_ms:$max_recovery_p99_ms,
    excluded_ingresses:
      (if $excluded_ingresses == "" then [] else
        ($excluded_ingresses | split(",") | map(tonumber))
      end),
    exit_code:$exit_code
  }' >"$local_output/driver.json"

echo "results=$local_output exit=$run_status"
exit "$run_status"
