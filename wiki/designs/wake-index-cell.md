# Wake index as a system cell — and what v1 already taught us

> **Status: NOT PENDING WORK.** Its sibling
> [wake-index-per-node](wake-index-per-node.md) was the stronger of the
> two, was built and modelled, and did not reduce the mechanism count
> ([wake-index-per-node-p0f](wake-index-per-node-p0f.md)). Alarm
> discovery is parked and the current design stays
> ([alarm-index-convergence](../alarm-index-convergence.md)). This page
> is kept for the v1 archaeology below, which is durable and worth
> reading before anyone proposes a fleet-central index again.

Status: shelved 2026-07-26, never prototyped. Sibling of
[wake-index-per-node](wake-index-per-node.md), which avoids all five of
the v1 modes scored below where this design avoids three.

ry, 2026-07-26: *"in old-v1/ we did this - it was not a panacea."*

He is right, and the archaeology is specific enough to design against.
**v1 shipped this idea in PR #14 and spent the next four months paying
for parts of it.** This document records what v1 built, which of its
failure modes v2 avoids *by construction*, which must be actively
designed against, and which are simply accepted.

## What v1 actually built

From the archive bundle (`cells-archive-20260725.bundle`; the working
copy was removed in `ac52cc3`):

- **`Alarms (#14)`, e3aac8c, 2025-05-21.** A central `global_alarms`
  table — `(scheduled_time_unix_ms, tenant, cell_id)`, indexed on
  scheduled time — living in `main.db` of the **`_system` tenant**, with
  *its own `SqliteReplica`* to S3. That is the index-as-cell idea,
  three years early.
- **Writes went through a leader.** The design text is explicit:
  *"Forwarding: Request must be forwarded to the current scheduler leader
  node"*, which then did `INSERT OR REPLACE INTO global_alarms`.
- **The system cell needed bespoke lifecycle code**: `system_cell.rs`
  (130 lines) plus a whole separate `system_cell_takeover.rs` (82 lines).
- **`Cell relocation and self TTL expiry check (#43)`, 0e6524a.**
  Deleted `SystemCellTakeover`, folded system-cell creation into
  `HeartbeatService`, and cut the `SystemCell` dependency out of
  `AlarmScheduler` entirely.
- **The scheduler polled.** Test note in #108: *"the 1s frequency of
  checking global_alarms table"*.
- **Recursive alarms deadlocked.** `fix: prevent deadlock in recursive
  alarm processing (#106)`, 6f77884, with the comment in the diff: *"If
  one is async, that may block the alarm processor loop from processing
  other queued messages… it may cause deadlock if the handler sends a
  message back to the channel and awaits it."* Then
  `Use multiple worker threads to workaround alarm deadlock (#117)`,
  cefe7df — a workaround, not a fix.

The v2 commit that reintroduced alarms calls them *"the capability that
killed v1"* (3e6147e). That is the weight this design carries.

## The five v1 failure modes, scored honestly

### 1. The system cell needed its own ownership machinery — AVOIDED

v1 needed `system_cell_takeover.rs` because it had **no uniform ownership
primitive**: ownership was consistent hashing plus `distributed_lock`,
and the system cell was a special case bolted onto it. Deleting that
special case took a 3-issue PR.

v2 has one primitive. `ensure_cell("system:wake")` is the same CAS,
epoch fence, litestream activation and restore path as any other cell.
There is no takeover service to write because takeover is what the
bucket already does. **This is the difference that makes the idea worth
revisiting**, and it exists only because [v1 failure classes 3 and
4](../v1-failure-modes.md) — hash relocation and membership — were
deleted first.

Residual: pinning the index cell resident is a special case, and every
special case is a mechanism. Keep it to exactly one flag.

### 2. Leader election and forwarding — AVOIDED as a concept, INHERITED as traffic

v1 had a *cluster-wide scheduler leader* and forwarded alarm writes to
it. v2 has no leader and no membership; the index cell has an owner, and
"who owns it" is answered by the same CAS as every other cell.

But be honest about what does not change: **every arm still has to reach
whichever node owns the index cell.** That is the same traffic shape as
v1's forwarding, minus the election. It is a cross-node RPC on a path
that today is a local SQLite write plus a background bucket PUT.

Mitigations, in order of preference:

- **Batch at the sweep, never per `setAlarm`.** The node's 5 s reconcile
  already coalesces per-cell alarm state; send one RPC per tick carrying
  all changes. This is the difference between ~167 RPC/s and ~0.2 RPC/s
  for a 10k-cell fleet arming once a minute.
