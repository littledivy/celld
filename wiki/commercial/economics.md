# Economics

**Status: hypothesis and measured constraints, not a shipped billing
contract.** The billing system is unbuilt. This page records the candidate
value metric, the abuse bound on free managed storage, and the control
channel's cost model, so a future billing implementation starts from
evidence rather than a round number.

## Value metric: resident cell-months

The candidate price is **$10 per 1,000 30-day resident cell-months**
(`$0.01` each), prorated, after a small account-level allowance. The
Apache-2.0 engine and standalone/BYO operation remain free. Managed-storage
pricing is a separate decision.

A resident cell consumes isolate, SQLite, thread, and machine capacity for
time. An inactive cell consumes mostly durable bytes and sparse activation
work. Charging both equally would make the managed fee largest for exactly
the idle-heavy workloads where celld is strongest, so inactive cells are
free. The unit is a time integral:

```text
resident_cell_seconds = integral(authoritative resident logical cells, dt)
resident_cell_months  = resident_cell_seconds / 2,592,000
```

Count one authoritative logical cell, not every process copy. Failed
activations, fenced copies, internal cells, and inactive cells do not
count.

**A hibernated cell is not free, and must not be metered as if it were.**
It left memory, but its host-held hibernatable WebSocket keeps the node
lease renewing, so the cell pins a node
(`tests/runtime/runtime_modes.ts`). Inactive cells are the free ones. Decide
deliberately whether a hibernated cell bills as resident, at a reduced
socket rate, or at zero; do not inherit the answer from the word. Short activations retain fractional usage; round currency only at
the final invoice. The metric avoids charging per VM or seat: better
density lowers the customer's infrastructure bill without erasing the value
of the fleet, and shared logins do not evade it.

```text
account_usage   = sum(resident cell-months across fleets and environments)
billable_usage  = max(0, account_usage - account_allowance)
CMCP charge     = billable_usage * published unit rate
```

The allowance applies once per billing account and period, not per fleet or
environment. Do not make a customer reproduce a changing VM/Cloudflare cost
model to understand an invoice.

## Billing system requirements

1. Account-level subscription and durable customer identity.
2. Authenticated, cumulative runtime residency observations with
   replay-safe window integration.
3. Idempotent managed-storage usage ingestion and provider reconciliation;
   delayed analytics is never invoice authority.
4. Versioned rate card and allowance attached to every invoice period.
5. Webhook idempotency, backfill, credits, refunds, trial, cancellation,
   and delinquency state machines; delinquency preserves a documented
   export/retention path.
6. Customer-visible raw window totals, calculation, and invoice preview.
7. Tests for duplicate, delayed, missing, reordered, and corrected usage.
8. No billing or telemetry work on the ordinary celld request path.
9. No billing outage or dispute changes bucket ownership/fencing authority.
10. Quantified maximum unbilled managed-storage liability.

## The managed-storage abuse bound

A public, no-card managed R2 tier cannot have all three properties:

1. direct bucket credentials, so CMCP is not on the storage data path;
2. a hard per-customer cost ceiling; and
3. no recoverable payment method or customer-owned provider account.

celld deliberately holds a bucket-scoped R2 credential so cold start and
serving survive a CMCP outage — but the customer controls the machine and
can use that credential without celld. R2 Analytics is delayed observation,
not an enforcement point, so an allowance enforced after ingestion is a
soft product limit, not a maximum liability bound. This is a product
constraint, not an unfinished `if usage > limit` statement.

Measured facts (2026-07-24, production account):

- One `PutObject` first appeared in an object-specific
  `r2OperationsAdaptiveGroups` query after **66 seconds**. One point
  sample, not a provider maximum or SLO.
- The collector ([`metering.ts`](../../control-plane/metering.ts)) runs
  hourly and refreshes the last 12 closed hourly windows; an operation is
  normally visible roughly 7–67 minutes after it happens, and a longer
  provider lag moves detection to a later run without bounding it.
- R2 credential revocation is eventually consistent, typically seconds to a
  minute. The reaction envelope is hour close + cron alignment + analytics
  lag + decision + revocation propagation.
- R2 publishes **no aggregate S3 object-operation cap**. The documented
  one-write-per-second limit applies only to one object key; unique keys
  make request volume during the detection window contractually unbounded.
  Per-bucket storage and object count are documented as unlimited.
