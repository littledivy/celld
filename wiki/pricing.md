# Pricing: resident cells, under the cheapness ceiling

**Summary.** The shipped shape (landing page, current): **Managed Control
Plane $10 per 1,000 resident cells/month, first 1,000 free. Managed storage
$0.15/GB-month and $45/M writes** — R2 at ~10x list, a framing we state
internally only. **BYO bucket** escapes managed storage and keeps the rest of
the control plane. The unit is resident cells because it is the noun of value
customers count, it cannot be gamed by resizing boxes, it rewards density
instead of capturing it, and — metering resident rather than total cells — it
never inflates an idle-heavy bill, the defect that killed the first flat
per-cell proposal on this page. The free tier and the BYO/manual path
([[product-shape]]) keep the `curl | sh` story a genuine $0 floor.

History: this page walked per-cell → per-node ($1, 5 free; ry 2026-07-22) →
per-seat ("price the workflow, not the infrastructure") → flat self-serve
Tailscale shape → per cell under management (ry, 2026-07-23: "pricing is
probably number of cells — our previous version") → shipped as resident-cell
metering (ry, 2026-07-25, set on the landing page: "$10 / 1000 cells" on the
chart's resident-cell axis — the narrowing from all cells to resident cells
rode in with the chart, whose whole argument is that resident count is the
only axis that costs anything). The workflow/seats thesis was overtaken by events; what survived
every iteration is the constraint, not the unit: **flat, published,
self-serve — checkout is a button, not a call** ([[maintenance-free]]).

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
- **Not gameable, not shareable.** Box resizing moved the per-node fee 4x on
  an unrelated decision; seats leak through shared logins. A resident-cell
  count is read from the bucket, and fragmenting fleets to under-report only
  fragments the customer's own fleet view.
- **Matches v1**, which priced per cell — real operating evidence.

## The cheapness ceiling

The finding that outlived every superseded unit on this page: **the product's
pitch is that infrastructure becomes very cheap, so any
percentage-of-infrastructure price is a fraction of a deliberately tiny
number.** At the fleet scales below, total infra spend is $10-370/month; 3%
of that is pocket change, and an infra-percentage business needs ~11,000
paying production fleets for $100k MRR. This is the quantitative form of ry's
"control-plane only is too thin" (2026-07-16). The shipped shape escapes it
two ways: the control-plane fee meters resident cells (a value unit priced
against the avoided DO bill, not against the crushed infra number), and
managed storage — the one component with real custody and switching cost —
carries a ~10x usage markup.

## Scaling by resident cells, with the DO bill alongside

Assumptions: DO duration $12.50/M GB-s after 400,000 GB-s included; one
always-resident 128 MB object burns 331,776 GB-s/month ⇒ **DO ≈ $4.15 × N −
$5**. Self-hosted uses the cheapest sensible box mix at the conservative
30 MB/cell basis (8 GB ≈ $8 → ~200 cells; 32 GB ≈ $27 → ~800 cells) plus a
small bucket line. MEASURED marginal residency is ~3.32 MB/cell
(REMEASURE-2026-07-24; landing math ~1,536 cells/8 GB box), so the infra
column is overstated up to ~9x — the customer's saving is even larger. Fee =
$10 per 1,000 resident cells past the first 1,000.

| resident cells (24/7) | Cloudflare DO | self-hosted infra | customer saves | our fee | fee vs DO avoided |
| --------------------- | ------------- | ----------------- | -------------- | ------- | ----------------- |
| 1                     | $0            | ~$9               | **−$9**        | $0      | —                 |
| 10                    | $36           | ~$9               | $27            | $0      | 0%                |
| 100                   | $410          | ~$9               | $401           | $0      | 0%                |
| 500                   | $2,069        | ~$26              | $2,043         | $0      | 0%                |
| 1,000                 | $4,142        | ~$43              | $4,099         | $0      | 0%                |
| 5,000                 | $20,731       | ~$210             | $20,521        | $40     | ~0.2%             |
| 10,000                | $41,467       | ~$370             | $41,097        | $90     | ~0.2%             |

Caveats that keep this honest: DO figures are **duration only** (requests,
rows and storage add to their side, so DO is understated), and they assume
work that genuinely cannot hibernate — see the duty-cycle correction below.
The crossover is visible in row one: **at 1-2 resident cells self-hosting
loses**, because a box costs more than DO's free allowance.

What the table says: the fee is noise against the avoided bill (~0.2%); the
entire long tail pays $0; revenue begins exactly where fleets are
resident-heavy, which is where the avoided DO bill is thousands per month.
The customer keeps ~99% of the saving and can check that in a spreadsheet —
the strongest form a pricing argument can take.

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

### The shipped fee against these personas

Every persona above has ≤1,000 resident cells, so all four pay **$0** for the
control plane. On managed storage the 10x markup makes their LTX line the
revenue: B ~$20/mo, C ~$50/mo. Persona D's $350 of writes would become
~$3,500/mo managed — more than its DO bill — so **write-heavy fleets must BYO
bucket**, and should be told so plainly rather than sold to; they are also
the segment where the underlying economics are thinnest.

## Current state and open questions

1. The price is live but not adoption-validated: the standing "defer revenue
   commitment until adoption data" concern now applies as willingness-to-pay
   risk on a published number, not as a reason to withhold one.
2. **Invoiced migration/support stays the near-term revenue line**
   ([[do-migration]] — "get us off Cloudflare" is a project people pay for).
3. The free tier (first 1,000 resident cells) plus BYO bucket is the honesty
   floor: evaluation, hobbyists, and the manual/OSS path always cost $0
   ([[product-shape]]).
4. The ~10x storage markup is internal framing only; the landing page states
   the prices, not the multiple.

## Sources

Arithmetic over [[do-cost-crossover]] (residency costs), [[global-topology]]
(4-region worked example), [[product-shape]] (metering critique, killed
candidates), [[idle-economics]] and [[alarms]] (waker cost shape, wake
economics), `raw/2026-06-19-cloudflare-do-pricing.md`. VPS prices are
approximate list rates, 2026-07, unverified. Density: resident marginal
~3.32 MB and hibernated ~6k cells/8 GB node are MEASURED
(REMEASURE-2026-07-24); the 30 MB/cell worst case retained in tables is
PREDICTED (ry's estimate). Landing prices as of 2026-07-25.
