> Superseded by [isolate-threading.md](isolate-threading.md), which
> collapses these notes. Kept for the measurements and the reasoning that
> produced the decision.

# Stateless Workers at scale

**Status: PLANNED (2026-08-05).** Every published stateless number is
mac-localhost (~94k rps after the logging fix) or fixed-host (90k); the
worker path has never been measured on fleet hardware, and its known sharp
edges are unquantified. Six experiments, each a question with a pathology
angle, on the standing 10+1 Vultr fleet (vc2-4c-8gb, ewr).

## Load generation

n11 alone cannot saturate ten nodes (the WebSocket runs already tracked
single-driver limits, not node limits). The idle `ry-celld-lab-20260804`
fleet — eleven 4-vCPU boxes on the same tailnet, celld stopped — becomes
the generator army: `oha` installed, fanned across the serving fleet, one
generator per target plus one coordinating. Adds a binary to those boxes
and nothing else.

## The experiments

**W1 — per-node and horizontal baseline.** worker-bench on one node across
`CELLD_WORKERS` = 1/2/4/8/16, then all ten under the army. The stateless
path skips the core loop, so 10 nodes should be exactly 10x — deviation is
a finding. Produces the honest per-node number for the landing table.
Pathology: locate the real-NIC ingress ceiling the mac loopback hid.

**W2 — head-of-line collapse curve.** Entries stopped landing on cells, so
`CELLD_WORKERS` bounds concurrent ingress entries and one slow handler
blocks a lane (the cancellation-suite lesson). Mix N% slow requests
(500 ms handler) into fast traffic at pools 4/16/64; chart collapse vs
slow-fraction. The most likely source of a "needs a fix" result — lane
isolation or async entry dispatch.

RESULT (2026-08-15, drill fleet n1, candidate b3dde444, W=4): the
collapse does not exist. Sustained `/worker/slow?ms=500` streams at 2,
10, and 40 rps — and a c=400 saturation stream, one hundred times the
pool — left fast `/worker/noop` traffic at 26.8–27.3k rps with p99
4.8–5.4 ms, while every waiter succeeded at ~500 ms. A waiting handler
releases its lane; the isolate-threading redesign delivered. The
CPU-bound variant (`/worker/cpu`, ~15 ms bursts at 200/s, ~3 of 4
cores busy) degrades proportionally to 8.2k rps / p99 20 ms with no
cliff and no errors — physics, not pathology. W=16/64 sweeps add
nothing when the tightest pool shows no effect. Episode
`upgrade-drill-20260815` in the lab records.

**W3 — streaming payloads.** Bodies 1 KB to 10 MB through the
stream-everywhere path: throughput, per-node memory under 200 concurrent
10 MB responses, and whether a slow-reading client pins a worker lane.
Pathology: slowloris-shaped clients against the pool.

**W4 — deploy cutover under load.** The worker A/B cutover scripts drive a
rolling restart under sustained load: per-node and fleet-wide availability
dip, mixed-version serving correctness. Pathology: deploy during peak.

**W5 — stateless/stateful interference.** Hello traffic sharing nodes with
the 20k-cell working set churning and RSS shedding active: does cell churn
starve worker latency, and does worker load delay durability proofs? The
realistic production mix, never measured. Folded into the overnight soak.

**W6 — outbound fetch fan-out.** Workers doing outbound fetches against a
stalling upstream: fd growth, `CELLD_FETCH_TIMEOUT_S` behaviour, and
whether fetch-stalled workers reproduce W2's collapse from the other side.

## Sequencing

After the kill-under-peak drill: W1 + W2 (need a quiet fleet, ~45 min
together), then the real-regime RSS shedding leg and the saturation
timeline from the shedding ladder, W5 inside the overnight soak, W3/W4/W6
after. Results land in each run's commit message with bundles under the lab
state results directory.