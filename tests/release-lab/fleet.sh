#!/usr/bin/env bash
# Reproducible 4-loaded + 1-spare standalone Cells fleet on exe.dev.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
STATE=${LAB_STATE_DIR:-"$ROOT/.state"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
CREDENTIALS=${LAB_R2_CREDENTIAL_ENV:-"$STATE/r2-credentials.env"}
TAG=cells-release-lab
SSH_OPTS=(
  -o StrictHostKeyChecking=accept-new
  -o ConnectTimeout=10
  -o ServerAliveInterval=5
  -o ServerAliveCountMax=3
)

usage() {
  cat <<'EOF'
usage: ./fleet.sh COMMAND [ARGS]

Commands:
  init                         create ignored state/config from the example
  provision                    create the five tagged exe.dev VMs
  setup                        install node prerequisites and start tailscaled
  overlay                      print a login URL for each unauthenticated node
  overlay-status               verify all nodes and print their MagicDNS names
  upload [ARTIFACT_DIR]        install the exact gated runtime pair and fixtures
  upload-celld FILE COMMIT     fast-loop install one ungated celld build
  upload-image FILE IMAGE SHA  load one ungated OCI image on every node
  configure                    install credentials and systemd units
  deploy                       deploy the density fixture directly to R2
  deploy-density               deploy the density fixture directly to R2
  deploy-chat                  deploy the durable chatroom directly to R2
  start-loaded                 start n1..n4; leave the spare stopped
  start-spare                  start n5
  start-all                    start all nodes
  wait-ready [SECONDS] [PEERS] wait for fresh load metrics from the active fleet
  stop-all                     stop celld on all nodes
  fresh-local-state LABEL      preserve and replace stopped fleet state
  status                       show service and load state on every node
  diagnose                     enumerate and probe the fleet from n1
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
  : "${LAB_BUCKET:?LAB_BUCKET is required}"
  : "${LAB_R2_ACCOUNT_ID:?LAB_R2_ACCOUNT_ID is required}"
  : "${LAB_R2_REGION:=auto}"
  : "${LAB_VM_CPU:?LAB_VM_CPU is required}"
  : "${LAB_VM_MEMORY:?LAB_VM_MEMORY is required}"
  : "${LAB_VM_DISK:?LAB_VM_DISK is required}"
  : "${LAB_VM_IMAGE:?LAB_VM_IMAGE is required}"
  : "${LAB_PORT:=8080}"
  : "${LAB_HEAP_KB:=100}"
  : "${LAB_IDLE_EVICT_S:=86400}"
  : "${LAB_TTL_MS:=10000}"
  : "${LAB_WORKERS:=16}"
  : "${LAB_LITESTREAM_GOMEMLIMIT:=runtime-default}"
  : "${LAB_ESBUILD_VERSION:=0.28.1}"
  LAB_ENDPOINT="https://$LAB_R2_ACCOUNT_ID.r2.cloudflarestorage.com"
  LOADED_NODES=(
    "$LAB_PREFIX-n1"
    "$LAB_PREFIX-n2"
    "$LAB_PREFIX-n3"
    "$LAB_PREFIX-n4"
  )
  SPARE_NODE="$LAB_PREFIX-n5"
  ALL_NODES=("${LOADED_NODES[@]}" "$SPARE_NODE")
}

target() {
  printf '%s.exe.xyz' "$1"
}

refresh_inventory() {
  mkdir -p "$STATE"
  ssh exe.dev ls --json >"$STATE/exe-vms.json"
  jq \
    --arg prefix "$LAB_PREFIX-" \
    '[.vms[] | select(.vm_name | startswith($prefix))]' \
    "$STATE/exe-vms.json" >"$STATE/fleet-vms.json"
}

vm_record() {
  jq -c --arg name "$1" '.[] | select(.vm_name == $name)' "$STATE/fleet-vms.json"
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

provision() {
  refresh_inventory
  local node record
  local -a create_args
  for node in "${ALL_NODES[@]}"; do
    record=$(vm_record "$node")
    if [[ -n "$record" ]]; then
      if ! jq -e --arg tag "$TAG" '(.tags // []) | index($tag) != null' <<<"$record" >/dev/null; then
        echo "refusing name collision with untagged VM: $node" >&2
        exit 1
      fi
      echo "exists $node"
      continue
    fi
    echo "creating $node"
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
  done
  refresh_inventory
  if [[ "$(jq 'length' "$STATE/fleet-vms.json")" -ne 5 ]]; then
    echo "expected five fleet VMs" >&2
    exit 1
  fi
  echo "inventory=$STATE/fleet-vms.json"
}

setup_nodes() {
  local node build_tools
  for node in "${ALL_NODES[@]}"; do
    echo "setting up $node"
    build_tools=0
    if [[ "$node" == "${LOADED_NODES[0]}" ]]; then
      build_tools=1
    fi
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "INSTALL_BUILD_TOOLS=$build_tools bash -s" <<'REMOTE'
set -euo pipefail
sudo apt-get update -qq
packages=(ca-certificates curl dnsutils iptables jq procps sysstat)
if [[ "$INSTALL_BUILD_TOOLS" == 1 ]]; then
  packages+=(nodejs npm)
fi
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "${packages[@]}"
if ! id celld >/dev/null 2>&1; then
  sudo useradd --system --home-dir /var/lib/celld --create-home \
    --shell /usr/sbin/nologin celld
fi
sudo install -d -o root -g root -m 755 /opt/cells-lab /opt/cells-lab/releases
sudo install -d -o celld -g celld -m 750 /var/lib/celld
sudo systemctl enable --now tailscaled
REMOTE
  done
}

overlay() {
  local node status backend auth_url up_output attempt
  for node in "${ALL_NODES[@]}"; do
    echo "=== $node ==="
    up_output=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo tailscale up --reset --hostname '$node' --accept-dns=true --timeout=2s" \
      2>&1 || true)
    auth_url=""
    for attempt in 1 2 3 4 5; do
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
  if [[ -n "$(git status --porcelain)" ]]; then
    echo "refusing to upload from a dirty checkout" >&2
    exit 1
  fi
  commit=$(git rev-parse HEAD)
  artifact_dir=${artifact_dir:-"$STATE/artifacts/$commit"}
  if [[ ! -f "$artifact_dir/inventory.json" ]]; then
    echo "missing artifact inventory: $artifact_dir/inventory.json" >&2
    exit 1
  fi
  if [[ "$(jq -r '.candidate_commit' "$artifact_dir/inventory.json")" != "$commit" ]]; then
    echo "artifact does not match current commit $commit" >&2
    exit 1
  fi

  for node in "${ALL_NODES[@]}"; do
    echo "uploading runtime pair to $node"
    remote_dir="/opt/cells-lab/releases/$commit"
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo install -d -o root -g root -m 755 '$remote_dir'"
    for component in celld litestream; do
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
       sudo ln -sfn '$remote_dir/celld' /usr/local/bin/celld &&
       sudo ln -sfn '$remote_dir/litestream' /usr/local/bin/litestream"
  done

  echo "uploading exact fixture sources and esbuild to ${LOADED_NODES[0]}"
  git archive --format=tar HEAD tests/p0/perf/density tests/release-lab/chatroom |
    ssh "${SSH_OPTS[@]}" "$(target "${LOADED_NODES[0]}")" \
      "sudo install -d -o root -g root -m 755 '/opt/cells-lab/source/$commit' &&
       sudo tar -xf - -C '/opt/cells-lab/source/$commit' &&
       sudo npm install --global --prefix /opt/cells-lab 'esbuild@$LAB_ESBUILD_VERSION' >/dev/null"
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
  stop_all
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
  stop_all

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
    sudo docker image rm "$candidate_image" >/dev/null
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
      ssh "${SSH_OPTS[@]}" "$(target "$node")" "bash -s -- '$image' '$commit' '$expected'" <<'REMOTE'
set -euo pipefail
image=$1
commit=$2
expected=$3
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
sudo rm -f "/tmp/celld-$commit" "/tmp/litestream-$commit" "/tmp/esbuild-$commit"
sudo docker cp "$container:/usr/local/bin/celld" "/tmp/celld-$commit"
sudo docker cp "$container:/usr/local/bin/litestream" "/tmp/litestream-$commit"
sudo docker cp "$container:/usr/local/bin/esbuild" "/tmp/esbuild-$commit"
remote_dir="/opt/cells-lab/dev/$commit"
sudo install -d -o root -g root -m 755 "$remote_dir"
sudo install -o root -g root -m 755 "/tmp/celld-$commit" "$remote_dir/celld"
sudo install -o root -g root -m 755 "/tmp/litestream-$commit" "$remote_dir/litestream"
sudo install -o root -g root -m 755 "/tmp/esbuild-$commit" "$remote_dir/esbuild"
sudo install -d -o root -g root -m 755 /opt/cells-lab/bin
sudo ln -sfn "$remote_dir/celld" /usr/local/bin/celld
sudo ln -sfn "$remote_dir/litestream" /usr/local/bin/litestream
sudo ln -sfn "$remote_dir/esbuild" /opt/cells-lab/bin/esbuild
sudo rm -f "/tmp/celld-$commit" "/tmp/litestream-$commit" "/tmp/esbuild-$commit"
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
    tests/p0/perf/density tests/release-lab/chatroom |
    ssh "${SSH_OPTS[@]}" "$(target "${LOADED_NODES[0]}")" \
      "sudo install -d -o root -g root -m 755 '/opt/cells-lab/source/$commit' &&
       sudo tar -xf - -C '/opt/cells-lab/source/$commit'"
  printf 'LAB_RUNTIME_IMAGE=%q\n' "$image" >"$STATE/runtime-image.env"
  echo "installed ungated image $image ($expected); run configure before starting"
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
  local node dns pressure exec_start exec_start_pre exec_stop service_user container_uid container_gid
  for node in "${ALL_NODES[@]}"; do
    dns=$(jq -er --arg node "$node" '.[] | select(.node == $node) | .dns' \
      "$STATE/overlay.json")
    echo "configuring $node ($dns)"
    {
      (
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
      )
      printf '%s\n' \
        "CELLD_CLOUD=off" \
        "TMPDIR=/var/lib/celld/sessions" \
        "CELLD_TTL_MS=$LAB_TTL_MS" \
        "CELLS_TTL_MS=$LAB_TTL_MS" \
        "CELLD_IDLE_EVICT_S=$LAB_IDLE_EVICT_S" \
        "CELLS_IDLE_EVICT_S=$LAB_IDLE_EVICT_S" \
        "CELLD_WORKERS=$LAB_WORKERS" \
        "CELLS_WORKERS=$LAB_WORKERS" \
        "RUST_LOG=info" \
        "LITESTREAM_BIN=/usr/local/bin/litestream"
      if [[ "$LAB_LITESTREAM_GOMEMLIMIT" != runtime-default ]]; then
        printf '%s\n' "GOMEMLIMIT=$LAB_LITESTREAM_GOMEMLIMIT"
      fi
      if [[ -n "${LAB_MAX_RESIDENT_CELLS:-}" ]]; then
        printf '%s\n' \
          "CELLD_MAX_RESIDENT_CELLS=$LAB_MAX_RESIDENT_CELLS" \
          "CELLS_MAX_RESIDENT_CELLS=$LAB_MAX_RESIDENT_CELLS"
      fi
      if [[ -n "${LAB_RESIDENT_LOW_WATER:-}" ]]; then
        printf '%s\n' \
          "CELLD_RESIDENT_LOW_WATER=$LAB_RESIDENT_LOW_WATER" \
          "CELLS_RESIDENT_LOW_WATER=$LAB_RESIDENT_LOW_WATER"
      fi
    } | ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      'sudo install -o celld -g celld -m 600 /dev/stdin /etc/cells-release-lab.env'

    pressure=
    if [[ -n "${LAB_MAX_RESIDENT_CELLS:-}" ]]; then
      pressure=" high=$LAB_MAX_RESIDENT_CELLS low=${LAB_RESIDENT_LOW_WATER:-auto}"
    fi
    if [[ -n "$runtime_image" ]]; then
      container_uid=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" 'id -u celld')
      container_gid=$(ssh "${SSH_OPTS[@]}" "$(target "$node")" 'id -g celld')
      service_user=root
      exec_start_pre="ExecStartPre=-/usr/bin/docker rm -f celld"
      exec_start="ExecStart=/usr/bin/docker run --rm --name celld --network host --user $container_uid:$container_gid --env-file /etc/cells-release-lab.env --volume /var/lib/celld:/var/lib/celld $runtime_image --bucket s3://$LAB_BUCKET --endpoint $LAB_ENDPOINT --region $LAB_R2_REGION --listen 0.0.0.0:$LAB_PORT --advertise $dns:$LAB_PORT"
      exec_stop="ExecStop=-/usr/bin/docker stop --time 30 celld"
    else
      service_user=celld
      exec_start_pre=
      exec_start="ExecStart=/usr/local/bin/celld --bucket s3://$LAB_BUCKET --endpoint $LAB_ENDPOINT --region $LAB_R2_REGION --listen 0.0.0.0:$LAB_PORT --advertise $dns:$LAB_PORT"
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
    ssh "${SSH_OPTS[@]}" "$(target "$node")" \
      "sudo systemctl daemon-reload; sudo systemctl disable celld >/dev/null 2>&1 || true; sudo systemctl stop celld >/dev/null 2>&1 || true"
    echo "configured $node$pressure"
  done
}

deploy_fixture() {
  local fixture=$1
  local node=${LOADED_NODES[0]}
  local commit runtime_image=
  if [[ -f "$STATE/runtime-image.env" ]]; then
    # shellcheck disable=SC1090
    source "$STATE/runtime-image.env"
    runtime_image=${LAB_RUNTIME_IMAGE:-}
  fi
  if [[ "$runtime_image" =~ ^celld-release-lab:([0-9a-f]{40})$ ]]; then
    commit=${BASH_REMATCH[1]}
  else
    commit=$(cd "$REPO" && git rev-parse HEAD)
  fi
  run_as_celld "$node" \
    env "PATH=/opt/cells-lab/bin:/usr/local/bin:/usr/bin:/bin" \
    "CELLD_ESBUILD=/opt/cells-lab/bin/esbuild" \
    "CELLS_ESBUILD=/opt/cells-lab/bin/esbuild" \
    /usr/local/bin/celld deploy \
    "/opt/cells-lab/source/$commit/$fixture" \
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

wait_ready() {
  local timeout=${1:-120}
  local expected=${2:-${#LOADED_NODES[@]}}
  local deadline output peer_count diagnose_ok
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
    diagnose_ok=0
    if output=$(diagnose 2>&1); then
      diagnose_ok=1
    fi
    peer_count=$(grep -c '^ok peer ' <<<"$output" || true)
    if [[ "$diagnose_ok" -eq 1 ]] &&
       [[ "$peer_count" -eq "$expected" ]] &&
       ! grep -Eq 'load_age_ms=unknown|rss_bytes=0' <<<"$output"; then
      printf '%s\n' "$output"
      return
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
  local peer_args=()
  local peer
  for peer in "$@"; do
    peer_args+=(--peer "$peer")
  done
  run_as_celld "${LOADED_NODES[0]}" \
    /usr/local/bin/celld diagnose \
    --listen 127.0.0.1:0 \
    --bucket "s3://$LAB_BUCKET" \
    --endpoint "$LAB_ENDPOINT" \
    --region "$LAB_R2_REGION" \
    "${peer_args[@]}"
}

collect() {
  local label=${1:-snapshot}
  local workload_manifest=${2:-}
  local workload_results=${3:-}
  local stamp out node candidate_commit artifact_inventory runtime_image candidate_mode
  local workload_manifest_sha256= workload_results_sha256= workload_trace_checksum=
  local workload_started_at=
  if [[ -n "$workload_manifest" || -n "$workload_results" ]]; then
    if [[ -z "$workload_manifest" || -z "$workload_results" ]]; then
      echo "collect requires both TRACE and RESULTS" >&2
      exit 2
    fi
    if [[ ! -f "$workload_manifest" || ! -f "$workload_results" ]]; then
      echo "collect trace or results file does not exist" >&2
      exit 2
    fi
  fi
  stamp=$(date -u +%Y%m%dT%H%M%SZ)
  out="$STATE/results/$stamp-$label"
  candidate_commit=$(jq -er '.candidate_commit' "$STATE/preregister.json")
  candidate_mode=gated-release
  artifact_inventory="$STATE/artifacts/$candidate_commit/inventory.json"
  runtime_image=
  if [[ -f "$STATE/runtime-image.env" ]]; then
    # shellcheck disable=SC1090
    source "$STATE/runtime-image.env"
    runtime_image=${LAB_RUNTIME_IMAGE:-}
    if [[ "$runtime_image" =~ ^celld-release-lab:([0-9a-f]{40})$ ]]; then
      candidate_commit=${BASH_REMATCH[1]}
      candidate_mode=ungated-fast-loop
      artifact_inventory="$STATE/dev-artifacts/$candidate_commit/inventory.json"
    fi
  fi
  mkdir -p "$out"
  cp "$STATE/fleet-vms.json" "$out/exe-vms.json"
  cp "$STATE/overlay.json" "$out/overlay.json"
  cp "$STATE/preregister.json" "$out/preregister.json"
  cp "$CONFIG" "$out/lab-config.env"
  if [[ -f "$artifact_inventory" ]]; then
    cp "$artifact_inventory" "$out/artifact-inventory.json"
  fi
  if [[ -n "$workload_manifest" ]]; then
    cp "$workload_manifest" "$out/workload-manifest.json"
    cp "$workload_results" "$out/workload-results.jsonl"
    workload_manifest_sha256=$(shasum -a 256 "$workload_manifest" | awk '{print $1}')
    workload_results_sha256=$(shasum -a 256 "$workload_results" | awk '{print $1}')
    workload_trace_checksum=$(jq -er '.trace_checksum' "$workload_manifest")
    workload_started_at=$(jq -er '.generated_at' "$workload_manifest")
    if [[ ! "$workload_started_at" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]+)?Z$ ]]; then
      echo "trace generated_at is not an ISO-8601 UTC timestamp" >&2
      exit 2
    fi
  fi
  for node in "${ALL_NODES[@]}"; do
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
litestream_rss_kb=0
local_sqlite_files=0
active_sqlite_files=0
active_watch=
if [[ -n "$pid" && "$pid" != 0 && -r "/proc/$pid/status" ]]; then
  rss_kb=$(awk '/^VmRSS:/{print $2}' "/proc/$pid/status")
  threads=$(awk '/^Threads:/{print $2}' "/proc/$pid/status")
  fds=$(sudo find "/proc/$pid/fd" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l)
fi
container_stats=$(docker stats --no-stream --format '{{json .}}' celld 2>/dev/null || true)
container_processes=$(docker top celld -eo pid,ppid,rss,comm 2>/dev/null || true)
litestream_pid=
if [[ -n "$container_processes" ]]; then
  litestream_rss_kb=$(awk 'NR > 1 && $4 == "litestream" { total += $3 } END { print total + 0 }' \
    <<<"$container_processes")
  litestream_pid=$(awk 'NR > 1 && $4 == "litestream" { print $1; exit }' \
    <<<"$container_processes")
fi
if [[ -z "$litestream_pid" && "$pid" =~ ^[1-9][0-9]*$ ]]; then
  litestream_pid=$(pgrep -P "$pid" -x litestream 2>/dev/null | head -1 || true)
fi
if [[ "$litestream_pid" =~ ^[1-9][0-9]*$ ]]; then
  litestream_config=$(sudo sh -c "tr '\\000' '\\n' < /proc/$litestream_pid/cmdline" \
    2>/dev/null | awk 'previous == "-config" { print; exit } { previous = $0 }')
  if [[ "$litestream_config" == /*/node.litestream.yml ]]; then
    active_watch=$(dirname "$litestream_config")
    active_sqlite_files=$(sudo find "$active_watch" -type f -name db.sqlite 2>/dev/null | wc -l)
  fi
fi
local_sqlite_files=$(sudo find /var/lib/celld -type f -name db.sqlite 2>/dev/null | wc -l)
installed_celld=$(readlink -f /usr/local/bin/celld 2>/dev/null || true)
installed_litestream=$(readlink -f /usr/local/bin/litestream 2>/dev/null || true)
celld_sha256=$(sha256sum "$installed_celld" 2>/dev/null | awk '{print $1}')
litestream_sha256=$(sha256sum "$installed_litestream" 2>/dev/null | awk '{print $1}')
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
  --argjson litestream_rss_kb "$litestream_rss_kb" \
  --argjson threads "$threads" \
  --argjson fds "$fds" \
  --argjson local_sqlite_files "$local_sqlite_files" \
  --argjson active_sqlite_files "$active_sqlite_files" \
  --arg active_watch "$active_watch" \
  --arg container_stats "$container_stats" \
  --arg container_processes "$container_processes" \
  --arg load "$(cut -d' ' -f1-3 /proc/loadavg)" \
  --arg memory "$(free -b | awk '/^Mem:/{print $2, $3, $7}')" \
  --arg disk "$(df -B1 --output=size,used,avail /var/lib/celld | tail -1 | xargs)" \
  --arg tailscale_ip "$(tailscale ip -4 2>/dev/null || true)" \
  --arg tailscale_dns "$(tailscale status --json 2>/dev/null | jq -r '.Self.DNSName // "" | rtrimstr(".")')" \
  --arg candidate_commit "$candidate_commit" \
  --arg celld_sha256 "$celld_sha256" \
  --arg litestream_sha256 "$litestream_sha256" \
  --arg installed_celld "$installed_celld" \
  --arg installed_litestream "$installed_litestream" \
  --arg systemd_state "$systemd_state" \
  '{
    captured_at:$captured_at,
    hostname:$hostname,
    kernel:$kernel,
    service:$active,
    pid:$pid,
    celld:{rss_kb:$rss_kb,threads:$threads,fds:$fds},
    litestream:{rss_kb:$litestream_rss_kb},
    container:{stats:$container_stats,processes:$container_processes},
    local_sqlite_files:$local_sqlite_files,
    active_watch:{path:$active_watch,sqlite_files:$active_sqlite_files},
    runtime:{
      candidate_commit:$candidate_commit,
      celld_sha256:$celld_sha256,
      litestream_sha256:$litestream_sha256,
      installed_celld:$installed_celld,
      installed_litestream:$installed_litestream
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
  done
  diagnose >"$out/diagnose.txt" 2>&1 || true
  jq -n \
    --arg captured_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --arg candidate_commit "$candidate_commit" \
    --arg candidate_mode "$candidate_mode" \
    --arg runtime_image "$runtime_image" \
    --argjson workers "$LAB_WORKERS" \
    --arg litestream_gomemlimit "$LAB_LITESTREAM_GOMEMLIMIT" \
    --argjson ttl_ms "$LAB_TTL_MS" \
    --argjson idle_evict_s "$LAB_IDLE_EVICT_S" \
    --arg max_resident_cells "${LAB_MAX_RESIDENT_CELLS:-}" \
    --arg resident_low_water "${LAB_RESIDENT_LOW_WATER:-}" \
    --arg bucket "$LAB_BUCKET" \
    --arg endpoint "$LAB_ENDPOINT" \
    --arg snapshot_label "$label" \
    --arg workload_manifest_sha256 "$workload_manifest_sha256" \
    --arg workload_results_sha256 "$workload_results_sha256" \
    --arg workload_trace_checksum "$workload_trace_checksum" \
    --arg workload_started_at "$workload_started_at" \
    '{
      schema:1,
      captured_at:$captured_at,
      label:$snapshot_label,
      candidate_commit:$candidate_commit,
      candidate_mode:$candidate_mode,
      runtime_image:$runtime_image,
      runtime_policy:{
        workers:$workers,
        litestream_gomemlimit:$litestream_gomemlimit,
        ttl_ms:$ttl_ms,
        idle_evict_s:$idle_evict_s,
        max_resident_cells:$max_resident_cells,
        resident_low_water:$resident_low_water
      },
      workload:{
        started_at:$workload_started_at,
        manifest_sha256:$workload_manifest_sha256,
        results_sha256:$workload_results_sha256,
        trace_checksum:$workload_trace_checksum
      },
      storage:{bucket:$bucket,endpoint:$endpoint}
    }' >"$out/manifest.json"
  echo "$out"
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
  ssh exe.dev rm "${ALL_NODES[@]}"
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
      provision) provision "$@" ;;
      setup) setup_nodes "$@" ;;
      overlay) overlay "$@" ;;
      overlay-status) overlay_status "$@" ;;
      upload) upload "$@" ;;
      upload-celld) upload_celld "$@" ;;
      upload-image) upload_image "$@" ;;
      configure) configure "$@" ;;
      deploy) deploy_fixture tests/p0/perf/density ;;
      deploy-density) deploy_fixture tests/p0/perf/density ;;
      deploy-chat) deploy_fixture tests/release-lab/chatroom ;;
      start-loaded) start_nodes "${LOADED_NODES[@]}" ;;
      start-spare) start_nodes "$SPARE_NODE" ;;
      start-all) start_nodes "${ALL_NODES[@]}" ;;
      wait-ready) wait_ready "$@" ;;
      stop-all) stop_all ;;
      fresh-local-state) fresh_local_state "$@" ;;
      status) status ;;
      diagnose) diagnose ;;
      collect) collect "$@" ;;
      destroy) destroy "$@" ;;
      *)
        usage
        exit 2
        ;;
    esac
    ;;
esac
