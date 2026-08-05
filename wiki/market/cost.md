# Cost: idle economics and the DO crossover

**Summary.** Merged from `idle-economics.md` and `do-cost-crossover.md`
(2026-08-04). Two findings, one page. First: "rock solid + very cheap" is the
same requirement stated twice — both are maximised by minimising what must be
_running_; an idle cell that nobody owns cannot be taken down by a node dying,
costs nothing but bytes, and has no failover path to get wrong. Reliability by
subtraction. Second: "can you run cheap cells, or only at scale?" is a
**residency** question, not a scale question. DO charges nothing for an idle
object and ~$4.15/month for a resident one; a self-hosted box charges a fixed
floor and nothing for residency. Self-hosting loses on price for light
inactive fleets _at any size_ — you cannot beat free with a VPS — and wins
by ~9-27x the moment cells must stay resident. Crossover: **~2 always-resident
cells**.

## The shape of the cost model

**Cost scales with activity and bytes — plus O(1) per fleet per wake tick
while inactive cells have alarms pending — never with cells × time.** That is
the property DO cannot match on a self-hosted footprint, and it falls out of
per-node (not per-cell) leases plus linger.

### The linger knob

Sticky ownership (DESIGN.md's cold-start default) optimises warm activation
but means idle cells pin a running node — _dense_, not _scale-to-zero_.
Ownership release is a required code path anyway (clean shutdown), promoted to
a policy:

| linger     | idle footprint                       | activation                    | deployable as                                    |
| ---------- | ------------------------------------ | ----------------------------- | ------------------------------------------------ |
| ∞ (sticky) | node stays up per owned cell         | warm, <5ms                    | standing fleet (DESIGN.md default)               |
| 30–60s     | node holds nothing after burst       | warm within burst, cool after | standing fleet, but shrinkable                   |
| 0          | **zero** — cell is unowned when idle | cool (measured below)         | Cloud Run / Lambda / any scale-to-zero container |

Cool-path latency is MEASURED
([REMEASURE-2026-07-24](../history/p0/REMEASURE-2026-07-24.md)): activation of
an evicted cell p50 1.9 ms / p99 68 ms; restore 0.72 s at 62 MB of state. The
1.9 ms is a same-node activation that reuses the local snapshot, not a wake
from hibernation — at `linger=0` the cell is unowned, which is *inactive*, and
an inactive cell by definition kept no sockets and no host. Naming it
hibernation contradicted the "unowned when idle" row directly above it. Same
binary, same protocol, same bucket layout; shipped as `CELLS_LEASE_LINGER_MS`
with the lazy-lease lifecycle.

**Reliability dividend.** At `linger=0` an idle cell has _no owner_: node
death is not an event for it — nothing to detect, no takeover, no epoch race —
and the blast radius of losing a node is bounded by _concurrently active_
cells, not cells resident.

### The wake system (shipped 2026-07-25, on by default)

Alarms are a function inside celld, not a hosted service. Three tiers, one
durable index ([[alarms]]):

- **Resident**: the cell's own scheduler fires from a cached deadline. ms
  precision, zero bucket ops.
- **Hibernated, node up**: the committed next-alarm time is written as a
  durable wake entry (`wake/<YYYY-MM-DDTHH:MM>/<cell>`) that commits with the
  truth replication itself; eviction is replica-verified and fails closed.
  A boot scan after restart and a SIGTERM drain cover deploys.
- **Orphaned**: a per-fleet ADVISORY waker role — one O(due) LIST of the due
  time-bucket per tick, plus one waker-lease GET per node per tick — fires
  alarms whose owner died. It ships in the Apache-2.0 engine, on by default
  (`CELLS_ALARM_WAKE=off` or `=shadow` opt out). There is no hosted waker and
  no waker billing meter.

The saving property: **the waker is allowed to be unreliable.** Alarm truth
lives only in each cell's own SQLite, never in the waker. A waker down for
five minutes fires alarms five minutes late: degraded, never lost, never
early. Contract: at-least-once, never early (within clock skew); alarm
durability inherits the fleet RPO. The simulator models eviction, alarms,
wake entries, and uncoordinated wakers
([P0F-SIMULATION](../history/p0/P0F-SIMULATION.md); the coverage now lives in
`tests/dst`).

Waker work is O(due alarms), not O(cells): one LIST per minute of the current
time bucket = 43,200/mo ≈ **$0.22/fleet-mo on S3 Standard**, independent of
fleet size, plus ~$0.017/node-mo of waker-lease GETs at a 60 s tick.

## What cheap actually costs (S3 Standard list, 2026-07)

Storage $0.023/GB-mo; PUT $0.005/1k; GET $0.0004/1k.

- **Idle cell**: bytes only — MEASURED at 0 idle bucket ops per cell
  ([RESULTS](../history/p0/RESULTS.md):14,89; re-confirmed on real celld,
  [REMEASURE-2026-07-24](../history/p0/REMEASURE-2026-07-24.md):128). 1 MB of
  LTX ⇒ $0.000023/mo. 10k idle cells ⇒ **$0.23/mo**; 100k ⇒ $2.30/mo.
- **Cool activation**: 1 CAS PUT + ~12 GETs ≈ $0.00001 ⇒ **~$10 per million
  activations** (arithmetic, PREDICTED).
- **Node lease**: 1 PUT/30s = $0.43/mo/node.
- **Waker**: $0.22/fleet-mo flat + ~$0.017/node-mo of lease GETs.

### The G0.1 history: why "idle = zero ops" is asserted, never assumed

G0.1 first FAILED by ~35,000x. Stock litestream 0.5.15 polled every LTX level
of every database on a timer regardless of writes — **242-540 LIST ops per DB
per hour at idle** — pricing 10k idle cells at **~$8,000/mo, not $0.23**.
Three config keys found the same day (2026-07-23) took the measurement to
exactly 0 ([RESULTS](../history/p0/RESULTS.md)).

Litestream has since been removed from the engine; replication is the
in-process Rust replicator (`celld/crates/ltx`). The lesson outlives the
dependency: an idle-polling default anywhere in the replication path is a
four-orders-of-magnitude cost bug that no code review flags and only a
bucket-op meter catches. **"An idle cell costs zero bucket ops" must be
RE-ASSERTED against the ltx replicator by measurement, and kept as a standing
gate, not inherited from the old result.**

### Self-hosted floor, and why not to market it

A fleet of ~6k mostly-idle cells — the measured density ceiling for one 8 GB
box, memory-bound (REMEASURE-2026-07-24; eviction frees threads, not RAM;
evicted RSS ~3.58 MB — measured on cells out of memory but still registered
on the node, so neither hibernated nor cleanly inactive) — is one small box
(~$5/mo) + ~$0.67 of bucket ops +
$0.14 of storage: **under $6/month all in**. Checkable arithmetic, not a
benchmark claim. Do not market it: DO does the same idle fleet for ~$1/month
(5 GB storage free, then $0.20/GB-mo), and self-hosting cannot beat free on
idle fleets at any size. The engineering stands; the wedge is resident cells
(marketing claim retracted 2026-07-22).

## The DO tariff, exactly (2026-06-19 list)

Full table in `raw/2026-06-19-cloudflare-do-pricing.md`.

- **Free plan**: 13,000 GB-s of duration per day — ≈1.2 always-resident
  objects run at $0, permanently.
- **Workers Paid, $5/mo**: 400,000 GB-s/month included (again ≈1.2
  always-resident objects), then $12.50/M GB-s. Duration is billed on the
  128 MB allocation "regardless of actual usage," for all wall-clock time the
  object is active **or idle in memory but unable to hibernate**.
- Rows written: 50M/month included, then $1.00/M. Rows read: **25
  billion**/month included — reads are effectively free on DO, and any pitch
  implying otherwise is dishonest.
- Requests: 1M/month included, then $0.15/M. Storage: 5 GB-month included,
  then $0.20/GB-month (~9x S3 Standard's $0.023, but the 5 GB floor swallows
  small fleets).

### The one number that decides it

A month is 2,592,000 s. One DO that stays resident burns 2,592,000 × 0.128 GB
= **331,776 GB-s** — so 1.2 always-resident objects exhaust the entire monthly
allowance, and each one after that costs:

> **~$4.15 per always-resident cell per month.**

| always-resident cells | DO duration cost      | self-hosted      |
| --------------------- | --------------------- | ---------------- |
| 1                     | $0 (inside allowance) | ~$5 box          |
| 2                     | ~$4/mo                | ~$5 box          |
| 10                    | ~$36/mo               | ~$5–10 box       |
| 100                   | ~$410/mo              | ~$10–20 box      |
| 1,000                 | ~$4,140/mo            | one or two boxes |

Hibernating fleets, by contrast:

| workload                                     | DO                                    | self-hosted |
| -------------------------------------------- | ------------------------------------- | ----------- |
| 10 cells, hourly wake, light writes          | **$0**                                | ~$5 box     |
| 10k idle cells (1 MB each)                   | **~$1/mo** (5 GB free + 5 GB × $0.20) | ~$6/mo      |
| 10k cells, hourly wake, 50 rows written/wake | ~$310/mo (360M rows)                  | ~$20–60     |

Both columns assume cells leave memory between wakes, and both sides now do:
alarm-driven cells go inactive and are woken by the in-engine waker
([[alarms]]).

> **History.** Until 2026-07-25 celld's scheduler pinned alarm-bearing cells
> resident, so our column was fiction for alarm-driven fleets — the duty-cycle
> argument inverted against us by up to ~50x. Fixed by alarm wake (tiers 1-3).

### You are billed for waiting

Duration is **wall-clock**, not CPU. An agent blocked on a 60-second LLM
response is billed 60s × 128 MB = 7.68 GB-s having consumed no CPU — and the
Agents SDK's prescribed `keepAlive()`/`runFiber()`
([[durable-execution-fibers]]) exists precisely to hold the object resident
across such waits. Agent workloads are almost entirely I/O wait on model
providers. Self-hosted, a blocked isolate is RAM and zero CPU.

### Conservative numbers

Using a hostile **30 MB per resident cell** and ~6 GB usable on an 8 GB box ⇒
~200 cells/node. The measured marginal is far better — **3.32 MB per trivial
resident cell, ~1,800/box** (REMEASURE-2026-07-24 §2) — so 30 MB reads as "a
cell holding ~27 MB of app state," kept deliberately.

| 100 resident agents | DO duration | self-hosted                       | ratio |
| ------------------- | ----------- | --------------------------------- | ----- |
| 24/7 resident       | ~$410/mo    | 8 GB box + bucket ≈ $15           | ~27x  |
| 8 h/day resident    | ~$133/mo    | same $15 (the box is rented 24/7) | ~9x   |

**~9x is the number to quote**, not 100x. It survives a hostile memory
assumption, a partial-residency workload, and paying for a box around the
clock. It does not survive genuinely idle, inactive agents — see above.
Billing-unit gap, stated separately: DO charges 128 MB per object "regardless
of actual usage"; at a 30 MB footprint you pay 4.3x the memory you use, at the
measured 3.32 MB marginal ~39x.

### Two conditions attach to every ratio on this page

- **Duty cycle.** DO bills duration only while an object is executing or
  unable to hibernate. A bursty agent (100 turns/day × 20 s) has a ~2% duty
  cycle, so $4.15/cell/mo applies only to genuinely continuous work. **The
  defensible general ratio is ~5-10x, not 30-100x**; the resident tables are a
  labelled upper bound for non-hibernatable workloads.
- **Bucket request costs.** The ratios count compute only. Steady-state LTX
  replication is noise for quiet fleets but reaches ~$2/cell/month for
  continuously writing cells, collapsing the write-heavy advantage from ~100x
  to **~3.5x** ([[spec-sheet]] §6). Every ratio holds with "residency-
  dominated, low write rate" attached — the ambient-agent workload we target,
  stated rather than assumed.

## Consequences, stated plainly

1. **The idle fleet is not the headline.** "10k mostly-idle cells for under
   $6/month" loses to DO's ~$1. The idle-cost work stands as engineering
   (reliability by subtraction); it fails as marketing.
2. **DO's cheapness is entirely a subsidy for leaving memory.** The 128 MB ×
   wall-clock meter is the real price; every DO best practice is downstream of
   dodging it.
3. **Self-hosting has no duration meter at all.** Residency is free; density
   is the only limit. `linger=0` competes where DO is free; `linger=∞` sticky
   residency competes where DO charges $4.15/cell/mo — so DESIGN.md's
   sticky-ownership default is competitively correct, not just
   latency-correct.
4. **The winning benchmark is the resident agent.** 100 always-connected
   agents: DO ~$410/mo, self-hosted one small box. That is the ambient-agent
   workload this project targets — long-lived connections, in-memory context,
   streaming, loops that cannot hibernate between turns. Density is measured:
   3.32 MB marginal, ~1,800 trivial resident cells on an 8 GB box; the binding
   limit is application state, which the customer controls.
5. **Below the crossover, do not pitch price.** For a handful of inactive
   cells DO is free and a VPS is $5. The honest pitch there is control, no
   lock-in, inspectable state, local dev, and legible failure
   ([[do-reliability]]) — never cost.
6. **The floor is the whole problem at small scale — so remove it.** A
   separate daemon has a hard ~$2-5/mo floor (Hetzner CX22 ≈ €3.79, Fly
   shared-cpu-1x ≈ $1.94). The library shape ([[comparison]]) has a
   floor of **zero** for anyone already running a process — the only
   configuration that beats DO's free tier.
7. **Fleet shapes.** Self-host cheapness is _density_ (given a box,
   stickiness is free). A multitenant **state** plane (customer runs the
   isolates; we hold buckets + coordination) inherits the idle economics:
   marginal cost of an idle cell ≈ bytes, and private SQLite state has no
   fraud resale value — near-zero COGS plus near-zero fraud value makes a
   free tier actually safe. A multitenant **compute** plane stays ruled out
   (2026-07-16, Deploy fraud experience); cheap compute attracts
   card-testers.

## Where DO genuinely wins, and we should say so

Reads are free to 25 billion rows/month. Idle objects cost storage only. There
is no box to patch, monitor, or back up — the operational floor, not the
dollar floor, is DO's real moat. A read-heavy, cleanly-inactive, low-write
workload under a few thousand cells has no cost argument for leaving, and
pretending otherwise costs more than it gains.

## Sources

`raw/2026-06-19-cloudflare-do-pricing.md` (DO pricing, page updated
2026-06-19, fetched 2026-07-22); arithmetic is ours: 30-day month, 128 MB
allocation, list prices, no committed-spend discounts. S3 prices are AWS
Standard list, us-east-1, as recorded 2026-07. Measured density and idle ops:
[RESULTS](../history/p0/RESULTS.md),
[REMEASURE-2026-07-24](../history/p0/REMEASURE-2026-07-24.md). Wake system:
[[alarms]]. Self-hosted box prices are public list rates as of 2026-07 and
were not re-verified.
