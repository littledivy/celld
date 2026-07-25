# Idle economics: ownership linger, the waker, and why cheap = reliable

**Summary.** "Rock solid + very cheap" is not a trade-off in this design — it is
the same requirement stated twice. Both are maximised by minimising what must be
_running_: an idle cell that nobody owns cannot be taken down by a node dying,
costs nothing but bytes, and has no failover path to get wrong. Reliability by
subtraction. Where the two genuinely diverge is **latency**, and DESIGN.md has
already silently picked latency over idle cost (§ Cold start, mechanism 1:
"sticky ownership makes warm the common case"). This page names that conflict
and resolves it with one policy knob instead of an architecture change.

## The conflict in the current docs

DESIGN.md's cold-start section optimises for warm activation: ownership is
sticky, "moves only on node death or pressure, never per-request," and a
sleeping fleet is "10k warm cells per node." That is the right call _if_ wake
latency is the product metric. It has a cost that is nowhere written down:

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
| 0          | **zero** — cell is unowned when idle | cool, ~150ms                  | Cloud Run / Lambda / any scale-to-zero container |

Same binary, same protocol, same bucket layout. `linger` is per-deployment (and
plausibly per-cell-class: an interactive chat cell wants ∞, a nightly-report
agent wants 0). This is a small feature that buys the whole serverless story,
and it should be in M2, not deferred.

**Reliability dividend.** At `linger=0` an idle cell has _no owner_, so:

- Node death is not an event for it. Nothing to detect, nothing to take over, no
  epoch race, no takeover herd. The failover machinery in [[regional-pinning]]
  only ever runs for cells that were actively serving.
- The "orphaned ownership" background scan in [[design-a-runtime]] loses most of
  its work.
- The blast radius of losing a node is bounded by _concurrently active_ cells,
  not by cells resident. For an ambient-agent fleet that ratio is enormous.

## The waker is NOT irreducible — corrected 2026-07-23, built 2026-07-25

> **Built 2026-07-25 ([[alarms]]), superseding the paragraph below in both
> directions.** The per-node wake index exists (an in-memory heap over
> durable `wake/<minute>/<cell>` bucket entries that commit with truth
> replication), and the "ownership scan" never happened — orphaned alarms
> are found by a per-fleet ADVISORY waker role doing an O(due) LIST per
> tick, plus a boot scan after restart. The waker is required for any
> fleet whose nodes can die or deploy, not only scale-to-zero; it ships in
> the MIT engine, on by default (`CELLS_ALARM_WAKE=off` opts out).

