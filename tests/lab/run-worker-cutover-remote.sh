#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

if [[ $# -lt 1 || $# -gt 4 ]]; then
  echo "usage: ./run-worker-cutover-remote.sh LABEL [STEADY_SECONDS] [CUTOVER_SECONDS] [CONCURRENCY]" >&2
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
remote_source="/opt/cells-lab/worker-cutover/$commit"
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
container="celld-worker-cutover-${label//[^a-zA-Z0-9_.-]/-}"
container=${container:0:63}

if [[ -e "$local_output" ]]; then
  echo "local result path already exists: $local_output" >&2
  exit 2
fi
mkdir -p "$local_output"
actions="$local_output/actions.jsonl"
: >"$actions"
ssh "${ssh_opts[@]}" "$driver_target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$REPO" archive --format=tar "$commit" \
  deno.json tests/lab/worker-probe.ts |
  ssh "${ssh_opts[@]}" "$driver_target" "tar -xf - -C '$remote_source'"
image_id=$(
  ssh "${ssh_opts[@]}" "$driver_target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect --format '{{.Id}}' '$DENO_IMAGE'"
)

declare -a ingress_args=()
for ip in "${ingress_ips[@]}"; do
  ingress_args+=(--ingress "http://$ip:$LAB_PORT")
done

record_action() {
  local action=$1
  local node=${2:-}
  local version=${3:-}
  jq -cn \
    --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --arg action "$action" \
    --arg node "$node" \
    --arg version "$version" \
    '{at:$at,action:$action} +
      (if $node == "" then {} else {node:$node} end) +
      (if $version == "" then {} else {version:$version} end)' >>"$actions"
}

probe_pid=""
probe_log=""
probe_name=""
start_probe() {
  probe_name=$1
  local duration=$2
  local max_transport=$3
  shift 3
  local remote_result="/results/$probe_name.json"
  local -a args=(
    run -A tests/lab/worker-probe.ts
    --profile noop
    --duration-seconds "$duration"
    --concurrency "$concurrency"
    --timeout-ms 10000
    --max-transport-fraction "$max_transport"
    --output "$remote_result"
    "${ingress_args[@]}"
  )
  local version
  for version in "$@"; do
    args+=(--expected-version "$version")
  done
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
    ssh "${ssh_opts[@]}" "$driver_target" \
      "docker rm -f '$container' >/dev/null 2>&1 || true" || true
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
  local index node public_ip overlay_ip response ready
  for index in $(seq 1 "$LAB_LOADED_NODE_COUNT"); do
    node="${LAB_PREFIX}-n$index"
    public_ip=$(node_public_ip "$node")
    overlay_ip=$(node_overlay_ip "$node")
    echo "restart $node for Worker version $expected"
    record_action restart_start "$node" "$expected"
    ssh "${ssh_opts[@]}" "root@$public_ip" 'systemctl restart celld'
    ready=0
    for _ in $(seq 1 90); do
      response=$(curl --max-time 3 -sf \
        "http://$overlay_ip:$LAB_PORT/worker/noop?seed=1" 2>/dev/null || true)
      if jq -e --arg version "$expected" \
        '.source == "worker" and .profile == "noop" and .version == $version' \
        >/dev/null 2>&1 <<<"$response"; then
        ready=1
        break
      fi
      sleep 1
    done
    if [[ "$ready" != 1 ]]; then
      record_action restart_timeout "$node" "$expected"
      echo "$node did not load Worker version $expected" >&2
      return 1
    fi
    record_action restart_ready "$node" "$expected"
    if ((pause > 0)); then
      sleep "$pause"
    fi
  done
  "$ROOT/fleet.sh" wait-ready 180 "$LAB_LOADED_NODE_COUNT" >/dev/null
}

snapshot_resources() {
  local name=$1
  local output="$local_output/resources-$name.jsonl"
  local index node public_ip
  local -a pids=()
  : >"$output"
  (
    ssh "${ssh_opts[@]}" "$driver_target" \
      "docker stats --no-stream --format \
        '{\"cpu\":\"{{.CPUPerc}}\",\"memory\":\"{{.MemUsage}}\",\"network\":\"{{.NetIO}}\",\"pids\":{{.PIDs}}}' \
        '$container'" |
      jq -c --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg node "$driver_name" \
        '. + {at:$at,node:$node,role:"driver"}' >>"$output"
  ) &
  pids+=("$!")
  for index in $(seq 1 "$LAB_LOADED_NODE_COUNT"); do
    node="${LAB_PREFIX}-n$index"
    public_ip=$(node_public_ip "$node")
    (
      ssh "${ssh_opts[@]}" "root@$public_ip" \
        "docker stats --no-stream --format \
          '{\"cpu\":\"{{.CPUPerc}}\",\"memory\":\"{{.MemUsage}}\",\"network\":\"{{.NetIO}}\",\"pids\":{{.PIDs}}}' \
          celld" |
        jq -c --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg node "$node" \
          '. + {at:$at,node:$node,role:"server"}' >>"$output"
    ) &
    pids+=("$!")
  done
  for index in "${pids[@]}"; do
    wait "$index"
  done
}

overall_status=0
record_action deploy_start "" A
"$ROOT/fleet.sh" deploy-worker-bench A | tee "$local_output/deploy-a.log"
record_action deploy_complete "" A
rolling_restart A

start_probe steady-a "$steady_seconds" 0 A
sleep 5
snapshot_resources steady-a
if ! finish_probe; then
  overall_status=1
fi

start_probe cutover "$cutover_seconds" 0.1 A B
sleep 5
snapshot_resources cutover-a
sleep 5
record_action deploy_start "" B
"$ROOT/fleet.sh" deploy-worker-bench B | tee "$local_output/deploy-b.log"
record_action deploy_complete "" B
if ! rolling_restart B 2; then
  overall_status=1
fi
if ! finish_probe; then
  overall_status=1
fi

start_probe steady-b "$steady_seconds" 0 B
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
    steady_seconds_per_version:$steady_seconds,
    cutover_seconds:$cutover_seconds,
    concurrency:$concurrency,
    cutover_max_transport_fraction:0.1,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

trap - EXIT
echo "results=$local_output exit=$overall_status"
exit "$overall_status"
