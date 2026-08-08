#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

if [[ $# -lt 1 || $# -gt 4 ]]; then
  echo "usage: ./run-asset-probe-remote.sh LABEL [STEADY_SECONDS] [CUTOVER_SECONDS] [CONCURRENCY]" >&2
  exit 2
fi
label=$1
steady_seconds=${2:-15}
cutover_seconds=${3:-120}
concurrency=${4:-64}
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
for value in "$steady_seconds" "$cutover_seconds" "$concurrency"; do
  if [[ ! "$value" =~ ^[1-9][0-9]*$ ]]; then
    echo "durations and concurrency must be positive integers" >&2
    exit 2
  fi
done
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

commit=$(git -C "$REPO" rev-parse HEAD)
if [[ -n "$(git -C "$REPO" status --short --untracked-files=no)" ]]; then
  echo "tracked files are dirty; commit the exact harness before remote execution" >&2
  exit 2
fi
driver_name="${LAB_PREFIX}-n$((LAB_LOADED_NODE_COUNT + 1))"
driver_public_ip=$(
  jq -er --arg node "$driver_name" \
    '.[] | select(.vm_name == $node) | .ipv4' "$STATE/fleet-vms.json"
)
driver_overlay_ip=$(
  jq -er --arg node "$driver_name" \
    '.[] | select(.node == $node) | .ip' "$STATE/overlay.json"
)
mapfile -t ingress_ips < <(
  jq -er --argjson count "$LAB_LOADED_NODE_COUNT" '.[0:$count][].ip' \
    "$STATE/overlay.json"
)
if ((${#ingress_ips[@]} != LAB_LOADED_NODE_COUNT)); then
  echo "overlay inventory does not contain every loaded node" >&2
  exit 2
fi

local_output="$STATE/results/$label"
remote_source="/opt/cells-lab/asset-probe/$commit"
remote_output="/var/lib/cells-driver/results/$label"
remote_cache="/var/lib/cells-driver/deno-cache"
ssh_opts=(
  -o BatchMode=yes
  -o ConnectTimeout=10
  -o ServerAliveInterval=15
  -o ServerAliveCountMax=4
  -o StrictHostKeyChecking=accept-new
)
driver_target="root@$driver_public_ip"
container="celld-asset-probe-${label//[^a-zA-Z0-9_.-]/-}"
container=${container:0:63}

if [[ -e "$local_output" ]]; then
  echo "local result path already exists: $local_output" >&2
  exit 2
fi
mkdir -p "$local_output"
ssh "${ssh_opts[@]}" "$driver_target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$REPO" archive --format=tar "$commit" \
  deno.json tests/lab/asset-probe.ts |
  ssh "${ssh_opts[@]}" "$driver_target" "tar -xf - -C '$remote_source'"
image_id=$(
  ssh "${ssh_opts[@]}" "$driver_target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect --format '{{.Id}}' '$DENO_IMAGE'"
)

declare -a ingress_args=()
for ip in "${ingress_ips[@]}"; do
  ingress_args+=(--ingress "http://$ip:$LAB_PORT")
done

probe_pid=""
probe_log=""
probe_name=""
start_probe() {
  local mode=$1
  local version=$2
  local duration=$3
  probe_name=$4
  local remote_result="/results/$probe_name.json"
  local -a args=(
    run -A tests/lab/asset-probe.ts
    --mode "$mode"
    --output "$remote_result"
    --duration-seconds "$duration"
    --concurrency "$concurrency"
    --request-timeout-ms 10000
    "${ingress_args[@]}"
  )
  if [[ -n "$version" ]]; then
    args+=(--expected-version "$version")
  fi
  local command
  printf -v command '%q ' "${args[@]}"
  probe_log="$local_output/$probe_name.log"
  set +e
  ssh "${ssh_opts[@]}" "$driver_target" \
    "docker run --rm --name '$container' --user root --network host \
      --ulimit nofile=1000000:1000000 \
      -e DENO_DIR=/deno-dir \
      -v '$remote_source:/workspace:ro' \
      -v '$remote_output:/results' \
      -v '$remote_cache:/deno-dir' \
      -w /workspace '$DENO_IMAGE' $command" >"$probe_log" 2>&1 &
  probe_pid=$!
  set -e
}

finish_probe() {
  local status
  set +e
  wait "$probe_pid"
  status=$?
  set -e
  echo "$status" >"$local_output/$probe_name.exit"
  probe_pid=""
  return "$status"
}

cleanup() {
  if [[ -n "$probe_pid" ]]; then
    ssh "${ssh_opts[@]}" "$driver_target" "docker rm -f '$container' >/dev/null 2>&1 || true" ||
      true
    kill "$probe_pid" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT

node_public_ip() {
  jq -er --arg node "$1" '.[] | select(.vm_name == $node) | .ipv4' \
    "$STATE/fleet-vms.json"
}

node_overlay_ip() {
  jq -er --arg node "$1" '.[] | select(.node == $node) | .ip' \
    "$STATE/overlay.json"
}

rolling_restart() {
  local expected=$1
  local pause=${2:-0}
  local index node public_ip overlay_ip headers ready
  for index in $(seq 1 "$LAB_LOADED_NODE_COUNT"); do
    node="${LAB_PREFIX}-n$index"
    public_ip=$(node_public_ip "$node")
    overlay_ip=$(node_overlay_ip "$node")
    echo "restart $node for asset version $expected"
    ssh "${ssh_opts[@]}" "root@$public_ip" 'systemctl restart celld'
    ready=0
    for _ in $(seq 1 90); do
      headers=$(curl --max-time 3 -sSI "http://$overlay_ip:$LAB_PORT/" 2>/dev/null || true)
      if grep -Eiq "^x-celld-asset-version: ${expected}\r?$" <<<"$headers"; then
        ready=1
        break
      fi
      sleep 1
    done
    if [[ "$ready" != 1 ]]; then
      echo "$node did not load asset version $expected" >&2
      return 1
    fi
    if ((pause > 0)); then
      sleep "$pause"
    fi
  done
  "$ROOT/fleet.sh" wait-ready 180 "$LAB_LOADED_NODE_COUNT" >/dev/null
}

snapshot_resources() {
  local name=$1
  local output="$local_output/resources-$name.jsonl"
  local index node public_ip stats
  : >"$output"
  stats=$(ssh "${ssh_opts[@]}" "$driver_target" \
    "docker stats --no-stream --format \
      '{\"cpu\":\"{{.CPUPerc}}\",\"memory\":\"{{.MemUsage}}\",\"network\":\"{{.NetIO}}\",\"pids\":{{.PIDs}}}' \
      '$container'")
  jq -cn --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg node "$driver_name" \
    --argjson stats "$stats" '{at:$at,node:$node,role:"driver"} + $stats' >>"$output"
  for index in $(seq 1 "$LAB_LOADED_NODE_COUNT"); do
    node="${LAB_PREFIX}-n$index"
    public_ip=$(node_public_ip "$node")
    stats=$(ssh "${ssh_opts[@]}" "root@$public_ip" \
      "docker stats --no-stream --format \
        '{\"cpu\":\"{{.CPUPerc}}\",\"memory\":\"{{.MemUsage}}\",\"network\":\"{{.NetIO}}\",\"pids\":{{.PIDs}}}' \
        celld")
    jq -cn --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg node "$node" \
      --argjson stats "$stats" '{at:$at,node:$node,role:"server"} + $stats' >>"$output"
  done
}

overall_status=0
echo "deploying static asset A through native celld deploy"
"$ROOT/fleet.sh" deploy-assets A | tee "$local_output/deploy-a.log"
rolling_restart A

start_probe steady A "$steady_seconds" steady-a
sleep 5
snapshot_resources steady-a
if ! finish_probe; then
  overall_status=1
fi

start_probe cutover "" "$cutover_seconds" cutover
sleep 10
echo "deploying static asset B while continuous reads remain active"
"$ROOT/fleet.sh" deploy-assets B | tee "$local_output/deploy-b.log"
if ! rolling_restart B 2; then
  overall_status=1
fi
if ! finish_probe; then
  overall_status=1
fi

start_probe steady B "$steady_seconds" steady-b
sleep 5
snapshot_resources steady-b
if ! finish_probe; then
  overall_status=1
fi

scp -r "${ssh_opts[@]}" "$driver_target:$remote_output/." "$local_output/"
jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg harness_commit "$commit" \
  --arg driver "$driver_name" \
  --arg driver_public_ip "$driver_public_ip" \
  --arg driver_overlay_ip "$driver_overlay_ip" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --argjson steady_seconds "$steady_seconds" \
  --argjson cutover_seconds "$cutover_seconds" \
  --argjson concurrency "$concurrency" \
  --argjson exit_code "$overall_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    harness_commit:$harness_commit,
    driver:{name:$driver,public_ip:$driver_public_ip,overlay_ip:$driver_overlay_ip},
    image:{reference:$image,id:$image_id},
    steady_seconds_per_asset:$steady_seconds,
    cutover_seconds:$cutover_seconds,
    concurrency:$concurrency,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

trap - EXIT
echo "results=$local_output exit=$overall_status"
exit "$overall_status"
