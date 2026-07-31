#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE="$ROOT/.state"
CONFIG="$STATE/config.env"
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

usage() {
  cat <<'EOF'
Usage: ./run-ws-density-remote.sh LABEL CORPUS_MANIFEST CLIENTS_PER_ROOM

Attaches a mostly-idle WebSocket cohort to every room in an existing chat
corpus from the credentialless spare VM. The sockets remain open for the
complete declared duration, validate replayed ledger messages, and fail on
any open error, protocol error, checksum error, or unsolicited close.

Environment:
  WS_DENSITY_SHARDS=16
  WS_DENSITY_DURATION_SECONDS=180
  WS_DENSITY_CONNECT_RAMP_SECONDS=120
  WS_DENSITY_REQUEST_TIMEOUT_MS=30000
EOF
}

if [[ $# -ne 3 ]]; then
  usage >&2
  exit 2
fi
label=$1
corpus_manifest=$2
clients_per_room=$3
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
if [[ ! -f "$corpus_manifest" ]]; then
  echo "corpus manifest does not exist: $corpus_manifest" >&2
  exit 2
fi
if [[ ! "$clients_per_room" =~ ^[1-9][0-9]*$ ]]; then
  echo "CLIENTS_PER_ROOM must be a positive integer" >&2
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

shards=${WS_DENSITY_SHARDS:-16}
duration=${WS_DENSITY_DURATION_SECONDS:-180}
connect_ramp=${WS_DENSITY_CONNECT_RAMP_SECONDS:-120}
request_timeout=${WS_DENSITY_REQUEST_TIMEOUT_MS:-30000}
for value_name in shards duration connect_ramp request_timeout; do
  value=${!value_name}
  if [[ ! "$value" =~ ^[1-9][0-9]*$ ]]; then
    echo "$value_name must be a positive integer" >&2
    exit 2
  fi
done
if ((connect_ramp >= duration)); then
  echo "WS_DENSITY_CONNECT_RAMP_SECONDS must be shorter than the duration" >&2
  exit 2
fi

rooms=$(jq -er '.shape.rooms | select(type == "number" and . > 0)' "$corpus_manifest")
run_prefix=$(jq -er '.shape.run_prefix | select(type == "string" and length > 0)' \
  "$corpus_manifest")
seed=$(jq -er '.seed | select(type == "number" and . >= 0)' "$corpus_manifest")
driver_name="${LAB_PREFIX}-n$((LAB_LOADED_NODE_COUNT + 1))"
driver_public_ip=$(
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

commit=$(git -C "$REPO" rev-parse HEAD)
if [[ -n "$(git -C "$REPO" status --short --untracked-files=no)" ]]; then
  echo "tracked files are dirty; commit the exact harness before remote execution" >&2
  exit 2
fi
local_output="$STATE/results/$label"
remote_source="/opt/cells-lab/ws-density/$commit"
remote_output="/var/lib/cells-driver/results/$label"
remote_cache="/var/lib/cells-driver/deno-cache"
container="cells-ws-density-$label"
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
  deno.json \
  tests/release-lab/run-chat.ts \
  tests/release-lab/swarm.ts \
  tests/release-lab/chatroom |
  ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"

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
  run -A
  tests/release-lab/run-chat.ts
  --shards "$shards"
  --lead-seconds 15
  --start-tolerance-ms 1000
  --verification-delay-seconds 0
  --skip-verification
  --timeout-seconds "$((duration + 300))"
  --messages-per-room-second 0
  --output-dir /results
)
for ip in "${ingress_ips[@]}"; do
  args+=(--ingress "http://$ip:$LAB_PORT")
done
args+=(
  --rooms "$rooms"
  --clients-per-room "$clients_per_room"
  --duration-seconds "$duration"
  --connect-ramp-seconds "$connect_ramp"
  --payload-bytes 128
  --churn-fraction 0
  --abrupt-fraction 0
  --duplicate-fraction 0
  --idle-room-fraction 0
  --idle-seconds 1
  --slow-client-fraction 0
  --slow-pause-ms 1
  --alarm-room-fraction 0
  --request-timeout-ms "$request_timeout"
  --verify-concurrency 1
  --seed "$seed"
  --run-prefix "$run_prefix"
)
printf -v command '%q ' "${args[@]}"

cleanup() {
  ssh "${ssh_opts[@]}" "$target" "docker rm -f '$container' >/dev/null 2>&1 || true" ||
    true
}
trap cleanup INT TERM

echo "driver=$driver_name public=$driver_public_ip overlay=$driver_overlay_ip"
echo "image=$DENO_IMAGE id=$image_id commit=$commit"
echo "rooms=$rooms clients_per_room=$clients_per_room clients=$((rooms * clients_per_room))"
echo "duration_s=$duration ramp_s=$connect_ramp shards=$shards ports=$port_range nofile=$nofile"
set +e
ssh "${ssh_opts[@]}" "$target" \
  "docker run --rm --name '$container' --user root --network host \
    --ulimit nofile=1000000:1000000 \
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
  --arg corpus_manifest "$corpus_manifest" \
  --arg corpus_manifest_sha256 "$(shasum -a 256 "$corpus_manifest" | awk '{print $1}')" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --arg port_range "$port_range" \
  --arg nofile "$nofile" \
  --argjson rooms "$rooms" \
  --argjson clients_per_room "$clients_per_room" \
  --argjson duration_seconds "$duration" \
  --argjson connect_ramp_seconds "$connect_ramp" \
  --argjson shards "$shards" \
  --argjson request_timeout_ms "$request_timeout" \
  --argjson exit_code "$run_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    driver:{name:$driver,public_ip:$public_ip,overlay_ip:$overlay_ip},
    harness_commit:$harness_commit,
    corpus_manifest:{path:$corpus_manifest,sha256:$corpus_manifest_sha256},
    image:{reference:$image,id:$image_id},
    ephemeral_port_range:$port_range,
    nofile:$nofile,
    rooms:$rooms,
    clients_per_room:$clients_per_room,
    clients:($rooms * $clients_per_room),
    duration_seconds:$duration_seconds,
    connect_ramp_seconds:$connect_ramp_seconds,
    shards:$shards,
    request_timeout_ms:$request_timeout_ms,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

echo "results=$local_output exit=$run_status"
exit "$run_status"
