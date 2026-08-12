#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
DENO_IMAGE=${DENO_IMAGE:-denoland/deno:2.9.4}

if [[ $# -ne 1 ]]; then
  echo "usage: ./run-working-set-remote.sh LABEL" >&2
  exit 2
fi
label=$1
if [[ ! "$label" =~ ^[a-zA-Z0-9][a-zA-Z0-9._-]*$ ]]; then
  echo "LABEL must contain only letters, digits, dots, underscores, and hyphens" >&2
  exit 2
fi
if [[ ! -f "$CONFIG" || ! -f "$STATE/overlay.json" || ! -f "$STATE/fleet-vms.json" ]]; then
  echo "missing fleet state; run fleet.sh init and overlay-status first" >&2
  exit 2
fi
# shellcheck disable=SC1090
source "$CONFIG"
LAB_INTERNAL_PORT=${LAB_INTERNAL_PORT:-8081}
if ((LAB_NODE_COUNT <= LAB_LOADED_NODE_COUNT)); then
  echo "a configured spare VM is required for the remote driver" >&2
  exit 2
fi

namespace=${WORKING_SET_NAMESPACE:-$label}
cells=${WORKING_SET_CELLS:-100000}
resident_target=${WORKING_SET_RESIDENT_TARGET:-10000}
hot_cells=${WORKING_SET_HOT_CELLS:-8000}
seed_concurrency=${WORKING_SET_SEED_CONCURRENCY:-96}
seed_retry=${WORKING_SET_SEED_RETRY_SECONDS:-600}
request_concurrency=${WORKING_SET_REQUEST_CONCURRENCY:-256}
request_rate=${WORKING_SET_REQUEST_RATE:-200}
phase_duration=${WORKING_SET_PHASE_DURATION_SECONDS:-300}
settle_duration=${WORKING_SET_SETTLE_SECONDS:-30}
request_timeout=${WORKING_SET_REQUEST_TIMEOUT_MS:-30000}
final_sample=${WORKING_SET_FINAL_SAMPLE:-10000}
seed=${WORKING_SET_SEED:-20260731}
sample_interval=${WORKING_SET_FLEET_SAMPLE_SECONDS:-60}
skip_seed=${WORKING_SET_SKIP_SEED:-0}
min_recent_retention=${WORKING_SET_MIN_RECENT_RETENTION:-0.80}
min_residents=${WORKING_SET_MIN_RESIDENTS:-0}
max_residents=${WORKING_SET_MAX_RESIDENTS:-$((LAB_MAX_RESIDENT_CELLS * LAB_LOADED_NODE_COUNT))}

if [[ ! "$namespace" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$ ]]; then
  echo "WORKING_SET_NAMESPACE must be a safe 1-64 character identifier" >&2
  exit 2
fi
for value_name in cells resident_target hot_cells seed_concurrency request_concurrency \
  seed_retry phase_duration request_timeout sample_interval max_residents; do
  value=${!value_name}
  if [[ ! "$value" =~ ^[1-9][0-9]*$ ]]; then
    echo "$value_name must be a positive integer" >&2
    exit 2
  fi
done
if [[ ! "$settle_duration" =~ ^[0-9]+$ ]]; then
  echo "settle_duration must be a non-negative integer" >&2
  exit 2
fi
if [[ ! "$min_residents" =~ ^[0-9]+$ ]]; then
  echo "min_residents must be a non-negative integer" >&2
  exit 2
fi
if [[ ! "$request_rate" =~ ^[0-9]+([.][0-9]+)?$ ]] || \
   [[ "$request_rate" =~ ^0+([.]0+)?$ ]]; then
  echo "request_rate must be a positive number" >&2
  exit 2
fi
if [[ ! "$min_recent_retention" =~ ^(0([.][0-9]+)?|1([.]0+)?)$ ]]; then
  echo "min_recent_retention must be between zero and one" >&2
  exit 2
fi
for value_name in final_sample seed; do
  value=${!value_name}
  if [[ ! "$value" =~ ^[0-9]+$ ]]; then
    echo "$value_name must be a non-negative integer" >&2
    exit 2
  fi
done
if [[ ! "$skip_seed" =~ ^[01]$ ]]; then
  echo "WORKING_SET_SKIP_SEED must be 0 or 1" >&2
  exit 2
fi

driver_name="${LAB_PREFIX}-n$((LAB_LOADED_NODE_COUNT + 1))"
driver_overlay_ip=$(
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

commit=$(git -C "$REPO" rev-parse HEAD)
if [[ -n "$(git -C "$REPO" status --short --untracked-files=no)" ]]; then
  echo "tracked files are dirty; commit the exact harness before remote execution" >&2
  exit 2
fi
local_output="$STATE/results/$label"
remote_source="/opt/cells-lab/working-set/$commit"
remote_output="/var/lib/cells-driver/results/$label"
remote_cache="/var/lib/cells-driver/deno-cache"
container="cells-working-set-$label"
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
mkdir -p "$local_output/fleet-samples" "$local_output/journals"
ssh "${ssh_opts[@]}" "$target" \
  "test ! -e '$remote_output' && mkdir -p '$remote_source' '$remote_output' '$remote_cache'"
git -C "$REPO" archive --format=tar "$commit" \
  deno.json deno.lock tests/lab/working-set.ts tests/lab/chatroom/index.js |
  ssh "${ssh_opts[@]}" "$target" "tar -xf - -C '$remote_source'"

jq -n --argjson port "$LAB_PORT" --argjson internal_port "$LAB_INTERNAL_PORT" \
  --argjson ips "$(printf '%s\n' "${ingress_ips[@]}" | jq -R . | jq -s .)" \
  '{ingresses:[$ips[] | "http://" + . + ":" + ($port | tostring)],
    internals:[$ips[] | "http://" + . + ":" + ($internal_port | tostring)]}' \
  >"$local_output/manifest.json"
scp "${ssh_opts[@]}" "$local_output/manifest.json" "$target:$remote_output/manifest.json"

image_id=$(
  ssh "${ssh_opts[@]}" "$target" \
    "docker pull '$DENO_IMAGE' >/dev/null && docker image inspect --format '{{.Id}}' '$DENO_IMAGE'"
)
args=(
  run --frozen --node-modules-dir=none -A tests/lab/working-set.ts
  --manifest /results/manifest.json
  --results /results/working-set.jsonl
  --corpus /results/corpus.json
  --namespace "$namespace"
  --cells "$cells"
  --resident-target "$resident_target"
  --hot-cells "$hot_cells"
  --seed-concurrency "$seed_concurrency"
  --seed-retry-seconds "$seed_retry"
  --request-concurrency "$request_concurrency"
  --request-rate "$request_rate"
  --phase-duration-seconds "$phase_duration"
  --settle-seconds "$settle_duration"
  --request-timeout-ms "$request_timeout"
  --final-sample "$final_sample"
  --seed "$seed"
)
if ((skip_seed)); then
  args+=(--skip-seed)
fi
printf -v command '%q ' "${args[@]}"

driver_pid=
sampler_pid=
cleanup() {
  if [[ -n "$sampler_pid" ]] && kill -0 "$sampler_pid" 2>/dev/null; then
    kill "$sampler_pid" >/dev/null 2>&1 || true
  fi
  if [[ -n "$driver_pid" ]] && kill -0 "$driver_pid" 2>/dev/null; then
    kill "$driver_pid" >/dev/null 2>&1 || true
  fi
  ssh "${ssh_opts[@]}" "$target" "docker rm -f '$container' >/dev/null 2>&1 || true" || true
}
trap cleanup EXIT INT TERM

started_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
echo "driver=$driver_name overlay=$driver_overlay_ip image=$DENO_IMAGE id=$image_id commit=$commit"
echo "cells=$cells resident_target=$resident_target hot_cells=$hot_cells namespace=$namespace"
echo "request_rate=$request_rate phase_seconds=$phase_duration seed_concurrency=$seed_concurrency"
driver_log="$local_output/driver.stdout.log"
ssh "${ssh_opts[@]}" "$target" \
  "docker run --rm --name '$container' --user root --network host \
    --ulimit nofile=1000000:1000000 \
    -e DENO_DIR=/deno-dir \
    -v '$remote_source:/workspace:ro' \
    -v '$remote_output:/results' \
    -v '$remote_cache:/deno-dir' \
    -w /workspace '$DENO_IMAGE' $command" >"$driver_log" 2>&1 &
driver_pid=$!

(
  sample=0
  while kill -0 "$driver_pid" 2>/dev/null; do
    sample=$((sample + 1))
    stamp=$(date -u +%Y%m%dT%H%M%SZ)
    "$ROOT/fleet.sh" diagnose >"$local_output/fleet-samples/$sample-$stamp.txt" 2>&1 || true
    sleep "$sample_interval"
  done
) &
sampler_pid=$!

set +e
wait "$driver_pid"
run_status=$?
set -e
driver_pid=
if [[ -n "$sampler_pid" ]]; then
  kill "$sampler_pid" >/dev/null 2>&1 || true
  wait "$sampler_pid" 2>/dev/null || true
fi
sampler_pid=
cat "$driver_log"
scp -r "${ssh_opts[@]}" "$target:$remote_output/." "$local_output/"
"$ROOT/fleet.sh" diagnose >"$local_output/diagnose-final.txt" 2>&1 || true

journal_pids=()
for index in "${!ingress_ips[@]}"; do
  node=$((index + 1))
  ssh "${ssh_opts[@]}" "root@${ingress_ips[$index]}" \
    "sudo journalctl -u celld --since '$started_at' --no-pager" \
    >"$local_output/journals/n$node.txt" 2>&1 &
  journal_pids+=("$!")
done
for pid in "${journal_pids[@]}"; do
  wait "$pid" || true
done

jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg started_at "$started_at" \
  --arg driver "$driver_name" \
  --arg overlay_ip "$driver_overlay_ip" \
  --arg harness_commit "$commit" \
  --arg image "$DENO_IMAGE" \
  --arg image_id "$image_id" \
  --arg namespace "$namespace" \
  --argjson cells "$cells" \
  --argjson resident_target "$resident_target" \
  --argjson hot_cells "$hot_cells" \
  --argjson seed_concurrency "$seed_concurrency" \
  --argjson seed_retry_seconds "$seed_retry" \
  --argjson request_concurrency "$request_concurrency" \
  --argjson request_rate "$request_rate" \
  --argjson phase_duration_seconds "$phase_duration" \
  --argjson settle_duration_seconds "$settle_duration" \
  --argjson request_timeout_ms "$request_timeout" \
  --argjson final_sample "$final_sample" \
  --argjson seed "$seed" \
  --argjson skip_seed "$skip_seed" \
  --argjson max_residents "$max_residents" \
  --argjson min_residents "$min_residents" \
  --argjson min_recent_retention "$min_recent_retention" \
  --argjson exit_code "$run_status" \
  '{
    schema:1,
    captured_at:$captured_at,
    started_at:$started_at,
    driver:{name:$driver,overlay_ip:$overlay_ip},
    harness_commit:$harness_commit,
    image:{reference:$image,id:$image_id},
    namespace:$namespace,
    cells:$cells,
    resident_target:$resident_target,
    hot_cells:$hot_cells,
    seed_concurrency:$seed_concurrency,
    seed_retry_seconds:$seed_retry_seconds,
    request_concurrency:$request_concurrency,
    request_rate:$request_rate,
    phase_duration_seconds:$phase_duration_seconds,
    settle_duration_seconds:$settle_duration_seconds,
    request_timeout_ms:$request_timeout_ms,
    final_sample:$final_sample,
    seed:$seed,
    skip_seed:($skip_seed == 1),
    max_residents:$max_residents,
    min_residents:$min_residents,
    min_recent_retention:$min_recent_retention,
    exit_code:$exit_code
  }' >"$local_output/driver.json"

# A red driver deliberately exits non-zero after writing its complete ledger.
# Always run the residency oracle when that ledger exists so failed hills keep
# the same evidence quality as green ones.
if [[ -s "$local_output/working-set.jsonl" ]]; then
  set +e
  deno run -A "$ROOT/summarize-working-set.ts" \
    --results "$local_output/working-set.jsonl" \
    --journals "$local_output/journals" \
    --output "$local_output/working-set-summary.json" \
    --min-residents "$min_residents" \
    --max-residents "$max_residents" \
    --min-recent-retention "$min_recent_retention" \
    --max-idle-evictions 0
  summary_status=$?
  set -e
else
  echo "driver did not produce working-set.jsonl" >&2
  summary_status=1
fi
if ((run_status != 0)); then
  final_status=$run_status
else
  final_status=$summary_status
fi
echo "results=$local_output driver_exit=$run_status summary_exit=$summary_status exit=$final_status"
exit "$final_status"
