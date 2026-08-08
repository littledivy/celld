#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
CREDENTIALS=${LAB_R2_CREDENTIAL_ENV:-"$STATE/r2-credentials.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

if [[ $# -lt 2 || $# -gt 4 ]]; then
  echo "usage: ./run-actor-bench-remote.sh LABEL MODE [DURATION_SECONDS] [CONCURRENCY]" >&2
  echo "MODE is smoke, waterfall, ring, or websocket" >&2
  exit 2
fi
label=$1
mode=$2
duration=${3:-30}
concurrency=${4:-32}
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
if [[ ! "$mode" =~ ^(smoke|waterfall|ring|websocket)$ ]]; then
  echo "invalid mode: $mode" >&2
  exit 2
fi
if [[ ! "$duration" =~ ^[1-9][0-9]*$ || ! "$concurrency" =~ ^[1-9][0-9]*$ ]]; then
  echo "duration and concurrency must be positive integers" >&2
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
remote_source="/opt/cells-lab/actor-bench/$commit"
remote_output="/var/lib/cells-driver/results/$label"
remote_cache="/var/lib/cells-driver/deno-cache"
ssh_opts=(
  -o BatchMode=yes
  -o ConnectTimeout=10
  -o ServerAliveInterval=15
  -o ServerAliveCountMax=4
  -o StrictHostKeyChecking=accept-new
)
target="root@$driver_public_ip"
if [[ -e "$local_output" ]]; then
  echo "local result path already exists: $local_output" >&2
  exit 2
fi
mkdir -p "$local_output"
ssh "${ssh_opts[@]}" "$target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$REPO" archive --format=tar "$commit" \
  deno.json tests/lab/actor-bench.ts |
  ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"
image_id=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect --format '{{.Id}}' '$DENO_IMAGE'"
)

args=(
  run -A tests/lab/actor-bench.ts
  --mode "$mode"
  --duration-seconds "$duration"
  --concurrency "$concurrency"
  --actors "${ACTOR_BENCH_ACTORS:-100}"
  --hops "${ACTOR_BENCH_HOPS:-10}"
  --ring-size "${ACTOR_BENCH_RING_SIZE:-10}"
  --sockets "${ACTOR_BENCH_SOCKETS:-100}"
  --request-timeout-ms "${ACTOR_BENCH_TIMEOUT_MS:-30000}"
  --prefix "${ACTOR_BENCH_PREFIX:-bench-$(date -u +%Y%m%d%H%M%S)}"
  --results /results/summary.json
)
for ip in "${ingress_ips[@]}"; do
  args+=(--ingress "http://$ip:$LAB_PORT")
done
printf -v command '%q ' "${args[@]}"

echo "driver=$driver_name public=$driver_public_ip overlay=$driver_overlay_ip"
echo "image=$DENO_IMAGE id=$image_id commit=$commit"
echo "mode=$mode duration_s=$duration concurrency=$concurrency ingresses=${#ingress_ips[@]}"
set +e
ssh "${ssh_opts[@]}" "$target" \
  "docker run --rm --user root --network host \
    --ulimit nofile=1000000:1000000 \
    -e DENO_DIR=/deno-dir \
    -v '$remote_source:/workspace:ro' \
    -v '$remote_output:/results' \
    -v '$remote_cache:/deno-dir' \
    -w /workspace '$DENO_IMAGE' $command" | tee "$local_output/driver.log"
run_status=${PIPESTATUS[0]}
set -e

scp -r "${ssh_opts[@]}" "$target:$remote_output/." "$local_output/"
if [[ "$mode" == smoke && -f "$local_output/summary.json" &&
      -f "$CREDENTIALS" && -x "$(command -v aws || true)" ]]; then
  # Snapshot authoritative ownership after the calls complete. Touching A and
  # B through different ingresses is an intent; distinct own.json node IDs are
  # the proof that the request actually crossed machines.
  # shellcheck disable=SC1091
  set -a
  source "$CREDENTIALS"
  set +a
  export LAB_BUCKET S3_ENDPOINT
  jq -r ".placements[] | [.prefix, (.current|tostring), .requested_ingress, .actor_id, .actor_name] | @tsv" \
    "$local_output/summary.json" |
    xargs -P 8 -n 5 bash -c '
      record=$(aws s3 cp \
        "s3://$LAB_BUCKET/cells/BenchActor:$3/own.json" - \
        --endpoint-url "$S3_ENDPOINT" --only-show-errors)
      jq -cn \
        --arg prefix "$0" \
        --argjson current "$1" \
        --arg requested_ingress "$2" \
        --arg actor_id "$3" \
        --arg actor_name "$4" \
        --argjson own "$record" \
        "{prefix:\$prefix,current:\$current,requested_ingress:\$requested_ingress,actor_id:\$actor_id,actor_name:\$actor_name,owner_node:\$own.node,epoch:\$own.epoch}"
    ' >"$local_output/ownership.jsonl"
  jq -s '
    group_by(.prefix)
    | map({
        prefix:.[0].prefix,
        requested_ingresses:(map(.requested_ingress)|unique),
        owner_nodes:(map(.owner_node)|unique),
        distinct_owners:(map(.owner_node)|unique|length)
      })
    | {
        pairs:length,
        cross_node_pairs:(map(select(.distinct_owners == 2))|length),
        colocated_pairs:(map(select(.distinct_owners != 2))|length),
        details:.
      }
  ' "$local_output/ownership.jsonl" >"$local_output/ownership-summary.json"
  if [[ "$(jq -r .colocated_pairs "$local_output/ownership-summary.json")" != 0 ]]; then
    echo "smoke did not place every A/B pair on distinct nodes" >&2
    run_status=1
  fi
fi
jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg harness_commit "$commit" \
  --arg driver "$driver_name" \
  --arg public_ip "$driver_public_ip" \
  --arg overlay_ip "$driver_overlay_ip" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --arg mode "$mode" \
  --argjson duration_seconds "$duration" \
  --argjson concurrency "$concurrency" \
  --argjson exit_code "$run_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    harness_commit:$harness_commit,
    driver:{name:$driver,public_ip:$public_ip,overlay_ip:$overlay_ip},
    image:{reference:$image,id:$image_id},
    mode:$mode,
    duration_seconds:$duration_seconds,
    concurrency:$concurrency,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

echo "results=$local_output exit=$run_status"
exit "$run_status"
