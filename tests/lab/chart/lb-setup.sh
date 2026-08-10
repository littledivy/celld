#!/usr/bin/env bash
# Install haproxy on one node (the spare) and point it at the loaded fleet,
# so the fault timeline can be measured through the front door a real
# deployment has. Round robin, active checks against celld's node-local health
# endpoint, and the check cadence is printed for the chart conditions row.
#
# usage: lb-setup.sh <lb-ssh> <nodes-json> [listen-port]
# nodes-json is the same [{name, ip, ssh}, ...] the collector takes; the ip
# is the address haproxy dials, so use the private ones.
set -euo pipefail

LB_SSH=${1:?usage: lb-setup.sh <lb-ssh> <nodes-json> [listen-port]}
NODES_JSON=${2:?missing nodes json}
PORT=${3:-8080}

INTER=500ms
FALL=2
RISE=2

servers=$(jq -r \
  --arg inter "$INTER" --arg fall "$FALL" --arg rise "$RISE" \
  '.[] | "    server \(.name) \(.ip):8080 check inter \($inter) fall \($fall) rise \($rise)"' \
  <<<"$NODES_JSON")

ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes \
  "root@$LB_SSH" "
  export DEBIAN_FRONTEND=noninteractive
  command -v haproxy >/dev/null || apt-get install -y -q haproxy >/dev/null
  cat > /etc/haproxy/haproxy.cfg <<'CFG'
defaults
  mode http
  timeout connect 1s
  timeout client 35s
  timeout server 30s

frontend fleet
  bind *:$PORT
  default_backend celld

backend celld
  balance roundrobin
  # An application path can route to one cell owner. Its failure would then
  # mark every backend down together instead of checking each process.
  option httpchk GET /__celld/health
$servers
CFG
  systemctl restart haproxy
  systemctl is-active haproxy
" </dev/null
echo "haproxy on $LB_SSH:$PORT — check inter $INTER fall $FALL rise $RISE" >&2
