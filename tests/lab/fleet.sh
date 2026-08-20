#!/usr/bin/env bash
# Reproducible standalone Cells fleet on exe.dev, DigitalOcean, or Vultr.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
# One state directory for every checkout. It holds credentials, the fleet
# manifest and run output, none of which is worktree-specific — and when it
# lived under the worktree, a second checkout could not see the credentials
# the first had minted. LAB_STATE_DIR overrides it.
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
# A leftover .state beside the scripts is now ignored. Say so rather than
# silently reading an empty shared directory and reporting missing files.
if [[ -d "$ROOT/.state" && ! -L "$ROOT/.state" ]]; then
  echo "note: $ROOT/.state is no longer used; state lives in $STATE" >&2
fi
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
CREDENTIALS=${LAB_R2_CREDENTIAL_ENV:-"$STATE/r2-credentials.env"}
TAG=cells-release-lab
REAPER_TAG=cells-release-lab-auto-reap
DO_CREDENTIALS=${LAB_DO_CREDENTIAL_ENV:-"$STATE/digitalocean.env"}
VULTR_CREDENTIALS=${LAB_VULTR_CREDENTIAL_ENV:-"$STATE/vultr.env"}
# The frozen experiment intent. Overridable like the other inputs, so a
# second fleet shape on the same machine does not have to overwrite the
# first one's preregistration to run.
PREREGISTRATION=${LAB_PREREGISTER:-"$STATE/preregister.json"}
SSH_OPTS=(
  -o StrictHostKeyChecking=accept-new
  -o ConnectTimeout=10
  -o ServerAliveInterval=5
  -o ServerAliveCountMax=3
  # Multiplex: a rollout sshes the same hosts dozens of times, and a fresh
  # handshake per command is a visible share of the per-node gate. %C keeps
  # the socket path short enough for the unix limit.
  -o ControlMaster=auto
  -o ControlPath="$HOME/.ssh/celld-lab-%C"
  -o ControlPersist=120
)

usage() {
  cat <<'EOF'
usage: ./fleet.sh COMMAND [ARGS]

Commands:
  init                         create ignored state/config from the example
  preregister-check            validate frozen experiment intent against config
  storage-check [--require-empty]
                               validate R2 credentials and capture bucket state
  provider-check               validate provider access, SKU, and SSH key
  provision-reaper             create and arm the dedicated Vultr reaper
  reaper-status                verify the dedicated Vultr reaper
  provision                    create the complete configured tagged fleet
  provision-step COUNT [--reuse-storage]
                               grow only to COUNT nodes (for the paid staircase)
  renew-lease [HOURS]          extend the Vultr dead-man lease (default: config)
  setup                        install node prerequisites and start tailscaled
  overlay                      print a login URL for each unauthenticated node
  overlay-status               verify all nodes and print their MagicDNS names
  upload [ARTIFACT_DIR]        install the preregistered gated pair and fixtures
  upload-celld FILE COMMIT
                               stage one ungated runtime pair without restart
  upload-image FILE IMAGE SHA  stage one ungated OCI image without restart
  pull-image IMAGE REVISION SOURCE_COMMIT
                               pull one immutable gated GHCR image on every node
  configure                    install credentials and systemd units
  deploy                       deploy the density fixture directly to R2
  deploy-density               deploy the density fixture directly to R2
  deploy-assets A|B            generate and deploy one static-asset version
  deploy-chat                  deploy the durable chatroom directly to R2
  deploy-rpo-writer            deploy the RPO validation writer directly to R2
  deploy-actor-bench           deploy the actor-call benchmark directly to R2
  deploy-worker-bench [A|B]    deploy the Worker-only benchmark directly to R2
  deploy-stateful-cutover A|B  deploy one stateful cutover version directly to R2
  deploy-services              deploy the co-hosted service-binding fixture
  deploy-example NAME          deploy an exact public celld example to R2
  start-loaded                 start the configured loaded nodes
  restart-loaded               restart loaded nodes serially and wait ready
  reload-loaded [--from NODE | --only NODE]
                               reload logical nodes without ownership handoff
  kill-loaded                  SIGKILL loaded nodes serially and wait ready
  start-spare                  start any configured spare nodes
  start-all                    start all nodes
  wait-ready [SECONDS] [PEERS] wait for fresh load metrics from the active fleet
  listener-backlog             verify 1,500 paused-listener handshakes on n1
  stop-all                     stop celld on all nodes
  fresh-local-state LABEL      preserve and replace stopped fleet state
  status                       show service and load state on every node
  diagnose [NODE]              enumerate the fleet or probe one logical node
  collect [LABEL] [TRACE RESULTS]
                               collect a timestamped, non-secret snapshot
  destroy --confirm PREFIX     permanently delete only this tagged fleet

Order: init, provision, setup, overlay, upload, configure, deploy, start-loaded.
EOF
}

need_config() {
  if [[ ! -f "$CONFIG" ]]; then
    echo "missing $CONFIG; run ./fleet.sh init" >&2
    exit 1
  fi
  # shellcheck disable=SC1090
  source "$CONFIG"
  : "${LAB_PREFIX:?LAB_PREFIX is required}"
  # Inventory is per fleet, not per state directory. Two fleet shapes share
  # ~/.celld-lab, and a single fleet-vms.json meant provisioning the second
  # silently erased the first one's inventory — after which every command
  # aimed at the first fleet either failed or addressed the wrong VMs.
  INVENTORY=${LAB_INVENTORY:-"$STATE/fleet-vms-$LAB_PREFIX.json"}
  PROVIDER_INVENTORY="$STATE/provider-vms-$LAB_PREFIX.json"
  PROVIDER_QUOTE="$STATE/provider-quote-$LAB_PREFIX.json"
  : "${LAB_BUCKET:?LAB_BUCKET is required}"
  : "${LAB_R2_ACCOUNT_ID:?LAB_R2_ACCOUNT_ID is required}"
  : "${LAB_R2_REGION:=auto}"
  : "${LAB_PROVIDER:=exe}"
  : "${LAB_NODE_COUNT:=5}"
  : "${LAB_LOADED_NODE_COUNT:=4}"
  : "${LAB_VM_CPU:?LAB_VM_CPU is required}"
  : "${LAB_VM_MEMORY:?LAB_VM_MEMORY is required}"
  : "${LAB_VM_DISK:?LAB_VM_DISK is required}"
  : "${LAB_VM_IMAGE:?LAB_VM_IMAGE is required}"
  : "${LAB_PORT:=8080}"
  : "${LAB_INTERNAL_PORT:=8081}"
  : "${LAB_HEAP_KB:=100}"
  : "${LAB_IDLE_EVICT_S:=86400}"
  : "${LAB_ALARM_RESIDENT_MS:=3600000}"
  : "${LAB_TTL_MS:=10000}"
  : "${LAB_ACTIVATIONS:=16}"
  : "${LAB_EVICTIONS:=4}"
  : "${LAB_PRESSURE_OWNERSHIP:=release}"
  : "${LAB_ESBUILD_VERSION:=0.28.1}"
  : "${LAB_OTEL:=0}"
  : "${LAB_LTX_COMPACTION:=1}"
  : "${LAB_SSH_VIA_OVERLAY:=0}"
  : "${LAB_VULTR_REAPER_ARMED:=0}"
  : "${LAB_VULTR_LEASE_HOURS:=6}"
  : "${LAB_VULTR_REAPER_LEASE_HOURS:=7}"
  : "${LAB_VULTR_REAPER_PLAN:=vc2-1c-1gb}"
  # The overlay carries celld's peer traffic. tailscale needs a browser
  # login per node; vpc rides the provider's private network, attaches at
  # provision time, and authenticates nothing — but wireguard is also not
  # in the path, so it is the mode for load the encryption tax would bend.
  : "${LAB_OVERLAY:=tailscale}"
  : "${LAB_VULTR_VPC_ID:=}"
  : "${LAB_VPC_CIDR:=}"
  if [[ "$LAB_OVERLAY" == vpc && "$LAB_PROVIDER" == vultr &&
    (-z "$LAB_VULTR_VPC_ID" || -z "$LAB_VPC_CIDR") ]]; then
    echo "LAB_OVERLAY=vpc requires LAB_VULTR_VPC_ID and LAB_VPC_CIDR" >&2
    exit 1
  fi
  : "${LAB_VULTR_REAPER_PREFIX:=cells-release-lab-reaper}"
  : "${LAB_DIAGNOSE_TIMEOUT_S:=30}"
  LAB_VULTR_REAPER_NAME="$LAB_VULTR_REAPER_PREFIX-n1"
  if [[ "$LAB_PROVIDER" != exe && "$LAB_PROVIDER" != digitalocean &&
        "$LAB_PROVIDER" != vultr ]]; then
    echo "LAB_PROVIDER must be exe, digitalocean, or vultr" >&2
    exit 2
  fi
  if [[ ! "$LAB_NODE_COUNT" =~ ^[1-9][0-9]*$ ||
        ! "$LAB_LOADED_NODE_COUNT" =~ ^[1-9][0-9]*$ ||
        "$LAB_LOADED_NODE_COUNT" -gt "$LAB_NODE_COUNT" ]]; then
    echo "node counts must be positive integers with loaded <= total" >&2
    exit 2
  fi
  if [[ ! "$LAB_ACTIVATIONS" =~ ^[1-9][0-9]*$ ]]; then
    echo "LAB_ACTIVATIONS must be a positive integer" >&2
    exit 2
  fi
  if [[ ! "$LAB_EVICTIONS" =~ ^[1-9][0-9]*$ ]]; then
    echo "LAB_EVICTIONS must be a positive integer" >&2
    exit 2
  fi
  if [[ ! "$LAB_DIAGNOSE_TIMEOUT_S" =~ ^[1-9][0-9]*$ ]]; then
    echo "LAB_DIAGNOSE_TIMEOUT_S must be a positive integer" >&2
    exit 2
  fi
  local flag flag_value_quoted
  for flag in LAB_OTEL LAB_LTX_COMPACTION LAB_SSH_VIA_OVERLAY LAB_VULTR_REAPER_ARMED; do
    if [[ "${!flag}" != 0 && "${!flag}" != 1 ]]; then
      printf -v flag_value_quoted '%q' "${!flag}"
      echo "$flag must be 0 or 1, not $flag_value_quoted" >&2
      exit 2
    fi
  done
  if [[ "$LAB_PRESSURE_OWNERSHIP" != release &&
        "$LAB_PRESSURE_OWNERSHIP" != sticky ]]; then
    echo "LAB_PRESSURE_OWNERSHIP must be release or sticky" >&2
    exit 2
  fi
  if [[ ! "$LAB_VULTR_LEASE_HOURS" =~ ^[1-9][0-9]*$ ||
        "$LAB_VULTR_LEASE_HOURS" -gt 24 ]]; then
    echo "LAB_VULTR_LEASE_HOURS must be an integer from 1 through 24" >&2
    exit 2
  fi
  if [[ ! "$LAB_VULTR_REAPER_LEASE_HOURS" =~ ^[1-9][0-9]*$ ||
        "$LAB_VULTR_REAPER_LEASE_HOURS" -gt 24 ||
        "$LAB_VULTR_REAPER_LEASE_HOURS" -le "$LAB_VULTR_LEASE_HOURS" ]]; then
    echo "LAB_VULTR_REAPER_LEASE_HOURS must exceed the fleet lease and be at most 24" >&2
    exit 2
  fi
  LAB_ENDPOINT="https://$LAB_R2_ACCOUNT_ID.r2.cloudflarestorage.com"
  LOADED_NODES=()
  SPARE_NODES=()
  ALL_NODES=()
  local index node
  for ((index = 1; index <= LAB_NODE_COUNT; index++)); do
    node="$LAB_PREFIX-n$index"
    ALL_NODES+=("$node")
    if ((index <= LAB_LOADED_NODE_COUNT)); then
      LOADED_NODES+=("$node")
    else
      SPARE_NODES+=("$node")
    fi
  done
}

# One controller can mutate a fleet at a time across every worktree. The lock
# lives beside the shared inventory, so a second checkout cannot start a load-
# affecting rollout while the first one is still changing ownership.
acquire_fleet_operation_lock() {
  local operation=$1 owner
  FLEET_OPERATION_LOCK="$STATE/fleet-operation-$LAB_PREFIX.lock"
  if command -v flock >/dev/null 2>&1; then
    exec 9>>"$FLEET_OPERATION_LOCK"
    if ! flock -n 9; then
      owner=$(head -n 1 "$FLEET_OPERATION_LOCK" 2>/dev/null || true)
      echo "fleet operation '$operation' refused: lock held at $FLEET_OPERATION_LOCK${owner:+ by $owner}" >&2
      exit 1
    fi
    printf 'pid=%s command=%s started=%s\n' "$$" "$operation" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >"$FLEET_OPERATION_LOCK"
    FLEET_OPERATION_LOCK_KIND=flock
  elif command -v shlock >/dev/null 2>&1; then
    if ! shlock -p "$$" -f "$FLEET_OPERATION_LOCK"; then
      owner=$(head -n 1 "$FLEET_OPERATION_LOCK" 2>/dev/null || true)
      echo "fleet operation '$operation' refused: lock held at $FLEET_OPERATION_LOCK${owner:+ by pid $owner}" >&2
      exit 1
    fi
    FLEET_OPERATION_LOCK_KIND=shlock
  else
    FLEET_OPERATION_LOCK="$FLEET_OPERATION_LOCK.d"
    if ! mkdir "$FLEET_OPERATION_LOCK"; then
      echo "fleet operation '$operation' refused: lock held at $FLEET_OPERATION_LOCK" >&2
      exit 1
    fi
    FLEET_OPERATION_LOCK_KIND=directory
  fi
  trap release_fleet_operation_lock EXIT
}

release_fleet_operation_lock() {
  case "${FLEET_OPERATION_LOCK_KIND:-}" in
    flock) flock -u 9 || true ;;
    shlock) rm -f "$FLEET_OPERATION_LOCK" ;;
    directory) rmdir "$FLEET_OPERATION_LOCK" 2>/dev/null || true ;;
  esac
  FLEET_OPERATION_LOCK_KIND=
}

target() {
  local node=$1 ip
  if [[ "$LAB_SSH_VIA_OVERLAY" == 1 ]]; then
    if [[ ! -f "$STATE/overlay.json" ]]; then
      echo "missing overlay inventory for LAB_SSH_VIA_OVERLAY=1" >&2
      return 1
    fi
    ip=$(jq -er --arg node "$node" \
      '.[] | select(.node == $node) | .ip' "$STATE/overlay.json")
    printf 'root@%s' "$ip"
    return
  fi
  case "$LAB_PROVIDER" in
    exe)
      printf '%s.exe.xyz' "$node"
      ;;
    digitalocean|vultr)
      if [[ ! -f "$INVENTORY" ]]; then
        echo "missing provider inventory; run ./fleet.sh provision" >&2
        return 1
      fi
      ip=$(jq -er --arg name "$node" \
        '.[] | select(.vm_name == $name) | .ipv4' "$INVENTORY")
      printf 'root@%s' "$ip"
      ;;
  esac
}

paid_provider_shape() {
  case "$LAB_PROVIDER" in
    digitalocean)
      printf '%s\t%s\t%s\n' \
        "${LAB_DO_REGION:-}" "${LAB_DO_SIZE:-}" "${LAB_DO_IMAGE:-}"
      ;;
    vultr)
      printf '%s\t%s\t%s\n' \
        "${LAB_VULTR_REGION:-}" "${LAB_VULTR_PLAN:-}" "${LAB_VULTR_OS_ID:-}"
      ;;
    *)
      printf '\t\t\n'
      ;;
  esac
}

load_do_credentials() {
  if [[ ! -f "$DO_CREDENTIALS" ]]; then
    echo "missing $DO_CREDENTIALS" >&2
    echo "create it mode 600 with DIGITALOCEAN_ACCESS_TOKEN='...'" >&2
    return 1
  fi
  # shellcheck disable=SC1090
  source "$DO_CREDENTIALS"
  : "${DIGITALOCEAN_ACCESS_TOKEN:?DIGITALOCEAN_ACCESS_TOKEN is required}"
}

load_vultr_credentials() {
  if [[ ! -f "$VULTR_CREDENTIALS" ]]; then
    echo "missing $VULTR_CREDENTIALS" >&2
    echo "create it mode 600 with VULTR_API_KEY='...'" >&2
    return 1
  fi
  # shellcheck disable=SC1090
  source "$VULTR_CREDENTIALS"
  : "${VULTR_API_KEY:?VULTR_API_KEY is required}"
}

format_epoch_utc() {
  if date -u -r "$1" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null; then
    return
  fi
  date -u -d "@$1" +%Y-%m-%dT%H:%M:%SZ
}

load_r2_credentials() {
  if [[ ! -f "$CREDENTIALS" ]]; then
    echo "missing $CREDENTIALS; run ./mint-r2-credentials.sh" >&2
    return 1
  fi
  # shellcheck disable=SC1090
  source "$CREDENTIALS"
  : "${AWS_ACCESS_KEY_ID:?AWS_ACCESS_KEY_ID is required}"
  : "${AWS_SECRET_ACCESS_KEY:?AWS_SECRET_ACCESS_KEY is required}"
  : "${AWS_SESSION_TOKEN:?AWS_SESSION_TOKEN is required}"
  export AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN
  export AWS_REGION AWS_EC2_METADATA_DISABLED
  if [[ "${S3_ENDPOINT:-}" != "$LAB_ENDPOINT" ]]; then
    echo "R2 credentials endpoint does not match LAB_R2_ACCOUNT_ID" >&2
    return 1
  fi
  if [[ "${CELLD_BUCKET:-}" != "$LAB_BUCKET" ]]; then
    echo "R2 credentials are scoped to ${CELLD_BUCKET:-<unset>}, not $LAB_BUCKET" >&2
    return 1
  fi
}

