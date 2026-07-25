# Test cluster: goals, measurements, and kill conditions

**Summary.** A four-region cluster to replace this wiki's estimates with
measurements. Expected values with tolerances are pre-registered in
[[spec-sheet]] — write the prediction first, then measure, so a surprising
result reads as falsification rather than as a number to quietly adopt. Every
goal below is falsifiable — a number and a method, plus what it would mean if
the number comes back wrong. **Sequencing note that matters more than the
topology: three of the highest-value unknowns (isolate density, wrangler
leakage, `agents` conformance) need one box, not four, and should be settled
before any cluster is provisioned.** The cluster's unique contributions are the
cross-region latency table and the failover number — everything else is cheaper
to learn locally.

Instrumentation, workload generator and per-metric methodology are specified
separately in [[measurement-plan]].

## Phase 0 — single box, before spending on a cluster

| #      | goal                                        | method                                                                                                                                                           | why first                                                                                                                                                         |
| ------ | ------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **G1** | **Resident isolate density (RSS per cell)** | spawn cells on one 8 GB box until memory pressure; measure RSS per resident isolate holding a realistic agent heap, and per _hibernated_ cell                    | **Load-bearing for every cost claim in the wiki.** [[do-cost-crossover]], [[pricing]] and [[market-size]] all scale directly with the unmeasured 30 MB assumption |
| **G2** | **wrangler does not leak to Cloudflare**    | `CF_API_BASE_URL=…` deploy with `api.cloudflare.com` blocked at the firewall and a logging proxy in front; assert zero escaping requests across the _whole_ path | The wrangler-legacy bug class was exactly "base URL ignored on file upload" ([[deployments]]). If any path escapes, the wrangler story needs a shim or dies       |
| **G3** | **`agents` package conformance**            | run `cloudflare/agents`' own examples and test suite against celld; count pass / fail / not-applicable                                                           | Answers the **blocking** open item: thin adapter or reimplementation ([[do-migration]], [[design-principles]] open tensions)                                      |
| **G4** | **Hibernated cells per node**               | 10k+ hibernated cells on one box; measure RSS, disk, and wake latency                                                                                            | DESIGN.md's 10k/node is a target that was never measured                                                                                                          |

P0 test specifications, with pre-registered predictions and falsification
criteria, are in [[measurement-plan]] §0. Both need **no celld** — pure
litestream against a bucket, and a bare deno_core harness — so they can start
before the runtime exists.

**Kill/flag conditions.** G1 materially worse than 30 MB ⇒ rewrite the cost
pages before any of it is published. G2 leaks ⇒ wrangler compatibility is not a
promise we can make as stated. G3 mostly fails ⇒ "bring your existing DOs"
([[do-migration]]) is a reimplementation project, and the schedule changes.

## Phase 1 — the four-region cluster

**Topology (primary): one bucket, four regions.** Deliberately the harder
configuration — it stresses cross-region coordination and is the one whose
latency numbers are currently guesses. Bucket-per-region ([[global-topology]])
is really four independent single-region clusters and proves less; run it as
Phase 2 to validate the region-prefix precondition.

- **us-west** — bucket lives here (R2 or Tigris; **not** S3, to avoid
  cross-region egress dominating, per [[object-storage-cas]])
- **eu-west** — Hetzner-class
- **tokyo** — Vultr/DO-class (no Hetzner presence)
- **sydney** — Vultr/DO-class

4 × 8 GB ≈ **$112/month** ([[global-topology]] worked example). A one-month run
is a rounding error against the information gained.

### G5 — install and join

`curl -fsSL … | sh` then `celld up --bucket …`, **byte-identical on all four**.

- Pass: the 4th node joins with no seed list, no config edit, no coordination
  with the other three.
- Measure: `curl | sh` → serving, per node. Target **< 60s**.
- Falsifies: the "there is no join" claim that [[adding-nodes]] leads with.

### G6 — control plane connection

