# Idle economics: ownership linger, the wake system, and why cheap = reliable

**Summary.** "Rock solid + very cheap" is not a trade-off in this design — it
is the same requirement stated twice. Both are maximised by minimising what
must be _running_: an idle cell that nobody owns cannot be taken down by a
node dying,
costs nothing but bytes, and has no failover path to get wrong. Reliability by
subtraction. Where the two genuinely diverge is **latency**, and DESIGN.md has
already silently picked latency over idle cost (§ Cold start, mechanism 1:
"sticky ownership makes warm the common case"). This page names that conflict
and resolves it with one policy knob instead of an architecture change.

## The conflict in the current docs

DESIGN.md's cold-start section optimises for warm activation: ownership is
sticky, "moves only on node death or pressure, never per-request," and a
sleeping fleet is thousands of warm cells per node. That is the right call _if_
wake latency is the product metric. It has a cost that is nowhere written down:

**Sticky ownership means idle cells pin a running node.** A fleet that serves no
requests for a week still needs its boxes up, holding NVMe replicas and renewing
leases. That is the precise opposite of serverless. [[design-a-runtime]]
inherits the same assumption ("ownership retained while node lives").

So the design as written is _dense_, not _scale-to-zero_. Those are different
kinds of cheap and we should stop conflating them.

## The knob: linger

Ownership release is already a required code path (clean node shutdown must
release). Promote it to a policy:

| linger     | idle footprint                       | activation                    | deployable as                                    |
| ---------- | ------------------------------------ | ----------------------------- | ------------------------------------------------ |
| ∞ (sticky) | node stays up per owned cell         | warm, <5ms                    | standing fleet (DESIGN.md default)               |
| 30–60s     | node holds nothing after burst       | warm within burst, cool after | standing fleet, but shrinkable                   |
| 0          | **zero** — cell is unowned when idle | cool (see measured wake below) | Cloud Run / Lambda / any scale-to-zero container |

Cool-path latency is MEASURED (p0/REMEASURE-2026-07-24): wake from hibernation
p50 1.9 ms / p99 68 ms; restore 0.72 s at 62 MB of state.

Same binary, same protocol, same bucket layout. Shipped as
`CELLS_LEASE_LINGER_MS` with the lazy-lease lifecycle ([[cmcp-roadmap]] M6):
a lazy node stops renewing after its last cell hibernates and the linger
expires. Per-cell-class linger (an interactive chat cell wants ∞, a
nightly-report agent wants 0) remains a plausible follow-up.

**Reliability dividend.** At `linger=0` an idle cell has _no owner_, so:

- Node death is not an event for it. Nothing to detect, nothing to take over, no
  epoch race, no takeover herd. The failover machinery in [[regional-pinning]]
  only ever runs for cells that were actively serving.
- The orphan-recovery machinery (boot scan, fleet waker — [[alarms]]) has less
  to find.
- The blast radius of losing a node is bounded by _concurrently active_ cells,
  not by cells resident. For an ambient-agent fleet that ratio is enormous.

## The wake system (shipped 2026-07-25, on by default)

Alarms are a function inside celld, not a hosted service. Three tiers, one
durable index ([[alarms]]):

- **Resident**: each cell's own scheduler fires from a cached deadline. ms
  precision, zero bucket ops.
- **Hibernated, node up**: the committed next-alarm time is written as a
  durable wake entry (`wake/<YYYY-MM-DDTHH:MM>/<cell>`) that commits with the
  truth replication itself; hibernation is replica-verified and fails closed.
  The node keeps an in-memory heap of its entries and re-activates cells when
  due. A boot scan after restart and a SIGTERM drain cover deploys.
- **Orphaned**: a per-fleet ADVISORY waker role — one O(due) LIST of the due
  time-bucket per tick, plus one waker-lease GET per node per tick — fires
  alarms whose owner died. It ships in the MIT engine, on by default
  (`CELLS_ALARM_WAKE=off` or `=shadow` opt out). There is no hosted waker and
  no waker billing meter.

The saving property: **the waker is allowed to be unreliable.** Alarm truth
lives only in each cell's own SQLite — `setAlarm` transactionality requires
it; there is no central alarm database — and never in the waker. A waker down
for five minutes fires alarms five minutes late: degraded, never lost, never
early. Contract: at-least-once, never early (within clock skew); alarm
durability inherits the fleet RPO. The p0f simulator models hibernation,
alarms, wake entries, and uncoordinated wakers — 100k adversarial schedules
clean ([[p0/P0F-SIMULATION]]).

Its work is O(due alarms), not O(cells): one LIST per minute of the current
time bucket = 43,200/mo ≈ **$0.22/fleet-mo on S3 Standard**, independent of
fleet size, plus ~$0.017/node-mo of waker-lease GETs at a 60 s tick.

