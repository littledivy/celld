#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
STATE="$ROOT/.state"
CONFIG="$STATE/config.env"
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

usage() {
  cat <<'EOF'
Usage: ./run-chat-remote.sh LABEL [ROOMS] [SEED]

Runs the standard chat hill-climb workload from the first configured spare VM.
The exact committed harness source is uploaded, the Deno image is pinned by
digest in the result metadata, and the complete result directory is copied
back into .state/results/LABEL.
EOF
}

if [[ $# -lt 1 || $# -gt 3 ]]; then
  usage >&2
  exit 2
fi
label=$1
rooms=${2:-10000}
seed=${3:-20260735}
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
if [[ ! "$rooms" =~ ^[1-9][0-9]*$ || ! "$seed" =~ ^[0-9]+$ ]]; then
  echo "ROOMS must be positive and SEED must be nonnegative" >&2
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

driver_name="${LAB_PREFIX}-n$((LAB_LOADED_NODE_COUNT + 1))"
driver_ip=$(
  jq -er --arg name "$driver_name" \
    '.[] | select(.vm_name == $name) | .ipv4' "$STATE/fleet-vms.json"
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

commit=$(git -C "$ROOT/../.." rev-parse HEAD)
if [[ -n "$(git -C "$ROOT/../.." status --short --untracked-files=no)" ]]; then
  echo "tracked files are dirty; commit the exact harness before remote execution" >&2
  exit 2
fi
local_output="$STATE/results/$label"
remote_source="/opt/cells-lab/driver/$commit"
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
mkdir -p "$STATE/results"
ssh "${ssh_opts[@]}" "$target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$ROOT/../.." archive --format=tar "$commit" \
  deno.json \
  tests/release-lab/run-chat.ts \
  tests/release-lab/swarm.ts \
  tests/release-lab/chatroom \
  | ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"

image_id=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect \
      --format '{{.Id}}' '$DENO_IMAGE'"
)
port_range=$(
  ssh "${ssh_opts[@]}" "$target" \
    "tr '\\t' '-' </proc/sys/net/ipv4/ip_local_port_range"
)
nofile=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker run --rm --entrypoint sh --ulimit nofile=1000000:1000000 '$DENO_IMAGE' \
      -c 'ulimit -n'"
)

args=(
  run --allow-env --allow-net --allow-read --allow-run --allow-write
  tests/release-lab/run-chat.ts
  --shards 8
  --lead-seconds 15
  --start-tolerance-ms 1000
  --verification-delay-seconds 60
  --timeout-seconds 1200
  --messages-per-room-second 0.25
  --output-dir /results
)
for ip in "${ingress_ips[@]}"; do
  args+=(--ingress "http://$ip:$LAB_PORT")
done
args+=(
  --rooms "$rooms"
  --clients-per-room 2
  --duration-seconds 300
  --connect-ramp-seconds 120
  --payload-bytes 128
  --churn-fraction 0.10
  --abrupt-fraction 0.25
  --duplicate-fraction 0.05
  --idle-room-fraction 0.10
  --idle-seconds 60
  --slow-client-fraction 0.02
  --slow-pause-ms 2000
  --alarm-room-fraction 0.01
  --request-timeout-ms 10000
  --verify-concurrency 64
  --seed "$seed"
)
printf -v command '%q ' "${args[@]}"

echo "driver=$driver_name overlay=$driver_overlay_ip ports=$port_range nofile=$nofile"
echo "image=$DENO_IMAGE id=$image_id commit=$commit rooms=$rooms clients=$((rooms * 2))"
set +e
ssh "${ssh_opts[@]}" "$target" \
  "docker run --rm --user root --network host --ulimit nofile=1000000:1000000 \
    -e DENO_DIR=/deno-dir \
    -v '$remote_source:/workspace' \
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
  --arg public_ip "$driver_ip" \
  --arg overlay_ip "$driver_overlay_ip" \
  --arg harness_commit "$commit" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --arg port_range "$port_range" \
  --arg nofile "$nofile" \
  --argjson exit_code "$run_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    driver:{name:$driver,public_ip:$public_ip,overlay_ip:$overlay_ip},
    harness_commit:$harness_commit,
    image:{reference:$image,id:$image_id},
    ephemeral_port_range:$port_range,
    nofile:$nofile,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

echo "results=$local_output exit=$run_status"
exit "$run_status"