preregister_check() {
  local preregistration="$PREREGISTRATION"
  if [[ ! -f "$preregistration" ]]; then
    echo "missing $preregistration; run ./fleet.sh init and freeze the experiment" >&2
    return 1
  fi
  if ! jq -e . "$preregistration" >/dev/null; then
    echo "invalid JSON in $preregistration" >&2
    return 1
  fi

  local candidate expected_heap_bytes spare_nodes schema status
  candidate=$(jq -er '.candidate_commit' "$preregistration")
  if [[ ! "$candidate" =~ ^[0-9a-f]{40}$ ]]; then
    echo "preregistered candidate_commit must be a full lowercase Git SHA" >&2
    return 1
  fi
  expected_heap_bytes=$((LAB_HEAP_KB * 1024))
  spare_nodes=$((LAB_NODE_COUNT - LAB_LOADED_NODE_COUNT))
  if ! jq -e \
    --arg provider "$LAB_PROVIDER" \
    --arg bucket "$LAB_BUCKET" \
    --arg endpoint "$LAB_ENDPOINT" \
    --argjson loaded "$LAB_LOADED_NODE_COUNT" \
    --argjson spare "$spare_nodes" \
    --argjson heap "$expected_heap_bytes" \
    '
      .fleet.provider == $provider and
      .fleet.loaded_nodes == $loaded and
      .fleet.spare_nodes == $spare and
      .storage.bucket == $bucket and
      .storage.endpoint == $endpoint and
      (
        (.runtime.retained_heap_bytes_per_room // (.density.retained_heap_kb_per_cell * 1024))
        == $heap
      )
    ' "$preregistration" >/dev/null; then
    echo "preregistration does not match configured fleet, storage, or retained heap" >&2
    return 1
  fi

  schema=$(jq -er '.schema' "$preregistration")
  status=$(jq -er '.status' "$preregistration")
  if ((schema >= 2)) && [[ "$status" == paid-* ]]; then
    : "${LAB_MAX_RESIDENT_CELLS:?LAB_MAX_RESIDENT_CELLS is required for a paid proof}"
    : "${LAB_MAX_RSS_MB:?LAB_MAX_RSS_MB is required for a paid proof}"
    if [[ "$LAB_PROVIDER" != digitalocean && "$LAB_PROVIDER" != vultr ]]; then
      echo "paid proof preregistration requires a supported paid provider" >&2
      return 1
    fi
    local paid_shape region size image
    paid_shape=$(paid_provider_shape)
    IFS=$'\t' read -r region size image <<<"$paid_shape"
    if ! jq -e \
      --arg region "$region" \
      --arg size "$size" \
      --arg image "$image" \
      --argjson max_resident "$LAB_MAX_RESIDENT_CELLS" \
      --argjson max_rss_mb "$LAB_MAX_RSS_MB" \
      '
        .fleet.region == $region and
        .fleet.size == $size and
        .fleet.image == $image and
        .storage.clean_start_required == true and
        .runtime.max_resident_cells_per_node == $max_resident and
        .runtime.max_rss_mb_per_node == $max_rss_mb and
        .workload.room_steps[-1] == 10000 and
        .healthy_step_gates.driver_errors == 0 and
        .healthy_step_gates.lost_acknowledged_messages == 0
      ' "$preregistration" >/dev/null; then
      echo "paid preregistration does not match configured runtime or 10,000-room proof" >&2
      return 1
    fi
    local inventory="$STATE/artifacts/$candidate/inventory.json"
    if [[ ! -f "$inventory" ]] ||
      [[ "$(jq -er '.candidate_commit' "$inventory")" != "$candidate" ]]; then
      echo "missing exact gated artifact inventory for preregistered candidate $candidate" >&2
      return 1
    fi
  fi

  echo "preregistered candidate=$candidate provider=$LAB_PROVIDER loaded=$LAB_LOADED_NODE_COUNT spare=$spare_nodes bucket=$LAB_BUCKET"
}

storage_check() {
  mkdir -p "$STATE"
  local require_empty=0
  if [[ "${1:-}" == --require-empty ]]; then
    require_empty=1
    shift
  fi
  if (($# != 0)); then
    echo "usage: ./fleet.sh storage-check [--require-empty]" >&2
    return 2
  fi
  if ! command -v aws >/dev/null 2>&1; then
    echo "aws CLI is required for storage-check" >&2
    return 1
  fi
  load_r2_credentials
  # LAB_BUCKET may carry a key prefix (NAME/PREFIX): celld scopes every
  # key under it, and the aws CLI needs the two halves split.
  local bucket_name="${LAB_BUCKET%%/*}"
  local key_prefix=""
  if [[ "$LAB_BUCKET" == */* ]]; then
    key_prefix="${LAB_BUCKET#*/}/"
  fi
  local key_count empty
  key_count=$(aws \
    --endpoint-url "$LAB_ENDPOINT" \
    --region "$LAB_R2_REGION" \
    s3api list-objects-v2 \
    --bucket "$bucket_name" \
    ${key_prefix:+--prefix "$key_prefix"} \
    --max-keys 1 \
    --query KeyCount \
    --output text)
  if [[ "$key_count" == 0 ]]; then
    empty=true
  else
    empty=false
  fi
  jq -n \
    --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --arg bucket "$LAB_BUCKET" \
    --arg endpoint "$LAB_ENDPOINT" \
    --arg minted_at "${LAB_R2_MINTED_AT:-}" \
    --arg ttl_seconds "${LAB_R2_TTL_SECONDS:-}" \
    --argjson empty "$empty" \
    '{
      schema:1,
      captured_at:$captured_at,
      bucket:$bucket,
      endpoint:$endpoint,
      empty:$empty,
      credential_minted_at:$minted_at,
      credential_ttl_seconds:$ttl_seconds
    }' >"$STATE/storage-preflight.json"
  if ((require_empty)) && [[ "$empty" != true ]]; then
    echo "$LAB_BUCKET is not empty; use a fresh bucket for the paid release proof" >&2
    return 1
  fi
  echo "storage bucket=$LAB_BUCKET empty=$empty"
}

do_api() {
  local method=$1 path=$2 body=${3:-}
  local -a args=(
    --fail-with-body --silent --show-error
    --request "$method"
    --header "Authorization: Bearer $DIGITALOCEAN_ACCESS_TOKEN"
    --header "Content-Type: application/json"
  )
  if [[ -n "$body" ]]; then
    args+=(--data "$body")
  fi
  curl "${args[@]}" "https://api.digitalocean.com/v2$path"
}

vultr_api() {
  local method=$1 path=$2 body=${3:-}
  local -a args=(
    --fail-with-body --silent --show-error
    --ipv4
    --request "$method"
    --header "Authorization: Bearer $VULTR_API_KEY"
    --header "Content-Type: application/json"
  )
  if [[ -n "$body" ]]; then
    args+=(--data "$body")
  fi
  curl "${args[@]}" "${LAB_VULTR_API_BASE_URL:-https://api.vultr.com/v2}$path"
}

ensure_do_tag() {
  local tag=$1
  if ! do_api GET "/tags/$tag" >/dev/null 2>&1; then
    do_api POST /tags "$(jq -cn --arg name "$tag" '{name:$name}')" >/dev/null
  fi
}

refresh_inventory() {
  mkdir -p "$STATE"
  case "$LAB_PROVIDER" in
    exe)
      ssh exe.dev ls --json >"$PROVIDER_INVENTORY"
      jq \
        --arg prefix "$LAB_PREFIX-" \
        '[.vms[] | select(.vm_name | startswith($prefix)) |
          . + {provider:"exe", ipv4:null}]' \
        "$PROVIDER_INVENTORY" >"$INVENTORY"
      ;;
    digitalocean)
      load_do_credentials
      do_api GET "/droplets?tag_name=$TAG&per_page=200" >"$PROVIDER_INVENTORY"
      jq \
        --arg prefix "$LAB_PREFIX-" \
        '[.droplets[] | select(.name | startswith($prefix)) | {
          provider:"digitalocean",
          vm_name:.name,
          vm_id:.id,
          ipv4:([.networks.v4[] | select(.type == "public") | .ip_address][0]),
          private_ipv4:([.networks.v4[] | select(.type == "private") | .ip_address][0]),
          status,
          region:.region.slug,
          size:.size_slug,
          image:.image.slug,
          tags
        }]' \
        "$PROVIDER_INVENTORY" >"$INVENTORY"
      ;;
    vultr)
      load_vultr_credentials
      vultr_api GET "/instances?per_page=500" >"$PROVIDER_INVENTORY"
      if ! jq -e \
        '(.meta.total // (.instances | length)) <= (.instances | length)' \
        "$PROVIDER_INVENTORY" >/dev/null; then
        echo "Vultr inventory exceeds one 500-instance page; refusing partial inventory" >&2
        return 1
      fi
      jq \
        --arg prefix "$LAB_PREFIX-" \
        '[.instances[] |
          select(.label | startswith($prefix)) | {
          provider:"vultr",
          vm_name:.label,
          vm_id:.id,
          ipv4:.main_ip,
          private_ipv4:.internal_ip,
          status,
          server_status,
          power_status,
          region,
          size:.plan,
          image:(.os_id | tostring),
          tags
        }]' \
        "$PROVIDER_INVENTORY" >"$INVENTORY"
      ;;
  esac
}

vm_record() {
  jq -c --arg name "$1" '.[] | select(.vm_name == $name)' "$INVENTORY"
}

select_provisioned_nodes() {
  if [[ ! -f "$INVENTORY" ]]; then
    echo "missing provider inventory; run ./fleet.sh provision-step first" >&2
    return 1
  fi
  local inventory_count record_count index node
  inventory_count=$(jq 'length' "$INVENTORY")
  ALL_NODES=()
  LOADED_NODES=()
  SPARE_NODES=()
  for ((index = 1; index <= LAB_NODE_COUNT; index++)); do
    node="$LAB_PREFIX-n$index"
    record_count=$(jq --arg name "$node" \
      '[.[] | select(.vm_name == $name)] | length' "$INVENTORY")
    if [[ "$record_count" -gt 1 ]]; then
      echo "provider inventory contains duplicate records named $node" >&2
      return 1
    fi
    if [[ "$record_count" -eq 1 ]]; then
      ALL_NODES+=("$node")
      if ((index <= LAB_LOADED_NODE_COUNT)); then
        LOADED_NODES+=("$node")
      else
        SPARE_NODES+=("$node")
      fi
    fi
  done
  if [[ "${#ALL_NODES[@]}" -ne "$inventory_count" ]]; then
    echo "provider inventory contains an unexpected release-lab node name" >&2
    return 1
  fi
  if [[ "${#ALL_NODES[@]}" -eq 0 ]]; then
    echo "provider inventory contains no provisioned nodes" >&2
    return 1
  fi
}