- Rates at measurement: $0.015/GB-month, $4.50/M Class A, $0.36/M Class B;
  the included allowances (10 GB, 1M A, 10M B) are account-wide, not per
  bucket.

| option | hard cost bound | CMCP off data path | no card | assessment |
| --- | --- | --- | --- | --- |
| verified, allowlisted beta with direct credentials | cohort-only | yes | yes | the safe bounded rollout |
| payment method or recoverable preauthorization | recoverable, not capped | yes | no | viable production default; harms first-run conversion |
| customer-owned R2 via provider OAuth | Cells liability is zero | yes | possibly | preserves reliability; needs a provider account |
| CMCP storage gateway with synchronous quota | yes | no | yes | rejected: a quota outage becomes a storage outage |
| provider-enforced per-token/bucket quota | yes | yes | yes | ideal; R2 does not expose it |

A gateway may be an optional paid feature, but never the default
architecture: failing open destroys the bound, failing closed destroys
availability. Before a public free tier, choose recoverable billing,
customer-owned storage, or a provider-enforced quota — and do not call a
delayed dashboard threshold a maximum liability bound. The website must not
advertise a public free managed-storage allowance until then.

## Control-channel cost model

The per-fleet hibernating Durable Object WebSocket
([`presence.ts`](../../control-plane/presence.ts),
[`ws_client.rs`](../../celld/crates/celld/ws_client.rs)) exists because it
is the only channel shape that hits ~$0.01/connected-node-month. Using a
30-day month and the four-second lease-renewal cadence (648,000 events per
always-on node-month), normalized marginal list prices:

| mechanism | monthly cost per connected node |
| --- | ---: |
| R2 conditional `PutObject` | `648,000 × $4.50/M = $2.916` |
| ordinary Worker HTTP request | `648,000 × $0.30/M = $0.194` |
| hibernating DO WebSocket requests | `648,000 / 20 × $0.15/M = $0.00486` |

At 128 MB, DO duration adds about `$0.00104 × average handler ms` per
node-month: a five-millisecond handler makes the channel ~$0.01004,
sub-millisecond ~$0.006. There must be no durable write on the
presence-message path. The one-cent figure covers the control channel only;
R2 lease, storage, LTX, and deployment costs are additional. The
two-second deployment poll this replaced would have cost ~$0.39/node-month
in Worker requests alone.

The DO is never lease authority: a node cannot distinguish "the DO platform
is down" from "I am partitioned," so authoritative DO leases would either
turn a DO incident into a Cells outage or permit split brain. Bucket leases
keep fast takeover and no hosted availability dependency at the price of
lease-renewal cost.

The remaining cost lever is the lease lifecycle itself: acquire the R2 node
lease on first cell ownership and release it when no cells remain, moving
cost from "installed daemon × wall time" toward "active ownership × wall
time." That lifecycle (and its shadow-mode model) was deleted on
2026-08-17 (cleanup 51343846) after fleet maintenance ticks broke its
zero-idle-I/O promise; the engine keeps only the continuous lifecycle. If
free-tier economics revive the idea, it restarts as a design with the
maintenance-quiescence question answered first.

Managed bucket placement stays one physical R2 bucket per fleet: clean
isolation, simple credentials, native metrics, easy deletion and export. R2
documents 1,000,000 buckets per account with limit increases available;
that ceiling is not an early design problem, but keep fleet identity
separate from bucket name so placement is not hard-coded.

## Evidence needed before choosing the rate

- resident-cell-hours versus node/R2 cost across real fleet shapes;
- ratio of resident to inactive cells;
- managed deployment/presence/storage COGS;
- support and failed-payment operating cost;
- customer comprehension of the unit; and
- whether the charge remains well below the value/cost avoided.

Use [`../release/release-lab.md`](../release/release-lab.md) and
[`../market/do-cost-crossover.md`](../market/cost.md) as the
evidence chain. Before launch, the website chart, rate card, contract,
meter, usage view, invoice preview, invoice, credits, and tests must
implement one identical formula; today they do not.

Sources: [R2 pricing](https://developers.cloudflare.com/r2/pricing/),
[R2 limits](https://developers.cloudflare.com/r2/platform/limits/),
[DO pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/),
[Workers pricing](https://developers.cloudflare.com/workers/platform/pricing/).
