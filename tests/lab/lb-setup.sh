#!/usr/bin/env bash
# Install and configure haproxy as the fault-chart front door: round robin
# over the loaded nodes, health-checked on celld's own endpoint so a dead
# node drains from rotation the way a real deployment's LB would drain it.
#
# Usage: lb-setup.sh <lb-ssh> <port> <backend-ip> [backend-ip...]
set -euo pipefail

LB_SSH=$1
PORT=$2
shift 2
(($# > 0)) || {
  echo "usage: lb-setup.sh <lb-ssh> <port> <backend-ip>..." >&2
  exit 2
}

SSH=(ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes)

backends=""
i=1
for ip in "$@"; do
  backends+="    server n$i $ip:$PORT check inter 500 fall 2 rise 2"$'\n'
  i=$((i + 1))
done

"${SSH[@]}" "$LB_SSH" "bash -s" <<REMOTE
set -euo pipefail
command -v haproxy >/dev/null || {
  sudo DEBIAN_FRONTEND=noninteractive apt-get update -qq
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq haproxy
}
sudo tee /etc/haproxy/haproxy.cfg >/dev/null <<'CFG'
global
    maxconn 65536
defaults
    mode http
    timeout connect 2s
    timeout client 65s
    timeout server 65s
    # No retries and no redispatch: the chart measures the client-visible
    # blip, and an LB that silently replays requests would hide it.
    retries 0

frontend celld
    bind *:$PORT
    maxconn 65536
    default_backend nodes

backend nodes
    balance roundrobin
    option httpchk GET /__celld/health
$backends
CFG
sudo systemctl enable --now haproxy
sudo systemctl restart haproxy
sleep 1
curl -fsS --max-time 2 "http://127.0.0.1:$PORT/__celld/health" >/dev/null
echo "haproxy healthy on :$PORT with $# backends"
REMOTE