- **Shard by cell-hash** (`system:wake-0..N`) if one owner saturates.
  Sharding needs no coordination — the shard is a pure function of the
  cell id.
- **Never block the request path on it.** `setAlarm` returns when the
  cell's own transaction commits, exactly as today. The index is updated
  behind the sweep; hibernation is what waits on the ack.

### 3. Polling the index — AVOIDED

v1's `AlarmScheduler` polled `global_alarms` every second, forever. The
v2 index cell is a **cell**, so it can call `setAlarm` on itself for the
fleet's next due time and sleep. The alarm system's scheduler becomes an
alarm.

That retires today's tier-3 poll (~$0.44/fleet-mo flat, paid whether or
not anything is due) and, more importantly, retires a *mechanism* rather
than merely making it cheaper.

Bootstrap circularity — who wakes the waker — resolves by pinning the
index cell resident, so its own alarm is tier-1 (the resident scheduler)
and needs no index at all.

### 4. Re-entrancy deadlock — NOT AVOIDED; must be designed against

This is the one that actually killed v1's velocity, and **nothing about
v2's cell model prevents it by construction.** A cell is still a
single-threaded job loop. If a cell's arm RPC blocks on the index cell,
and the index cell's handler calls back into a cell and awaits it, that
is precisely #106 again, and v2 would reach for #117's workaround.

Design rules, non-negotiable, all testable:

- **The index cell never calls into other cells synchronously.** It emits
  wake intents; it does not await activations.
- **Index updates are fire-and-forget from the writer's perspective.**
  The sweep sends and moves on; the ack is observed on a later tick, not
  awaited inside a handler.
- **No handler may await a message it also serves.** This is v1 failure
  class 5 restated, and it is the rule that file existed to violate.

If the p0f prototype cannot express these as invariants, the design is
not ready.

### 5. Shared fate — NOT AVOIDED; accepted with a rebuild path

One cell holding fleet-wide state is a blast radius, and v1 had exactly
this with one `global_alarms` table for all tenants.

The mitigating fact is a real asymmetry: **an index is reconstructible,
alarm truth is not.** The index can be rebuilt by scanning cells and
reading their restored alarm rows — which is what the owner-death sweep
already does today, per node. So the sweep is not deleted by this
design; it is demoted from "the recovery path" to "the rebuild path",
and it must stay real and tested rather than theoretical.

[alarms](../alarms.md) decision 1 stands unchanged: alarm **truth** never
leaves the cell's own database. This design moves only the index, and
`setAlarm` still commits atomically inside the cell's transaction domain.

## Sketch

```
system:wake                     (one pinned-resident cell per fleet)
  table wake(cell TEXT PRIMARY KEY, due_ms INTEGER NOT NULL)
  index on due_ms
  alarm() -> for each row due now: emit wake intent; setAlarm(next due)
```

- Node sweep (existing 5 s tick): collect `(cell, next_alarm_ms)` deltas
  for resident cells → one RPC to `system:wake` → on ack, those cells
  become hibernation-eligible.
- Hibernation gate: unchanged in spirit, simpler in mechanism — an ack
  from the index replaces the bucket PUT plus replica verification.
- Discovery: the index cell's own alarm fires; it emits wake intents for
  due cells. **O(due)**, and zero cost when nothing is due.
- Owner death: the index still names the cells, so recovery does not
  depend on scanning. The death sweep remains as the rebuild path for
  index rows lost to a node dying mid-sweep.

## What must be true before this is believed

1. **The re-entrancy rules in mode 4 hold as p0f invariants.** If they
   cannot be stated as invariants, stop.
2. **Batching keeps write contention flat** as fleet size grows, and
   sharding works when it does not.
3. **Degradation runs toward residency**, never toward lost alarms: if
   the index cell is unreachable, arms are unacked, cells fail closed and
   stay resident. Assert it; do not assume it.
4. **The rebuild path is exercised**, not just present — wipe the index
   cell in a test and require the fleet to recover every armed alarm.
5. **Mechanism count actually falls.** The claim is ~11 → ~5. If the
   prototype lands above 8, the idea has not paid for itself.

## Why this is worth doing anyway

v1's version failed for reasons that were mostly *about v1*: no uniform
ownership primitive, a cluster leader, membership, and an actor that
owned live resources. Three of those four are already deleted in v2 and
have not recurred. The fourth — re-entrancy — is a discipline, and it is
now the single thing this design has to get right, rather than one of
five.

That is a much narrower bet than v1 made. It is still a bet.