History: the waker was first sketched as "the only always-on component" and a
natural hosted billing meter; retracted 2026-07-23 (ry: "seems good if you're
deploying somewhere serverless, but unclear why it's necessary") in favor of
celld firing its own alarms, with orphans found by an O(cells) ownership
scan. The shipped design keeps the local-firing half, rejects the ownership
scan, and restores a minimal waker as an advisory in-engine role — needed by
any fleet whose nodes can die or deploy, not only scale-to-zero.

## What cheap actually costs (S3 Standard list, 2026-07)

Storage $0.023/GB-mo; PUT $0.005/1k; GET $0.0004/1k.

- **Idle cell**: bytes only — MEASURED at 0 idle bucket ops per cell, with
  three global litestream config keys quieting its timers
  (p0/RESULTS.md:14,89; re-confirmed on real celld,
  p0/REMEASURE-2026-07-24.md:128). 1 MB of LTX ⇒ $0.000023/mo. 10k idle
  cells ⇒ **$0.23/mo**; 100k ⇒ $2.30/mo.
- **Cool activation**: 1 CAS PUT + ~12 GETs ≈ $0.00001 ⇒ **~$10 per million
  activations** (arithmetic, PREDICTED).
- **Node lease**: 1 PUT/30s = $0.43/mo/node ([[object-storage-cas]]).
- **Waker**: $0.22/fleet-mo flat + ~$0.017/node-mo of lease GETs. The
  measured idle floor is therefore zero per cell plus O(1) per fleet per
  wake tick; a fleet next-wake pointer can restore near-zero if it ever
  matters ([[alarms]]).

History: G0.1 first FAILED by ~35,000x — stock litestream 0.5.15 polls every
LTX level of every database on a timer regardless of writes, 242-540 LIST ops
per DB per hour at idle, pricing 10k idle cells at ~$8,000/mo, not $0.23 —
until three config keys found the same day (2026-07-23) took the measurement
to exactly 0 (p0/RESULTS.md).

⇒ **A self-hosted fleet of ~6k mostly-idle cells — the measured density
ceiling for one 8 GB box, memory-bound (REMEASURE-2026-07-24; hibernation
frees threads, not RAM) — is one small box (~$5/mo) + ~$0.67 of bucket
operations + $0.14 of storage: under $6/month all in.** Checkable arithmetic
rather than a benchmark claim. Do not market this number: DO does the same
idle fleet for ~$1/month (5 GB storage free, then $0.20/GB-mo), and
self-hosting cannot beat free on idle fleets at any size. The engineering
stands; the real wedge is resident cells, not idle ones
([[do-cost-crossover]]; marketing claim retracted 2026-07-22).

The important shape: **cost scales with activity and bytes — plus O(1) per
fleet per wake tick while hibernated alarms are pending — never with cells ×
time.** That is the property DO cannot match on a self-hosted footprint, and
it falls out of per-node (not per-cell) leases plus linger.

## Consequences for the two shapes

**Open source / self-host.** Cheapness here is _density_, not scale-to-zero —
given you already run a box, stickiness is free, so keep cells warm on it —
and per [[do-cost-crossover]] that residency is also where the cost argument
against DO actually lives. But `linger=0` still matters for the small user
with three cells who does not want a daemon at all (the always-on toxicity
[[agent-state-market]] recorded from OpenClaw); for them the answer is
scale-to-zero container + platform scheduler.

**Multitenant BaaS.** Sharpen which one is meant, because the two readings land
on opposite sides of [[design-principles]] #11:

- _Multitenant **state** plane_ (we hold buckets + coordination; the customer
  runs the isolates — and the waker, which lives in the engine) — **already
  the sanctioned plan**, principle #11 and DESIGN.md money §2. And the idle
  economics above make it materially stronger than it looked: marginal cost
  of an idle cell ≈ bytes, and private SQLite state has no fraud resale
  value. Near-zero COGS _and_ near-zero fraud value is the rare combination
  that makes a **free tier actually safe** — something that was structurally
  impossible when the product was compute.
- _Multitenant **compute** plane_ (we run customer isolates) — ruled out
  2026-07-16 on Deploy fraud experience, and nothing in the cheapness argument
  changes that calculus; cheap compute is _more_ attractive to card-testers, not
  less.

## Consequences for v2 (inference)

- Add `linger` to the ownership record semantics and to the M2 milestone; write
  the idle-footprint row into the cold-start table so the latency/cost trade is
  explicit rather than assumed.
- The wake index shipped time-bucketed from the start ([[alarms]]) — the
  difference between a waker that costs $0.22/fleet-mo and one that scans the
  fleet.
- Density is benchmarked: ~6k cells per 8 GB box, memory-bound; hibernated
  RSS is ~3.58 MB, so hibernation frees threads, not RAM
  (REMEASURE-2026-07-24). The 10k/node "disk-bound" target is falsified;
  publish the measured number, never the target.
- State the cost model as arithmetic (storage + ops), not as a benchmark — but
  lead with the **resident**-cell comparison, not the idle one
  ([[do-cost-crossover]]); idle is where DO is free.
- The top threat to "rock solid" remains **not** architectural: it is
  litestream, an external dependency — the restore data-loss issue cluster
  ([[litestream-05]]), plus a macOS live-sync defect against which
  replica-verified hibernation fails closed (Linux is the verified platform).
  Litestream is pinned at v0.5.15 and run via a bundled supervisor. The
  mandatory post-restore integrity check and the LTX-reader-in-Rust hedge are
  reliability features, not nice-to-haves. Second: lease correctness must
  rest on fencing epochs, never wall-clock, since litestream's lease has no
  skew compensation ([[object-storage-cas]]).

## Sources

Inference over [[design-a-runtime]], DESIGN.md § Cold start,
[[object-storage-cas]] (pricing, lease economics), [[design-b-library]] (waker
problem), [[design-principles]] #11, [[alarms]] (the shipped wake system),
p0/{RESULTS,REMEASURE-2026-07-24,P0F-SIMULATION}. Prices are AWS S3 Standard
list, us-east-1, as recorded 2026-07.
