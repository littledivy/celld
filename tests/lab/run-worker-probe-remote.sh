#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

if [[ $# -ne 1 ]]; then
  echo "usage: ./run-worker-probe-remote.sh LABEL" >&2
  exit 2
fi
label=$1
duration=${WORKER_PROBE_DURATION_SECONDS:-30}
concurrency_csv=${WORKER_PROBE_CONCURRENCIES:-16,64,256}
cpu_iterations=${WORKER_PROBE_CPU_ITERATIONS:-100000}
request_timeout=${WORKER_PROBE_REQUEST_TIMEOUT_MS:-10000}
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
for value in "$duration" "$cpu_iterations" "$request_timeout"; do
  if [[ ! "$value" =~ ^[1-9][0-9]*$ ]]; then
    echo "duration, iterations, and timeout must be positive integers" >&2
    exit 2
  fi
done
IFS=, read -r -a concurrencies <<<"$concurrency_csv"
for concurrency in "${concurrencies[@]}"; do
  if [[ ! "$concurrency" =~ ^[1-9][0-9]*$ ]] || ((concurrency > 4096)); then
    echo "WORKER_PROBE_CONCURRENCIES must be comma-separated integers <= 4096" >&2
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
driver_ip=$(
  jq -er --arg node "$driver_name" '.[] | select(.node == $node) | .ip' \
    "$STATE/overlay.json"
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
remote_source="/opt/cells-lab/worker-probe/$commit"
remote_output="/var/lib/cells-driver/results/$label"
remote_cache="/var/lib/cells-driver/deno-cache"
ssh_opts=(
  -o BatchMode=yes
  -o ConnectTimeout=10
  -o ServerAliveInterval=15
  -o ServerAliveCountMax=4
  -o StrictHostKeyChecking=accept-new
)
target="root@$driver_ip"
if [[ -e "$local_output" ]]; then
  echo "local result path already exists: $local_output" >&2
  exit 2
fi
mkdir -p "$local_output"
ssh "${ssh_opts[@]}" "$target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$REPO" archive --format=tar "$commit" \
  deno.json tests/lab/worker-probe.ts |
  ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"
image_id=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect --format '{{.Id}}' '$DENO_IMAGE'"
)

echo "deploying Worker-only benchmark through native celld deploy"
"$ROOT/fleet.sh" deploy-worker-bench | tee "$local_output/deploy.log"
"$ROOT/fleet.sh" stop-all
"$ROOT/fleet.sh" start-loaded
"$ROOT/fleet.sh" wait-ready 180 "$LAB_LOADED_NODE_COUNT" >/dev/null

for ip in "${ingress_ips[@]}"; do
  response=$(curl --fail --silent --max-time 10 "http://$ip:$LAB_PORT/worker/noop?seed=0")
  jq -e '.source == "worker" and .profile == "noop" and .seed == 0' \
    <<<"$response" >/dev/null
done

declare -a ingress_args=()
for ip in "${ingress_ips[@]}"; do
  ingress_args+=(--ingress "http://$ip:$LAB_PORT")
done

snapshot_resources() {
  local name=$1
  local container=$2
  local output="$local_output/resources-$name.jsonl"
  local index node public_ip pid failed=0
  local -a pids=()
  : >"$output"
  (
    stats=$(ssh "${ssh_opts[@]}" "$target" \
      "docker stats --no-stream --format \
        '{\"cpu\":\"{{.CPUPerc}}\",\"memory\":\"{{.MemUsage}}\",\"network\":\"{{.NetIO}}\",\"pids\":{{.PIDs}}}' \
        '$container'")
    jq -cn --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg node "$driver_name" \
      --argjson stats "$stats" '{at:$at,node:$node,role:"driver"} + $stats' >>"$output"
  ) &
  pids+=("$!")
  for index in $(seq 1 "$LAB_LOADED_NODE_COUNT"); do
    node="${LAB_PREFIX}-n$index"
    public_ip=$(jq -er --arg node "$node" \
      '.[] | select(.vm_name == $node) | .ipv4' "$STATE/fleet-vms.json")
    (
      stats=$(ssh "${ssh_opts[@]}" "root@$public_ip" \
        "docker stats --no-stream --format \
          '{\"cpu\":\"{{.CPUPerc}}\",\"memory\":\"{{.MemUsage}}\",\"network\":\"{{.NetIO}}\",\"pids\":{{.PIDs}}}' \
          celld")
      jq -cn --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg node "$node" \
        --argjson stats "$stats" '{at:$at,node:$node,role:"server"} + $stats' >>"$output"
    ) &
    pids+=("$!")
  done
  for pid in "${pids[@]}"; do
    if ! wait "$pid"; then
      failed=1
    fi
  done
  return "$failed"
}

overall_status=0
probe_pid=""
active_container=""
cleanup() {
  if [[ -n "$active_container" ]]; then
    ssh "${ssh_opts[@]}" "$target" \
      "docker rm -f '$active_container' >/dev/null 2>&1 || true" || true
  fi
  if [[ -n "$probe_pid" ]]; then
    kill "$probe_pid" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT
for profile in noop cpu; do
  for concurrency in "${concurrencies[@]}"; do
    name="$profile-c$concurrency"
    container="celld-worker-${label//[^a-zA-Z0-9_.-]/-}-$name"
    container=${container:0:63}
    active_container=$container
    remote_result="/results/$name.json"
    args=(
      run -A tests/lab/worker-probe.ts
      --profile "$profile"
      --duration-seconds "$duration"
      --concurrency "$concurrency"
      --iterations "$cpu_iterations"
      --timeout-ms "$request_timeout"
      --output "$remote_result"
      "${ingress_args[@]}"
    )
    printf -v command '%q ' "${args[@]}"
    echo "running profile=$profile concurrency=$concurrency duration_s=$duration"
    set +e
    ssh "${ssh_opts[@]}" "$target" \
      "docker run --rm --name '$container' --user root --network host \
        --ulimit nofile=1000000:1000000 \
        -e DENO_DIR=/deno-dir \
        -v '$remote_source:/workspace:ro' \
        -v '$remote_output:/results' \
        -v '$remote_cache:/deno-dir' \
        -w /workspace '$DENO_IMAGE' $command" >"$local_output/$name.log" 2>&1 &
    probe_pid=$!
    set -e
    sleep 5
    snapshot_resources "$name" "$container"
    set +e
    wait "$probe_pid"
    status=$?
    set -e
    probe_pid=""
    active_container=""
    echo "$status" >"$local_output/$name.exit"
    if ((status != 0)); then
      overall_status=1
    fi
  done
done

scp -r "${ssh_opts[@]}" "$target:$remote_output/." "$local_output/"
jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg harness_commit "$commit" \
  --arg driver "$driver_name" \
  --arg driver_ip "$driver_ip" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --arg concurrencies "$concurrency_csv" \
  --argjson duration_seconds "$duration" \
  --argjson cpu_iterations "$cpu_iterations" \
  --argjson exit_code "$overall_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    harness_commit:$harness_commit,
    driver:{name:$driver,overlay_ip:$driver_ip},
    image:{reference:$image,id:$image_id},
    profiles:["noop","cpu"],
    concurrencies:($concurrencies|split(",")|map(tonumber)),
    duration_seconds:$duration_seconds,
    cpu_iterations:$cpu_iterations,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

echo "results=$local_output exit=$overall_status"
trap - EXIT
exit "$overall_status"