- All four nodes visible in the console within seconds of start.
- **Verify nodes dial out**: block all inbound except the serving port; the
  control-plane connection must survive ([[product-shape]]'s no-ingress claim).
- Verify deploys still work with the control plane unreachable ([[deployments]]:
  soft dependency, not hard).

### G7 — the latency table (the cluster's main product)

Replace estimates with p50/p95/p99, n ≥ 1000, from each region:

| operation                       | us-west (est.) | eu-west (est.) | tokyo (est.) | sydney (est.) |
| ------------------------------- | -------------- | -------------- | ------------ | ------------- |
| raw bucket GET/PUT baseline     | ~25ms          | ~165ms         | ~120ms       | ~175ms        |
| warm request (owned + resident) | local          | local          | local        | local         |
| cool activation (unowned)       | ~75ms          | ~495ms         | ~360ms       | ~525ms        |
| `stash()` flush-on-write        | ~25ms          | ~165ms         | ~120ms       | ~175ms        |
| cross-region proxy hop          | —              | eu→tok ~230ms  | —            | —             |
| 307 redirect path               | —              | —              | —            | —             |

Every figure above is **estimated RTT arithmetic and has never been measured.**
The deliverable is this table with a measured column; where reality disagrees,
[[global-topology]] gets corrected.

Specifically test the claim the design rests on: **a warm request performs zero
bucket round trips**, so a Tokyo user hitting a Tokyo-owned resident cell is
unaffected by the bucket being in us-west. If that is false, the single-bucket
topology is dead.

### G8 — failover, and the number worth publishing

Kill a node (SIGKILL, not graceful) holding N owned cells.

- Measure: time to first successful request for an affected cell. Expect ≈ lease
  TTL + restore.
- Verify: zero lost committed writes; fencing epoch increments; no split brain.
- **This number is the direct answer to DO's "until placement recovers"**
  ([[durable-objects-reliability]]) and should be published.

### G9 — partition and self-fencing

Block a node's access to the bucket with iptables while leaving it serving.

- Verify it **stops accepting writes within the TTL** (it cannot fence, so it
  must refuse — the read-only-degraded mode from [[idle-economics]]).
- Verify another node takes over with epoch+1.
- Verify that on heal the old node does not resurrect and write.

### G10 — deploy across the fleet

- `wrangler deploy` a basic DO class; measure deploy → all four nodes serving
  the new version.
- Exercise `--now`, `--drain`, `--canary 25%` ([[deployments]]); verify version
  skew is visible and bounded, and that a `--canary` assignment is stable for a
  given cell across activations.
- Roll back; measure convergence.

### G11 — data integrity under chaos

Known-checksum workload, random node kills, continuous verification that no
committed write is lost and every restore passes its integrity check. This
targets the **#1 reliability risk** — the litestream restore issue cluster
([[litestream-05]]) — which no amount of architecture review can retire.

### G12 — cost validation

Run 30 days; compare the actual bucket bill against the arithmetic in
[[idle-economics]] and [[pricing]] (waker ≈ $0.22/mo, activation ≈ $10/M).
Confirms or corrects the numbers the entire pricing argument rests on.

## Explicitly out of scope

Multi-tenancy (single tenant now, [[product-shape]]); TLS ([[adding-nodes]] —
plaintext on trusted networks, mesh VPN otherwise); LRU shedding/rebalancing
(does not exist yet — so **do not claim "just add a node" relieves load** based
on this cluster, [[adding-nodes]]); region-sharded topology (Phase 2).

## Phase 2 — control plane (celld.dev)

ry, 2026-07-22: validate what it does, and **make sure it's not being pinged
endlessly**. Not first — the runtime must work before the console around it
matters — but it needs its own goals, because an unvalidated control plane is
how a "soft dependency" quietly becomes a hard one.

### CP-1 — chattiness budget

Measure node→control-plane bytes and requests per hour **at idle** (fleet up, no
deploys, no console open). Pre-registered budget in [[spec-sheet]] §9.

Note a persistent connection is _cheaper_ than polling here: a 30 s keepalive is
~50 bytes ≈ 6 KB/hour, where a 60 s poll with request+response headers is ~24
KB/hour. But polling survives NAT and middleboxes with no reconnect logic.
**Measure both and pick on evidence**, not on the assumption that a socket is
more efficient.

### CP-2 — the zero-telemetry claim

Assert the console can render full fleet state — cells, owners, node liveness,
due alarms, stuck fibers, deploy version skew — **from the bucket alone**, with
the node→CP channel carrying nothing but keepalives and nudges
([[product-shape]]). Any datum that turns out to require node telemetry is a
finding: record it and justify it explicitly, because each one re-couples the
control plane to the data path.

### CP-3 — soft dependency (the important one)

Block celld.dev at the firewall on all nodes and assert **zero impact**:

- serving continues (warm and cool paths unaffected);
- `cells deploy` still works via the local shim → bucket → pointer path
  ([[deployments]]);
- alarms still fire — resident scheduler, wake heap, and the in-engine
  per-fleet waker are all bucket-only, no CMCP involvement ([[alarms]]);
- nodes reconnect cleanly when it returns.

If any of these fail, the control plane is a hard dependency and the claim in
[[product-shape]] is false. **This is the highest-value control-plane test.**

### CP-4 — credential scope

Attempt to read cell LTX data using the control plane's vended credentials and
**expect denial**. Turns "we can't read your agents' memory" into an assertion a
customer can verify themselves.

### CP-5 — reconnect storm

Restart the control plane with all nodes connected; assert jittered backoff and
no synchronised reconnect. Trivial at 4 nodes, fatal at 10,000 — so measure the
_jitter distribution_, not just that it recovers.

### CP-6 — deploy nudge propagation

Measure deploy → all nodes serving the new version, with the nudge channel and
with it disabled (poll-only backstop). The gap is the cost of losing the control
plane, and it should be minutes, not hours.

## "Install trivially on any machine" has concrete enemies

ry's framing of the product (2026-07-22) is _install it on any machine and
suddenly have a fleet of DOs_. The things that break "trivially" are mostly in
Phase 0, and they are unglamorous:

- `ulimit -n` defaults to 1024 against ~30k FDs needed at 10k cells (P0-A)
- `fs.inotify.max_user_watches` defaults to ~8192 (P0-A)
- V8's per-process pointer cage may force a multi-process design (P0-B)
- non-root install vs binding port 80 ([[adding-nodes]])
- systemd/launchd unit generation, arch detection, static musl build

None are research problems; all of them are the difference between `curl | sh`
working on a stranger's box and not. **The installer must detect and fix or
loudly refuse each one** — that is what "fail-safe defaults and an installer
that refuses dangerous configurations" cashes out to in practice.

## What this cluster is for

Not a demo. It exists to **falsify**: the wiki currently contains one measured
external fact set and a large volume of arithmetic and inference built on top of
it. Phase 0 alone could invalidate the cost thesis, the wrangler strategy, or
the migration promise — for the price of one VM and a few days.

## Sources

Goals derived from the open items in [[design-principles]] (open tensions),
[[do-cost-crossover]], [[global-topology]], [[deployments]], [[do-migration]],
[[adding-nodes]], [[idle-economics]]. Latency estimates to be replaced by
measurement. Box prices approximate, 2026-07.


