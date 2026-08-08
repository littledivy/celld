#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

if [[ $# -lt 1 || $# -gt 3 ]]; then
  echo "usage: ./run-stateful-cutover-remote.sh LABEL [REQUESTS] [CONCURRENCY]" >&2
  exit 2
fi
label=$1
requests=${2:-200}
concurrency=${3:-32}
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]{0,50}$ ]]; then
  echo "LABEL must be an actor-safe value of at most 51 characters" >&2
  exit 2
fi
if [[ ! "$requests" =~ ^[1-9][0-9]*$ || ! "$concurrency" =~ ^[1-9][0-9]*$ ]]; then
  echo "requests and concurrency must be positive integers" >&2
  exit 2
fi
if [[ ! -f "$CONFIG" || ! -f "$STATE/overlay.json" || ! -f "$STATE/fleet-vms.json" ]]; then
  echo "missing fleet state; run fleet.sh init and overlay-status first" >&2
  exit 2
fi
# shellcheck disable=SC1090
source "$CONFIG"

commit=$(git -C "$REPO" rev-parse HEAD)
if [[ -n "$(git -C "$REPO" status --short --untracked-files=no)" ]]; then
  echo "tracked files are dirty; commit the exact harness before remote execution" >&2
  exit 2
fi

if ((LAB_NODE_COUNT > LAB_LOADED_NODE_COUNT)); then
  driver_index=$((LAB_LOADED_NODE_COUNT + 1))
  driver_role=spare
else
  # This is a semantic continuity probe, not a throughput measurement. A
  # one-node development lab may colocate its bounded Deno driver with celld.
  driver_index=1
  driver_role=loaded-cohost
fi
driver_name="${LAB_PREFIX}-n$driver_index"
driver_overlay_ip=$(
  jq -er --arg node "$driver_name" \
    '.[] | select(.node == $node) | .ip' "$STATE/overlay.json"
)
if [[ "${LAB_SSH_VIA_OVERLAY:-0}" == 1 ]]; then
  driver_address=$driver_overlay_ip
  target="root@$driver_address"
elif [[ "$LAB_PROVIDER" == exe ]]; then
  driver_address=$(
    jq -er --arg node "$driver_name" \
      '.[] | select(.vm_name == $node) | .ssh_dest' "$STATE/fleet-vms.json"
  )
  target=$driver_address
else
  driver_address=$(
    jq -er --arg node "$driver_name" \
      '.[] | select(.vm_name == $node) | .ipv4' "$STATE/fleet-vms.json"
  )
  target="root@$driver_address"
fi
mapfile -t ingress_ips < <(
  jq -er --argjson count "$LAB_LOADED_NODE_COUNT" '.[0:$count][].ip' \
    "$STATE/overlay.json"
)
if ((${#ingress_ips[@]} != LAB_LOADED_NODE_COUNT)); then
  echo "overlay inventory does not contain every loaded node" >&2
  exit 2
fi

local_output="$STATE/results/$label"
cell="cutover-$label"
ssh_opts=(
  -o BatchMode=yes
  -o ConnectTimeout=10
  -o ServerAliveInterval=15
  -o ServerAliveCountMax=4
  -o StrictHostKeyChecking=accept-new
)
if [[ -e "$local_output" ]]; then
  echo "result path already exists: $local_output" >&2
  exit 2
fi
remote_user_dir=$(ssh "${ssh_opts[@]}" "$target" pwd)
if [[ ! "$remote_user_dir" =~ ^/[a-zA-Z0-9/_.-]+$ ]]; then
  echo "unsafe remote user directory: $remote_user_dir" >&2
  exit 2
fi
remote_source="$remote_user_dir/.cells-lab/stateful-cutover/$commit"
remote_output="$remote_user_dir/.cells-lab/results/$label"
remote_cache="$remote_user_dir/.cells-lab/deno-cache"
mkdir -p "$local_output"
ssh "${ssh_opts[@]}" "$target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$REPO" archive --format=tar "$commit" \
  deno.json tests/lab/stateful-cutover-probe.ts |
  ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"
image_id=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect --format '{{.Id}}' '$DENO_IMAGE'"
)

declare -a ingress_args=()
for ip in "${ingress_ips[@]}"; do
  ingress_args+=(--ingress "http://$ip:$LAB_PORT")
done

run_phase() {
  local phase=$1
  local version=$2
  local container="celld-stateful-${label//[^a-zA-Z0-9_.-]/-}-$phase"
  container=${container:0:63}
  local -a args=(
    run -A tests/lab/stateful-cutover-probe.ts
    --cell "$cell"
    --expected-version "$version"
    --expected-created-by A
    --requests "$requests"
    --concurrency "$concurrency"
    --timeout-ms 30000
    --output "/results/$phase.json"
    "${ingress_args[@]}"
  )
  local command
  printf -v command '%q ' "${args[@]}"
  ssh "${ssh_opts[@]}" "$target" \
    "docker run --rm --name '$container' --user root --network host \
      --ulimit nofile=1000000:1000000 \
      -e DENO_DIR=/deno-dir \
      -v '$remote_source:/workspace:ro' \
      -v '$remote_output:/results' \
      -v '$remote_cache:/deno-dir' \
      -w /workspace '$DENO_IMAGE' $command" | tee "$local_output/$phase.log"
}

deploy_and_restart() {
  local version=$1
  echo "deploying stateful cutover version $version"
  "$ROOT/fleet.sh" deploy-stateful-cutover "$version" | tee "$local_output/deploy-$version.log"
  "$ROOT/fleet.sh" restart-loaded | tee "$local_output/restart-$version.log"
  "$ROOT/fleet.sh" wait-ready 180 "$LAB_LOADED_NODE_COUNT" | tee "$local_output/ready-$version.log"
}

deploy_and_restart A
run_phase version-a A
deploy_and_restart B
run_phase version-b B
"$ROOT/fleet.sh" restart-loaded | tee "$local_output/restart-b-again.log"
"$ROOT/fleet.sh" wait-ready 180 "$LAB_LOADED_NODE_COUNT" | tee "$local_output/ready-b-again.log"
run_phase version-b-restart B

scp -r "${ssh_opts[@]}" "$target:$remote_output/." "$local_output/"
deno run --quiet --allow-read "$ROOT/stateful-cutover.ts" \
  "$local_output/version-a.json" \
  "$local_output/version-b.json" \
  "$local_output/version-b-restart.json" >"$local_output/summary.json"
jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg harness_commit "$commit" \
  --arg driver "$driver_name" \
  --arg driver_role "$driver_role" \
  --arg address "$driver_address" \
  --arg overlay_ip "$driver_overlay_ip" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --arg cell "$cell" \
  --argjson requests "$requests" \
  --argjson concurrency "$concurrency" \
  '{
    schema:1,
    captured_at:$captured_at,
    harness_commit:$harness_commit,
    driver:{name:$driver,role:$driver_role,address:$address,overlay_ip:$overlay_ip},
    image:{reference:$image,id:$image_id},
    cell:$cell,
    requests_per_phase:$requests,
    concurrency:$concurrency,
    exit_code:0
  }' >"$local_output/driver.json"

echo "results=$local_output"
