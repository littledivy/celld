#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}
reuse_deployment=${EXAMPLE_PROBE_REUSE_DEPLOYMENT:-0}

if [[ $# -lt 2 || $# -gt 5 ]]; then
  echo "usage: ./run-example-probe-remote.sh LABEL EXAMPLE [REQUESTS] [CONCURRENCY] [ACTORS]" >&2
  exit 2
fi
label=$1
example=$2
requests=${3:-100}
concurrency=${4:-32}
actors=${5:-16}
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
if [[ ! "$example" =~ ^(hello|webapi|counter|async|body|router|wsecho|alarm)$ ]]; then
  echo "invalid example: $example" >&2
  exit 2
fi
if [[ ! "$requests" =~ ^[1-9][0-9]*$ ||
      ! "$concurrency" =~ ^[1-9][0-9]*$ ||
      ! "$actors" =~ ^[1-9][0-9]*$ ]]; then
  echo "requests, concurrency, and actors must be positive integers" >&2
  exit 2
fi
if [[ "$reuse_deployment" != 0 && "$reuse_deployment" != 1 ]]; then
  echo "EXAMPLE_PROBE_REUSE_DEPLOYMENT must be 0 or 1" >&2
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
remote_source="/opt/cells-lab/example-probe/$commit"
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

if [[ "$reuse_deployment" == 0 ]]; then
  echo "deploying exact celld/examples/$example through native celld deploy"
  "$ROOT/fleet.sh" deploy-example "$example" | tee "$local_output/deploy.log"
  "$ROOT/fleet.sh" stop-all | tee "$local_output/stop.log"
  "$ROOT/fleet.sh" start-loaded | tee "$local_output/start.log"
else
  echo "reusing the caller-verified current $example deployment" | tee "$local_output/reuse.log"
fi
"$ROOT/fleet.sh" wait-ready 180 "$LAB_LOADED_NODE_COUNT" |
  tee "$local_output/ready.log" |
  awk '/^ok (listen|advertise|bucket|peer )/ || /^ok fleet ([0-9]+ node|skipped)/'

ssh "${ssh_opts[@]}" "$target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$REPO" archive --format=tar "$commit" deno.json tests/lab/example-probe.ts |
  ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"
image_id=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect --format '{{.Id}}' '$DENO_IMAGE'"
)

args=(
  run -A tests/lab/example-probe.ts
  --example "$example"
  --requests "$requests"
  --concurrency "$concurrency"
  --actors "$actors"
  --timeout-ms "${EXAMPLE_PROBE_TIMEOUT_MS:-30000}"
  --prefix "${EXAMPLE_PROBE_PREFIX:-probe-$(date -u +%Y%m%d%H%M%S)}"
  --upstream-host "$driver_overlay_ip"
  --upstream-port "${EXAMPLE_PROBE_UPSTREAM_PORT:-19090}"
  --results /results/summary.json
)
for ip in "${ingress_ips[@]}"; do
  args+=(--ingress "http://$ip:$LAB_PORT")
done
printf -v command '%q ' "${args[@]}"

echo "driver=$driver_name public=$driver_public_ip overlay=$driver_overlay_ip"
echo "image=$DENO_IMAGE id=$image_id commit=$commit"
echo "example=$example requests=$requests concurrency=$concurrency actors=$actors"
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
jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg harness_commit "$commit" \
  --arg driver "$driver_name" \
  --arg public_ip "$driver_public_ip" \
  --arg overlay_ip "$driver_overlay_ip" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --arg example "$example" \
  --argjson requests "$requests" \
  --argjson concurrency "$concurrency" \
  --argjson actors "$actors" \
  --argjson deployment_reused "$reuse_deployment" \
  --argjson exit_code "$run_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    harness_commit:$harness_commit,
    driver:{name:$driver,public_ip:$public_ip,overlay_ip:$overlay_ip},
    image:{reference:$image,id:$image_id},
    example:$example,
    requests:$requests,
    concurrency:$concurrency,
    actors:$actors,
    deployment_reused:($deployment_reused == 1),
    exit_code:$exit_code
  }' >"$local_output/driver.json"

echo "results=$local_output exit=$run_status"
exit "$run_status"
