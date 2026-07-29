# Pricing: resident cells, under the cheapness ceiling

**Summary.** The landing page currently publishes the optional Managed Control
Plane at **$10 per 1,000 resident cell-months, prorated** (`$0.01` per
resident cell-month). The MIT engine remains **$0 forever**, with no account
or hosted dependency. A resident cell-month is a time integral, not a peak or
a count of distinct cells: 30 days of one authoritative in-memory cell. The
recommended executable interpretation of “billing begins past the modeled
Cells/DO crossover” is a two-resident-cell-month allowance per billing account,
then the linear rate. That allowance is a proposal until the chart, contract,
meter, and invoice tests adopt the same formula; production billing has not
shipped.

The rate returned to **$10 per 1,000** on 2026-07-28, when the cost chart's
node price was corrected from $8 (Hetzner EU) to $48 (us-east list) and $5 /
1,000 no longer reflected the value delivered. The **first 1,000 free** tier
that accompanied the original $10 price is _not_ restored: the allowance is
still the two-cell-month crossover rule below. The old managed-storage rates
on this page likewise predate a
recoverable billing source and are not a current public commitment. BYO bucket
remains the escape from managed-storage custody while retaining the rest of
the control plane.

History: this page walked per-cell → per-node ($1, 5 free; ry 2026-07-22) →
per-seat ("price the workflow, not the infrastructure") → flat self-serve
Tailscale shape → per cell under management (ry, 2026-07-23: "pricing is
probably number of cells — our previous version") → shipped as resident-cell
metering (ry, 2026-07-25, initially "$10 / 1000 cells" with the first 1,000
free) → $5 / 1,000 beginning near the modeled cost crossover (ry, 2026-07-27)
→ **$10 / 1,000 resident cell-months, same crossover allowance** (ry,
2026-07-28). The workflow/seats thesis was overtaken by
events; what survived every iteration is the constraint, not the unit:
**linear, published, self-serve — checkout is a button, not a call**
([[maintenance-free]]).

## Why resident cells is the right unit

- **A value metric, not an infra meter** — like Linear charging per user
  whether or not they log in. Density inverts from adversarial to aligned:
  better density → the customer packs the same fleet on fewer boxes → _their_
  bill drops → they still have the same cells → our revenue holds, and they
  can afford more cells. Per-node had the opposite property: shipping the
  density improvement we are proudest of would cut our own revenue.
- **Resident-only fixes the idle-heavy failure.** An earlier flat per-cell
  fee was ~3% of a resident-heavy fleet's infra spend but ~100% of an
  idle-heavy one's — and idle-heavy is the target workload, exactly where DO
  is near-free ([[do-cost-crossover]]). Hibernated cells now cost the
  customer ~nothing ([[idle-economics]]) and cost us nothing to manage, so
  they are free. The fee lands only on resident-heavy fleets, which are the
  fleets avoiding real DO money (table below).
- **Not coupled to box shape or seats.** Box resizing moved the per-node fee
  4x on an unrelated decision; seats leak through shared logins. Residency is
  aggregated once per billing account across every fleet and environment, so
  fleet fragmentation does not multiply an allowance. Because the engine is
  MIT and customer-controlled, no self-reported meter is cryptographically
  tamper-proof; low-dollar self-serve billing is authenticated best-effort
  telemetry plus contract, while enterprise plans can use commitments and
  audit terms.
- **Matches v1**, which priced per cell — real operating evidence.

## Exact billing unit

Do not bill peak resident cells or distinct cells seen during a month. Both
punish bursty workloads and contradict the hibernation argument. Integrate
authoritative residency over time:

```
resident_cell_seconds
  = integral(authoritative resident logical cells, dt)

resident_cell_months
  = resident_cell_seconds / 2,592,000
```

`2,592,000` is 30 days in seconds, matching the landing-page cost model. This
is a fixed usage unit rather than “one calendar month,” so a cell resident
through all 31 days contributes `1.0333` cell-months and one resident through
28 days contributes `0.9333`. The invoice should call the unit a **30-day
resident cell-month** and may also show resident cell-hours.

A cell starts accruing when its isolate enters the resident state and it holds
current authoritative ownership. It stops accruing when it hibernates,
releases ownership, terminates, or is fenced. Busy cells and idle cells that
remain in memory both count. These do not:

- hibernated cells, including host-held hibernatable WebSockets;
- failed activations that never enter the resident state;
- internal/system cells;
- stale or fenced copies after ownership moves;
- duplicate process copies during failover or migration.

The logical ownership rule matters: bill one cell, not one process containing a
copy. Short activations retain their fractional time. Never round per cell or
per window; round only the final invoice currency amount.

### Crossover allowance

The recommended billing formula is:

```
account_resident_cell_months = sum(all fleets and environments)
billable_resident_cell_months = max(0, account_resident_cell_months - 2)
managed_control_plane_charge = billable_resident_cell_months * $0.01
```

The fixed two-cell-month allowance encodes the modeled Cells/DO crossover
without making a customer contract depend on future Cloudflare or VM prices.
It applies once per billing account per monthly billing period, not once per
fleet. A short first period may receive the full allowance; that customer-
favouring rule is simpler than prorating pennies and must not be reset by
cancel/recreate churn.

The landing chart currently implements a different discontinuous rule: zero
while modeled DO cost is at or below modeled Cells cost, then `$0.01` times
**all** resident cells. At twenty continuously resident cells it therefore
shows `$0.20`, while the allowance formula invoices `$0.18`. Before charging anyone,
choose one rule and make the chart, pricing card, contract, meter, preview, and
invoice fixtures identical. The allowance formula is preferred because a
customer can calculate it without replaying our infrastructure-cost model.

| account resident cell-months | billable | control-plane charge |
| ---------------------------: | -------: | -------------------: |
|                            1 |        0 |                $0.00 |
|                            2 |        0 |                $0.00 |
|                           10 |        8 |                $0.04 |
|                          100 |       98 |                $0.49 |
|                        1,000 |      998 |                $4.99 |
|                       10,000 |    9,998 |               $49.99 |

Small invoices should carry forward rather than causing a card charge every
month. Carry-forward is a collection policy, not a usage discount: the invoice
must still expose the accrued quantity and amount.

## Meter and ledger

The current authenticated advisory presence heartbeat reports a per-process
`owned_cells` gauge every 30 seconds. Gauges are useful for the console but are
not a sufficient billing record: a dropped connection creates an ambiguous
gap, and summing samples introduces sampling error.

Add a monotonic `resident_cell_ms_total` counter per node session. Update it on
every resident-count transition and before each heartbeat by integrating the
previous count over elapsed monotonic time. Report the cumulative counter on
the existing presence socket. CMCP converts accepted cumulative samples into
replay-safe deltas and persists closed five-minute windows:

```
resident_usage_window(
  billing_account_id,
  fleet_id,
  environment_id,
  node_session_id,
  window_start,
  window_end,
  resident_cell_ms,
  meter_version,
  source_sequence,
  received_at
)
```

Requirements:

1. The runtime keeps accumulating locally while CMCP is unavailable and
   reports the cumulative value after reconnect.
2. Duplicate and reordered heartbeats cannot add usage twice. Closed-window
   upserts use monotonic `MAX`, like the existing lease operational series.
3. A graceful disconnect flushes the final counter. A process hard-kill may
   lose at most one heartbeat tail; resolve ambiguity in the customer's favour.
4. Five-minute windows never straddle a billing boundary. Corrections create
   an auditable replacement/backfill rather than mutating issued truth in
   place.
5. CMCP aggregates usage by billing account. Fleet/environment/node dimensions
   remain available for explanation, but do not receive separate allowances.
6. Billing failure, delinquency, or missing telemetry can warn and eventually
   suspend managed-control-plane mutations. It must never stop the MIT engine,
   revoke customer-owned bucket access, fence a cell, or enter the serving and
   ownership paths.

CMCP's durable usage ledger is the billing source of record. Orb, Stripe, and
invoice previews are downstream projections that must be reproducible from
it. Do not emit one vendor event per cell or heartbeat. Emit one event per
closed fleet window with a deterministic idempotency key such as
`resident:v1:<fleet>:<window-start>` and a numeric
`resident_cell_seconds` property.

## Billing system: Orb versus Stripe

The old launch plan said Orb would earn its keep only when a usage dimension
shipped. Resident cell-time is now exactly that dimension.

Orb is a strong functional fit for the downstream billing layer: raw
idempotent events, numeric `SUM` and custom SQL metrics, reversible backfills,
plan/version migrations, usage and spend alerts, and Stripe-backed collection.
The billable metric can be:

```sql
SELECT SUM(resident_cell_seconds) / 2592000.0
FROM events
WHERE event_name = 'resident_cell_seconds'
```

Apply a usage allowance of `2` to that metric and a unit price of `$0.01`,
billed monthly in arrears. Keep the raw event dimensions for customer-visible
fleet breakdowns, but apply the allowance after account-wide aggregation.

Orb is not automatically the economic choice. Its public pricing is custom and
based partly on billings and event volume; this product's ARPU begins in
pennies. Obtain a quote and send closed-window aggregates rather than
heartbeats. Stripe Meters is adequate for one linear `SUM` metric and can
remain the initial invoicing/collection path if Orb's cost or integration
weight is disproportionate. Orb becomes materially more valuable when managed
storage adds stored-byte, Class A/B operation, credits, corrections, plan
versions, and enterprise terms.

Rollout:

1. Ship and soak the internal meter and durable ledger without charging.
2. Generate customer-visible shadow statements from the ledger.
3. Dual-run at least two billing periods through Orb test mode and/or Stripe
   test meters; reconcile every quantity and invoice.
4. Exercise disconnect, replay, duplicate, late-window, month-boundary,
   correction, cancellation, and small-balance fixtures.
5. Enable collection only after the published formula and shadow invoices
   agree exactly.

## The cheapness ceiling

The finding that outlived every superseded unit on this page: **the product's
pitch is that infrastructure becomes very cheap, so any
percentage-of-infrastructure price is a fraction of a deliberately tiny
number.** At the fleet scales below, modeled base infrastructure spend is
$9–170/month; 3% of even the top row is pocket change and would require
~19,600 such fleets for $100k MRR. This is the quantitative form of ry's
"control-plane only is too thin" (2026-07-16). The published shape partially
escapes it by metering resident time: a value unit priced against the avoided
DO bill, not a percentage of the crushed infrastructure number. It does not
make the control plane a large revenue line. Managed storage may eventually
add real custody and margin, but its old ~10x markup proposal is not a current
price and paid managed-storage billing remains unresolved.

## Scaling by resident cells, with the DO bill alongside

Assumptions: DO duration $12.50/M GB-s after 400,000 GB-s included; one
always-resident 128 MB object burns 331,776 GB-s/month ⇒ **DO ≈ $4.15 × N −
$5**. The landing chart shows one Cells total, with the managed control plane
included: whole **$48 / 8 GB nodes** (DigitalOcean basic 4 vCPU / 8 GB,
us-east on-demand list — Vultr $40, Lightsail $44, GCP e2-standard-2 $49 sit in
the same band; the older $8 figure was Hetzner CX32 in the EU and does not
match the us-east-1 bucket the rest of the model prices), each capped at
**1,000 resident cells**, plus bucket coordination and the control-plane fee.
It buys `ceil(N / 1000)` nodes, so its line is a step function, not prorated
RAM. This is not a claim that a large production fleet should keep buying
identical small VMs. Bigger machines, workload-aware placement, redundancy,
and volume pricing belong in a real capacity plan.

The 1,000-cell cap is the top of the **measured** range, not the ceiling:
trivial resident cells measured **3.7 MB marginal RSS settled and 4.2 MB at a
replication peak**, linear to 1,000 (REMEASURE-2026-07-29), so 1,000 × 4 MB is
~4 GB of an 8 GB node and the ~1,620 implied by extrapolating the slope is
deliberately not monetized. It is the same trivial-idle-cell
condition every other input to the chart assumes (4 MB RSS, 5 MB of state per
cell, DO's 128 MB always-resident object). The remaining ~4 GB is explicit
room for OS and base processes, activation and ownership churn, application
heaps, file cache, and CPU headroom — 1,000 resident cells is also 1,000 OS
threads, which binds before RAM does on a 4 vCPU box. Application traffic and writes can require still more compute
and bucket operations; the chart is the resident fleet's base cost. Fee =
`$0.01` per resident cell-month after the proposed two-cell-month account
allowance.

| resident cells (24/7) | Cloudflare DO | Cells base infra | control plane | Cells total | customer saves |
| --------------------- | ------------- | ---------------- | ------------- | ----------- | -------------- |
| 1                     | $0            | ~$49             | $0.00         | ~$49        | **−$49**       |
| 10                    | $36           | ~$49             | $0.08         | ~$49        | **−$13**       |
| 100                   | $410          | ~$49             | $0.98         | ~$50        | ~$360          |
| 500                   | $2,069        | ~$49             | $4.98         | ~$54        | ~$2,015        |
| 1,000                 | $4,142        | ~$49             | $9.98         | ~$59        | ~$4,083        |
| 5,000                 | $20,731       | ~$243            | $49.98        | ~$293       | ~$20,438       |
| 10,000                | $41,467       | ~$486            | $99.98        | ~$586       | ~$40,881       |

Caveats that keep this honest: DO figures are **duration only** (requests,
rows and storage add to their side, so DO is understated), and they assume
work that genuinely cannot hibernate — see the duty-cycle correction below.
The crossover is visible in the first two rows: **below ~12 resident cells
self-hosting loses**, because a box costs more than DO's free allowance.

What the table says: the public comparison should price the control plane in,
not draw a cheaper self-hosted line and ask the reader to mentally add the
product. The fee is still noise against the avoided bill (~0.1%), starts before
a customer reaches 1,000 residents, and leaves the customer virtually all of
the saving.

## Duty cycle: the honest ratio is ~5-10x, not 38-58x

Cloudflare's own wording (`raw/2026-06-19-cloudflare-do-pricing.md`): duration
is billed "while the Durable Object is **actively running or is idle in
memory but unable to hibernate**"; hibernation-eligible objects are not
billed even before the runtime hibernates them. So $4.15/cell-month applies
only to a cell executing, or holding a non-hibernatable connection, all
month. Real agents are bursty — 100 turns/day at 20 s each is a **2.3% duty
cycle**. Redone with duty cycle:

|                         | B. small SaaS        | C. ambient fleet    |
| ----------------------- | -------------------- | ------------------- |
| cells                   | 1,000                | 10,000              |
| activity                | 100 turns/day × 20 s | 50 turns/day × 30 s |
| duty cycle              | 2.3%                 | 1.7%                |
| mean concurrent cells   | ~23                  | ~120                |
| **DO (duration)**       | **~$91**             | **~$715**           |
| ours (box + LTX + rest) | ~$11                 | ~$111               |
| **ratio**               | **~8×**              | **~6×**             |

Consequences, all standing:

1. **Keep 24/7 numbers only as a labelled upper bound** for genuinely
   non-hibernatable connections. Any 30-100x figure assumed a workload that
   essentially does not exist.
2. **LTX writes are the dominant term at fleet scale** (persona C: ~$101 of
   ~$111) — _all_ cells write even though ~120 execute at once. Bucket ops,
   not compute, are the main cost.
3. **The addressable segment is workloads that cannot hibernate** — live
   non-hibernatable WebSockets, long in-flight fetches, large in-memory
   context. A competent DO developer using WebSocket hibernation and
   alarm-driven continuation pays very little. How large the
   non-hibernatable population is remains unmeasured — the real market
   question ([[market-size]]).

## The customer bill model

A customer's monthly infrastructure cost is five terms, not one:

```
monthly = ceil(resident_cells × RSS / RAM_per_box) × box_price  # compute
        + total_cells × cell_size × storage_rate                # storage
        + active_cells × syncs_per_mo × PUT_rate × compaction   # LTX writes
        + activations × (1 PUT + ~12 GET)                       # wakes
        + nodes × $0.43 + waker                                 # leases + waker
```

The waker term is in-engine ([[alarms]]), paid to the customer's own bucket,
never to us: one O(due) LIST per tick per fleet (≈$0.19-0.22/fleet-month,
PREDICTED from list prices; op-count matches the O(1) prediction on the
counting proxy) — paid only while hibernated cells hold pending alarms — plus
a waker-lease GET per node per tick (≈$0.02/node-month). Alarm-heavy fleets
also carry the stay-resident policy: cells whose next alarm is due within
~1 h stay resident rather than cycling (break-even 260-2,000 wake cycles/mo,
[[alarms]]).

At R2 rates (Class A $4.50/M, Class B $0.36/M, storage $0.015/GB), 1 MB/cell
SQLite, and the conservative 30 MB/cell compute basis (PREDICTED worst case,
ry; MEASURED marginal is ~3.32 MB, so compute rows are overstated up to ~9x):

|                 | A. hobby | B. small SaaS | C. ambient fleet | D. write-heavy |
| --------------- | -------- | ------------- | ---------------- | -------------- |
| total cells     | 20       | 1,000         | 10,000           | 200            |
| resident        | 2        | 100           | 500              | 200            |
| writes          | light    | 100/day       | 50/day           | 1 row/s        |
| compute         | $5       | $8            | $27              | $16            |
| storage         | ~$0      | $0.02         | $0.15            | $0.03          |
| **LTX writes**  | ~$0      | $2.03         | $5.06            | **$350**       |
| activations     | ~$0      | $0.53         | $2.65            | ~$0            |
| leases + waker  | $0.65    | $0.65         | $1.08            | $1.08          |
| **total infra** | **~$6**  | **~$11**      | **~$36**         | **~$367**      |
| **same on DO**  | ~$5-8    | **$415**      | **$2,076**       | **$1,298**     |
| ratio (24/7 UB) | ~1×      | **38×**       | **58×**          | **3.5×**       |

Hibernated density is MEASURED at ~6k cells per 8 GB node, memory-bound —
the earlier 10k/node disk-bound target is falsified.

What the model says, unchanged:

1. **LTX writes are the swing term.** Noise in A-C, 95% of the bill in D.
2. **Write-heavy is our weakest segment (3.5x), not our strongest.** The
   pitch targets _resident-but-quiet_ agents — blocked on model I/O, which is
   what the ambient-agent workload is ([[agent-state-market]]).
3. **The hobbyist is a wash**: below the crossover, do not pitch price
   ([[do-cost-crossover]]).

### The published fee against these personas

At steady residency, the proposed account allowance makes A pay **$0**, B
about **$0.49/mo**, C about **$2.49/mo**, and D about **$0.99/mo** for the
control plane. Actual bills use integrated residency rather than the table's
steady snapshot. Managed-storage billing is a separate, unresolved decision:
the previous markup examples are useful economic warnings, not a current
public price. Write-heavy fleets should retain the BYO-bucket escape because
they are also the segment where the underlying economics are thinnest.

## Current state and open questions

1. The price is live but not adoption-validated: the standing "defer revenue
   commitment until adoption data" concern now applies as willingness-to-pay
   risk on a published number, not as a reason to withhold one.
2. **Invoiced migration/support stays the near-term revenue line**
   ([[do-migration]] — "get us off Cloudflare" is a project people pay for).
3. The complete MIT engine and BYO/manual path are the honesty floor and remain
   $0. The two-cell-month allowance belongs only to the optional managed
   control-plane subscription.
4. Managed-storage price, recoverable source, and collection policy remain
   release gates; no old storage markup on this page is a current commitment.

## Sources

Arithmetic over [[do-cost-crossover]] (residency costs), [[global-topology]]
(4-region worked example), [[product-shape]] (metering critique, killed
candidates), [[idle-economics]] and [[alarms]] (waker cost shape, wake
economics), `raw/2026-06-19-cloudflare-do-pricing.md`. VPS prices are
approximate list rates, 2026-07, unverified. Density: resident marginal
~3.32 MB and hibernated ~6k cells/8 GB node are MEASURED
(REMEASURE-2026-07-24); the 30 MB/cell worst case retained in tables is
PREDICTED (ry's estimate). Landing price and billing design updated
2026-07-27.

Billing-system capability references, checked 2026-07-27:

- [Orb events and metrics](https://docs.withorb.com/how-orb-works)
- [Orb event ingestion and idempotency](https://docs.withorb.com/api-reference/event/ingest-events)
- [Orb reporting grace, amendments, and backfills](https://docs.withorb.com/events-and-metrics/reporting-errors)
- [Orb advanced SQL metrics](https://docs.withorb.com/extensibility/advanced-metrics)
- [Orb public pricing](https://www.withorb.com/pricing)
- [Stripe usage meters](https://docs.stripe.com/billing/subscriptions/usage-based/meters/configure)
