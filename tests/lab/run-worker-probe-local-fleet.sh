#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

if [[ $# -ne 1 ]]; then
  echo "usage: ./run-worker-probe-local-fleet.sh LABEL" >&2
  exit 2
fi
label=$1
duration=${WORKER_PROBE_DURATION_SECONDS:-30}
concurrency_csv=${WORKER_PROBE_CONCURRENCIES:-64}
profile_csv=${WORKER_PROBE_PROFILES:-noop,cpu}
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
IFS=, read -r -a profiles <<<"$profile_csv"
for profile in "${profiles[@]}"; do
  if [[ "$profile" != noop && "$profile" != cpu ]]; then
    echo "WORKER_PROBE_PROFILES must contain only noop and cpu" >&2
    exit 2
  fi
done
if [[ ! -f "$CONFIG" || ! -f "$STATE/fleet-vms.json" ]]; then
  echo "missing fleet state; run fleet.sh init first" >&2
  exit 2
fi
# shellcheck disable=SC1090
source "$CONFIG"

commit=$(git -C "$REPO" rev-parse HEAD)
if [[ -n "$(git -C "$REPO" status --short --untracked-files=no)" ]]; then
  echo "tracked files are dirty; commit the exact harness before remote execution" >&2
  exit 2
fi
local_output="$STATE/results/$label"
remote_source="/opt/cells-lab/worker-local/$commit"
remote_root="/var/lib/cells-driver/results/$label"
remote_cache="/var/lib/cells-driver/deno-cache"
ssh_opts=(
  -o BatchMode=yes
  -o ConnectTimeout=10
  -o ServerAliveInterval=15
  -o ServerAliveCountMax=4
  -o StrictHostKeyChecking=accept-new
)
node_target() {
  local node=$1 address
  case "$LAB_PROVIDER" in
    exe)
      printf '%s.exe.xyz' "$node"
      ;;
    digitalocean|vultr)
      address=$(jq -er --arg node "$node" \
        '.[] | select(.vm_name == $node) | .ipv4' "$STATE/fleet-vms.json")
      printf 'root@%s' "$address"
      ;;
    *)
      echo "unsupported LAB_PROVIDER: $LAB_PROVIDER" >&2
      return 1
      ;;
  esac
}

remote_sudo=
if [[ "$LAB_PROVIDER" == exe ]]; then
  remote_sudo=sudo
fi

declare -a nodes=() targets=()
for index in $(seq 1 "$LAB_LOADED_NODE_COUNT"); do
  node="${LAB_PREFIX}-n$index"
  nodes+=("$node")
  targets+=("$(node_target "$node")")
done
if [[ -e "$local_output" ]]; then
  echo "local result path already exists: $local_output" >&2
  exit 2
fi
mkdir -p "$local_output"

echo "deploying Worker-only benchmark through native celld deploy"
"$ROOT/fleet.sh" deploy-worker-bench | tee "$local_output/deploy.log"
"$ROOT/fleet.sh" stop-all
"$ROOT/fleet.sh" start-loaded
"$ROOT/fleet.sh" wait-ready 180 "$LAB_LOADED_NODE_COUNT" >/dev/null

declare -a setup_pids=()
for index in "${!nodes[@]}"; do
  node=${nodes[$index]}
  target=${targets[$index]}
  (
    ssh "${ssh_opts[@]}" "$target" \
      "$remote_sudo install -d -o \$(id -u) -g \$(id -g) \
        '$remote_source' '$remote_root/$node' '$remote_cache'"
    git -C "$REPO" archive --format=tar "$commit" \
      deno.json tests/lab/worker-probe.ts |
      ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"
    ssh "${ssh_opts[@]}" "$target" \
      "$remote_sudo docker pull '$DENO_IMAGE' >/dev/null"
  ) &
  setup_pids+=("$!")
done
for pid in "${setup_pids[@]}"; do
  wait "$pid"
done

declare -a active_containers=() active_targets=() probe_pids=()
cleanup() {
  local index
  for index in "${!active_containers[@]}"; do
    ssh "${ssh_opts[@]}" "${active_targets[$index]}" \
      "$remote_sudo docker rm -f '${active_containers[$index]}' >/dev/null 2>&1 || true" || true
  done
  for pid in "${probe_pids[@]}"; do
    kill "$pid" >/dev/null 2>&1 || true
  done
}
trap cleanup EXIT

aggregate_step() {
  local step=$1
  jq -s --arg step "$step" '
    def stats(values):
      (values | sort) as $v |
      {min:$v[0],avg:($v|add/length),p50:$v[((length-1)/2|floor)],max:$v[-1]};
    {
      schema:1,
      type:"worker_local_fleet_summary",
      step:$step,
      ok:all(.ok),
      profile:.[0].profile,
      iterations:.[0].iterations,
      concurrency_per_node:.[0].concurrency,
      nodes:length,
      requests:(map(.requests)|add),
      requests_per_second:(map(.requests_per_second)|add),
      failures:(map(.failures)|add),
      node_requests_per_second:stats(map(.requests_per_second)),
      node_latency_p50_ms:stats(map(.latency_ms.p50)),
      node_latency_p99_ms:stats(map(.latency_ms.p99)),
      node_latency_max_ms:stats(map(.latency_ms.max))
    }
  ' "$local_output/$step"-*.json >"$local_output/aggregate-$step.json"
}

