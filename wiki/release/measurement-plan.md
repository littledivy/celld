# Measurement plan

This page defines how to validate celld's cost and robustness claims. The
executable multi-node method and measured envelope live in
[`release-lab.md`](release-lab.md); predicted and measured values live in
[`spec-sheet.md`](spec-sheet.md). The old pre-runtime phase plan is historical
and recoverable from Git.

## Rules

1. **Measure a curve, not one favorable point.** Sweep cell count, residency,
   write cadence, connection count, and failures independently.
2. **Count bucket operations at the source.** Billing dashboards aggregate
   away purpose and lag reality. Reconcile source counters against provider
   analytics/invoice separately.
3. **Measure density as a slope.** Report base RSS and marginal RSS per cell,
   plus celld, Litestream, and whole-container memory distributions.
4. **Use exact correctness oracles.** Known message IDs, SQLite ledgers,
   generations, hashes, and fencing epochs are stronger than “the service
   returned 200.”
5. **Capture tails and phases.** p50 alone hides R2, restore, queue, and
   admission failure modes. Report p50/p95/p99/max/mean and phase timings.
6. **Preregister bounds.** Workload, timeout, error budget, resource ceiling,
   and expected ownership transition are fixed before the run.
7. **Separate dependency floors.** Record network, object-store, Litestream,
   runtime, and driver resource behavior so one is not blamed for another.
8. **Preserve misses.** A falsified prediction changes the spec and website;
   it is not silently replaced by the observed value.

## Cost accounting

Instrument or derive every bucket operation by purpose:

```text
node lease
cell ownership/fencing
deployment
LTX write/read/compaction
wake index and alarms
dead process index maintenance
diagnostics
```

For each purpose record operation, bytes, duration, status/retry, and whether it
was on the foreground request path. Report normalized rates:

- compute dollars per node-hour;
- resident cells per node at the declared fault reserve;
- dollars per resident cell-hour;
- dollars per hibernated cell-hour;
- dollars and bucket operations per activation/wake;
- dollars per 1,000 application writes; and
- fixed per-fleet/per-node coordination cost.

Provider invoices are a reconciliation input, not the primary iteration loop.
Run one sufficiently long controlled configuration to compare counted versus
billed operations and explain every material difference.

## Minimum workload matrix

| axis | useful levels |
| --- | --- |
| resident cells | 100, 1,000, 10,000 |
| addressable/resident ratio | 1×, 2×, 10× |
| writes | none, hourly, minutely, every 10 s, sustained |
| SQLite size | small, 1 MB, 10 MB, large restore case |
| WebSockets | none, 2/cell, mostly-idle density staircase |
| alarms | resident, hibernated, recurring, storm |
| topology | one node, normal fleet, spare, N-1, N-2 |
| deployment | clean, rolling compatible, incompatible historical class |

Do not run the full Cartesian product. Use discriminating experiments: one
axis at a time until a mechanism is understood, then a small number of mixed
soaks to catch interactions.

## Required reports

### Density

- cells successfully resident and addressable;
- celld/Litestream/container RSS p50/p95/max;
- file descriptors, thread/goroutine count, CPU, disk and local DB count;
- marginal RSS per additional cell;
- steady state and peak during synchronized replication/activation; and
- state after repeated hibernate/wake cycles to catch leaks.

### Latency and throughput

- warm Worker and Durable Object paths;
- cool and cold activation;
- same-node and cross-node calls;
- WebSocket attach and ping-pong;
- asset hits/misses during steady state and rolling deploy;
- alarm lateness for resident and hibernated cells; and
- availability after node loss.

Every row includes concurrency, duration, request count, errors/timeouts,
p50/p95/p99/max/mean, driver saturation evidence, and relevant server resource
samples.

### Correctness and robustness

- one writer per cell epoch;
- no acknowledged ledger entry lost;
- no early alarm, and exact expected generation counts;
- no deployment content/status mixing;
- bounded owner-loss behavior for WebSockets;
- explicit self-fencing on bucket partition; and
- durable progress or retained retry signal for partial maintenance work.

## Publication rule

Bind public numbers to a clean exact commit, immutable image digest, provider
quote, node inventory, isolated bucket, workload manifest, and evidence hash.
Publish the conditions with the number. “10,000 cells” without resident state,
node count, fault reserve, workload, and resource distribution is not a useful
claim.
