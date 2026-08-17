# Alarms

celld implements Durable Object alarms for resident and inactive cells. Alarm
truth stays in the cell's SQLite transaction domain; durable bucket objects are
discovery hints. The design is intentionally fail-closed: if celld cannot prove
that an inactive cell's alarm is discoverable and its replica is current, it keeps the
cell resident.

The alarm path is shipped and has been exercised across ten nodes with 1,000
recurring alarm-bearing cells. Since 2026-08-01, wake entries are durable at
arm time: a committed alarm that tightens the durable bound PUTs its bucket
entry before the application's `setAlarm()` (or transaction) ack resolves.
The consume side is weaker than intended: the entry delete is gated on the
`sync_refused` probe, which wrongly refuses for databases the replicator
never registered, so **entries can outlive their consumed alarms** — the cost
is spurious wakes, never a lost alarm. The fix (gate the delete on the
consuming commit's own `DurableReached` signal, as arm-time PUTs already are)
is designed but not built; see
[`../designs/wake-entry-consume.md`](../designs/wake-entry-consume.md).
Dead-node reconciliation is garbage collection of index debris, not an
activation sweep; see
[`../designs/arm-time-wake.md`](../designs/arm-time-wake.md) for the evidence
that retired the sweep.

## Contract

The supported Durable Objects semantics are:

- one scheduled alarm per object;
- the alarm is part of the object's SQLite transaction and rolls back with it;
- at-least-once delivery, with exponential retry for an uncaught handler error;
- one `alarm()` invocation at a time per object;
- constructor execution before an alarm wakes a new isolate;
- `getAlarm()` appears clear during its own handler unless the handler re-arms;
- pending alarms do not prevent eviction; and
- an alarm may fire late, but never before its scheduled time.

Cron triggers are a consumer of this contract and not a second mechanism
beside it (`designs/cron-triggers.md`). One reserved cell for each script
holds that script's whole schedule in an ordinary alarm, so single firing
across the fleet is the ownership CAS doing what it already did. Two
consequences point back at this page. The retry backoff a `scheduled`
handler gets is `alarm::alarm_retry`'s, capped by the next occurrence, so
changing the backoff or `RETRY_CEILING` changes how a failing cron behaves
— the ceiling counts failures within one occurrence there, not across a
schedule. And "an alarm may fire late, but never before its scheduled
time" is what lets a cron promise the occurrence rather than the moment
the handler ran.

Ordinary writes and alarms share one durability contract now: the output gate
holds a write's response until it is replicated, so an acknowledged SQLite write
is durable (RPO=0), and an acked `setAlarm()` is durable the same way — both its
wake entry and its payload writes are in the bucket before the ack. The earlier
divergence (ordinary writes riding an asynchronous replication window while the
wake entry was stronger) is closed. An unreplicated arm can still cost at most
one spurious activation, which the consumed-alarm reconciliation absorbs.

## The four wake paths

Alarm truth is authoritative; every index and election below is advisory.
Duplicate or stale hints cost work, while cell ownership CAS and fencing prevent
them from creating a second writer.

### 1. Resident scheduler

Each resident cell caches its next alarm deadline. The cell thread waits on its
job channel and checks the deadline after every job so steady traffic cannot
starve the alarm. The SQLite row is cleared for delivery, the handler runs, and
the runtime applies the configured retry policy when necessary.

### 2. Owning-node heap

A cell whose alarm is sufficiently far in the future may be evicted. Before closing the
cell, celld writes a time-bucketed `wake/` hint, verifies that the corresponding
SQLite transaction is present in the replica, and rechecks cell activity. A
failed hint write, replica check, or close race leaves the cell resident.

The owning process retains the hint in one in-memory timer heap. When due, it
reactivates the cell; the cell scheduler still decides when the handler may
fire. `CELLD_ALARM_RESIDENT_MS` controls the near-alarm residency window and
defaults to one hour.

### 3. Boot scan and fleet waker

At startup, a node scans due wake buckets once. During steady state, one
bucket-leased waker per fleet scans the due time buckets every
`CELLD_WAKER_TICK_MS` (60 seconds by default). The role only avoids every node
polling. If election is delayed or two candidates overlap, alarms are late or
one activation loses CAS; authority is unchanged.

Wake entries are deleted only after activation adopts the entry or durable
truth shows that it is consumed. A waker never deletes a hint merely because it
attempted a wake.

### 4. Dead-node reconciliation

Arm-time entries mean an expired process generation leaves no undiscoverable
alarms: everything its cells armed and acked is covered by `wake/` entries the
fleet waker already scans, and ownership takeover is lazy on the next request.
What a dead generation does leave is debris — `node-cells/` markers written by
pre-GC deployments and its node-session record. The elected waker deletes the
markers in bounded concurrent batches (no activation, no restore), retries
survivors with exponential backoff up to 64 ticks, and retires the node record
once its prefix is clean. New processes write no markers, so this pass shrinks
to record retirement as historical buckets drain.

If celld wins a cell ownership CAS but fails before publishing the resident
route, the live node lease would hide that cell from every discovery path. The
runtime therefore keeps explicit activation debt and retries it until the cell
becomes routable. This is a separate local invariant.

## Why the design has these pieces

- Alarm truth cannot move to a fleet-global database without becoming a
  non-transactional dual write and a new shared failure domain.
- The arm-time PUT prices correctly because entries are minute-bucketed lower
  bounds: same-minute re-arms are covered, postponements are lazy (a
  stale-early entry is one spurious wake, never a lost one), and only
  tightening pays. The periodic flusher already paid this entry churn for
  resident armed cells; arm-time moves the write before the ack instead of
  adding one. The alternative — activating every dead generation's cell to
  rediscover alarms — measured 13 hours and fleet-wide contention against a
  113k-cell bucket, per deploy, not per rare death.
- Entry deletion must wait for the consuming commit's replication because
  deleting early and losing that commit to the replication window leaves
  replicated truth armed with no entry — the one unrecoverable state. (The
  shipped gate errs the other way: the `sync_refused` probe over-refuses, so
  deletes are skipped and entries outlive alarms; see
  [`../designs/wake-entry-consume.md`](../designs/wake-entry-consume.md).)
- The waker lease is never authority. Correctness must survive a delayed,
  duplicated, or restarted waker.
- Early activation is legal; early handler execution is not. This permits
  coarse wake ticks and future pre-warming.

The historical alternatives and falsification work are preserved in
[`alarm-index-convergence.md`](alarm-index-convergence.md) and
[`../designs/wake-index-per-node-p0f.md`](../designs/wake-index-per-node-p0f.md).
They are design records, not the current runtime description.

## Measured behavior

The release lab separates resident scheduling from inactive-cell wake throughput:

| workload | result |
| --- | --- |
| 1,000 resident cells, three recurring generations | exactly 3,000/3,000 fires; p50/p95/p99/max lateness 0.260/0.472/0.494/0.500 s |
| 1,000 inactive cells, three recurring generations | exactly 3,000/3,000 fires; p50/p95/p99/max lateness 9.79/16.03/18.72/24.40 s |
| earlier serial inactive wake | only 486/1,000 visible by the boundary; p99 174.2 s |
| bounded-concurrency wake fix | single generation exactly 1,000/1,000; p99 19.2 s |

The clean inactive run armed all cells before the due window, observed fleet
residency fall to 109, and then watched repeated hibernate/wake turnover across
ten nodes. The semantic oracle found no early, missing, duplicate, pending,
room, message, or ledger error. Its remaining roughly 19-second p99 is a
restore/admission tax, not resident scheduler precision.

The large historical actor bucket also quantified reconciliation debt. One
batch contained 211,172 markers for 113,443 distinct cells across 312 expired
generations; cross-generation deduplication removed 97,729 redundant activation
attempts before work began. Incremental marker retirement had already proven
that successful prefixes survive a restart.

## Verification

Alarm behavior is covered at several layers:

- private Workerd-derived storage and API conformance tests;
- deterministic schedules and mutation teeth in `tests/dst/`, including the
  always-checked wake invariant that replicated armed truth is never
  entryless (which caught two real lost-wake orderings on arrival);
- black-box tests for bounded wake concurrency, activation debt, marker GC
  without ownership reads or activation, delete-fault retry backoff with
  eventual retirement, and the no-marker-PUT activation cost ratchet; and
- exact-ledger multi-node release-lab workloads.

The DST wishlist in [`../designs/dst.md`](../designs/dst.md) records the parts
still
owned by process/storage tests, especially deployment-aware class migration.

## Remaining work

- Define deployment migration or quarantine semantics for replicas whose
  historical Durable Object class is absent from the current deployment.
  Today they remain durable and retryable, but cannot activate successfully.
- Model paginated generation indexes and waker lease loss directly in DST.
- Continue measuring wake/restore throughput beyond 1,000 concurrent schedules
  and under simultaneous node loss.
- Consider pre-warming only after the restore-latency distribution justifies a
  stable budget.
- Keep public durability and alarm-lateness claims aligned with measured R2
  and replicator behavior.
- Build the consume-delete fix: gate the wake-entry delete on the consuming
  commit's `DurableReached`, replacing the `sync_refused` probe
  ([`../designs/wake-entry-consume.md`](../designs/wake-entry-consume.md)).

Terminology: this page uses **dead-node reconciliation** only for processing
expired node sessions. Client reconnection, failover as observed by a caller,
and same-host SQLite restart behavior remain forms of **recovery**.