overall_status=0
for profile in "${profiles[@]}"; do
  for concurrency in "${concurrencies[@]}"; do
    step="$profile-c$concurrency"
    echo "running distributed profile=$profile concurrency_per_node=$concurrency duration_s=$duration"
    active_containers=()
    active_targets=()
    probe_pids=()
    for index in "${!nodes[@]}"; do
      node=${nodes[$index]}
      target=${targets[$index]}
      container="celld-worker-local-${label//[^a-zA-Z0-9_.-]/-}-$index"
      container=${container:0:63}
      remote_result="/results/$node/$step.json"
      args=(
        run -A tests/lab/worker-probe.ts
        --profile "$profile"
        --duration-seconds "$duration"
        --concurrency "$concurrency"
        --iterations "$cpu_iterations"
        --timeout-ms "$request_timeout"
        --output "$remote_result"
        --ingress "http://127.0.0.1:$LAB_PORT"
      )
      printf -v command '%q ' "${args[@]}"
      set +e
      ssh "${ssh_opts[@]}" "$target" \
        "$remote_sudo docker run --rm --name '$container' --user root --network host \
          --ulimit nofile=1000000:1000000 \
          -e DENO_DIR=/deno-dir \
          -v '$remote_source:/workspace:ro' \
          -v '$remote_root:/results' \
          -v '$remote_cache:/deno-dir' \
          -w /workspace '$DENO_IMAGE' $command" >"$local_output/$step-$node.log" 2>&1 &
      probe_pids+=("$!")
      active_containers+=("$container")
      active_targets+=("$target")
      set -e
    done

    sleep 5
    resource_output="$local_output/resources-$step.jsonl"
    : >"$resource_output"
    declare -a stats_pids=()
    for index in "${!nodes[@]}"; do
      node=${nodes[$index]}
      target=${targets[$index]}
      container=${active_containers[$index]}
      (
        ssh "${ssh_opts[@]}" "$target" \
          "if $remote_sudo docker container inspect celld >/dev/null 2>&1; then \
             $remote_sudo docker stats --no-stream --format \
               '{\"container\":\"{{.Name}}\",\"cpu\":\"{{.CPUPerc}}\",\"memory\":\"{{.MemUsage}}\",\"pids\":{{.PIDs}}}' \
               celld '$container'; \
           else \
             $remote_sudo docker stats --no-stream --format \
               '{\"container\":\"{{.Name}}\",\"cpu\":\"{{.CPUPerc}}\",\"memory\":\"{{.MemUsage}}\",\"pids\":{{.PIDs}}}' \
               '$container'; \
             pid=\$(systemctl show -p MainPID --value celld); \
             ps -p \"\$pid\" -o %cpu=,rss=,nlwp= | awk \
               '{printf \"{\\\"container\\\":\\\"celld-host\\\",\\\"cpu\\\":\\\"%s%%\\\",\\\"memory\\\":\\\"%s KiB\\\",\\\"pids\\\":%s}\\n\", \$1, \$2, \$3}'; \
           fi" |
          jq -c --arg at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg node "$node" \
            '. + {at:$at,node:$node}' >>"$resource_output"
      ) &
      stats_pids+=("$!")
    done
    for pid in "${stats_pids[@]}"; do
      if ! wait "$pid"; then
        overall_status=1
      fi
    done

    for index in "${!probe_pids[@]}"; do
      set +e
      wait "${probe_pids[$index]}"
      status=$?
      set -e
      if ((status != 0)); then
        overall_status=1
      fi
    done
    active_containers=()
    active_targets=()
    probe_pids=()

    for index in "${!nodes[@]}"; do
      node=${nodes[$index]}
      target=${targets[$index]}
      scp "${ssh_opts[@]}" "$target:$remote_root/$node/$step.json" \
        "$local_output/$step-$node.json"
    done
    aggregate_step "$step"
    jq -c . "$local_output/aggregate-$step.json"
  done
done

jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg harness_commit "$commit" \
  --arg image "$DENO_IMAGE" \
  --arg profiles "$profile_csv" \
  --arg concurrencies "$concurrency_csv" \
  --argjson nodes "$LAB_LOADED_NODE_COUNT" \
  --argjson duration_seconds "$duration" \
  --argjson cpu_iterations "$cpu_iterations" \
  --argjson exit_code "$overall_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    harness_commit:$harness_commit,
    image:$image,
    driver_mode:"one loopback generator per loaded node",
    nodes:$nodes,
    profiles:($profiles|split(",")),
    concurrencies:($concurrencies|split(",")|map(tonumber)),
    duration_seconds:$duration_seconds,
    cpu_iterations:$cpu_iterations,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

trap - EXIT
echo "results=$local_output exit=$overall_status"
exit "$overall_status"
