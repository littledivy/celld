# Pricing hypothesis

**Status: website model, not a shipped billing contract.** The billing system
is unbuilt. This page records the candidate value metric and the decisions a
real implementation must make; it does not imply that CMCP can charge anyone
today.

The current website hypothesis is **$10 per 1,000 30-day resident cell-months**
(`$0.01` each), prorated, after a small account-level allowance. The MIT engine
and standalone/BYO operation remain free. Managed-storage pricing is a separate
decision.

Before launch, the website chart, rate card, contract, meter, usage view,
invoice preview, invoice, credits, and tests must implement one identical
formula. Today they do not.

## Why residency is the candidate unit

A resident cell consumes isolate, SQLite/Litestream, thread, and machine
capacity for time. A hibernated cell consumes mostly durable bytes and sparse
wake work. Charging both equally would make the managed fee largest for the
idle-heavy workloads where Durable Objects are already inexpensive and celld's
hibernation story is strongest.

The proposed usage unit is therefore a time integral:

```text
resident_cell_seconds
  = integral(authoritative resident logical cells, dt)

resident_cell_months
  = resident_cell_seconds / 2,592,000
```

Count one authoritative logical cell, not every process copy. Failed
activations, fenced copies, internal cells, and hibernated cells do not count.
Short activations retain fractional usage; round currency only at the final
invoice.

This value metric also avoids charging per VM or seat. Better density lowers
the customer's infrastructure bill without erasing the value of the fleet,
and shared logins do not evade it.

## Candidate formula

The current preferred shape is:

```text
account_usage = sum(resident cell-months across fleets and environments)
billable_usage = max(0, account_usage - account_allowance)
CMCP charge = billable_usage * published unit rate
```

The allowance applies once per billing account and period, not once per fleet
or environment. The earlier two-cell-month allowance and the website's
cost-crossover discontinuity are competing drafts; choose one before building
fixtures. Do not make a customer reproduce a changing VM/Cloudflare cost model
to understand an invoice.

## Managed storage is separate

CMCP convenience and storage custody have different cost and exit semantics:

- managed + BYO uses the customer's credential chain and provider bill;
- managed R2 needs a published storage/operation allowance and rate card;
- delayed R2 analytics is observation, not a hard quota or invoice authority;
- a free managed bucket cannot launch with unbounded liability; and
- delinquency must preserve a documented export/retention path.

The implementation already has usage ingestion, alerts, containment, and
read-only export foundations. Those are operational controls, not billing.

## Billing system requirements

1. Account-level subscription and durable customer identity.
2. Authenticated, cumulative runtime residency observations with replay-safe
   window integration.
3. Idempotent managed-storage usage ingestion and provider reconciliation.
4. Versioned rate card and allowance attached to every invoice period.
5. Webhook idempotency, backfill, credits, refunds, trial, cancellation, and
   delinquency state machines.
6. Customer-visible raw window totals, calculation, and invoice preview.
7. Tests for duplicate, delayed, missing, reordered, and corrected usage.
8. No billing or telemetry work on the ordinary celld request path.
9. No billing outage or dispute changes bucket ownership/fencing authority.
10. Quantified maximum unbilled managed-storage liability.

## Evidence needed before choosing the rate

The ten-node release lab validates the infrastructure denominator and workload
shape. A paid beta must additionally measure:

- resident-cell-hours versus node/R2 cost across real fleet shapes;
- ratio of resident to hibernated cells;
- managed deployment/presence/storage COGS;
- support and failed-payment operating cost;
- customer comprehension of the unit; and
- whether the proposed charge remains well below the value/cost avoided.

Use [`release-lab.md`](release-lab.md),
[`do-cost-crossover.md`](do-cost-crossover.md), and
[`managed-storage-abuse-bound.md`](managed-storage-abuse-bound.md) as the
evidence chain. Do not turn the current round number into a commitment before
that chain and the billing implementation agree.
