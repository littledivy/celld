# Pricing: the cheapness ceiling, and why infra-percentage pricing caps out

**Summary.** ry asked what a proposed fee is _as a percentage of the customer's
budget_. Computing it kills the per-cell recommendation from [[product-shape]]:
$10/10k cells is ~3% of a resident-heavy fleet's spend and **~100% of an
idle-heavy fleet's** — and idle-heavy is our stated target workload. Per-node at
$1 turns out to be the _stable_ option (0-5% across shapes), so ry's instinct
was better than my counter-proposal. But the deeper finding matters more than
the unit: **the product's pitch is that infrastructure becomes very cheap, so
any percentage-of-infrastructure price is a fraction of a deliberately tiny
number.** Cheapness is the pitch and the ceiling. Escaping it means pricing the
_team workflow_, not the infrastructure.

## The percentages, computed

Assumptions from [[do-cost-crossover]] and [[global-topology]]: 30 MB/resident
cell (ry's worst case), ~200 resident cells per 8 GB box, ~10k _hibernated_
cells per node (a target, unmeasured), Hetzner-class pricing.

| fleet                                                   | their infra | $10/10k cells          | $1/node (5 free)      |
| ------------------------------------------------------- | ----------- | ---------------------- | --------------------- |
| 10k **resident** cells (~300 GB RAM, ~12 × 32 GB boxes) | ~$320/mo    | $10 = **3.1%**         | $7 = **2.2%**         |
| 10k **hibernated** cells (1 node, disk-bound)           | ~$10-18/mo  | $10 = **~60-100%**     | $0 = **0%**           |
| 4-region, 800 resident agents ([[global-topology]])     | ~$127/mo    | $0 (under 1k) = **0%** | $0 (4 nodes) = **0%** |
| 100k hibernated cells, 10 nodes                         | ~$100/mo    | $100 = **100%**        | $5 = **5%**           |

**My per-cell proposal was wrong and I should retract it.** It charges the same
for a cell costing the customer $0.03/mo in RAM as for one costing nothing at
all, so on an idle-heavy fleet it _doubles the bill_. And idle-heavy is exactly
the ambient-agent workload this project targets — DESIGN.md's own framing is
"idle 97% of the time."

Per-node is stable at 0-5% because **a node is the unit of the customer's
spend**, so metering nodes is metering their bill. The density anti-alignment
objection from [[product-shape]] still stands, but it now looks different: if
density improves 10×, their cost drops 10× and our revenue drops 10× — we stay a
_constant percentage_. Per-cell has the opposite and worse failure: density
improves, their cost drops, our fee stays flat, and we grow from 3% to 30% of
their bill. **We would capture the entire density win from the customer.** That
is the unstable direction.

## Scaling by resident cells, with the DO bill alongside

Same assumptions, plus: DO duration is $12.50/M GB-s after 400,000 GB-s
included, and one always-resident object burns 331,776 GB-s/month ⇒ **DO ≈ $4.15
× N − $5**. Self-hosted uses the cheapest sensible box mix (8 GB ≈ $8 → ~200
cells; 32 GB ≈ $27 → ~800 cells) plus a small bucket line.

| resident cells (24/7) | Cloudflare DO | self-hosted infra | customer saves | $1/node fee (5 free) | fee as % of their infra | fee as % of the DO bill avoided |
| --------------------- | ------------- | ----------------- | -------------- | -------------------- | ----------------------- | ------------------------------- |
| 1                     | $0            | ~$9               | **−$9**        | $0                   | —                       | —                               |
| 10                    | $36           | ~$9               | $27            | $0                   | 0%                      | 0%                              |
| 100                   | $410          | ~$9               | $401           | $0                   | 0%                      | 0%                              |
| 500                   | $2,069        | ~$26              | $2,043         | $0                   | 0%                      | 0%                              |
| 1,000                 | $4,142        | ~$43              | $4,099         | $0                   | 0%                      | 0%                              |
| 5,000                 | $20,731       | ~$210             | $20,521        | ~$2-20               | ~1-10%                  | ~0.1%                           |
| 10,000                | $41,467       | ~$370             | $41,097        | ~$8-45               | ~2-12%                  | ~0.1%                           |

Caveats that keep this honest: DO figures are **duration only** (requests, rows
written and storage add to their side, so DO is understated), and they assume
work that genuinely cannot hibernate — a cleanly-hibernating fleet pays DO
almost nothing and this whole table collapses ([[do-cost-crossover]]). The
crossover is also visible in row one: **at 1-2 resident cells self-hosting
loses**, because a box costs more than DO's free allowance.

### What the table says

1. **The value delivered and the fee are disconnected by three orders of
   magnitude.** At 1,000 resident cells the customer avoids $4,099/month and
   pays us **$0**. At 10,000 they avoid $41,097 and pay us $8-45. No adjustment
   to the per-node number fixes a gap that large.
2. **Per-node is gameable by box size.** The same 10,000 cells is 50 small boxes
   or 13 large ones — a customer halves the fee by resizing. A meter that moves
   4× on an unrelated decision is not a meter.
3. **The DO column is the only number in the table that scales with value.** It
   is what the customer would otherwise pay, it grows linearly with their fleet,
   and it is checkable by both sides.

### Anchor on the avoided bill, don't meter the infrastructure

Not _metering_ a percentage of DO — the OSS is free, so there is nothing to
meter against. **Anchoring**: price tiers with explicit reference to the bill
being avoided. A team tier at $200-500/month is trivially justified to someone
escaping $4,142/month, and absurd to someone escaping $36. That is the same
seat/tier recommendation as below, but it says how to _set_ the number:

- Individual / small: free. They are avoiding $0-400 and they are the adoption
  engine.
- Team: per-seat, sized so that a fleet avoiding thousands per month pays
  hundreds. **~10% of the avoided bill is a defensible anchor** and leaves the
  customer a 90% saving.
- Large fleets: negotiated, which is what invoiced support already is
  ([[product-shape]]).

⇒ Revenue then tracks the DO column (linear in fleet size, thousands per month
at scale) rather than the infra column (a fraction of a number we deliberately
crushed).

## CORRECTION 2026-07-22 — "resident 24/7" was a modelling artifact

Re-reading Cloudflare's own wording in
`raw/2026-06-19-cloudflare-do-pricing.md`: duration is billed "while the Durable
Object is **actively running or is idle in memory but unable to hibernate**,"
and objects "idle and eligible for hibernation are **not** billed for duration,
even before the runtime has hibernated them."

So $4.15/cell/month applies only to a cell that is **executing, or holding a
non-hibernatable connection, for the entire month**. Real agents are bursty. An
agent doing 100 turns/day at 20 s each is active 2,000 s/day — a **2.3% duty
cycle**, not 100%.

Redoing the personas with duty cycle instead of nominal residency:

|                         | B. small SaaS        | C. ambient fleet    |
| ----------------------- | -------------------- | ------------------- |
| cells                   | 1,000                | 10,000              |
| activity                | 100 turns/day × 20 s | 50 turns/day × 30 s |
| duty cycle              | 2.3%                 | 1.7%                |
| mean concurrent cells   | ~23                  | ~120                |
| **DO (duration)**       | **~$91**             | **~$715**           |
| ~~previously claimed~~  | ~~$415~~             | ~~$2,076~~          |
| ours (box + LTX + rest) | ~$11                 | ~$111               |
| **ratio**               | **~8×**              | **~6×**             |
| ~~previously claimed~~  | ~~38×~~              | ~~58×~~             |

**The defensible ratio is ~5-10×, not 38-58×.** Note this lands back on the "~9×
conservative" figure that [[do-cost-crossover]] originally derived, before later
pages drifted into 24/7-residency framing and inflated it.

Consequences:

1. **Every 30-100× figure in this wiki assumed a workload that essentially does
   not exist** — an agent executing continuously for a month. Correct wherever
   it appears; keep the 24/7 numbers only as a labelled upper bound for genuine
   always-on connections.
2. **LTX write cost becomes the dominant term again** in persona C (~$101 of
   ~$111), because _all_ 10,000 cells write even though only ~120 are executing
   at once. Bucket ops, not compute, are our main cost at fleet scale.
3. **The pricing anchor shrinks with it**: 10% of persona C's avoided $604 is
   ~$60/month, not $200. The seat-tier recommendation survives; the numbers
   under it do not.
4. **The addressable segment narrows.** DO is genuinely expensive only for
   workloads that cannot hibernate — live non-hibernatable WebSockets, long
   in-flight fetches, large in-memory context. A competent DO developer using
   the WebSocket Hibernation API and alarm-driven continuation pays very little.
   **How large that non-hibernatable population actually is remains unmeasured,
   and it is the real market question** ([[market-size]]).

## The customer bill model

Added 2026-07-22 after ry noted bucket **requests** had never been priced (fixed
in [[spec-sheet]] §6). A customer's monthly cost is five terms, not one:

```
monthly = ceil(resident_cells × RSS / usable_RAM_per_box) × box_price   # compute
        + total_cells × cell_size × storage_rate                        # storage
        + active_cells × syncs_per_month × PUT_rate × compaction        # LTX writes
        + activations × (1 PUT + ~12 GET)                               # wakes
        + nodes × $0.43 + $0.22                                         # leases + waker
```

At R2 rates (Class A $4.50/M, Class B $0.36/M, storage $0.015/GB), 30 MB/cell, 1
MB/cell SQLite:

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
| ratio           | ~1×      | **38×**       | **58×**          | **3.5×**       |

### What the model says

1. **LTX writes are the swing term.** In A-C they are noise; in D they are 95%
   of the bill. Anyone reasoning about cells' economics without that line is
   reasoning about the wrong system — which describes every earlier page here
   before today.
2. **Write-heavy is our weakest segment (3.5×), not our strongest.** All the
   headline ratios come from residency-dominated fleets. The pitch should target
   _resident-but-quiet_ agents — blocked on model I/O, which is what the
   ambient-agent workload actually is ([[agent-state-market]]).
3. **The hobbyist is a wash**, confirming the standing rule: below the crossover
   do not pitch price ([[do-cost-crossover]]).

### With our fee attached

At the ~10%-of-avoided-bill anchor:

|                     | A    | B                | C                | D                |
| ------------------- | ---- | ---------------- | ---------------- | ---------------- |
| avoided DO bill     | ~$0  | $404             | $2,040           | $931             |
| our fee             | free | $40              | $200             | $93              |
| **customer all-in** | $6   | **$51**          | **$236**         | **$460**         |
| vs staying on DO    | ~1×  | **8.1× cheaper** | **8.8× cheaper** | **2.8× cheaper** |

The story this supports, and it is a good one: **you cut infrastructure ~10×, we
take a tenth of what you saved, you keep the other 90%.** It is checkable by the
customer in a spreadsheet, which is the strongest form a pricing argument can
take.

The exception is again D — 2.8× after our fee is probably not enough to justify
migrating. **Write-heavy fleets should be told so honestly** rather than sold
to; they are also the segment where our own margin is thinnest.

## The real problem is not the unit

Any of these prices is a small slice of a small number, because **we
deliberately made the number small.** The whole pitch is ~9-25× cheaper than
Durable Objects. Total addressable spend per customer, at the scales examined
above, is $10-320 a month. Three percent of that is $0.30-$10.

Revenue arithmetic:

- **Infra-percentage at ~3%**: $100k MRR requires customers collectively
  spending ~$3.3M/month on cells infrastructure. At ~$300/customer/month that is
  ~11,000 paying production fleets, of a self-hosted OSS tool.
- **$1/node with 5 free**: worse — most fleets in the table pay $0-7.

This is the quantitative form of ry's own "control-plane only is too thin"
(2026-07-16), and it is not fixable by choosing a better infrastructure meter.
**A tool whose value proposition is "spend 10× less" cannot fund itself on a
percentage of that spend.**

## The escape: price the workflow, not the infrastructure

Decouple the meter from infra cost entirely and price what the _team_ gets:
deploy history, fleet-wide rollback, canary gating, version-skew visibility,
audit, RBAC, SLA support ([[deployments]]).

Why seats work here where they failed the console argument in [[product-shape]]:
a **console** is a dashboard, and nobody buys dashboard seats — but **deployment
is a developer workflow product**, and developer workflow products sell seats
routinely (Vercel, GitHub, Linear, CircleCI). The buyer is a team with a budget
line for developer tooling, not for infrastructure.

| model           | $100k MRR requires                   |
| --------------- | ------------------------------------ |
| $1/node, 5 free | ~100,000 billable nodes              |
| ~3% of infra    | ~11,000 production fleets            |
| $25/seat        | ~4,000 seats ≈ **800 teams of five** |

Roughly an order of magnitude less adoption for the same revenue, and it is
adoption of a kind that exists (teams that pay for dev tooling) rather than a
kind that mostly does not (self-hosters who pay for infrastructure add-ons).

It also fixes every alignment problem at once: seats do not punish density, do
not punish idleness, do not tax `curl | sh`, and grow with the customer's
organisation rather than with how badly they have optimised.

## Recommendation

1. **Free forever for individuals** — unlimited nodes and cells, single user.
   Protects adoption, which is the actual gate ([[product-shape]]).
2. **Per-seat team tier** for the control plane's workflow features, with the
   number **anchored on the avoided DO bill** (~10% of it), not on the
   customer's infra spend. This is the business.
3. **Do not meter infrastructure at all.** If a usage meter is wanted later for
   very large fleets, use nodes (stable %), never cells (unstable, and it
   penalises the target workload).
4. Keep **invoiced migration/support** as the near-term revenue line
   ([[do-migration]] — "get us off Cloudflare" is a project people pay for).
5. Hosting the bucket remains the one option that creates real custody, a real
   meter and real switching cost — worth keeping on the table
   ([[product-shape]]).

Unchanged: none of this should be _committed_ before adoption data exists. The
value of doing the arithmetic now is knowing which shapes are dead ends, not
picking a price.

## Sources

Arithmetic over [[do-cost-crossover]] (residency costs, density assumption),
[[global-topology]] (4-region worked example), [[product-shape]] (metering
critique), [[idle-economics]] (idle-fleet costs). VPS prices are approximate
list rates, 2026-07, unverified this pass. Density of 30 MB/resident cell is
ry's estimate, still unmeasured — every percentage here scales with it.

## Open: the per-seat conclusion assumed a sales motion (2026-07-23)

ry's maintenance-free constraint ([[maintenance-free]]) reopens this page's
recommendation. The per-seat tier was chosen anchored on the avoided DO bill —
but **anchoring implies a human sizing the customer's savings**, i.e. a sales
conversation, which contradicts "people just buy without a conversation and it
scales; two people run a system serving millions." Two problems now stand:

1. **Anchoring needs a call** — drop it, publish a flat price.
2. **Seats are hackable** — a team shares one login; leaky at the scale where
   revenue matters.

The unresolved question: a **flat, published, self-serve** price (Stripe
Checkout) on a unit that grows with usage and resists sharing. Seats stay the
easy default; _cells-under-management_ or _connected-nodes_ scale better and
can't be shared **if** legible enough to publish without a conversation.
**Constraint: checkout is a button, not a call.** Still to resolve.

## Resolution direction: the Tailscale model (2026-07-23)

ry's "cumbersome without the control plane" framing ([[product-shape]]) points
the self-serve question at a known-good answer: **price the control plane like
Tailscale prices its coordinator.** Self-hostable (headscale exists), but most
pay because operating it yourself is real work; flat published per-user/team
price; self-serve checkout, no call. This satisfies every constraint that sank
the earlier candidates — it does not meter infrastructure (so it does not punish
density or idleness, and is not gameable by box size), it grows with the
customer's org, and it is a button not a conversation. The open detail is only
the unit (per-user vs per-team vs per-fleet), not the model.

## DECISION 2026-07-23: price per cell under management (supersedes per-seat)

ry: "pricing is probably number of cells — our previous version." This overrules
the per-seat recommendation above, and on reflection the per-seat detour rested
on a **category error in this page's earlier per-cell critique**.

The earlier objection analysed per-cell as an **infrastructure meter** (price ∝
the RAM a cell uses): under that frame an idle cell unfairly pays like a
resident one, and a density win silently transfers from customer to us. But
**per-cell _under management by the control plane_ is a value metric, not an
infra meter** — like Linear charging per user whether or not they log in.
Re-analysed correctly:

- **Density inverts from adversarial to aligned.** Better density → the customer
  packs the same 10k cells on fewer boxes → _their_ infra bill drops (their win)
  → they still have 10k cells → they pay us the same → **and can now afford more
  cells → more revenue.** Per-cell rewards density; it does not capture it.
- **Less gameable than per-node** — you cannot resize a box to cheat a cell
  count. Fragmenting across buckets to under-report only fragments the
  customer's own fleet view; self-defeating.
- **It is the noun of value** — customers count agents, not seats or nodes.
- **Self-serve and scales**, satisfying [[maintenance-free]]: connect the fleet,
  the control plane counts cells from the bucket, a flat published per-cell
  price applies, checkout is a button. The Tailscale _pricing shape_ survives;
  the _unit_ is cells, not seats.
- **Matches v1**, which priced per cell — real operating evidence.

**Two caveats that survive:**

1. **Free allowance** (first N cells free). Evaluation and hobbyists pay
   nothing, and the manual / OSS path ([[product-shape]]) is always the $0
   floor.
2. **Keep the per-cell price low in absolute terms** — fractions of a cent, as
   v1 did. Idle-heavy fleets are exactly where DO is near-free
   ([[do-cost-crossover]]); if managing 100k mostly-idle agents costs more than
   it saves, the customer self-hosts operations. The price is for the management
   convenience, not the infrastructure, and must read as cheap even on an
   all-idle fleet.

⇒ **Unit: cells under management. Shape: flat, published, self-serve, with a
free tier.** The per-seat conclusion earlier on this page is superseded.