> **ry, 2026-07-23: "I don't understand the waker exactly — seems good if you're
> deploying somewhere serverless, but unclear why it's necessary." Correct, and
> the section below over-elevated it.** Alarms are a **function inside celld**,
> not a service. A running node knows the next-alarm time for every cell it owns
> (mirrored from each cell's SQLite into a per-node wake index), sets a timer,
> and activates the cell when due — purely local, no external component. If the
> owner dies with alarms pending, any surviving node finds them on its ownership
> scan and takes over. **A standing fleet (the normal self-hosted case) needs no
> separate waker; celld fires its own alarms.** A dedicated waker is needed ONLY
> for scale-to-zero / serverless deployments where no node is always on — and
> there a platform scheduler (Cloud Scheduler, EventBridge, cron) usually
> substitutes for it. The "only always-on component" and "natural billing meter"
> claims below are retracted: in a standing fleet the always-on component is
> celld itself.

## The waker (serverless-only convenience)

Alarms are the only thing that forces something to be always-on;
[[design-b-library]] already identified this as what unravels a library into a
runtime. If a cell must wake at 03:00, something must be alive at 03:00.

The saving property: **the waker is allowed to be unreliable.** Alarm state
lives in the cell's own SQLite and in the bucket, never in the waker. A waker
down for five minutes fires alarms five minutes late — a degradation, not a
correctness violation, and never a lost alarm. So the one always-on component is
also the one component whose failure is benign. Design it as the cheapest, most
disposable process in the system.

Make its work O(due alarms), not O(cells): a **time-bucketed wake index** in the
bucket (`wake/<YYYY-MM-DDTHH:MM>/<cell>`), so the waker does one LIST per minute
of the current bucket. One LIST/min = 43,200/mo ≈ **$0.22/mo on S3 Standard**,
independent of fleet size. A hosted deployment can substitute the platform
scheduler (Cloud Scheduler, SQS delayed messages, a cron trigger) and have no
process of its own at all.

## What cheap actually costs (S3 Standard list, 2026-07)

Storage $0.023/GB-mo; PUT $0.005/1k; GET $0.0004/1k.

- **Idle cell**: bytes only. 1 MB of LTX ⇒ $0.000023/mo. 10k idle cells ⇒
  **$0.23/mo**; 100k ⇒ $2.30/mo.
- **Cool activation**: 1 CAS PUT + ~12 GETs ≈ $0.00001 ⇒ **~$10 per million
  activations.**
- **Node lease**: 1 PUT/30s = $0.43/mo/node ([[object-storage-cas]]).
- **Waker**: $0.22/mo, flat — plus one waker-lease GET per node per tick
  (~$0.02/node-mo at 60 s). Measured idle is therefore O(1) per fleet per
  tick, not literally zero; a fleet next-wake pointer can restore near-zero
  if it ever matters ([[alarms]]).

⇒ **A self-hosted fleet of 10k mostly-idle cells: one small box
(~$5/mo) + ~$0.90 of bucket operations + $0.23 of storage — under $6/month all
in.** Checkable arithmetic rather than a benchmark claim. (Density target of 10k
hibernated cells/node is a DESIGN.md _target_, not yet a measurement — it must
be benchmarked before the claim ships.)

> **MEASURED 2026-07-23 — G0.1 FAILED. The arithmetic below is wrong by
> ~35,000x.** Stock litestream 0.5.15 polls every LTX level of every database on
> a timer, **independent of whether the DB changed**: 242-540 LIST ops per DB
> per hour at idle, measured on a real box (`p0/RESULTS.md`). That is
> ~$0.79-0.88 per idle
>
>> cell per month, so 10k idle cells cost **~$8,000/mo, not $0.23**. Idle cells
>> do NOT cost bytes only. The fix is to own the LTX write/compaction path
>> rather than shelling out to litestream (+4-6 weeks); until then every
>> idle-cost claim on this page is void.
>
> **SUPERSEDED 2026-07-23 later the same day — G0.1 PASSES with
> configuration.** Three global litestream config keys quiet the timers;
> measured 0 idle ops (`p0/RESULTS.md:14,89`, re-confirmed on real celld in
> `p0/REMEASURE-2026-07-24.md:128`). The claims on this page stand as
> written, with the wake-tick amendment above.

**Correction 2026-07-22 — do not use this as marketing.** I originally called
the $6/month figure "the number the OSS README should lead with." It is a losing
number: DO does the same 10k idle cells for ~$1/month (5 GB storage free, then
$0.20/GB-mo). Self-hosting cannot beat free on idle fleets at any size. The
engineering above stands; the marketing claim is retracted, and the real wedge
is resident cells, not idle ones. See [[do-cost-crossover]].

The important shape: **cost scales with activity and bytes, never with cells ×
time.** That is the property DO cannot match on a self-hosted footprint, and it
falls out of per-node (not per-cell) leases plus linger.

## Consequences for the two shapes

**Open source / self-host.** Cheapness here is _density_, not scale-to-zero —
given you already run one box for the waker, stickiness is free, so keep cells
warm on it — and per [[do-cost-crossover]] that residency is also where the cost
argument against DO actually lives. But `linger=0` still matters for the small
user with three cells who does not want a daemon at all (the always-on toxicity
[[agent-state-market]] recorded from OpenClaw); for them the answer is
scale-to-zero container + platform scheduler.

**Multitenant BaaS.** Sharpen which one is meant, because the two readings land
on opposite sides of [[design-principles]] #11:

- _Multitenant **state** plane_ (we hold buckets + coordination + waker;
  customer runs the isolates) — **already the sanctioned plan**, principle #11
  and DESIGN.md money §2. And the idle economics above make it materially
  stronger than it looked: marginal cost of an idle cell ≈ bytes, and private
  SQLite state has no fraud resale value. Near-zero COGS _and_ near-zero fraud
  value is the rare combination that makes a **free tier actually safe** —
  something that was structurally impossible when the product was compute.
- _Multitenant **compute** plane_ (we run customer isolates) — ruled out
  2026-07-16 on Deploy fraud experience, and nothing in the cheapness argument
  changes that calculus; cheap compute is _more_ attractive to card-testers, not
  less.

## Consequences for v2 (inference)

- Add `linger` to the ownership record semantics and to the M2 milestone; write
  the idle-footprint row into the cold-start table so the latency/cost trade is
  explicit rather than assumed.
- Design the wake index as time-bucketed keys from the start — it is the
  difference between a waker that costs $0.22/mo and one that scans the fleet.
- Benchmark hibernated-cells-per-node before publishing any density number.
- State the cost model as arithmetic (storage + ops), not as a benchmark — but
  lead with the **resident**-cell comparison, not the idle one
  ([[do-cost-crossover]]); idle is where DO is free.
- The top threat to "rock solid" remains **not** architectural: it is the
  litestream restore data-loss issue cluster ([[litestream-05]]), an external
  dependency. Mandatory post-restore integrity check and the LTX-reader-in-Rust
  hedge are reliability features, not nice-to-haves. Second: lease correctness
  must rest on fencing epochs, never wall-clock, since litestream's lease has no
  skew compensation ([[object-storage-cas]]).

## Sources

Inference over [[design-a-runtime]], DESIGN.md § Cold start,
[[object-storage-cas]] (pricing, lease economics), [[design-b-library]] (waker
problem), [[design-principles]] #11. Prices are AWS S3 Standard list, us-east-1,
as recorded 2026-07.


