# Alarm discovery: converged at its floor

> **RESOLVED 2026-07-26.** This page originally argued alarm discovery
> was *diverging* and needed replacing. Building the strongest rival
> design falsified that: it lands at the same mechanism count. Discovery
> is **at its floor, not diverging**. Decision: keep the current design
> and stop working on it. Evidence:
> [wake-index-per-node-p0f](../designs/wake-index-per-node-p0f.md).

ry, 2026-07-26: *"I broadly consider this work the hard distributed
systems problems ... I'm a little suspicious this is growing deeper
rather than converging."* The suspicion was reasonable and worth the
week it cost to answer.

## Score the subsystems separately

| subsystem | mechanisms | verdict |
| --------- | ---------- | ------- |
| Ownership & fencing | 3 — CAS acquire, node lease, monotonic self-fence | **converged** |
| State durability | 1 — the replicator | **converged** |
| Alarm discovery | ~11 | **at its floor** |

The ownership core took a week of adversarial simulation and needed
nothing added; three of v1's six failure classes are structurally
deleted by it ([v1-failure-modes](v1-failure-modes.md)). Alarm discovery
is large because **its problem is large**: maintaining a derived index
(`wake/<minute>/<cell>` bucket objects) consistent with a primary (each
cell's alarm row, inside that cell's replicated SQLite), across
failures, with no transaction spanning both. Every bug found that week
was a textbook index-maintenance shape: the index outlived the primary,
was never written, disagreed about identity, was believed unverified, or
the writer died between the two updates.

The replicator cannot absorb this. It owns durability, and durability
was never the hard part — it will happily replicate an index database.
What no storage primitive answers is *which node is responsible for
waking cell X right now, and how that responsibility moves when a node
dies*. Discovery is a coordination problem wearing a storage problem's
clothes; moving the index moves the problem, it does not dissolve it.

## The rivals, built and counted

Two index redesigns were modelled under an identical adversary:

- **Per-node index db** (a small `alarms.sqlite` per node, replicated
  like cell state): needs **ten** discovery mechanisms against today's
  nine. Both headline deletions were false — a wholesale-rewritten
  publication still needs a deletion protocol (a restarted node has
  forgotten what it owned; republishing that ignorance erases its own
  live-alarm record), and a dead node still costs a scan (it can commit
  alarm truth and die before its index row replicates). Per-seed
  evidence:
  [wake-index-per-node-p0f](../designs/wake-index-per-node-p0f.md).
- **Index-as-a-cell** (`system:wake`, pinned resident, inheriting CAS
  ownership, fencing, replication and single-writer for free): never
  prototyped, and the archaeology is why. **celld v1 shipped exactly
  this in PR #14 (`global_alarms`, e3aac8c, 2025-05-21)**: a central
  alarms table in the `_system` tenant's database, written through a
  scheduler leader, with a dedicated `system_cell_takeover.rs`. It
  polled every second, and its alarm processor **deadlocked on recursive
  alarms (#106)** badly enough to be "fixed" by adding worker threads
  (#117). v2 avoids three of v1's failure modes only because it first
  deleted membership, leader election, and hash relocation; the fourth —
  **re-entrancy deadlock — is not avoided by construction** and would be
  the single thing the design must get right. Scored per failure mode in
  [../designs/wake-index-cell.md](../designs/wake-index-cell.md). Write
  contention, shared fate (the index is rebuildable from truth; alarm
  truth is not), and degradation direction (unreachable index ⇒ cells
  fail closed and stay resident — cost, not loss) are the other checks
  recorded there.

Neither violates the invariant that alarm truth stays in the cell's
database — both change only the index medium — but neither pays.

## Where this landed

**Decision, 2026-07-26: keep the current design.** The shelf list from
that decision, updated:

1. **Publish at the arm, not on the sweep — SHIPPED 2026-08-01**
   (commit `03cc848`, arm-time wake-entry durability gate). The one
   change that carried the prototype's entire quality gain (crash-window
   orphans 259 → 43, worst uncovered window 17.4 s → 3.4 s) landed in
   the real engine: a committed alarm that tightens the durable bound
   PUTs its entry before the ack resolves. See
   [../designs/arm-time-wake.md](../designs/arm-time-wake.md) and
   [alarms](alarms.md).
2. Deploy-scale death-sweep testing and `owed_activations` backoff —
   tracked in [alarms](alarms.md).
3. **The model-vs-code diff process** — the item that generalizes. Every
   model divergence found here came from modelling the design document
   instead of the code
   ([test-vacuity-2026-07-25](../history/test-vacuity-2026-07-25.md)); the
   prototype added one more (modelling the tier-2 heap from the
   in-memory alarm rather than `WakeFlusher::flushed` silently disarmed
   the shipped fail-closed gate, then survived 20,000 seeds of
   sabotage). A model that quietly agrees with you is a worse threat
   than any index design.

## The generalizable claim, corrected

The original rule — *a subsystem whose mechanism count grows under
scrutiny is probably maintaining state some other component could own* —
sent a week at a rewrite that does not pay. Corrected: **mechanism count
is evidence about the problem, not only the solution.** Before
concluding a subsystem is badly factored because it is large, build the
smallest honest rival and count; if it lands in the same place, the
count is the problem's floor and the right move is to stop. Delegating
to a strong primitive works only when the primitive owns the hard part:
the replicator owns durability and the bucket's CAS owns arbitration —
both genuinely gone — but no storage primitive owns wake responsibility
handover.