provider_check() {
  mkdir -p "$STATE"
  local requested_nodes=${1:-$LAB_NODE_COUNT}
  if [[ ! "$requested_nodes" =~ ^[1-9][0-9]*$ ||
        "$requested_nodes" -gt "$LAB_NODE_COUNT" ]]; then
    echo "provider target must be from 1 through LAB_NODE_COUNT" >&2
    return 2
  fi
  case "$LAB_PROVIDER" in
    exe)
      refresh_inventory
      jq -n \
        --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
        --argjson nodes "$LAB_NODE_COUNT" \
        --argjson loaded "$LAB_LOADED_NODE_COUNT" \
        '{
          captured_at:$captured_at,
          provider:"exe",
          nodes:$nodes,
          loaded_nodes:$loaded,
          spare_nodes:($nodes - $loaded)
        }' >"$PROVIDER_QUOTE"
      jq -r \
        '"provider=\(.provider) nodes=\(.nodes) loaded=\(.loaded_nodes)"' \
        "$PROVIDER_QUOTE"
      ;;
    digitalocean)
      : "${LAB_DO_REGION:?LAB_DO_REGION is required for DigitalOcean}"
      : "${LAB_DO_SIZE:?LAB_DO_SIZE is required for DigitalOcean}"
      : "${LAB_DO_IMAGE:?LAB_DO_IMAGE is required for DigitalOcean}"
      load_do_credentials
      local account sizes keys droplets fleet_droplets account_status droplet_limit
      local existing_droplets existing_fleet_droplets new_droplets projected_droplets
      account=$(do_api GET /account)
      sizes=$(do_api GET "/sizes?per_page=200")
      keys=$(do_api GET "/account/keys?per_page=200")
      droplets=$(do_api GET "/droplets?per_page=200")
      fleet_droplets=$(do_api GET "/droplets?tag_name=$TAG&per_page=200")
      account_status=$(jq -er '.account.status' <<<"$account")
      if [[ "$account_status" != active ]]; then
        echo "DigitalOcean account is not active: $account_status" >&2
        return 1
      fi
      droplet_limit=$(jq -er '.account.droplet_limit' <<<"$account")
      existing_droplets=$(jq -er '.meta.total // (.droplets | length)' <<<"$droplets")
      existing_fleet_droplets=$(jq -er \
        --arg prefix "$LAB_PREFIX-" \
        '[.droplets[] | select(.name | startswith($prefix))] | length' \
        <<<"$fleet_droplets")
      if ((existing_fleet_droplets > LAB_NODE_COUNT)); then
        echo "existing tagged fleet has more nodes than LAB_NODE_COUNT" >&2
        return 1
      fi
      new_droplets=$((LAB_NODE_COUNT - existing_fleet_droplets))
      projected_droplets=$((existing_droplets + new_droplets))
      if ((projected_droplets > droplet_limit)); then
        echo "DigitalOcean droplet limit is too small for this run" >&2
        echo "limit=$droplet_limit existing=$existing_droplets new=$new_droplets projected=$projected_droplets" >&2
        return 1
      fi
      jq -e \
        --arg slug "$LAB_DO_SIZE" \
        --arg region "$LAB_DO_REGION" \
        '.sizes[] | select(.slug == $slug and .available and
          (.regions | index($region) != null))' \
        <<<"$sizes" >/dev/null || {
          echo "$LAB_DO_SIZE is not available in $LAB_DO_REGION" >&2
          return 1
        }
      if [[ -z "${LAB_DO_SSH_KEY:-}" ]]; then
        echo "LAB_DO_SSH_KEY is required for DigitalOcean" >&2
        echo "available key IDs, names, and fingerprints:" >&2
        jq -r '.ssh_keys[] | [.id, .name, .fingerprint] | @tsv' <<<"$keys" >&2
        return 1
      fi
      jq -e \
        --arg key "$LAB_DO_SSH_KEY" \
        '.ssh_keys[] | select((.id | tostring) == $key or .fingerprint == $key)' \
        <<<"$keys" >/dev/null || {
          echo "LAB_DO_SSH_KEY does not match an account SSH key" >&2
          echo "available key IDs, names, and fingerprints:" >&2
          jq -r '.ssh_keys[] | [.id, .name, .fingerprint] | @tsv' <<<"$keys" >&2
          return 1
        }
      jq -n \
        --arg slug "$LAB_DO_SIZE" \
        --arg region "$LAB_DO_REGION" \
        --argjson count "$LAB_NODE_COUNT" \
        --argjson loaded "$LAB_LOADED_NODE_COUNT" \
        --arg status "$account_status" \
        --argjson droplet_limit "$droplet_limit" \
        --argjson existing_droplets "$existing_droplets" \
        --argjson existing_fleet_droplets "$existing_fleet_droplets" \
        --argjson new_droplets "$new_droplets" \
        --argjson projected_droplets "$projected_droplets" \
        --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
        --argjson size "$(jq --arg slug "$LAB_DO_SIZE" \
          '.sizes[] | select(.slug == $slug)' <<<"$sizes")" \
        '{
          captured_at:$captured_at,
          provider:"digitalocean",
          account_status:$status,
          account_droplet_limit:$droplet_limit,
          existing_account_droplets:$existing_droplets,
          existing_fleet_droplets:$existing_fleet_droplets,
          new_droplets:$new_droplets,
          projected_account_droplets:$projected_droplets,
          region:$region,
          size:$slug,
          nodes:$count,
          loaded_nodes:$loaded,
          spare_nodes:($count - $loaded),
          per_node_monthly_usd:$size.price_monthly,
          per_node_hourly_usd:$size.price_hourly,
          loaded_monthly_cap_usd:($size.price_monthly * $loaded),
          loaded_hourly_usd:
            (($size.price_hourly * $loaded * 100000 | round) / 100000),
          fleet_monthly_cap_usd:($size.price_monthly * $count),
          fleet_hourly_usd:
            (($size.price_hourly * $count * 100000 | round) / 100000)
        }' >"$PROVIDER_QUOTE"
      jq -r \
        '"provider=\(.provider) account_status=\(.account_status) " +
        "droplet_limit=\(.account_droplet_limit) " +
        "existing=\(.existing_account_droplets) new=\(.new_droplets) " +
        "projected=\(.projected_account_droplets) " +
        "region=\(.region) size=\(.size) nodes=\(.nodes) " +
        "loaded=\(.loaded_nodes) spare=\(.spare_nodes) " +
        "per_node_monthly_usd=\(.per_node_monthly_usd) " +
        "loaded_monthly_cap_usd=\(.loaded_monthly_cap_usd) " +
        "loaded_hourly_usd=\(.loaded_hourly_usd) " +
        "fleet_monthly_cap_usd=\(.fleet_monthly_cap_usd) " +
        "fleet_hourly_usd=\(.fleet_hourly_usd)"' \
        "$PROVIDER_QUOTE"
      ;;
    vultr)
      : "${LAB_VULTR_REGION:?LAB_VULTR_REGION is required for Vultr}"
      : "${LAB_VULTR_PLAN:?LAB_VULTR_PLAN is required for Vultr}"
      : "${LAB_VULTR_OS_ID:?LAB_VULTR_OS_ID is required for Vultr}"
      if [[ ! "$LAB_VULTR_OS_ID" =~ ^[1-9][0-9]*$ ]]; then
        echo "LAB_VULTR_OS_ID must be a numeric OS ID" >&2
        return 2
      fi
      load_vultr_credentials
      local account plans regions availability operating_systems keys instances
      local existing_instances existing_fleet_instances new_instances key_count
      local collisions duplicates
      account=$(vultr_api GET /account)
      plans=$(vultr_api GET "/plans?per_page=500")
      regions=$(vultr_api GET "/regions?per_page=500")
      availability=$(vultr_api GET "/regions/$LAB_VULTR_REGION/availability")
      operating_systems=$(vultr_api GET "/os?per_page=500")
      keys=$(vultr_api GET "/ssh-keys?per_page=500")
      instances=$(vultr_api GET "/instances?per_page=500")
      if ! jq -e '.account and (.account.email | type == "string")' \
        <<<"$account" >/dev/null; then
        echo "Vultr account response is incomplete" >&2
        return 1
      fi
      if ! jq -e --arg region "$LAB_VULTR_REGION" \
        '.regions[] | select(.id == $region)' <<<"$regions" >/dev/null; then
        echo "unknown Vultr region: $LAB_VULTR_REGION" >&2
        return 1
      fi
      if ! jq -e --arg plan "$LAB_VULTR_PLAN" \
        '.available_plans | index($plan) != null' <<<"$availability" >/dev/null; then
        echo "$LAB_VULTR_PLAN is not currently available in $LAB_VULTR_REGION" >&2
        return 1
      fi
      if ! jq -e \
        --arg plan "$LAB_VULTR_PLAN" \
        --arg region "$LAB_VULTR_REGION" \
        '.plans[] | select(.id == $plan and
          (.locations | index($region) != null) and .deploy_ondemand)' \
        <<<"$plans" >/dev/null; then
        echo "$LAB_VULTR_PLAN cannot be deployed on demand in $LAB_VULTR_REGION" >&2
        return 1
      fi
      if ! jq -e --argjson os "$LAB_VULTR_OS_ID" \
        '.os[] | select(.id == $os and .arch == "x64")' \
        <<<"$operating_systems" >/dev/null; then
        echo "LAB_VULTR_OS_ID does not identify an x64 operating system" >&2
        return 1
      fi
      key_count=$(jq -er '.ssh_keys | length' <<<"$keys")
      if [[ -z "${LAB_VULTR_SSH_KEY:-}" && "$key_count" -eq 1 ]]; then
        LAB_VULTR_SSH_KEY=$(jq -er '.ssh_keys[0].id' <<<"$keys")
      fi
      if [[ -z "${LAB_VULTR_SSH_KEY:-}" ]]; then
        echo "LAB_VULTR_SSH_KEY is required when the account has $key_count SSH keys" >&2
        echo "available key IDs and names:" >&2
        jq -r '.ssh_keys[] | [.id, .name] | @tsv' <<<"$keys" >&2
        return 1
      fi
      if ! jq -e --arg key "$LAB_VULTR_SSH_KEY" \
        '.ssh_keys[] | select(.id == $key)' <<<"$keys" >/dev/null; then
        echo "LAB_VULTR_SSH_KEY does not match an account SSH key ID" >&2
        echo "available key IDs and names:" >&2
        jq -r '.ssh_keys[] | [.id, .name] | @tsv' <<<"$keys" >&2
        return 1
      fi
      if ! jq -e \
        '(.meta.total // (.instances | length)) <= (.instances | length)' \
        <<<"$instances" >/dev/null; then
        echo "Vultr inventory exceeds one 500-instance page; refusing partial preflight" >&2
        return 1
      fi
      existing_instances=$(jq -er \
        '.meta.total // (.instances | length)' <<<"$instances")
      collisions=$(jq -er \
        --arg prefix "$LAB_PREFIX-" \
        --arg owner "$TAG" \
        --arg run "$LAB_PREFIX" \
        --arg reaper "$REAPER_TAG" \
        '[.instances[] | select(
          (.label | startswith($prefix)) and (
            ((.tags // []) | index($owner) == null) or
            ((.tags // []) | index($run) == null) or
            ((.tags // []) | index($reaper) == null)
          )
        )] | length' <<<"$instances")
      duplicates=$(jq -er \
        --arg prefix "$LAB_PREFIX-" \
        '[.instances[] | select(.label | startswith($prefix)) | .label] |
        group_by(.) | map(select(length > 1)) | length' <<<"$instances")
      if ((collisions > 0 || duplicates > 0)); then
        echo "Vultr account contains colliding or duplicate run-prefix labels" >&2
        return 1
      fi
      existing_fleet_instances=$(jq -er \
        --arg prefix "$LAB_PREFIX-" \
        --arg owner "$TAG" \
        --arg run "$LAB_PREFIX" \
        --arg reaper "$REAPER_TAG" \
        '[.instances[] | select(
          (.label | startswith($prefix)) and
          ((.tags // []) | index($owner) != null) and
          ((.tags // []) | index($run) != null) and
          ((.tags // []) | index($reaper) != null)
        )] | length' <<<"$instances")
      if ((existing_fleet_instances > requested_nodes)); then
        echo "existing tagged fleet is larger than the requested staircase step" >&2
        return 1
      fi
      new_instances=$((requested_nodes - existing_fleet_instances))
      jq -n \
        --arg region "$LAB_VULTR_REGION" \
        --arg plan_id "$LAB_VULTR_PLAN" \
        --argjson os_id "$LAB_VULTR_OS_ID" \
        --arg ssh_key_id "$LAB_VULTR_SSH_KEY" \
        --argjson max_nodes "$LAB_NODE_COUNT" \
        --argjson requested_nodes "$requested_nodes" \
        --argjson loaded "$LAB_LOADED_NODE_COUNT" \
        --argjson existing_instances "$existing_instances" \
        --argjson existing_fleet_instances "$existing_fleet_instances" \
        --argjson new_instances "$new_instances" \
        --argjson lease_hours "$LAB_VULTR_LEASE_HOURS" \
        --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
        --argjson plan "$(jq \
          --arg plan "$LAB_VULTR_PLAN" \
          --arg region "$LAB_VULTR_REGION" \
          '.plans[] | select(.id == $plan) |
          . + {
            selected_monthly_cost:
              (.location_cost[$region].monthly_cost // .monthly_cost),
            selected_hourly_cost:
              (.location_cost[$region].hourly_cost // .hourly_cost)
          }' <<<"$plans")" \
        '{
          captured_at:$captured_at,
          provider:"vultr",
          region:$region,
          plan:$plan_id,
          os_id:$os_id,
          ssh_key_id:$ssh_key_id,
          max_nodes:$max_nodes,
          requested_nodes:$requested_nodes,
          loaded_nodes:$loaded,
          spare_nodes:($max_nodes - $loaded),
          existing_account_instances:$existing_instances,
          existing_fleet_instances:$existing_fleet_instances,
          new_instances:$new_instances,
          lease_hours:$lease_hours,
          per_node_monthly_usd:$plan.selected_monthly_cost,
          per_node_hourly_usd:$plan.selected_hourly_cost,
          requested_monthly_cap_usd:
            ($plan.selected_monthly_cost * $requested_nodes),
          requested_hourly_usd:
            (($plan.selected_hourly_cost * $requested_nodes * 100000 | round) / 100000),
          loaded_monthly_cap_usd:($plan.selected_monthly_cost * $loaded),
          loaded_hourly_usd:
            (($plan.selected_hourly_cost * $loaded * 100000 | round) / 100000),
          fleet_monthly_cap_usd:($plan.selected_monthly_cost * $max_nodes),
          fleet_hourly_usd:
            (($plan.selected_hourly_cost * $max_nodes * 100000 | round) / 100000),
          shape:{
            vcpus:$plan.vcpu_count,
            ram_mb:$plan.ram,
            disk_gb:$plan.disk,
            bandwidth_gb:$plan.bandwidth
          }
        }' >"$PROVIDER_QUOTE"
      jq -r \
        '"provider=\(.provider) region=\(.region) plan=\(.plan) " +
        "requested=\(.requested_nodes)/\(.max_nodes) " +
        "existing=\(.existing_fleet_instances) new=\(.new_instances) " +
        "lease_hours=\(.lease_hours) " +
        "per_node_monthly_usd=\(.per_node_monthly_usd) " +
        "requested_monthly_cap_usd=\(.requested_monthly_cap_usd) " +
        "requested_hourly_usd=\(.requested_hourly_usd) " +
        "loaded_monthly_cap_usd=\(.loaded_monthly_cap_usd) " +
        "fleet_monthly_cap_usd=\(.fleet_monthly_cap_usd)"' \
        "$PROVIDER_QUOTE"
      ;;
  esac
}

future_utc() {
  if date -u -v+"$1"d +%Y-%m-%dT%H:%M:%SZ 2>/dev/null; then
    return
  fi
  date -u -d "+$1 days" +%Y-%m-%dT%H:%M:%SZ
}

create_reaper_api_key() {
  load_vultr_credentials
  local keys response expires_at count
  keys=$(vultr_api GET "/apikeys")
  count=$(jq -er --arg name "$LAB_VULTR_REAPER_PREFIX" \
    '[.api_keys[] | select(.name == $name)] | length' <<<"$keys")
  if ((count > 0)); then
    echo "refusing collision with an existing API key named $LAB_VULTR_REAPER_PREFIX" >&2
    return 1
  fi
  expires_at=$(future_utc 7)
  response=$(vultr_api POST /apikeys "$(jq -cn \
    --arg name "$LAB_VULTR_REAPER_PREFIX" \
    --arg expires_at "$expires_at" \
    '{name:$name,expire:true,date_expire:$expires_at}')")
  REAPER_API_KEY_ID=$(jq -er '.api_key.id' <<<"$response")
  REAPER_API_TOKEN=$(jq -er \
    '.api_key.api_key // .api_key.key // .api_key.token' <<<"$response")
  jq -n \
    --arg id "$REAPER_API_KEY_ID" \
    --arg name "$LAB_VULTR_REAPER_PREFIX" \
    --arg expires_at "$expires_at" \
    '{id:$id,name:$name,expires_at:$expires_at}' \
    >"$STATE/reaper-api-key.json"
  chmod 600 "$STATE/reaper-api-key.json"
}

reaper_api_key_owner() {
  local api_key_id=$1 users user_id keys
  local -a owners=()
  users=$(vultr_api GET "/users?per_page=500")
  if ! jq -e \
    '(.meta.total // (.users | length)) <= (.users | length)' \
    <<<"$users" >/dev/null; then
    echo "Vultr user inventory exceeds one 500-user page; refusing partial API-key lookup" >&2
    return 1
  fi
  while IFS= read -r user_id; do
    keys=$(vultr_api GET "/users/$user_id/apikeys")
    if ! jq -e \
      '(.meta.total // (.api_keys | length)) <= (.api_keys | length)' \
      <<<"$keys" >/dev/null; then
      echo "Vultr API-key inventory exceeds one page for user $user_id" >&2
      return 1
    fi
    if jq -e --arg id "$api_key_id" \
      'any(.api_keys[]; .id == $id)' <<<"$keys" >/dev/null; then
      owners+=("$user_id")
    fi
  done < <(jq -er '.users[].id' <<<"$users")
  if ((${#owners[@]} != 1)); then
    echo "expected exactly one owner for reaper API key $api_key_id; found ${#owners[@]}" >&2
    return 1
  fi
  printf '%s\n' "${owners[0]}"
}

ensure_reaper_api_allowlist() {
  local reaper_ip=$1 api_key_id owner_id whitelist count created=false
  local record_tmp
  if [[ ! -f "$STATE/reaper-api-key.json" ]]; then
    echo "missing dedicated reaper API-key record" >&2
    return 1
  fi
  api_key_id=$(jq -er '.id' "$STATE/reaper-api-key.json")
  owner_id=$(reaper_api_key_owner "$api_key_id")
  whitelist=$(vultr_api GET "/users/$owner_id/ip-whitelist")
  if ! jq -e \
    '(.meta.total // (.ip_whitelist | length)) <= (.ip_whitelist | length)' \
    <<<"$whitelist" >/dev/null; then
    echo "Vultr IP allowlist exceeds one page for user $owner_id" >&2
    return 1
  fi
  count=$(jq -er --arg subnet "$reaper_ip" \
    '[.ip_whitelist[] |
      select(.subnet == $subnet and (.subnet_size | tonumber) == 32)] |
      length' <<<"$whitelist")
  if ((count > 1)); then
    echo "duplicate Vultr IP allowlist entries for $reaper_ip/32" >&2
    return 1
  fi
  if ((count == 0)); then
    vultr_api POST "/users/$owner_id/ip-whitelist" "$(jq -cn \
      --arg subnet "$reaper_ip" \
      '{subnet:$subnet,subnet_size:32}')" >/dev/null
    created=true
    echo "allowed dedicated reaper source $reaper_ip/32"
  else
    echo "adopted dedicated reaper source $reaper_ip/32"
  fi
  record_tmp=$(mktemp "$STATE/reaper-api-key.json.XXXXXX")
  jq \
    --arg owner_user_id "$owner_id" \
    --arg allowlist_subnet "$reaper_ip" \
    --argjson allowlist_created "$created" \
    '. + {
      owner_user_id:$owner_user_id,
      allowlist_subnet:$allowlist_subnet,
      allowlist_subnet_size:32,
      allowlist_managed:true,
      allowlist_created:$allowlist_created
    }' "$STATE/reaper-api-key.json" >"$record_tmp"
  chmod 600 "$record_tmp"
  mv "$record_tmp" "$STATE/reaper-api-key.json"
}

remove_reaper_api_allowlist() {
  local expected_ip=$1 owner_id subnet subnet_size whitelist count
  if [[ ! -f "$STATE/reaper-api-key.json" ]] ||
    ! jq -e '.allowlist_managed == true' \
      "$STATE/reaper-api-key.json" >/dev/null; then
    return
  fi
  owner_id=$(jq -er '.owner_user_id' "$STATE/reaper-api-key.json")
  subnet=$(jq -er '.allowlist_subnet' "$STATE/reaper-api-key.json")
  subnet_size=$(jq -er '.allowlist_subnet_size' "$STATE/reaper-api-key.json")
  if [[ "$subnet" != "$expected_ip" || "$subnet_size" != 32 ]]; then
    echo "refusing to remove reaper allowlist entry that does not match $expected_ip/32" >&2
    return 1
  fi
  whitelist=$(vultr_api GET "/users/$owner_id/ip-whitelist")
  count=$(jq -er --arg subnet "$subnet" \
    '[.ip_whitelist[] |
      select(.subnet == $subnet and (.subnet_size | tonumber) == 32)] |
      length' <<<"$whitelist")
  if ((count > 1)); then
    echo "refusing duplicate Vultr IP allowlist entries for $subnet/32" >&2
    return 1
  fi
  if ((count == 1)); then
    vultr_api DELETE "/users/$owner_id/ip-whitelist" "$(jq -cn \
      --arg subnet "$subnet" \
      '{subnet:$subnet,subnet_size:32}')" >/dev/null
    echo "removed dedicated reaper source $subnet/32"
  fi
}

refresh_reaper_inventory() {
  if [[ "$LAB_PROVIDER" != vultr ]]; then
    echo "the dedicated reaper is only supported for Vultr" >&2
    return 2
  fi
  load_vultr_credentials
  local instances count
  instances=$(vultr_api GET "/instances?per_page=500")
  count=$(jq -er --arg name "$LAB_VULTR_REAPER_NAME" \
    '[.instances[] | select(.label == $name)] | length' <<<"$instances")
  if ((count > 1)); then
    echo "duplicate Vultr reaper labels: $LAB_VULTR_REAPER_NAME" >&2
    return 1
  fi
  jq \
    --arg name "$LAB_VULTR_REAPER_NAME" \
    '[.instances[] | select(.label == $name) | {
      provider:"vultr",
      vm_name:.label,
      vm_id:.id,
      ipv4:.main_ip,
      status,
      server_status,
      power_status,
      region,
      size:.plan,
      image:(.os_id | tostring),
      tags
    }] | .[0] // null' <<<"$instances" >"$STATE/reaper-vm.json"
}

validate_reaper_record() {
  local record=$1
  jq -e \
    --arg owner "$TAG" \
    --arg run "$LAB_VULTR_REAPER_PREFIX" \
    --arg reaper "$REAPER_TAG" \
    --arg name "$LAB_VULTR_REAPER_NAME" \
    '
      .vm_name == $name and
      (.tags | length) == 4 and
      (.tags | index($owner) != null) and
      (.tags | index($run) != null) and
      (.tags | index($reaper) != null) and
      ([.tags[] | select(test("^cells-release-lab-expires-[0-9]+$"))] |
        length) == 1
    ' <<<"$record" >/dev/null
}

renew_reaper_lease() {
  refresh_reaper_inventory
  local record expires_at expires_tag tags vm_id
  record=$(cat "$STATE/reaper-vm.json")
  if [[ "$record" == null ]]; then
    echo "dedicated Vultr reaper does not exist" >&2
    return 1
  fi
  if ! validate_reaper_record "$record"; then
    echo "refusing to renew a malformed dedicated reaper record" >&2
    return 1
  fi
  expires_at=$(($(date +%s) + LAB_VULTR_REAPER_LEASE_HOURS * 3600))
  expires_tag="cells-release-lab-expires-$expires_at"
  tags=$(jq -cn \
    --arg owner "$TAG" \
    --arg run "$LAB_VULTR_REAPER_PREFIX" \
    --arg reaper "$REAPER_TAG" \
    --arg expires "$expires_tag" \
    '[$owner, $run, $reaper, $expires]')
  vm_id=$(jq -er '.vm_id' <<<"$record")
  vultr_api PATCH "/instances/$vm_id" "$(jq -cn --argjson tags "$tags" \
    '{tags:$tags}')" >/dev/null
  echo "renewed dedicated reaper through $(format_epoch_utc "$expires_at")"
}

reaper_status() {
  refresh_reaper_inventory
  local record target
  record=$(cat "$STATE/reaper-vm.json")
  if [[ "$record" == null ]]; then
    echo "dedicated Vultr reaper does not exist" >&2
    return 1
  fi
  if ! validate_reaper_record "$record"; then
    echo "dedicated Vultr reaper has an invalid ownership lease" >&2
    return 1
  fi
  if ! jq -e '.status == "active" and .server_status == "ok" and
    (.ipv4 // "") != "" and .ipv4 != "0.0.0.0"' <<<"$record" >/dev/null; then
    echo "dedicated Vultr reaper is not active" >&2
    return 1
  fi
  target="root@$(jq -er '.ipv4' <<<"$record")"
  if ! ssh "${SSH_OPTS[@]}" "$target" \
    'sudo systemctl is-enabled cells-release-lab-reaper.timer &&
     sudo systemctl is-active cells-release-lab-reaper.timer &&
     set -a &&
     source /etc/cells-release-lab-reaper.env &&
     set +a &&
     /usr/local/sbin/cells-release-lab-reaper --dry-run'; then
    return 1
  fi
  jq -r \
    '"reaper=\(.vm_name) id=\(.vm_id) ip=\(.ipv4) status=\(.status) " +
    "server_status=\(.server_status) plan=\(.size)"' <<<"$record"
}

wait_reaper_status() {
  local deadline output
  deadline=$((SECONDS + ${LAB_VULTR_REAPER_API_READY_SECONDS:-900}))
  while true; do
    if output=$(reaper_status 2>&1); then
      printf '%s\n' "$output"
      return
    fi
    if [[ "$output" != *"Unauthorized IP address"* &&
          "$output" != *"requested URL returned error: 401"* ]] ||
      ((SECONDS >= deadline)); then
      printf '%s\n' "$output" >&2
      return 1
    fi
    echo "waiting for Vultr to authorize the dedicated reaper source IP" >&2
    sleep "${LAB_VULTR_REAPER_API_RETRY_SECONDS:-10}"
  done
}

provision_reaper() {
  if [[ "$LAB_PROVIDER" != vultr ]]; then
    echo "provision-reaper is only supported for Vultr" >&2
    return 2
  fi
  # Not 1: the staircase guard in provider_check compares the existing
  # tagged fleet against this number, and the reaper is not a fleet node —
  # it carries its own prefix. Passing 1 refused to arm a reaper whenever
  # more than one node was already up, which is exactly when it is wanted.
  provider_check "$LAB_NODE_COUNT"
  load_vultr_credentials
  local plans availability plan
  plans=$(vultr_api GET "/plans?per_page=500")
  availability=$(vultr_api GET "/regions/$LAB_VULTR_REGION/availability")
  plan=$(jq -c \
    --arg plan "$LAB_VULTR_REAPER_PLAN" \
    --arg region "$LAB_VULTR_REGION" \
    --argjson availability "$availability" \
    '.plans[] | select(
      .id == $plan and .deploy_ondemand and
      (.locations | index($region) != null) and
      ($availability.available_plans | index($plan) != null)
    )' <<<"$plans")
  if [[ -z "$plan" ]]; then
    echo "$LAB_VULTR_REAPER_PLAN is not available in $LAB_VULTR_REGION" >&2
    return 1
  fi

  refresh_reaper_inventory
  local record expires_at expires_tag body vm_id deadline target
  record=$(cat "$STATE/reaper-vm.json")
  if [[ "$record" != null ]]; then
    if ! validate_reaper_record "$record"; then
      echo "refusing collision with malformed reaper VM: $LAB_VULTR_REAPER_NAME" >&2
      return 1
    fi
    echo "exists $LAB_VULTR_REAPER_NAME"
  else
    expires_at=$(($(date +%s) + LAB_VULTR_REAPER_LEASE_HOURS * 3600))
    expires_tag="cells-release-lab-expires-$expires_at"
    body=$(jq -cn \
      --arg name "$LAB_VULTR_REAPER_NAME" \
      --arg region "$LAB_VULTR_REGION" \
      --arg plan "$LAB_VULTR_REAPER_PLAN" \
      --argjson os_id "$LAB_VULTR_OS_ID" \
      --arg key "$LAB_VULTR_SSH_KEY" \
      --arg owner "$TAG" \
      --arg run "$LAB_VULTR_REAPER_PREFIX" \
      --arg reaper "$REAPER_TAG" \
      --arg expires "$expires_tag" \
      '{
        region:$region,
        plan:$plan,
        os_id:$os_id,
        label:$name,
        hostname:$name,
        sshkey_id:[$key],
        backups:"disabled",
        enable_ipv6:false,
        activation_email:false,
        tags:[$owner, $run, $reaper, $expires]
      }')
    echo "creating $LAB_VULTR_REAPER_NAME"
    vultr_api POST /instances "$body" >/dev/null
  fi

  deadline=$((SECONDS + 600))
  while ((SECONDS < deadline)); do
    refresh_reaper_inventory
    record=$(cat "$STATE/reaper-vm.json")
    if [[ "$record" != null ]] &&
      jq -e '.status == "active" and .server_status == "ok" and
        (.ipv4 // "") != "" and .ipv4 != "0.0.0.0"' \
        <<<"$record" >/dev/null; then
      break
    fi
    sleep 5
  done
  if [[ "$record" == null ]] ||
    ! jq -e '.status == "active" and .server_status == "ok" and
      (.ipv4 // "") != "" and .ipv4 != "0.0.0.0"' \
      <<<"$record" >/dev/null; then
    echo "dedicated Vultr reaper did not become active within 600 seconds" >&2
    return 1
  fi
  if ! validate_reaper_record "$record"; then
    echo "dedicated Vultr reaper ownership tags are invalid" >&2
    return 1
  fi
  vm_id=$(jq -er '.vm_id' <<<"$record")
  target="root@$(jq -er '.ipv4' <<<"$record")"
  deadline=$((SECONDS + 300))
  until ssh "${SSH_OPTS[@]}" "$target" true 2>/dev/null; do
    if ((SECONDS >= deadline)); then
      echo "dedicated Vultr reaper SSH did not become ready" >&2
      return 1
    fi
    sleep 5
  done

  scp "${SSH_OPTS[@]}" -q "$ROOT/reap-vultr.sh" "$target:/tmp/reap-vultr.sh"
  if [[ ! -f "$STATE/reaper-api-key.json" ]] ||
    ! ssh "${SSH_OPTS[@]}" "$target" \
      'sudo test -f /etc/cells-release-lab-reaper.env'; then
    create_reaper_api_key
    {
      printf 'VULTR_API_KEY=%q\n' "$REAPER_API_TOKEN"
      printf 'LAB_REAPER_INSTANCE_ID=%q\n' "$vm_id"
      printf 'LAB_REAPER_API_KEY_ID=%q\n' "$REAPER_API_KEY_ID"
    } | ssh "${SSH_OPTS[@]}" "$target" \
      'sudo install -o root -g root -m 600 /dev/stdin /etc/cells-release-lab-reaper.env'
  fi
  ensure_reaper_api_allowlist "$(jq -er '.ipv4' <<<"$record")"
  {
    printf 'LAB_REAPER_API_OWNER_USER_ID=%q\n' \
      "$(jq -er '.owner_user_id' "$STATE/reaper-api-key.json")"
    printf 'LAB_REAPER_ALLOWLIST_SUBNET=%q\n' \
      "$(jq -er '.allowlist_subnet' "$STATE/reaper-api-key.json")"
  } | ssh "${SSH_OPTS[@]}" "$target" \
    'sudo sed -i \
       -e "/^LAB_REAPER_API_OWNER_USER_ID=/d" \
       -e "/^LAB_REAPER_ALLOWLIST_SUBNET=/d" \
       /etc/cells-release-lab-reaper.env &&
     sudo tee -a /etc/cells-release-lab-reaper.env >/dev/null'
  ssh "${SSH_OPTS[@]}" "$target" 'bash -s' <<'REMOTE'
set -euo pipefail
sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq ca-certificates curl jq
sudo install -o root -g root -m 755 \
  /tmp/reap-vultr.sh /usr/local/sbin/cells-release-lab-reaper
rm -f /tmp/reap-vultr.sh
sudo tee /etc/systemd/system/cells-release-lab-reaper.service >/dev/null <<'UNIT'
[Unit]
Description=Delete expired tagged celld release-lab VMs
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
EnvironmentFile=/etc/cells-release-lab-reaper.env
ExecStart=/usr/local/sbin/cells-release-lab-reaper --confirm-expired
UNIT
sudo tee /etc/systemd/system/cells-release-lab-reaper.timer >/dev/null <<'UNIT'
[Unit]
Description=Check celld release-lab leases every five minutes

[Timer]
OnBootSec=2min
OnUnitActiveSec=5min
Persistent=true

[Install]
WantedBy=timers.target
UNIT
sudo systemctl daemon-reload
sudo systemctl enable --now cells-release-lab-reaper.timer
REMOTE
  wait_reaper_status
  unset REAPER_API_TOKEN 2>/dev/null || true
  jq -n \
    --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --argjson plan "$plan" \
    '{
      captured_at:$captured_at,
      provider:"vultr",
      role:"dedicated-release-lab-reaper",
      per_node_monthly_usd:$plan.monthly_cost,
      per_node_hourly_usd:$plan.hourly_cost,
      shape:{
        vcpus:$plan.vcpu_count,
        ram_mb:$plan.ram,
        disk_gb:$plan.disk
      }
    }' >"$STATE/reaper-quote.json"
  echo "reaper_quote=$STATE/reaper-quote.json"
}

run_as_celld() {
  local node=$1
  shift
  ssh "${SSH_OPTS[@]}" "$(target "$node")" \
    "sudo -u celld bash -lc 'set -a; source /etc/cells-release-lab.env; set +a; exec \"\$@\"' bash" \
    "$@"
}

init() {
  if [[ -e "$CONFIG" ]]; then
    echo "state config already exists: $CONFIG" >&2
    exit 1
  fi
  mkdir -p "$STATE"
  chmod 700 "$STATE"
  cp "$ROOT/config.env.example" "$CONFIG"
  chmod 600 "$CONFIG"
  cp "$ROOT/preregister.example.json" "$STATE/preregister.json"
  chmod 600 "$STATE/preregister.json"
  echo "created $CONFIG"
  echo "review it before provisioning"
}

ensure_paid_storage_preflight() {
  local reuse_storage=${1:-0} existing
  existing=$(jq -er \
    '.existing_fleet_instances // .existing_fleet_droplets // 0' \
    "$PROVIDER_QUOTE")
  if ((existing == 0)); then
    if ((reuse_storage)); then
      storage_check
      local preflight_tmp
      preflight_tmp=$(mktemp "$STATE/storage-preflight.json.XXXXXX")
      jq '. + {
        reuse_approved:true,
        evidence_class:"development-only-used-storage"
      }' "$STATE/storage-preflight.json" >"$preflight_tmp"
      mv "$preflight_tmp" "$STATE/storage-preflight.json"
      echo "warning: used storage is development-only and cannot support release evidence" >&2
      return
    fi
    storage_check --require-empty
    return
  fi
  load_r2_credentials
  if [[ ! -f "$STATE/storage-preflight.json" ]] ||
    ! jq -e \
      --arg bucket "$LAB_BUCKET" \
      --arg endpoint "$LAB_ENDPOINT" \
      '(.empty == true or .reuse_approved == true) and
       .bucket == $bucket and .endpoint == $endpoint' \
      "$STATE/storage-preflight.json" >/dev/null; then
    echo "missing the original storage preflight for this existing fleet" >&2
    return 1
  fi
}

renew_lease() {
  local hours=${1:-$LAB_VULTR_LEASE_HOURS}
  if [[ "$LAB_PROVIDER" != vultr ]]; then
    echo "renew-lease is only supported for Vultr" >&2
    return 2
  fi
  if [[ ! "$hours" =~ ^[1-9][0-9]*$ || "$hours" -gt 24 ]]; then
    echo "lease hours must be an integer from 1 through 24" >&2
    return 2
  fi
  load_vultr_credentials
  refresh_inventory
  local expires_at expires_tag record vm_id tags
  expires_at=$(($(date +%s) + hours * 3600))
  expires_tag="cells-release-lab-expires-$expires_at"
  while IFS= read -r record; do
    if ! jq -e \
      --arg owner "$TAG" \
      --arg run "$LAB_PREFIX" \
      --arg reaper "$REAPER_TAG" \
      '(.tags | index($owner) != null) and
       (.tags | index($run) != null) and
       (.tags | index($reaper) != null)' <<<"$record" >/dev/null; then
      echo "refusing to renew a VM without all lab ownership tags" >&2
      return 1
    fi
    vm_id=$(jq -er '.vm_id' <<<"$record")
    tags=$(jq -cn \
      --arg owner "$TAG" \
      --arg run "$LAB_PREFIX" \
      --arg reaper "$REAPER_TAG" \
      --arg expires "$expires_tag" \
      '[$owner, $run, $reaper, $expires]')
    vultr_api PATCH "/instances/$vm_id" "$(jq -cn --argjson tags "$tags" \
      '{tags:$tags}')" >/dev/null
  done < <(jq -c '.[]' "$INVENTORY")
  echo "renewed Vultr fleet lease through $(format_epoch_utc "$expires_at")"
  if [[ -f "$STATE/reaper-vm.json" ]] &&
    [[ "$(cat "$STATE/reaper-vm.json")" != null ]]; then
    renew_reaper_lease
  fi
}

provision_to() {
  local desired_nodes=$1
  local reuse_storage=${2:-0}
  if [[ ! "$desired_nodes" =~ ^[1-9][0-9]*$ ||
        "$desired_nodes" -gt "$LAB_NODE_COUNT" ]]; then
    echo "provision target must be from 1 through LAB_NODE_COUNT" >&2
    return 2
  fi
  preregister_check
  if [[ "$LAB_PROVIDER" == vultr &&
        "$LAB_VULTR_REAPER_ARMED" != 1 ]]; then
    echo "refusing paid Vultr provisioning without LAB_VULTR_REAPER_ARMED=1" >&2
    echo "install the VULTR_API_KEY GitHub secret and test the reaper first" >&2
    return 1
  fi
  provider_check "$desired_nodes"
  if [[ "$LAB_PROVIDER" == digitalocean || "$LAB_PROVIDER" == vultr ]]; then
    ensure_paid_storage_preflight "$reuse_storage"
  fi
  refresh_inventory
  if [[ "$LAB_PROVIDER" == digitalocean ]]; then
    ensure_do_tag "$TAG"
    ensure_do_tag "$LAB_PREFIX"
  fi
  local node record ready
  local -a create_args
  local -a target_nodes=("${ALL_NODES[@]:0:desired_nodes}")
  local expires_at expires_tag
  expires_at=$(($(date +%s) + LAB_VULTR_LEASE_HOURS * 3600))
  expires_tag="cells-release-lab-expires-$expires_at"
  for node in "${target_nodes[@]}"; do
    record=$(vm_record "$node")
    if [[ -n "$record" ]]; then
      if [[ "$(wc -l <<<"$record" | tr -d ' ')" -ne 1 ]]; then
        echo "refusing duplicate provider records named $node" >&2
        exit 1
      fi
      if ! jq -e --arg tag "$TAG" '(.tags // []) | index($tag) != null' <<<"$record" >/dev/null; then
        echo "refusing name collision with untagged VM: $node" >&2
        exit 1
      fi
      echo "exists $node"
      continue
    fi
    echo "creating $node"
    case "$LAB_PROVIDER" in
      exe)
        create_args=(
          "--name=$node"
          "--cpu=$LAB_VM_CPU"
          "--memory=$LAB_VM_MEMORY"
          "--disk=$LAB_VM_DISK"
          "--tag=$TAG"
          "--comment=standalone-cells-v0.0.1-release-lab-node"
          --no-email
          --json
        )
        if [[ "$LAB_VM_IMAGE" != default ]]; then
          create_args+=("--image=$LAB_VM_IMAGE")
        fi
        ssh exe.dev new "${create_args[@]}"
        ;;
      digitalocean)
        local body
        body=$(jq -cn \
          --arg name "$node" \
          --arg region "$LAB_DO_REGION" \
          --arg size "$LAB_DO_SIZE" \
          --arg image "$LAB_DO_IMAGE" \
          --arg key "$LAB_DO_SSH_KEY" \
          --arg tag "$TAG" \
          --arg run "$LAB_PREFIX" \
          '{
            name:$name,
            region:$region,
            size:$size,
            image:$image,
            ssh_keys:[
              ($key | if test("^[0-9]+$") then tonumber else . end)
            ],
            backups:false,
            ipv6:false,
            monitoring:true,
            tags:[$tag, $run]
          }')
        do_api POST /droplets "$body" >/dev/null
        ;;
      vultr)
        local vultr_body
        vultr_body=$(jq -cn \
          --arg name "$node" \
          --arg region "$LAB_VULTR_REGION" \
          --arg plan "$LAB_VULTR_PLAN" \
          --argjson os_id "$LAB_VULTR_OS_ID" \
          --arg key "$LAB_VULTR_SSH_KEY" \
          --arg tag "$TAG" \
          --arg run "$LAB_PREFIX" \
          --arg reaper "$REAPER_TAG" \
          --arg expires "$expires_tag" \
          --arg vpc "$LAB_VULTR_VPC_ID" \
          '{
            region:$region,
            plan:$plan,
            os_id:$os_id,
            label:$name,
            hostname:$name,
            sshkey_id:[$key],
            backups:"disabled",
            enable_ipv6:false,
            activation_email:false,
            tags:[$tag, $run, $reaper, $expires]
          } + (if $vpc == "" then {} else {attach_vpc:[$vpc]} end)')
        vultr_api POST /instances "$vultr_body" >/dev/null
        ;;
    esac
  done
  if [[ "$LAB_PROVIDER" == digitalocean || "$LAB_PROVIDER" == vultr ]]; then
    local deadline=$((SECONDS + 600))
    while ((SECONDS < deadline)); do
      refresh_inventory
      if [[ "$LAB_PROVIDER" == digitalocean ]]; then
        ready=$(jq '[.[] | select(
          .status == "active" and (.ipv4 // "") != "")] | length' \
          "$INVENTORY")
      else
        ready=$(jq '[.[] | select(
          .status == "active" and .server_status == "ok" and
          (.ipv4 // "") != "" and .ipv4 != "0.0.0.0")] | length' \
          "$INVENTORY")
      fi
      if [[ "$ready" -eq "$desired_nodes" ]]; then
        break
      fi
      sleep 5
    done
  else
    refresh_inventory
  fi
  if [[ "$(jq 'length' "$INVENTORY")" -ne "$desired_nodes" ]]; then
    echo "expected $desired_nodes fleet VMs" >&2
    exit 1
  fi
  if [[ "$LAB_PROVIDER" == digitalocean ]] &&
     ! jq -e 'all(.[]; .status == "active" and (.ipv4 // "") != "")' \
       "$INVENTORY" >/dev/null; then
    echo "DigitalOcean fleet did not become active within 600 seconds" >&2
    exit 1
  fi
  if [[ "$LAB_PROVIDER" == vultr ]] &&
     ! jq -e 'all(.[]; .status == "active" and .server_status == "ok" and
       (.ipv4 // "") != "" and .ipv4 != "0.0.0.0")' \
       "$INVENTORY" >/dev/null; then
    echo "Vultr fleet did not become active within 600 seconds" >&2
    exit 1
  fi
  if [[ "$LAB_PROVIDER" == vultr ]]; then
    renew_lease
  fi
  echo "inventory=$INVENTORY"
}

provision() {
  provision_to "$LAB_NODE_COUNT"
}

provision_step() {
  local reuse_storage=0
  if (($# < 1 || $# > 2)) ||
    [[ "${2:-}" != "" && "${2:-}" != --reuse-storage ]]; then
    echo "usage: ./fleet.sh provision-step COUNT [--reuse-storage]" >&2
    return 2
  fi
  if [[ "${2:-}" == --reuse-storage ]]; then
    reuse_storage=1
  fi
  provision_to "$1" "$reuse_storage"
}

wait_node_ssh() {
  local node=$1 deadline
  deadline=$((SECONDS + ${LAB_SSH_READY_SECONDS:-300}))
  until ssh "${SSH_OPTS[@]}" "$(target "$node")" true 2>/dev/null; do
    if ((SECONDS >= deadline)); then
      echo "$node SSH did not become ready" >&2
      return 1
    fi
    echo "waiting for $node SSH" >&2
    sleep "${LAB_SSH_READY_RETRY_SECONDS:-5}"
  done
}

setup_node() {
  local node=$1
  echo "setting up $node"
  wait_node_ssh "$node"
  ssh "${SSH_OPTS[@]}" "$(target "$node")" \
    "bash -s -- '$LAB_OVERLAY'" <<'REMOTE'
set -euo pipefail
# A package upgrade may otherwise restart celld in the middle of a paid run.
# Mask future timers first, then let any upgrade already in flight finish
# normally before taking apt's lock.
sudo systemctl mask --now apt-daily.timer apt-daily-upgrade.timer >/dev/null
printf '%s\n' \
  'APT::Periodic::Enable "0";' \
  'APT::Periodic::Update-Package-Lists "0";' \
  'APT::Periodic::Unattended-Upgrade "0";' \
  | sudo tee /etc/apt/apt.conf.d/20auto-upgrades >/dev/null
deadline=$((SECONDS + 300))
while sudo systemctl is-active --quiet apt-daily.service ||
  sudo systemctl is-active --quiet apt-daily-upgrade.service; do
  if ((SECONDS >= deadline)); then
    echo "timed out waiting for automatic apt work to finish" >&2
    exit 1
  fi
  sleep 1
done
sudo apt-get -o DPkg::Lock::Timeout=300 update -qq
packages=(ca-certificates curl dnsutils iptables jq procps sysstat zstd)
if ! command -v docker >/dev/null 2>&1; then
  packages+=(docker.io)
fi
sudo DEBIAN_FRONTEND=noninteractive \
  apt-get -o DPkg::Lock::Timeout=300 install -y -qq "${packages[@]}"
if ! id celld >/dev/null 2>&1; then
  sudo useradd --system --home-dir /var/lib/celld --create-home \
    --shell /usr/sbin/nologin celld
fi
sudo install -d -o root -g root -m 755 /opt/cells-lab /opt/cells-lab/releases
sudo install -d -o celld -g celld -m 750 /var/lib/celld
if [[ "${1:-tailscale}" == tailscale ]] &&
  ! command -v tailscale >/dev/null 2>&1; then
  curl -fsSL https://tailscale.com/install.sh | sh
fi
# Keep the OS resolver as Tailscale's upstream across reboot. If Tailscale
# replaces /etc/resolv.conf directly, its next boot can discover only its own
# 100.100.100.100 stub and return SERVFAIL for public names.
resolver_dns=$(awk '
  $1 == "nameserver" &&
  $2 != "127.0.0.1" && $2 != "127.0.0.53" && $2 != "100.100.100.100" {
    printf "%s ", $2
  }
' /etc/resolv.conf)
resolver_dns=${resolver_dns% }
if [[ -z "$resolver_dns" ]]; then
  resolver_dns="1.1.1.1 8.8.8.8"
fi
sudo install -d -o root -g root -m 755 /etc/systemd/resolved.conf.d
printf '[Resolve]\nFallbackDNS=%s\n' "$resolver_dns" |
  sudo tee /etc/systemd/resolved.conf.d/cells-release-lab.conf >/dev/null
sudo systemctl unmask systemd-resolved
sudo systemctl enable --now systemd-resolved
sudo systemctl restart systemd-resolved
sudo ln -sfn /run/systemd/resolve/stub-resolv.conf /etc/resolv.conf
if [[ "${1:-tailscale}" == tailscale ]]; then
  sudo systemctl enable --now tailscaled
fi
sudo systemctl enable --now docker
REMOTE
}

setup_nodes() {
  local node pid failed=0
  local -a pids=()
  for node in "${ALL_NODES[@]}"; do
    setup_node "$node" &
    pids+=("$!")
  done
  for pid in "${pids[@]}"; do
    if ! wait "$pid"; then
      failed=1
    fi
  done
  if ((failed)); then
    echo "one or more node setups failed" >&2
    return 1
  fi
}

overlay() {
  if [[ "$LAB_OVERLAY" == vpc ]]; then
    echo "LAB_OVERLAY=vpc: nothing to authenticate; run ./fleet.sh overlay-status"
    return 0
  fi
  local node status backend auth_url up_output
  for node in "${ALL_NODES[@]}"; do
    echo "=== $node ==="
    up_output=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo tailscale up --reset --hostname '$node' --accept-dns=false --timeout=2s" \
      2>&1 || true)
    auth_url=""
    for _ in 1 2 3 4 5; do
      status=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" 'tailscale status --json')
      backend=$(jq -r '.BackendState' <<<"$status")
      auth_url=$(jq -r '.AuthURL // empty' <<<"$status")
      if [[ "$backend" != NeedsLogin || -n "$auth_url" ]]; then
        break
      fi
      sleep 1
    done
    if [[ "$backend" == NeedsLogin ]]; then
      if [[ -z "$auth_url" ]]; then
        auth_url=$(awk '/https:\/\/login\.tailscale\.com\/a\// { print $1; exit }' \
          <<<"$up_output")
      fi
      if [[ -z "$auth_url" ]]; then
        echo "could not obtain a Tailscale login URL for $node" >&2
        exit 1
      fi
      echo "authenticate $node: $auth_url"
    else
      echo "$node: $backend"
    fi
  done
  echo "Open each printed login URL, then run: ./fleet.sh overlay-status"
}

overlay_status() {
  local node status dns ip
  mkdir -p "$STATE"
  if [[ "$LAB_OVERLAY" == vpc ]]; then
    # The provider's private addresses are the overlay: same overlay.json
    # shape, so configure() and every downstream consumer are unchanged.
    refresh_inventory
    jq '[.[] | select((.private_ipv4 // "") != "") |
        {node:.vm_name, dns:"", ip:.private_ipv4}]' \
      "$INVENTORY" >"$STATE/overlay.json"
    local expected got
    expected=${#ALL_NODES[@]}
    got=$(jq 'length' "$STATE/overlay.json")
    if [[ "$got" != "$expected" ]]; then
      echo "only $got of $expected nodes have a VPC address" >&2
      exit 1
    fi
    jq -c '.[]' "$STATE/overlay.json"
    return 0
  fi
  : >"$STATE/overlay.jsonl"
  for node in "${ALL_NODES[@]}"; do
    status=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" 'tailscale status --json')
    if [[ "$(jq -r '.BackendState' <<<"$status")" != Running ]]; then
      echo "$node is not connected to Tailscale" >&2
      exit 1
    fi
    dns=$(jq -er '.Self.DNSName | rtrimstr(".")' <<<"$status")
    ip=$(jq -er '.Self.TailscaleIPs[0]' <<<"$status")
    jq -cn --arg node "$node" --arg dns "$dns" --arg ip "$ip" \
      '{node:$node,dns:$dns,ip:$ip}' | tee -a "$STATE/overlay.jsonl"
  done
  jq -s '.' "$STATE/overlay.jsonl" >"$STATE/overlay.json"
  rm "$STATE/overlay.jsonl"
}

upload() {
  local artifact_dir=${1:-}
  local commit component node remote_dir expected actual
  cd "$REPO"
  if [[ -z "$artifact_dir" ]]; then
    if [[ ! -f "$PREREGISTRATION" ]]; then
      echo "missing $STATE/preregister.json" >&2
      exit 1
    fi
    commit=$(jq -er '.candidate_commit' "$STATE/preregister.json")
    artifact_dir="$STATE/artifacts/$commit"
  fi
  if [[ ! -f "$artifact_dir/inventory.json" ]]; then
    echo "missing artifact inventory: $artifact_dir/inventory.json" >&2
    exit 1
  fi
  commit=$(jq -er '.candidate_commit' "$artifact_dir/inventory.json")
  if [[ ! "$commit" =~ ^[0-9a-f]{40}$ ]] ||
     ! git cat-file -e "$commit:celld/crates/celld/Cargo.toml"; then
    echo "artifact candidate is not a local celld source commit: $commit" >&2
    exit 1
  fi
  if [[ -f "$STATE/preregister.json" ]]; then
    local preregistered_commit
    preregistered_commit=$(jq -er '.candidate_commit' "$STATE/preregister.json")
    if [[ "$preregistered_commit" != "$commit" ]]; then
      echo "artifact candidate $commit does not match preregistered candidate $preregistered_commit" >&2
      exit 1
    fi
  fi

  for node in "${ALL_NODES[@]}"; do
    echo "uploading runtime pair to $node"
    remote_dir="/opt/cells-lab/releases/$commit"
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo install -d -o root -g root -m 755 '$remote_dir'"
    for component in celld; do
      expected=$(jq -r ".$component.binary_sha256" "$artifact_dir/inventory.json")
      actual=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "sha256sum '$remote_dir/$component' 2>/dev/null | cut -d' ' -f1" || true)
      if [[ "$actual" != "$expected" ]]; then
        scp "${SSH_OPTS[@]}" -q "$artifact_dir/$component" \
          "$(target "$node"):/tmp/$component-$commit"
        ssh "${SSH_OPTS[@]}" "$(target "$node")" \
          "sudo install -o root -g root -m 755 '/tmp/$component-$commit' '$remote_dir/$component' &&
           rm -f '/tmp/$component-$commit'"
      fi
      actual=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "sha256sum '$remote_dir/$component' | cut -d' ' -f1")
      if [[ "$actual" != "$expected" ]]; then
        echo "$node $component checksum mismatch" >&2
        exit 1
      fi
    done
    scp "${SSH_OPTS[@]}" -q "$artifact_dir/inventory.json" \
      "$(target "$node"):/tmp/cells-inventory-$commit.json"
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo install -o root -g root -m 644 '/tmp/cells-inventory-$commit.json' '$remote_dir/inventory.json' &&
       rm -f '/tmp/cells-inventory-$commit.json' &&
       sudo ln -sfn '$remote_dir/celld' /usr/local/bin/celld"
  done

  echo "uploading exact fixture sources and esbuild to ${LOADED_NODES[0]}"
  git archive --format=tar "$commit" \
    tests/p0/perf/density tests/lab/chatroom |
    ssh "${SSH_OPTS[@]}" "$(target "${LOADED_NODES[0]}")" \
      "if ! command -v npm >/dev/null 2>&1; then
         sudo apt-get update -qq &&
         sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq nodejs npm
       fi &&
       sudo install -d -o root -g root -m 755 '/opt/cells-lab/source/$commit' &&
       sudo tar -xf - -C '/opt/cells-lab/source/$commit' &&
       sudo npm install --global --prefix /opt/cells-lab 'esbuild@$LAB_ESBUILD_VERSION' >/dev/null"
  {
    printf 'LAB_RUNTIME_CANDIDATE_COMMIT=%q\n' "$commit"
    printf 'LAB_RUNTIME_MODE=%q\n' gated-binaries
  } >"$STATE/runtime-image.env"
  echo "installed gated runtime pair for $commit; run configure before starting"
}

upload_celld() {
  local file=${1:-}
  local commit=${2:-}
  local node remote_dir expected actual
  if [[ ! -f "$file" || ! -x "$file" ]]; then
    echo "upload-celld requires an executable celld file" >&2
    exit 2
  fi
  if [[ ! "$commit" =~ ^[0-9a-f]{40}$ ]]; then
    echo "upload-celld commit must be a full lowercase Git SHA" >&2
    exit 2
  fi
  file=$(cd "$(dirname "$file")" && pwd)/$(basename "$file")
  expected=$(shasum -a 256 "$file" | cut -d' ' -f1)
  for node in "${ALL_NODES[@]}"; do
    echo "uploading fast-loop celld to $node"
    remote_dir="/opt/cells-lab/dev/$commit"
    scp "${SSH_OPTS[@]}" -q "$file" "$(target "$node"):/tmp/celld-$commit"
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo install -d -o root -g root -m 755 '$remote_dir' &&
       sudo install -o root -g root -m 755 '/tmp/celld-$commit' '$remote_dir/celld' &&
       rm -f '/tmp/celld-$commit' &&
       sudo ln -sfn '$remote_dir/celld' /usr/local/bin/celld"
    actual=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sha256sum '$remote_dir/celld' | cut -d' ' -f1")
    if [[ "$actual" != "$expected" ]]; then
      echo "$node celld checksum mismatch" >&2
      exit 1
    fi
  done
  echo "installing esbuild on ${LOADED_NODES[0]} for fixture deployment"
  ssh "${SSH_OPTS[@]}" "$(target "${LOADED_NODES[0]}")" \
    "if ! command -v npm >/dev/null 2>&1; then
       sudo apt-get update -qq &&
       sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq nodejs npm
     fi &&
     sudo npm install --global --prefix /opt/cells-lab 'esbuild@$LAB_ESBUILD_VERSION' >/dev/null"
  # Staging a native binary must clear any image left by an earlier Docker
  # run. configure sources this file and picks the Docker ExecStart whenever
  # LAB_RUNTIME_IMAGE is set, so a stale value silently runs the wrong
  # runtime — and it fails as a restart loop pulling an image that does not
  # exist, not as an error from this command.
  {
    printf 'LAB_RUNTIME_CANDIDATE_COMMIT=%q\n' "$commit"
    printf 'LAB_RUNTIME_MODE=%q\n' ungated-native
  } >"$STATE/runtime-image.env"
  echo "installed ungated celld $commit ($expected); run the full release gate before publication"
}

upload_image() {
  local file=${1:-}
  local image=${2:-}
  local commit=${3:-}
  local expected node pid failed=0
  local -a pids=()
  if [[ ! -f "$file" ]]; then
    echo "upload-image requires a zstd-compressed Docker archive" >&2
    exit 2
  fi
  if [[ ! "$image" =~ ^celld-release-lab:[0-9a-f]{40}$ ]]; then
    echo "upload-image image must be celld-release-lab:<full Git SHA>" >&2
    exit 2
  fi
  if [[ ! "$commit" =~ ^[0-9a-f]{40}$ || "$image" != "celld-release-lab:$commit" ]]; then
    echo "upload-image commit must match the image tag" >&2
    exit 2
  fi
  file=$(cd "$(dirname "$file")" && pwd)/$(basename "$file")
  expected=$(shasum -a 256 "$file" | cut -d' ' -f1)
  for node in "${ALL_NODES[@]}"; do
    (
      # Keep only the installed rollback point and the candidate about to be
      # loaded. Repeated 545 MB images plus extracted runtime triples filled
      # the lab's 10 GB root disks before the ninth hill-climb iteration.
      ssh "${SSH_OPTS[@]}" "$(target "$node")" "bash -s -- '$image'" <<'REMOTE'
set -euo pipefail
wanted_image=$1
wanted_commit=${wanted_image#celld-release-lab:}
installed_celld=$(readlink -f /usr/local/bin/celld 2>/dev/null || true)
installed_commit=
if [[ "$installed_celld" =~ ^/opt/cells-lab/dev/([0-9a-f]{40})/celld$ ]]; then
  installed_commit=${BASH_REMATCH[1]}
fi
while IFS= read -r candidate_image; do
  [[ -n "$candidate_image" ]] || continue
  candidate_commit=${candidate_image#celld-release-lab:}
  if [[ "$candidate_commit" != "$wanted_commit" &&
        "$candidate_commit" != "$installed_commit" ]]; then
    # Best-effort: a candidate still referenced by the running container
    # cannot be removed, and that must not abort the upload. The free-space
    # guard below is what actually enforces the bound.
    sudo docker image rm "$candidate_image" >/dev/null 2>&1 || true
  fi
done < <(sudo docker images --format '{{.Repository}}:{{.Tag}}' |
  grep '^celld-release-lab:[0-9a-f]\{40\}$' || true)
for root in /opt/cells-lab/dev /opt/cells-lab/source; do
  [[ -d "$root" ]] || continue
  for candidate_dir in "$root"/*; do
    [[ -d "$candidate_dir" ]] || continue
    candidate_commit=${candidate_dir##*/}
    [[ "$candidate_commit" =~ ^[0-9a-f]{40}$ ]] || continue
    if [[ "$candidate_commit" != "$wanted_commit" &&
          "$candidate_commit" != "$installed_commit" ]]; then
      sudo rm -rf -- "$candidate_dir"
    fi
  done
done
available=$(df --output=avail -B1 / | tail -1 | tr -d ' ')
if ((available < 1073741824)); then
  echo "less than 1 GiB free after bounded candidate cleanup" >&2
  df -h / >&2
  exit 1
fi
REMOTE
      remote_revision=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "sudo docker image inspect --format '{{ index .Config.Labels \"org.opencontainers.image.revision\" }}' '$image' 2>/dev/null" || true)
      if [[ "$remote_revision" != "$commit" ]]; then
        echo "uploading $image to $node"
        scp "${SSH_OPTS[@]}" -q "$file" "$(target "$node"):/tmp/celld-image-$commit.tar.zst"
      else
        echo "reusing $image on $node"
      fi
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "bash -s -- '$image' '$commit' '$expected' '$LAB_ESBUILD_VERSION'" <<'REMOTE'
set -euo pipefail
image=$1
commit=$2
expected=$3
esbuild_version=$4
archive="/tmp/celld-image-$commit.tar.zst"
revision=$(sudo docker image inspect \
  --format '{{ index .Config.Labels "org.opencontainers.image.revision" }}' \
  "$image" 2>/dev/null || true)
if [[ "$revision" != "$commit" ]]; then
  actual=$(sha256sum "$archive" | cut -d' ' -f1)
  test "$actual" = "$expected"
  zstd -dc "$archive" | sudo docker image load >/dev/null
  rm -f "$archive"
fi
revision=$(sudo docker image inspect \
  --format '{{ index .Config.Labels "org.opencontainers.image.revision" }}' \
  "$image")
test "$revision" = "$commit"
container=$(sudo docker create "$image")
trap 'sudo docker rm -f "$container" >/dev/null 2>&1 || true' EXIT
sudo rm -f "/tmp/celld-$commit" "/tmp/esbuild-$commit"
sudo docker cp "$container:/usr/local/bin/celld" "/tmp/celld-$commit"
remote_dir="/opt/cells-lab/dev/$commit"
sudo install -d -o root -g root -m 755 "$remote_dir"
sudo install -o root -g root -m 755 "/tmp/celld-$commit" "$remote_dir/celld"
sudo install -d -o root -g root -m 755 /opt/cells-lab/bin
sudo ln -sfn "$remote_dir/celld" /usr/local/bin/celld
# The public image stopped bundling esbuild (377ba9be), so fall back to
# the pinned npm install the gated upload path already uses.
if sudo docker cp "$container:/usr/local/bin/esbuild" \
  "/tmp/esbuild-$commit" 2>/dev/null; then
  sudo install -o root -g root -m 755 "/tmp/esbuild-$commit" "$remote_dir/esbuild"
  sudo ln -sfn "$remote_dir/esbuild" /opt/cells-lab/bin/esbuild
else
  if ! command -v npm >/dev/null 2>&1; then
    sudo apt-get -o DPkg::Lock::Timeout=300 update -qq
    sudo DEBIAN_FRONTEND=noninteractive \
      apt-get -o DPkg::Lock::Timeout=300 install -y -qq nodejs npm
  fi
  sudo npm install --global --prefix /opt/cells-lab \
    "esbuild@$esbuild_version" >/dev/null
fi
sudo rm -f "/tmp/celld-$commit" "/tmp/esbuild-$commit"
REMOTE
    ) &
    pids+=("$!")
  done
  for pid in "${pids[@]}"; do
    if ! wait "$pid"; then
      failed=1
    fi
  done
  if ((failed)); then
    echo "one or more image uploads failed" >&2
    exit 1
  fi
  echo "uploading exact fixture sources to ${LOADED_NODES[0]}"
  git -C "$REPO" archive --format=tar "$commit" \
    tests/p0/perf/density tests/lab/chatroom |
    ssh "${SSH_OPTS[@]}" "$(target "${LOADED_NODES[0]}")" \
      "sudo install -d -o root -g root -m 755 '/opt/cells-lab/source/$commit' &&
       sudo tar -xf - -C '/opt/cells-lab/source/$commit'"
  {
    printf 'LAB_RUNTIME_IMAGE=%q\n' "$image"
    printf 'LAB_RUNTIME_CANDIDATE_COMMIT=%q\n' "$commit"
    printf 'LAB_RUNTIME_IMAGE_REVISION=%q\n' "$commit"
    printf 'LAB_RUNTIME_MODE=%q\n' ungated-fast-loop
  } >"$STATE/runtime-image.env"
  echo "installed ungated image $image ($expected); run configure before starting"
}

pull_image() {
  local image=${1:-}
  local revision=${2:-}
  local source_commit=${3:-}
  local version node pid failed=0
  local -a pids=()
  if [[ ! "$image" =~ ^ghcr\.io/denoland/celld@sha256:[0-9a-f]{64}$ ]]; then
    echo "pull-image requires an immutable ghcr.io/denoland/celld digest" >&2
    exit 2
  fi
  if [[ ! "$revision" =~ ^[0-9a-f]{40}$ ]]; then
    echo "pull-image REVISION must be the full public commit SHA" >&2
    exit 2
  fi
  if [[ ! "$source_commit" =~ ^[0-9a-f]{40}$ ]] ||
     ! git -C "$REPO" cat-file -e "$source_commit:celld/crates/celld/Cargo.toml"; then
    echo "pull-image SOURCE_COMMIT must be a local monorepo commit" >&2
    exit 2
  fi
  version=$(git -C "$REPO" show "$source_commit:celld/crates/celld/Cargo.toml" |
    sed -n 's/^version = "\(.*\)"$/\1/p' | head -1)
  : "${version:?could not resolve source package version}"
  for node in "${ALL_NODES[@]}"; do
    (
      echo "pulling $image on $node"
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "bash -s -- '$image' '$revision' '$source_commit' '$version'" <<'REMOTE'
set -euo pipefail
image=$1
revision=$2
source_commit=$3
version=$4
sudo docker pull "$image" >/dev/null
actual_revision=$(sudo docker image inspect \
  --format '{{ index .Config.Labels "org.opencontainers.image.revision" }}' \
  "$image")
actual_version=$(sudo docker image inspect \
  --format '{{ index .Config.Labels "org.opencontainers.image.version" }}' \
  "$image")
test "$actual_revision" = "$revision"
test "$actual_version" = "$version"
container=$(sudo docker create "$image")
trap 'sudo docker rm -f "$container" >/dev/null 2>&1 || true' EXIT
sudo rm -f \
  "/tmp/celld-$source_commit" \
  "/tmp/esbuild-$source_commit"
sudo docker cp "$container:/usr/local/bin/celld" "/tmp/celld-$source_commit"
sudo docker cp "$container:/usr/local/bin/esbuild" "/tmp/esbuild-$source_commit"
remote_dir="/opt/cells-lab/dev/$source_commit"
sudo install -d -o root -g root -m 755 "$remote_dir"
sudo install -o root -g root -m 755 \
  "/tmp/celld-$source_commit" "$remote_dir/celld"
sudo install -o root -g root -m 755 \
  "/tmp/esbuild-$source_commit" "$remote_dir/esbuild"
sudo install -d -o root -g root -m 755 /opt/cells-lab/bin
sudo ln -sfn "$remote_dir/celld" /usr/local/bin/celld
sudo ln -sfn "$remote_dir/esbuild" /opt/cells-lab/bin/esbuild
sudo rm -f \
  "/tmp/celld-$source_commit" \
  "/tmp/esbuild-$source_commit"
REMOTE
    ) &
    pids+=("$!")
  done
  for pid in "${pids[@]}"; do
    if ! wait "$pid"; then
      failed=1
    fi
  done
  if ((failed)); then
    echo "one or more immutable image pulls failed" >&2
    exit 1
  fi
  echo "uploading exact fixture sources to ${LOADED_NODES[0]}"
  git -C "$REPO" archive --format=tar "$source_commit" \
    tests/p0/perf/density tests/lab/chatroom |
    ssh "${SSH_OPTS[@]}" "$(target "${LOADED_NODES[0]}")" \
      "sudo install -d -o root -g root -m 755 '/opt/cells-lab/source/$source_commit' &&
       sudo tar -xf - -C '/opt/cells-lab/source/$source_commit'"
  local component_hashes
  component_hashes=$(ssh "${SSH_OPTS[@]}" "$(target "${LOADED_NODES[0]}")" \
    'sha256sum /usr/local/bin/celld /opt/cells-lab/bin/esbuild')
  local artifact_dir="$STATE/ghcr-artifacts/$source_commit"
  mkdir -p "$artifact_dir"
  jq -n \
    --arg source_commit "$source_commit" \
    --arg public_revision "$revision" \
    --arg version "$version" \
    --arg image "$image" \
    --arg celld_sha256 "$(awk '$2 == "/usr/local/bin/celld" { print $1 }' \
      <<<"$component_hashes")" \
    --arg esbuild_sha256 "$(awk '$2 == "/opt/cells-lab/bin/esbuild" { print $1 }' \
      <<<"$component_hashes")" \
    --arg installed_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    '{
      schema:1,
      mode:"gated-ghcr",
      candidate_commit:$source_commit,
      public_revision:$public_revision,
      celld_version:$version,
      installed_at:$installed_at,
      image:{reference:$image},
      components:{
        celld:{sha256:$celld_sha256},
        esbuild:{sha256:$esbuild_sha256}
      }
    }' >"$artifact_dir/inventory.json"
  {
    printf 'LAB_RUNTIME_IMAGE=%q\n' "$image"
    printf 'LAB_RUNTIME_CANDIDATE_COMMIT=%q\n' "$source_commit"
    printf 'LAB_RUNTIME_IMAGE_REVISION=%q\n' "$revision"
    printf 'LAB_RUNTIME_MODE=%q\n' gated-ghcr
  } >"$STATE/runtime-image.env"
  echo "installed gated image $image; run configure before starting"
}

install_egress_deny() {
  local node=$1
  ssh "${SSH_OPTS[@]}" "$(target "$node")" 'bash -s' <<'REMOTE'
set -euo pipefail
marker="# cells-release-lab celld.dev deny"
if ! grep -Fq "$marker" /etc/hosts; then
  printf '%s\n' "$marker" '127.0.0.2 celld.dev' '::2 celld.dev' |
    sudo tee -a /etc/hosts >/dev/null
fi
uid=$(id -u celld)
sudo iptables -C OUTPUT -m owner --uid-owner "$uid" -d 127.0.0.2 \
  -m comment --comment cells-release-lab-celld-dev -j REJECT 2>/dev/null ||
  sudo iptables -A OUTPUT -m owner --uid-owner "$uid" -d 127.0.0.2 \
    -m comment --comment cells-release-lab-celld-dev -j REJECT
sudo ip6tables -C OUTPUT -m owner --uid-owner "$uid" -d ::2 \
  -m comment --comment cells-release-lab-celld-dev -j REJECT 2>/dev/null ||
  sudo ip6tables -A OUTPUT -m owner --uid-owner "$uid" -d ::2 \
    -m comment --comment cells-release-lab-celld-dev -j REJECT
REMOTE
}

configure() {
  if [[ ! -f "$CREDENTIALS" ]]; then
    echo "missing $CREDENTIALS; run ./mint-r2-credentials.sh" >&2
    exit 1
  fi
  if [[ ! -f "$STATE/overlay.json" ]]; then
    echo "missing overlay inventory; run ./fleet.sh overlay-status" >&2
    exit 1
  fi
  local runtime_image=
  if [[ -f "$STATE/runtime-image.env" ]]; then
    # shellcheck disable=SC1090
    source "$STATE/runtime-image.env"
    runtime_image=${LAB_RUNTIME_IMAGE:-}
  fi
  local node advertise pressure exec_start exec_start_pre exec_stop service_user container_uid container_gid
  local loaded loaded_node
  for node in "${ALL_NODES[@]}"; do
    loaded=0
    for loaded_node in "${LOADED_NODES[@]}"; do
      if [[ "$node" == "$loaded_node" ]]; then
        loaded=1
        break
      fi
    done
    advertise=$(jq -er --arg node "$node" '.[] | select(.node == $node) | .ip' \
      "$STATE/overlay.json")
    echo "configuring $node ($advertise)"
    {
      if ((loaded)); then (
        set -a
        # shellcheck disable=SC1090
        source "$CREDENTIALS"
        set +a
        for credential_name in \
          AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN AWS_REGION AWS_EC2_METADATA_DISABLED; do
          credential_value=${!credential_name:-}
          if [[ "$credential_value" == *$'\n'* ]]; then
            echo "$credential_name must not contain a newline" >&2
            exit 1
          fi
          if [[ -n "$credential_value" ]]; then
            printf '%s=%s\n' "$credential_name" "$credential_value"
          fi
        done
      ); fi
      printf '%s\n' \
        "CELLD_CLOUD=0" \
        "CELLD_NODE=$node" \
        "CELLD_WATCH=/var/lib/celld/sessions/celld-1" \
        "TMPDIR=/var/lib/celld/sessions" \
        "CELLD_TTL_MS=$LAB_TTL_MS" \
        "CELLD_IDLE_EVICT_S=$LAB_IDLE_EVICT_S" \
        "CELLD_ALARM_RESIDENT_MS=$LAB_ALARM_RESIDENT_MS" \
        "CELLD_ACTIVATIONS=$LAB_ACTIVATIONS" \
        "CELLD_EVICTIONS=$LAB_EVICTIONS" \
        "CELLD_PRESSURE_OWNERSHIP=$LAB_PRESSURE_OWNERSHIP" \
        "RUST_LOG=info,timing=debug"
      if [[ -n "${LAB_MAX_RESIDENT_CELLS:-}" ]]; then
        printf '%s\n' "CELLD_MAX_RESIDENT_CELLS=$LAB_MAX_RESIDENT_CELLS"
      fi
      # The log-tier durability posture (fleet | bucket). Unset keeps the
      # binary's default (bucket).
      if [[ -n "${LAB_DURABILITY:-}" ]]; then
        printf '%s\n' "CELLD_DURABILITY=$LAB_DURABILITY"
      fi
      # Bundle the paced tiering (one PUT per node-flush).
      if [[ -n "${LAB_LOG_BUNDLE:-}" ]]; then
        printf '%s\n' "CELLD_LOG_BUNDLE=$LAB_LOG_BUNDLE"
      fi
      # The flush dial (ms between bundle PUTs); E3 sweeps it.
      if [[ -n "${LAB_LOG_FLUSH_MS:-}" ]]; then
        printf '%s\n' "CELLD_LOG_FLUSH_MS=$LAB_LOG_FLUSH_MS"
      fi
      # Telemetry: wide events as Parquet into the fleet bucket, sampled
      # so the instrument never becomes the workload.
      if [[ "$LAB_OTEL" == 1 ]]; then
        printf '%s\n' \
          "CELLD_OTEL=1" \
          "OTEL_TRACES_SAMPLER=traceidratio" \
          "OTEL_TRACES_SAMPLER_ARG=${LAB_OTEL_SAMPLE:-0.01}"
      fi
      # RSS shedding defaults on in the engine (80% of memory); a run sets
      # LAB_MAX_RSS_MB to pin the ceiling, or 0 for a shedding-off baseline.
      if [[ -n "${LAB_MAX_RSS_MB:-}" ]]; then
        printf '%s\n' "CELLD_MAX_RSS_MB=$LAB_MAX_RSS_MB"
      fi
      # LTX compaction is on by default. A canary setting disables it on every
      # other node, so an experiment still has one writer and many readers.
      compact=$LAB_LTX_COMPACTION
      if [[ -n "${LAB_LTX_COMPACTION_CANARY:-}" &&
        "$node" != "$LAB_LTX_COMPACTION_CANARY" ]]; then
        compact=0
      fi
      printf '%s\n' "CELLD_LTX_COMPACTION=$compact"
      if [[ "$compact" == 1 ]]; then
        if [[ -n "${LAB_LTX_COMPACTION_MIN_TXIDS:-}" ]]; then
          printf '%s\n' \
            "CELLD_LTX_COMPACTION_MIN_TXIDS=$LAB_LTX_COMPACTION_MIN_TXIDS"
        fi
        if [[ -n "${LAB_LTX_COMPACTIONS:-}" ]]; then
          printf '%s\n' "CELLD_LTX_COMPACTIONS=$LAB_LTX_COMPACTIONS"
        fi
      fi
    } | ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      'sudo install -o celld -g celld -m 600 /dev/stdin /etc/cells-release-lab.env'

    policy=
    if [[ -n "${LAB_MAX_RESIDENT_CELLS:-}" ]]; then
      policy=" resident-cap=$LAB_MAX_RESIDENT_CELLS"
    fi
    if [[ -n "${LAB_MAX_RSS_MB:-}" ]]; then
      policy+=" rss-max-mb=$LAB_MAX_RSS_MB"
    fi
    if [[ -n "$runtime_image" ]]; then
      container_uid=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" 'id -u celld')
      container_gid=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" 'id -g celld')
      service_user=root
      exec_start_pre="ExecStartPre=-/usr/bin/docker rm -f celld"
      exec_start="ExecStart=/usr/bin/docker run --rm --name celld --network host --user $container_uid:$container_gid --env-file /etc/cells-release-lab.env --volume /var/lib/celld:/var/lib/celld $runtime_image --bucket s3://$LAB_BUCKET --endpoint $LAB_ENDPOINT --region $LAB_R2_REGION --listen 0.0.0.0:$LAB_PORT --internal-listen $advertise:$LAB_INTERNAL_PORT --advertise $advertise:$LAB_INTERNAL_PORT"
      exec_stop="ExecStop=-/usr/bin/docker stop --time 30 celld"
    else
      service_user=celld
      exec_start_pre=
      exec_start="ExecStart=/usr/local/bin/celld --bucket s3://$LAB_BUCKET --endpoint $LAB_ENDPOINT --region $LAB_R2_REGION --listen 0.0.0.0:$LAB_PORT --internal-listen $advertise:$LAB_INTERNAL_PORT --advertise $advertise:$LAB_INTERNAL_PORT"
      exec_stop=
    fi

    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo tee /etc/systemd/system/celld.service >/dev/null" <<UNIT
[Unit]
Description=Cells standalone release lab
After=network-online.target tailscaled.service docker.service
Wants=network-online.target tailscaled.service docker.service

[Service]
Type=simple
User=$service_user
Group=celld
EnvironmentFile=/etc/cells-release-lab.env
$exec_start_pre
$exec_start
$exec_stop
Restart=on-failure
RestartSec=2
TimeoutStopSec=30
LimitNOFILE=1048576
NoNewPrivileges=true
PrivateTmp=true
ProtectHome=true
ProtectSystem=strict
ReadWritePaths=/var/lib/celld

[Install]
WantedBy=multi-user.target
UNIT
    install_egress_deny "$node"
    # The image ships ufw default-deny with only ssh open; Tailscale adds
    # its own allowance, so only VPC mode must open both service ports,
    # and only to the private subnet — the public interface stays shut.
    if [[ "$LAB_OVERLAY" == vpc ]]; then
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "sudo ufw allow proto tcp from $LAB_VPC_CIDR to any port $LAB_PORT >/dev/null && sudo ufw allow proto tcp from $LAB_VPC_CIDR to any port $LAB_INTERNAL_PORT >/dev/null"
    fi
    if ((loaded)); then
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "sudo systemctl daemon-reload; sudo systemctl enable celld >/dev/null"
    else
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "sudo systemctl daemon-reload; sudo systemctl disable celld >/dev/null 2>&1 || true"
    fi
    echo "configured $node$policy"
  done
}

deploy_fixture() {
  local fixture=$1
  local prepare=${2:-}
  local node=${LOADED_NODES[0]}
  local commit remote_source
  commit=$(git -C "$REPO" rev-parse HEAD)
  if [[ -n "$(git -C "$REPO" status --short --untracked-files=no)" ]]; then
    echo "tracked files are dirty; commit the exact fixture before deployment" >&2
    exit 2
  fi
  git -C "$REPO" cat-file -e "$commit:$fixture"
  remote_source="/opt/cells-lab/source/$commit/$fixture"
  ssh "${SSH_OPTS[@]}" "$(target "$node")" \
    "sudo install -d -o \"\$(id -un)\" -g \"\$(id -gn)\" -m 755 '$remote_source'"
  git -C "$REPO" archive "$commit:$fixture" |
    ssh "${SSH_OPTS[@]}" "$(target "$node")" "tar -xf - -C '$remote_source'"
  if [[ -n "$prepare" ]]; then
    if [[ ! "$prepare" =~ ^[A-Z0-9][A-Z0-9._-]*$ ]]; then
      echo "invalid fixture preparation argument: $prepare" >&2
      exit 2
    fi
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "bash '$remote_source/prepare.sh' '$prepare'"
  fi
  run_as_celld "$node" \
    env "PATH=/opt/cells-lab/bin:/usr/local/bin:/usr/bin:/bin" \
    "CELLD_ESBUILD=/opt/cells-lab/bin/esbuild" \
    /usr/local/bin/celld deploy \
    "$remote_source" \
    --bucket "s3://$LAB_BUCKET" \
    --endpoint "$LAB_ENDPOINT" \
    --region "$LAB_R2_REGION"
}

start_nodes() {
  local node
  for node in "$@"; do
    echo "starting $node"
    ssh "${SSH_OPTS[@]}" "$(target "$node")" 'sudo systemctl start celld'
  done
}

restart_loaded() {
  local node t0 t1 t2
  for node in "${LOADED_NODES[@]}"; do
    echo "restarting $node"
    t0=$SECONDS
    # Restart and prove the new process serves, in one connection: the
    # health probe flips only after the replacement acquires its node
    # lease, so the roll stays serial without paying a full fleet
    # diagnose per node. The old per-node wait_ready spent most of the
    # roll re-verifying seventeen idle peers.
    ssh "${SSH_OPTS[@]}" "$(target "$node")" "bash -s" <<REMOTE
set -euo pipefail
sudo systemctl restart celld
for _ in \$(seq 1 300); do
  if curl -fsS --max-time 1 \
    "http://127.0.0.1:${LAB_PORT}/__celld/health" >/dev/null 2>&1; then
    exit 0
  fi
  sleep 0.2
done
echo "celld did not report healthy after restart" >&2
exit 1
REMOTE
    t1=$SECONDS
    # The handoff pacing gate: block while any peer still reports a
    # cold-activation backlog, so one restart's restore burst is absorbed
    # before the next begins -- the 2026-08-09 collapse mode.
    wait_backlog_drained 180
    t2=$SECONDS
    echo "  restart+health=$((t1 - t0))s backlog-gate=$((t2 - t1))s"
  done
  # The full-fleet proof once, at the end: every peer probed, fresh
  # metrics, no backlog. A staged executable does not replace the inode of
  # an already-running process, so this is what stops a rollout silently
  # measuring the old binary.
  wait_ready 180 "${#LOADED_NODES[@]}" >/dev/null
}

# A planned binary or application update replaces the process, not the logical
# node. The preserve shutdown drains requests but keeps owner records and the
# local replica cache. A stable CELLD_NODE lets the replacement resume that
# authority, so a serial update does not turn every warm cell into a fleet-wide
# handoff and does not leave the replacement permanently empty.
mix_driver_inventory() {
  local config=${LAB_FLEETDRV_ENV:-"$STATE/config-fleetdrv.env"} prefix inventory
  [[ -f "$config" ]] || return 1
  prefix=$(
    # shellcheck disable=SC1090
    source "$config"
    printf '%s' "$LAB_PREFIX"
  )
  inventory=${LAB_FLEETDRV_INVENTORY:-"$STATE/fleet-vms-$prefix.json"}
  [[ -f "$inventory" ]] || return 1
  jq -e 'length > 0' "$inventory" >/dev/null || return 1
  printf '%s' "$inventory"
}

# A process can be ready while requests admitted during its gap are still
# failing. Require three fresh, exact ten-second client windows from every
# standing driver. This covers one complete 30-second logical deadline and
# prevents the next process gap from overlapping the prior retry wave.
wait_mix_healthy() {
  local since_us=$1 timeout=$2 inventory deadline now_us name ip raw verdict healthy
  inventory=$(mix_driver_inventory) || {
    echo "  workload gate skipped (no standing driver inventory)"
    return 0
  }
  deadline=$((SECONDS + timeout))
  while ((SECONDS < deadline)); do
    now_us=$(( $(date +%s) * 1000000 ))
    healthy=1
    while IFS=$'\t' read -r name ip; do
      raw=$(ssh "${SSH_OPTS[@]}" "root@$ip" \
        'journalctl -u mix-driver --no-pager -o cat -n 64' 2>/dev/null || true)
      verdict=$(jq -Rsrc --argjson since "$since_us" \
        --argjson fresh "$((now_us - 20000000))" '
        [split("\n")[] | fromjson?
          | select(.event == "mix_window" and .time_unix_us >= $since)]
        | sort_by(.time_unix_us)
        | .[-3:] as $windows
        | {
            count: ($windows | length),
            last_us: ($windows[-1].time_unix_us // 0),
            logical_failed: ([$windows[].logical_failed] | add // 0),
            attempts_failed: ([$windows[].attempts_failed] | add // 0),
            healthy: (($windows | length) >= 3
              and ($windows[-1].time_unix_us // 0) >= $fresh
              and all($windows[]; .logical_failed == 0 and .attempts_failed == 0))
          }
      ' <<<"$raw")
      if [[ "$(jq -r '.healthy' <<<"$verdict")" != true ]]; then
        healthy=0
        printf '  workload waiting: %s windows=%s logical-failed=%s attempts-failed=%s\n' \
          "$name" "$(jq -r '.count' <<<"$verdict")" \
          "$(jq -r '.logical_failed' <<<"$verdict")" \
          "$(jq -r '.attempts_failed' <<<"$verdict")"
      fi
    done < <(jq -r '.[] | [.vm_name, .ipv4] | @tsv' "$inventory")
    if ((healthy == 1)); then
      return 0
    fi
    sleep 2
  done
  echo "client workload did not produce three fresh zero-failure windows within ${timeout}s" >&2
  return 1
}

reload_loaded() {
  local from_node="" only_node="" node advertise output baseline_restoring
  local restore_ceiling step_started_us t0 t1 t2 t3 started=0
  if [[ "${1:-}" == --from ]]; then
    from_node=${2:-}
    shift 2 || true
  elif [[ "${1:-}" == --only ]]; then
    only_node=${2:-}
    shift 2 || true
  fi
  if (($# != 0)); then
    echo "usage: ./fleet.sh reload-loaded [--from NODE | --only NODE]" >&2
    exit 2
  fi
  if [[ -n "$from_node$only_node" ]]; then
    for node in "${LOADED_NODES[@]}"; do
      if [[ "$node" == "${from_node:-$only_node}" ]]; then
        started=1
        break
      fi
    done
    if ((started == 0)); then
      echo "reload target is not a loaded node: ${from_node:-$only_node}" >&2
      exit 2
    fi
    started=0
  fi

  # Establish one authoritative fleet baseline. The old loop repeated this
  # eighteen times before changing anything, although a preserve reload keeps
  # the logical placement stable. A resumed run takes a fresh baseline, so it
  # never trusts state captured before an interrupted rollout.
  output=$(diagnose 2>&1)
  if [[ "$(grep -c '^ok peer ' <<<"$output" || true)" -ne "${#LOADED_NODES[@]}" ]] ||
    grep -Eq 'load_age_ms=unknown|rss_bytes=(0|unknown)|pressured=true' <<<"$output"; then
    echo "cannot establish a healthy pre-reload fleet baseline" >&2
    printf '%s\n' "$output" >&2
    exit 1
  fi
  baseline_restoring=$(fleet_restoring "$output")
  # Continuous demand keeps a small healthy restore population. Compare each
  # replacement with the measured fleet baseline instead of waiting for an
  # exact zero that a busy fleet may never publish.
  restore_ceiling=$((baseline_restoring + 32))

  for node in "${LOADED_NODES[@]}"; do
    if [[ -n "$only_node" && "$node" != "$only_node" ]]; then
      continue
    fi
    if [[ -n "$from_node" && "$started" -eq 0 ]]; then
      if [[ "$node" != "$from_node" ]]; then
        continue
      fi
      started=1
      echo "resuming reload at $node"
    fi
    echo "reloading $node (restore ceiling $restore_ceiling)"
    advertise=$(jq -er --arg node "$node" '.[] | select(.node == $node) | .ip' \
      "$STATE/overlay.json")
    step_started_us=$(( $(date +%s) * 1000000 ))
    t0=$SECONDS
    ssh "${SSH_OPTS[@]}" "$(target "$node")" "bash -s" <<REMOTE
set -euo pipefail
# A predecessor from before the internal-listener split serves /shutdown
# on the public port only; one that postdates it serves it on the internal
# port only. Try internal first, fall back for the one upgrade that
# crosses the split.
curl -fsS --max-time 2 -X POST \
  "http://${advertise}:${LAB_INTERNAL_PORT}/shutdown?handoff=preserve" >/dev/null ||
  curl -fsS --max-time 2 -X POST \
    "http://127.0.0.1:${LAB_PORT}/shutdown?handoff=preserve" >/dev/null
# A predecessor can predate celld's bounded transport drain. Close any
# connections that survived its two-second grace, so one idle or streaming
# HTTP connection cannot consume the complete preserve deadline and discard
# the local-reload certificate. The core still drains durability separately.
sleep 2
if systemctl is-active --quiet celld; then
  sudo ss -K state established "( sport = :${LAB_PORT} )" >/dev/null 2>&1 || true
fi
for _ in \$(seq 1 150); do
  if ! systemctl is-active --quiet celld; then
    break
  fi
  sleep 0.2
done
if systemctl is-active --quiet celld; then
  echo "celld did not exit after the preserve drain" >&2
  exit 1
fi
source /etc/cells-release-lab.env
clean_reload_marker=0
data_dir=\${CELLD_TEST_DATA_DIR:-\${CELLD_WATCH:-}}
if [[ -n "\$data_dir" && -f "\$data_dir/.clean-reload.json" ]]; then
  clean_reload_marker=1
fi
sudo systemctl start celld
for _ in \$(seq 1 300); do
  if curl -fsS --max-time 1 \
    "http://127.0.0.1:${LAB_PORT}/__celld/health" >/dev/null 2>&1; then
    if ((clean_reload_marker == 0)); then
      echo "celld replacement is healthy but the predecessor did not prepare a clean reload" >&2
      exit 1
    fi
    exit 0
  fi
  sleep 0.2
done
echo "celld did not report healthy after reload" >&2
exit 1
REMOTE
    t1=$SECONDS
    wait_reloaded_node "$node" "$restore_ceiling" 180
    t2=$SECONDS
    wait_mix_healthy "$step_started_us" 120
    t3=$SECONDS
    echo "  reload+health=$((t1 - t0))s fleet-gate=$((t2 - t1))s workload-gate=$((t3 - t2))s"
    if [[ -n "$only_node" ]]; then
      break
    fi
  done
}

node_diagnose_line() {
  local node=$1 output=$2 advertise
  advertise=$(jq -er --arg node "$node" '.[] | select(.node == $node) | .ip' \
    "$STATE/overlay.json")
  grep -F " at $advertise:$LAB_INTERNAL_PORT " <<<"$output" | head -n 1 || true
}

load_field() {
  local line=$1 field=$2 value
  value=$(grep -oE "${field}=[0-9]+" <<<"$line" | head -n 1 | cut -d= -f2)
  if [[ ! "$value" =~ ^[0-9]+$ ]]; then
    echo "missing numeric $field in diagnose line: $line" >&2
    exit 1
  fi
  printf '%s\n' "$value"
}

fleet_restoring() {
  local output=$1
  awk '/^ok peer / { for (i = 1; i <= NF; i++) if ($i ~ /^restoring=[0-9]+$/) { split($i, v, "="); total += v[2] } } END { print total + 0 }' <<<"$output"
}

wait_reloaded_node() {
  local node=$1 restore_ceiling=$2 timeout=${3:-180}
  local deadline output="" state line peer_count resident restoring diagnose_ok
  local remaining attempt_timeout ready_samples=0
  deadline=$((SECONDS + timeout))

  # First prove that the replacement is stable and is not adding excessive
  # restore work. Resident count is a cache-warmth observation, not a safety
  # condition: a replacement can serve correctly while its bounded local
  # adoption queue is still filling the cache. Requiring 90% of the old count
  # made healthy loaded reloads wait as long as two minutes per node.
  while ((SECONDS < deadline)); do
    diagnose_ok=0
    if state=$(node_state_load "$node" 2>&1); then
      diagnose_ok=1
    fi
    read -r resident restoring <<<"$state"
    resident=${resident:-0}
    restoring=${restoring:-0}
    if [[ "$diagnose_ok" -eq 1 ]] &&
      [[ "$resident" =~ ^[0-9]+$ ]] &&
      [[ "$restoring" =~ ^[0-9]+$ ]] &&
      ((restoring <= restore_ceiling)); then
      ((ready_samples += 1))
      if ((ready_samples >= 2)); then
        break
      fi
    else
      ready_samples=0
    fi
    sleep 1
  done
  if ((ready_samples < 2)); then
    printf '%s\n' "$state" >&2
    echo "$node did not recover resident warmth within ${timeout}s" >&2
    exit 1
  fi

  # Then take one full-fleet sample before advancing. This catches a restore
  # burst, an unhealthy peer, or pressure elsewhere without requiring two or
  # more expensive all-peer diagnoses for every replacement.
  while ((SECONDS < deadline)); do
    remaining=$((deadline - SECONDS))
    attempt_timeout=$LAB_DIAGNOSE_TIMEOUT_S
    if ((attempt_timeout > remaining)); then
      attempt_timeout=$remaining
    fi
    diagnose_ok=0
    if output=$(CELLD_DIAGNOSE_TIMEOUT_S=$attempt_timeout diagnose 2>&1); then
      diagnose_ok=1
    fi
    peer_count=$(grep -c '^ok peer ' <<<"$output" || true)
    line=$(node_diagnose_line "$node" "$output")
    restoring=$(fleet_restoring "$output")
    if [[ "$diagnose_ok" -eq 1 ]] &&
      [[ "$peer_count" -eq "${#LOADED_NODES[@]}" ]] &&
      [[ "$line" == "ok peer $node "* ]] &&
      ((restoring <= restore_ceiling)) &&
      ! grep -Eq 'load_age_ms=unknown|rss_bytes=(0|unknown)|pressured=true' <<<"$output"; then
      return
    fi
    sleep 2
  done
  printf '%s\n' "$output" >&2
  echo "fleet health did not settle after reloading $node within ${timeout}s" >&2
  exit 1
}

node_state_load() {
  local node=$1 advertise
  advertise=$(jq -er --arg node "$node" '.[] | select(.node == $node) | .ip' \
    "$STATE/overlay.json")
  ssh "${SSH_OPTS[@]}" "$(target "$node")" \
    "curl -fsS --max-time 2 'http://${advertise}:${LAB_INTERNAL_PORT}/state' | \
     jq -er 'if ((.occupied | type) == \"number\" and \
                    (.restoring | type) == \"number\" and \
                    .shedding == null) \
               then [.occupied, .restoring] | @tsv \
               else error(\"invalid or pressured celld state\") end'"
}

# Block while any peer's lease reports restoring>0: cold demand is queued
# behind an activation ceiling somewhere, so a restore burst is still
# draining and a rollout must not restart the next node yet.
wait_backlog_drained() {
  local timeout=${1:-180} deadline output ready_samples=0
  deadline=$((SECONDS + timeout))
  while ((SECONDS < deadline)); do
    output=$(diagnose 2>&1) || true
    if grep -q '^ok peer ' <<<"$output" &&
      ! grep -Eq 'restoring=[1-9]' <<<"$output"; then
      ((ready_samples += 1))
      if ((ready_samples >= 2)); then
        return
      fi
    else
      ready_samples=0
    fi
    sleep 2
  done
  printf '%s\n' "$output" >&2
  echo "fleet restore backlog did not drain within ${timeout}s" >&2
  exit 1
}

kill_loaded() {
  local node
  for node in "${LOADED_NODES[@]}"; do
    echo "SIGKILLing $node"
    ssh "${SSH_OPTS[@]}" "$(target "$node")" 'bash -s' <<'REMOTE'
set -euo pipefail
old=$(systemctl show -p MainPID --value celld)
if [[ "$old" == 0 ]]; then
  echo "celld has no main process to kill" >&2
  exit 1
fi
sudo systemctl kill --kill-who=main --signal=SIGKILL celld
for _ in $(seq 1 150); do
  new=$(systemctl show -p MainPID --value celld)
  if [[ "$new" != 0 && "$new" != "$old" ]]; then
    echo "old_pid=$old new_pid=$new"
    exit 0
  fi
  sleep 0.2
done
echo "systemd did not replace celld after SIGKILL" >&2
exit 1
REMOTE
    # Require fresh authoritative state before faulting another node. An old
    # bucket lease surviving SIGKILL is not evidence that the new process is
    # healthy.
    wait_ready 180 "${#LOADED_NODES[@]}" >/dev/null
  done
}

wait_ready() {
  local timeout=${1:-120}
  local expected=${2:-${#LOADED_NODES[@]}}
  local deadline output peer_count diagnose_ok remaining attempt_timeout ready_samples=0
  if [[ ! "$timeout" =~ ^[1-9][0-9]*$ ]]; then
    echo "wait-ready timeout must be a positive integer" >&2
    exit 2
  fi
  if [[ ! "$expected" =~ ^[1-9][0-9]*$ ]]; then
    echo "wait-ready peer count must be a positive integer" >&2
    exit 2
  fi
  deadline=$((SECONDS + timeout))
  while ((SECONDS < deadline)); do
    remaining=$((deadline - SECONDS))
    attempt_timeout=$LAB_DIAGNOSE_TIMEOUT_S
    if ((attempt_timeout > remaining)); then
      attempt_timeout=$remaining
    fi
    diagnose_ok=0
    if output=$(CELLD_DIAGNOSE_TIMEOUT_S=$attempt_timeout diagnose 2>&1); then
      diagnose_ok=1
    fi
    peer_count=$(grep -c '^ok peer ' <<<"$output" || true)
    # restoring>0 means a peer still has admitted or queued cold work. Require
    # two clean observations so a replacement cannot publish one zero sample
    # before its first requests arrive and advance the rollout prematurely.
    if [[ "$diagnose_ok" -eq 1 ]] &&
       [[ "$peer_count" -eq "$expected" ]] &&
       ! grep -Eq 'load_age_ms=unknown|rss_bytes=(0|unknown)|restoring=[1-9]' <<<"$output"; then
      ((ready_samples += 1))
      if ((ready_samples >= 2)); then
        printf '%s\n' "$output"
        return
      fi
    else
      ready_samples=0
    fi
    sleep 2
  done
  printf '%s\n' "$output" >&2
  echo "loaded nodes did not publish fresh process metrics within ${timeout}s" >&2
  exit 1
}

stop_all() {
  local node
  for node in "${ALL_NODES[@]}"; do
    echo "stopping $node"
    ssh "${SSH_OPTS[@]}" "$(target "$node")" 'sudo systemctl stop celld' || true
  done
}

fresh_local_state() {
  local label=${1:-}
  local node backup active
  if [[ ! "$label" =~ ^[a-z0-9][a-z0-9-]{0,62}$ ]]; then
    echo "fresh-local-state label must be a lowercase alphanumeric slug" >&2
    exit 2
  fi
  backup="/var/lib/celld-preserved-$label"
  for node in "${ALL_NODES[@]}"; do
    active=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      'systemctl is-active celld 2>/dev/null || true')
    if [[ "$active" != inactive && "$active" != failed ]]; then
      echo "refusing to replace local state while $node is $active" >&2
      exit 1
    fi
    if ssh "${SSH_OPTS[@]}" "$(target "$node")" "test -e '$backup'"; then
      echo "refusing to overwrite $node:$backup" >&2
      exit 1
    fi
  done
  for node in "${ALL_NODES[@]}"; do
    echo "preserving $node:/var/lib/celld as $backup"
    ssh "${SSH_OPTS[@]}" "$(target "$node")" "
      set -e
      sudo mv /var/lib/celld '$backup'
      sudo install -d -o celld -g celld -m 750 /var/lib/celld
      sudo du -sh '$backup'
    "
  done
}

status() {
  local node
  for node in "${ALL_NODES[@]}"; do
    echo "=== $node ==="
    ssh "${SSH_OPTS[@]}" "$(target "$node")" '
      systemctl is-active celld 2>/dev/null || true
      pid=$(systemctl show celld -p MainPID --value 2>/dev/null || true)
      container_pid=$(docker inspect -f "{{.State.Pid}}" celld 2>/dev/null || true)
      if [[ -n "$container_pid" && "$container_pid" != 0 ]]; then
        pid=$container_pid
      fi
      if [[ -n "$pid" && "$pid" != 0 && -r "/proc/$pid/status" ]]; then
        grep -E "^(VmRSS|VmSize|Threads):" "/proc/$pid/status"
        printf "fds: "; sudo find "/proc/$pid/fd" -mindepth 1 -maxdepth 1 | wc -l
      fi
      docker stats --no-stream \
        --format "container: memory={{.MemUsage}} memory_percent={{.MemPerc}} pids={{.PIDs}}" \
        celld 2>/dev/null || true
      docker top celld -eo pid,ppid,rss,comm 2>/dev/null || true
    '
  done
}

diagnose() {
  local timeout_s=${CELLD_DIAGNOSE_TIMEOUT_S:-$LAB_DIAGNOSE_TIMEOUT_S}
  local -a peer_args=()
  if (($# == 1)); then
    peer_args=(--peer "$1")
  elif (($# != 0)); then
    echo "usage: ./fleet.sh diagnose [NODE]" >&2
    return 2
  fi
  run_as_celld "${LOADED_NODES[0]}" \
    /usr/bin/timeout --signal=TERM --kill-after=5s "${timeout_s}s" \
    /usr/local/bin/celld diagnose \
    --listen 127.0.0.1:0 \
    --bucket "s3://$LAB_BUCKET" \
    --endpoint "$LAB_ENDPOINT" \
    --region "$LAB_R2_REGION" \
    ${peer_args[@]+"${peer_args[@]}"}
}

listener_backlog() {
  local commit node remote_source image
  if (($# != 0)); then
    echo "usage: ./fleet.sh listener-backlog" >&2
    exit 2
  fi
  if [[ -n "$(git -C "$REPO" status --short --untracked-files=no)" ]]; then
    echo "tracked files are dirty; commit the exact probe before remote execution" >&2
    exit 2
  fi
  commit=$(git -C "$REPO" rev-parse HEAD^{commit})
  node=${LOADED_NODES[0]}
  remote_source="/opt/cells-lab/listener-backlog/$commit"
  image=${DENO_IMAGE:-denoland/deno:2.9.4}
  ssh "${SSH_OPTS[@]}" "$(target "$node")" \
    "sudo install -d -o root -g root -m 755 '$remote_source'"
  git -C "$REPO" archive --format=tar "$commit" \
    deno.json tests/lab/listener-backlog-probe.ts |
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo tar -xf - -C '$remote_source'"
  ssh "${SSH_OPTS[@]}" "$(target "$node")" \
    "sudo docker pull '$image' >/dev/null &&
     printf 'binary_sha256=' && sudo sha256sum /usr/local/bin/celld | cut -d' ' -f1 &&
     sudo docker run --rm --network host --ulimit nofile=8192:8192 \
       -v \"\$(readlink -f /usr/local/bin/celld):/candidate/celld:ro\" \
       -v '$remote_source:/source:ro' -w /source '$image' \
       run -A tests/lab/listener-backlog-probe.ts --binary /candidate/celld"
}

collect() {
  local label=${1:-snapshot}
  local workload_manifest=${2:-}
  local workload_results=${3:-}
  local stamp out node candidate_commit artifact_inventory runtime_image candidate_mode
  local workload_manifest_sha256="" workload_results_sha256="" workload_trace_checksum=""
  local workload_started_at="" workload_result_trace_checksums=""
  local workload_result_manifest_sha256="" workload_driver="" workload_driver_sha256=""
  local collection_failed=0
  local -a collection_pids=()
  if [[ -n "$workload_manifest" || -n "$workload_results" ]]; then
    if [[ -z "$workload_manifest" || -z "$workload_results" ]]; then
      echo "collect requires both TRACE and RESULTS" >&2
      exit 2
    fi
    if [[ ! -f "$workload_manifest" || ! -f "$workload_results" ]]; then
      echo "collect trace or results file does not exist" >&2
      exit 2
    fi
    workload_manifest_sha256=$(shasum -a 256 "$workload_manifest" | awk '{print $1}')
    workload_results_sha256=$(shasum -a 256 "$workload_results" | awk '{print $1}')
    workload_trace_checksum=$(jq -er '.trace_checksum' "$workload_manifest")
    workload_started_at=$(jq -er '.generated_at' "$workload_manifest")
    if [[ ! "$workload_started_at" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]+)?Z$ ]]; then
      echo "trace generated_at is not an ISO-8601 UTC timestamp" >&2
      exit 2
    fi
    workload_result_trace_checksums=$(
      jq -r '
        select(.type == "summary" or .type == "aggregate_summary")
        | .trace_checksum // empty
      ' "$workload_results" | sort -u
    )
    if [[ "$workload_result_trace_checksums" != "$workload_trace_checksum" ]]; then
      echo "results do not contain exactly one terminal trace checksum matching the manifest" >&2
      exit 2
    fi
    workload_result_manifest_sha256=$(
      jq -r '
        select(.type == "aggregate_summary")
        | .manifest.sha256 // empty
      ' "$workload_results" | sort -u
    )
    if [[ -n "$workload_result_manifest_sha256" &&
          "$workload_result_manifest_sha256" != "$workload_manifest_sha256" ]]; then
      echo "aggregate result manifest hash does not match the collected manifest" >&2
      exit 2
    fi
    workload_driver="$(dirname "$workload_manifest")/driver.json"
    if [[ -f "$workload_driver" ]]; then
      workload_driver_sha256=$(shasum -a 256 "$workload_driver" | awk '{print $1}')
    else
      workload_driver=""
    fi
  fi
  stamp=$(date -u +%Y%m%dT%H%M%SZ)
  out="$STATE/results/$stamp-$label"
  candidate_commit=$(jq -er '.candidate_commit' "$STATE/preregister.json")
  candidate_mode=gated-release
  artifact_inventory="$STATE/artifacts/$candidate_commit/inventory.json"
  runtime_image=
  local runtime_candidate_commit="" runtime_image_revision="" runtime_mode=""
  if [[ -f "$STATE/runtime-image.env" ]]; then
    # shellcheck disable=SC1090
    source "$STATE/runtime-image.env"
    runtime_image=${LAB_RUNTIME_IMAGE:-}
    runtime_candidate_commit=${LAB_RUNTIME_CANDIDATE_COMMIT:-}
    runtime_image_revision=${LAB_RUNTIME_IMAGE_REVISION:-}
    runtime_mode=${LAB_RUNTIME_MODE:-}
    if [[ "$runtime_candidate_commit" =~ ^[0-9a-f]{40}$ ]]; then
      candidate_commit=$runtime_candidate_commit
      candidate_mode=${runtime_mode:-container}
      case "$candidate_mode" in
        ungated-fast-loop)
          artifact_inventory="$STATE/dev-artifacts/$candidate_commit/inventory.json"
          ;;
        gated-ghcr)
          artifact_inventory="$STATE/ghcr-artifacts/$candidate_commit/inventory.json"
          ;;
      esac
    elif [[ "$runtime_image" =~ ^celld-release-lab:([0-9a-f]{40})$ ]]; then
      candidate_commit=${BASH_REMATCH[1]}
      candidate_mode=ungated-fast-loop
      artifact_inventory="$STATE/dev-artifacts/$candidate_commit/inventory.json"
    fi
  fi
  mkdir -p "$out"
  cp "$INVENTORY" "$out/fleet-vms.json"
  if [[ -f "$PROVIDER_QUOTE" ]]; then
    cp "$PROVIDER_QUOTE" "$out/provider-quote.json"
  fi
  if [[ -f "$STATE/storage-preflight.json" ]]; then
    cp "$STATE/storage-preflight.json" "$out/storage-preflight.json"
  fi
  cp "$STATE/overlay.json" "$out/overlay.json"
  cp "$STATE/preregister.json" "$out/preregister.json"
  cp "$CONFIG" "$out/lab-config.env"
  if [[ -f "$artifact_inventory" ]]; then
    cp "$artifact_inventory" "$out/artifact-inventory.json"
  fi
  if [[ -n "$workload_manifest" ]]; then
    cp "$workload_manifest" "$out/workload-manifest.json"
    cp "$workload_results" "$out/workload-results.jsonl"
    if [[ -n "$workload_driver" ]]; then
      cp "$workload_driver" "$out/workload-driver.json"
    fi
  fi
  for node in "${ALL_NODES[@]}"; do
    (
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "bash -s -- '$candidate_commit'" >"$out/$node.json" <<'REMOTE'
set -euo pipefail
candidate_commit=$1
pid=$(systemctl show celld -p MainPID --value 2>/dev/null || true)
container_pid=$(docker inspect -f '{{.State.Pid}}' celld 2>/dev/null || true)
if [[ -n "$container_pid" && "$container_pid" != 0 ]]; then
  pid=$container_pid
fi
active=$(systemctl is-active celld 2>/dev/null || true)
rss_kb=0
threads=0
fds=0
local_sqlite_files=0
if [[ -n "$pid" && "$pid" != 0 && -r "/proc/$pid/status" ]]; then
  rss_kb=$(awk '/^VmRSS:/{print $2}' "/proc/$pid/status")
  threads=$(awk '/^Threads:/{print $2}' "/proc/$pid/status")
  fds=$(sudo find "/proc/$pid/fd" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l)
fi
container_stats=$(docker stats --no-stream --format '{{json .}}' celld 2>/dev/null || true)
container_processes=$(docker top celld -eo pid,ppid,rss,comm 2>/dev/null || true)
local_sqlite_files=$(
  sudo find /var/lib/celld -type f -name db.sqlite 2>/dev/null | wc -l || true
)
installed_celld=$(readlink -f /usr/local/bin/celld 2>/dev/null || true)
celld_sha256=$(
  sha256sum "$installed_celld" 2>/dev/null | awk '{print $1}' || true
)
systemd_state=$(systemctl show celld \
  -p NRestarts -p ExecMainCode -p ExecMainStatus -p Result \
  -p ActiveEnterTimestamp -p InactiveEnterTimestamp 2>/dev/null || true)
jq -n \
  --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg hostname "$(hostname)" \
  --arg kernel "$(uname -srmo)" \
  --arg active "$active" \
  --argjson pid "${pid:-0}" \
  --argjson rss_kb "$rss_kb" \
  --argjson threads "$threads" \
  --argjson fds "$fds" \
  --argjson local_sqlite_files "$local_sqlite_files" \
  --arg container_stats "$container_stats" \
  --arg container_processes "$container_processes" \
  --arg load "$(cut -d' ' -f1-3 /proc/loadavg)" \
  --arg memory "$(free -b | awk '/^Mem:/{print $2, $3, $7}')" \
  --arg disk "$(df -B1 --output=size,used,avail /var/lib/celld 2>/dev/null \
    | tail -1 | xargs || true)" \
  --arg tailscale_ip "$(tailscale ip -4 2>/dev/null || true)" \
  --arg tailscale_dns "$(tailscale status --json 2>/dev/null | jq -r '.Self.DNSName // "" | rtrimstr(".")')" \
  --arg candidate_commit "$candidate_commit" \
  --arg celld_sha256 "$celld_sha256" \
  --arg installed_celld "$installed_celld" \
  --arg systemd_state "$systemd_state" \
  '{
    captured_at:$captured_at,
    hostname:$hostname,
    kernel:$kernel,
    service:$active,
    pid:$pid,
    celld:{rss_kb:$rss_kb,threads:$threads,fds:$fds},
    container:{stats:$container_stats,processes:$container_processes},
    local_sqlite_files:$local_sqlite_files,
    runtime:{
      candidate_commit:$candidate_commit,
      celld_sha256:$celld_sha256,
      installed_celld:$installed_celld
    },
    systemd:$systemd_state,
    host:{load:$load,memory_total_used_available_bytes:$memory,disk_total_used_available_bytes:$disk},
    overlay:{ip:$tailscale_ip,dns:$tailscale_dns}
  }'
REMOTE
    if [[ -n "$workload_started_at" ]]; then
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "sudo journalctl -u celld --no-pager --since '$workload_started_at'" \
        >"$out/$node-journal.txt" 2>&1 || true
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        "sudo journalctl -k --no-pager --since '$workload_started_at'" \
        >"$out/$node-kernel.txt" 2>&1 || true
    else
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        'sudo journalctl -u celld --no-pager -n 2000' >"$out/$node-journal.txt" 2>&1 || true
      ssh "${SSH_OPTS[@]}" "$(target "$node")" \
        'sudo journalctl -k --no-pager -n 500' >"$out/$node-kernel.txt" 2>&1 || true
    fi
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      'sudo iptables -nvL OUTPUT; sudo ip6tables -nvL OUTPUT' \
      >"$out/$node-egress-deny.txt" 2>&1 || true
    ) &
    collection_pids+=("$!")
  done
  for pid in "${collection_pids[@]}"; do
    if ! wait "$pid"; then
      collection_failed=1
    fi
  done
  if ((collection_failed)); then
    echo "one or more node evidence captures failed" >&2
    return 1
  fi
  deno run --quiet --allow-read "$ROOT/summarize-timings.ts" \
    "$out"/*-journal.txt >"$out/phase-timings.json"
  diagnose >"$out/diagnose.txt" 2>&1 || true
  jq -n \
    --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --arg candidate_commit "$candidate_commit" \
    --arg candidate_mode "$candidate_mode" \
    --arg runtime_image "$runtime_image" \
    --arg runtime_image_revision "$runtime_image_revision" \
    --argjson activations "$LAB_ACTIVATIONS" \
    --argjson evictions "$LAB_EVICTIONS" \
    --arg pressure_ownership "$LAB_PRESSURE_OWNERSHIP" \
    --argjson ttl_ms "$LAB_TTL_MS" \
    --argjson idle_evict_s "$LAB_IDLE_EVICT_S" \
    --arg max_resident_cells "${LAB_MAX_RESIDENT_CELLS:-}" \
    --arg max_rss_mb "${LAB_MAX_RSS_MB:-}" \
    --arg bucket "$LAB_BUCKET" \
    --arg endpoint "$LAB_ENDPOINT" \
    --arg snapshot_label "$label" \
    --arg workload_manifest_sha256 "$workload_manifest_sha256" \
    --arg workload_results_sha256 "$workload_results_sha256" \
    --arg workload_driver_sha256 "$workload_driver_sha256" \
    --arg workload_trace_checksum "$workload_trace_checksum" \
    --arg workload_started_at "$workload_started_at" \
    --arg provider "$LAB_PROVIDER" \
    --argjson node_count "$LAB_NODE_COUNT" \
    --argjson loaded_node_count "$LAB_LOADED_NODE_COUNT" \
    '{
      schema:1,
      captured_at:$captured_at,
      label:$snapshot_label,
      candidate_commit:$candidate_commit,
      candidate_mode:$candidate_mode,
      runtime_image:$runtime_image,
      runtime_image_revision:$runtime_image_revision,
      runtime_policy:{
        activations:$activations,
        evictions:$evictions,
        pressure_ownership:$pressure_ownership,
        ttl_ms:$ttl_ms,
        idle_evict_s:$idle_evict_s,
        max_resident_cells:$max_resident_cells,
        max_rss_mb:$max_rss_mb
      },
      workload:{
        preregistration:"immutable workload manifest generated before driver launch",
        started_at:$workload_started_at,
        manifest_sha256:$workload_manifest_sha256,
        results_sha256:$workload_results_sha256,
        driver_sha256:$workload_driver_sha256,
        trace_checksum:$workload_trace_checksum
      },
      phase_timings:{schema:2,summary:"phase-timings.json"},
      fleet_preregistration:"preregister.json",
      fleet:{
        provider:$provider,
        node_count:$node_count,
        loaded_node_count:$loaded_node_count
      },
      storage:{bucket:$bucket,endpoint:$endpoint}
    }' >"$out/manifest.json"
  echo "$out"
}

destroy_reaper() {
  refresh_reaper_inventory
  local record reaper_ip api_key_id
  record=$(cat "$STATE/reaper-vm.json")
  if [[ "$record" == null ]]; then
    if [[ -f "$STATE/reaper-api-key.json" ]]; then
      api_key_id=$(jq -er '.id' "$STATE/reaper-api-key.json")
      if vultr_api GET "/apikeys/$api_key_id" >/dev/null 2>&1; then
        vultr_api DELETE "/apikeys/$api_key_id"
        echo "revoked dedicated reaper API key id=$api_key_id"
      fi
      if jq -e '.allowlist_managed == true' \
        "$STATE/reaper-api-key.json" >/dev/null; then
        remove_reaper_api_allowlist \
          "$(jq -er '.allowlist_subnet' "$STATE/reaper-api-key.json")"
      fi
    fi
    return
  fi
  if ! validate_reaper_record "$record"; then
    echo "refusing to delete malformed dedicated reaper" >&2
    return 1
  fi
  reaper_ip=$(jq -er '.ipv4' <<<"$record")
  vultr_api DELETE "/instances/$(jq -er '.vm_id' <<<"$record")"
  echo "deleted $LAB_VULTR_REAPER_NAME"
  if [[ -f "$STATE/reaper-api-key.json" ]]; then
    api_key_id=$(jq -er '.id' "$STATE/reaper-api-key.json")
    if vultr_api GET "/apikeys/$api_key_id" >/dev/null 2>&1; then
      vultr_api DELETE "/apikeys/$api_key_id"
      echo "revoked dedicated reaper API key id=$api_key_id"
    fi
  fi
  remove_reaper_api_allowlist "$reaper_ip"
}

wait_for_vultr_destruction() {
  local deadline remaining reaper_record
  deadline=$((SECONDS + ${LAB_VULTR_DESTROY_WAIT_SECONDS:-120}))
  while true; do
    refresh_inventory
    refresh_reaper_inventory
    remaining=$(jq -er 'length' "$INVENTORY")
    reaper_record=$(cat "$STATE/reaper-vm.json")
    if ((remaining == 0)) && [[ "$reaper_record" == null ]]; then
      echo "verified Vultr release-lab inventory is empty"
      return
    fi
    if ((SECONDS >= deadline)); then
      echo "Vultr still reports release-lab instances after deletion" >&2
      jq . "$INVENTORY" >&2
      jq . "$STATE/reaper-vm.json" >&2
      return 1
    fi
    sleep "${LAB_VULTR_DESTROY_RETRY_SECONDS:-2}"
  done
}

destroy() {
  if [[ "${1:-}" != --confirm || "${2:-}" != "$LAB_PREFIX" ]]; then
    echo "refusing: pass --confirm $LAB_PREFIX" >&2
    exit 2
  fi
  refresh_inventory
  local node record
  for node in "${ALL_NODES[@]}"; do
    record=$(vm_record "$node")
    if [[ -z "$record" ]]; then
      continue
    fi
    if ! jq -e --arg tag "$TAG" '(.tags // []) | index($tag) != null' <<<"$record" >/dev/null; then
      echo "refusing to delete untagged VM: $node" >&2
      exit 1
    fi
  done
  case "$LAB_PROVIDER" in
    exe)
      ssh exe.dev rm "${ALL_NODES[@]}"
      ;;
    digitalocean)
      for node in "${ALL_NODES[@]}"; do
        record=$(vm_record "$node")
        if [[ -n "$record" ]]; then
          do_api DELETE "/droplets/$(jq -er '.vm_id' <<<"$record")"
          echo "deleted $node"
        fi
      done
      ;;
    vultr)
      load_vultr_credentials
      for node in "${ALL_NODES[@]}"; do
        record=$(vm_record "$node")
        if [[ -n "$record" ]]; then
          vultr_api DELETE "/instances/$(jq -er '.vm_id' <<<"$record")"
          echo "deleted $node"
        fi
      done
      destroy_reaper
      wait_for_vultr_destruction
      ;;
  esac
  echo "deleted tagged fleet ${ALL_NODES[*]}"
}

command=${1:-}
shift || true
case "$command" in
  init)
    init
    ;;
  "")
    usage
    exit 2
    ;;
  *)
    need_config
    case "$command" in
      provision-reaper | provision | provision-step | renew-lease | setup | overlay | \
        upload | upload-celld | upload-image | pull-image | configure | deploy | \
        deploy-density | deploy-chat | deploy-rpo-writer | deploy-actor-bench | \
        deploy-stream-probe | deploy-services | deploy-worker-bench | \
        deploy-stateful-cutover | deploy-example | deploy-assets | start-loaded | \
        restart-loaded | reload-loaded | kill-loaded | start-spare | start-all | listener-backlog | \
        stop-all | fresh-local-state | destroy)
        acquire_fleet_operation_lock "$command"
        ;;
    esac
    case "$command" in
      setup | overlay | overlay-status | upload | upload-celld | upload-image | \
        pull-image | configure | deploy | deploy-density | deploy-chat | deploy-rpo-writer | deploy-actor-bench | \
        deploy-stream-probe | deploy-services | \
        deploy-worker-bench | deploy-stateful-cutover | deploy-example | start-loaded | restart-loaded | reload-loaded | kill-loaded | start-spare | start-all | \
        wait-ready | listener-backlog | stop-all | \
        fresh-local-state | status | diagnose | collect)
        select_provisioned_nodes
        ;;
    esac
    case "$command" in
      preregister-check) preregister_check "$@" ;;
      provider-check) provider_check "$@" ;;
      provision-reaper) provision_reaper "$@" ;;
      reaper-status) reaper_status "$@" ;;
      storage-check) storage_check "$@" ;;
      provision) provision "$@" ;;
      provision-step) provision_step "$@" ;;
      renew-lease) renew_lease "$@" ;;
      setup) setup_nodes "$@" ;;
      overlay) overlay "$@" ;;
      overlay-status) overlay_status "$@" ;;
      upload) upload "$@" ;;
      upload-celld) upload_celld "$@" ;;
      upload-image) upload_image "$@" ;;
      pull-image) pull_image "$@" ;;
      configure) configure "$@" ;;
      deploy) deploy_fixture tests/p0/perf/density ;;
      deploy-density) deploy_fixture tests/p0/perf/density ;;
      deploy-chat) deploy_fixture tests/lab/chatroom ;;
      deploy-rpo-writer) deploy_fixture tests/lab/rpo-writer ;;
      deploy-actor-bench) deploy_fixture tests/lab/actor-bench ;;
      deploy-stream-probe) deploy_fixture tests/lab/stream-probe ;;
      deploy-services)
        deploy_fixture tests/lab/service-bindings/target
        deploy_fixture tests/lab/service-bindings/main
        ;;
      deploy-worker-bench)
        if [[ $# -gt 1 || ($# -eq 1 && ! "$1" =~ ^(A|B)$) ]]; then
          echo "usage: ./fleet.sh deploy-worker-bench [A|B]" >&2
          exit 2
        fi
        deploy_fixture tests/lab/worker-bench "${1:-}"
        ;;
      deploy-stateful-cutover)
        if [[ $# -ne 1 || ! "$1" =~ ^(A|B)$ ]]; then
          echo "usage: ./fleet.sh deploy-stateful-cutover A|B" >&2
          exit 2
        fi
        deploy_fixture tests/lab/stateful-cutover "$1"
        ;;
      deploy-example)
        if [[ $# -ne 1 || ! "$1" =~ ^(hello|webapi|counter|async|body|router|wsecho|alarm)$ ]]; then
          echo "usage: ./fleet.sh deploy-example hello|webapi|counter|async|body|router|wsecho|alarm" >&2
          exit 2
        fi
        deploy_fixture "celld/examples/$1"
        ;;
      deploy-assets)
        if [[ $# -ne 1 || ! "$1" =~ ^(A|B)$ ]]; then
          echo "usage: ./fleet.sh deploy-assets A|B" >&2
          exit 2
        fi
        deploy_fixture tests/lab/static-assets "$1"
        ;;
      start-loaded) start_nodes "${LOADED_NODES[@]}" ;;
      restart-loaded) restart_loaded ;;
      reload-loaded) reload_loaded "$@" ;;
      kill-loaded) kill_loaded ;;
      start-spare)
        if [[ "${#SPARE_NODES[@]}" -eq 0 ]]; then
          echo "no spare nodes are provisioned" >&2
          exit 2
        fi
        start_nodes "${SPARE_NODES[@]}"
        ;;
      start-all) start_nodes "${ALL_NODES[@]}" ;;
      wait-ready) wait_ready "$@" ;;
      listener-backlog) listener_backlog "$@" ;;
      stop-all) stop_all ;;
      fresh-local-state) fresh_local_state "$@" ;;
      status) status ;;
      diagnose) diagnose "$@" ;;
      collect) collect "$@" ;;
      destroy) destroy "$@" ;;
      *)
        usage
        exit 2
        ;;
    esac
    ;;
esac
