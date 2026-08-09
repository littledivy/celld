#!/usr/bin/env bash
# Find the fleet's aggregate cell-read capacity before choosing the fault
# chart's rate: wrk from the driver node, randomized cell addressing, one
# 15 s step per connection count. The fault run should then be paced at
# ~70% of the knee this prints — the fleet demonstrably cruising, with the
# headroom to absorb a dead node's share.
#
# usage: capacity-sweep.sh <driver-ssh> <target-url> [cells] [conns...]
# target-url is normally the haproxy front door; run it once more against a
# single node's address to see what the balancer itself costs.
set -euo pipefail

DRIVER_SSH=${1:?usage: capacity-sweep.sh <driver-ssh> <target-url> [cells] [conns...]}
URL=${2:?missing target url}
CELLS=${3:-5000}
shift 3 2>/dev/null || shift $#
CONNS=("${@:-256 512 1024 2048}")
[[ ${#CONNS[@]} -eq 1 && ${CONNS[0]} == *" "* ]] && read -ra CONNS <<<"${CONNS[0]}"

SSH=(ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes)
scp -o StrictHostKeyChecking=accept-new -q \
  "$(dirname "$0")/fixtures/wrk-cells.lua" "root@$DRIVER_SSH:/root/wrk-cells.lua"

for c in "${CONNS[@]}"; do
  out=$("${SSH[@]}" "root@$DRIVER_SSH" \
    "wrk -t16 -c$c -d15s --latency -s /root/wrk-cells.lua '$URL' -- $CELLS 2>&1" </dev/null)
  rps=$(awk '/^Requests\/sec:/ {print $2}' <<<"$out")
  p99=$(awk '/^ *99%/ {print $2}' <<<"$out")
  bad=$(awk '/Non-2xx/ {print $NF}' <<<"$out")
  echo "c=$c rps=$rps p99=$p99 non2xx=${bad:-0}"
done
