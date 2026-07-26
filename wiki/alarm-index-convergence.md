# Is the distributed-systems problem converging?

ry, 2026-07-26: *"I broadly consider this work the hard distributed
systems problems — which we largely hope to lean on Litestream to avoid.
I'm a little suspicious this is growing deeper rather than converging."*

Short answer: **the suspicion is right, and it is localized.** Two of the
three distributed subsystems have converged. One is diverging, and it is
precisely the one that does not lean on litestream.

## Score the subsystems separately

| subsystem | mechanisms | last structural change | verdict |
| --------- | ---------- | ---------------------- | ------- |
| Ownership & fencing | 3 — CAS acquire, node lease, monotonic self-fence | 2026-07-23 | **converged** |
| State durability | 1 — litestream/LTX | adopted, not designed | **converged** |
| Alarm discovery | ~11 (below) | 2026-07-26, twice | **diverging** |

The ownership core has taken adversarial simulation for a week and needed
nothing added. Three of v1's six failure classes are structurally deleted
by it and have not recurred ([v1-failure-modes](v1-failure-modes.md)).
Durability is litestream's problem and litestream solves it.

Alarm discovery, by contrast, currently needs: entries-follow-truth, the
reconcile sweep, replica-verified fail-closed eviction, tier-1 resident
scheduling, tier-2 heap wake, boot scan, SIGTERM drain, tier-3 advisory
waker, deletion-only-on-completion, entry adoption with a verified flag
(2026-07-25), the owner-death sweep (2026-07-26), and owed-activation
retry (2026-07-26). Every one of those was added to close a hole the
previous set left open, and the rate has not slowed: two were added this
week, both found by looking rather than by failing.

**That is the definition of diverging.** Three mechanisms that survive
scrutiny versus eleven that grow under it.

## Name the problem correctly

This is not "distributed systems" in general. It is one specific and very
old problem: **maintaining a derived index consistent with a primary,
across failures, with no transaction spanning both.**

- The primary is each cell's alarm row, inside that cell's SQLite,
  replicated by litestream.
- The index is `wake/<minute>/<cell>` objects in the bucket.
- The index exists because discovery must not require opening the cell —
  that is the whole point of hibernation.

Every bug found this week is an index-maintenance bug, and they are the
textbook shapes: the index outlived the primary (orphaned entries), the
index was never written (the sweep-window hole), the index disagreed
about identity (minute-bucket keys), the index was believed without being
verified (the adopted/verified distinction), and the writer died between
updating the primary and the index (option 4's whole reason to exist).

Litestream cannot help with this, and it is worth being precise about
why: **litestream replicates one database.** The index problem is
inherently cross-database — cell A's alarm must be visible without
opening cell A. No amount of leaning on litestream makes a single-DB
replicator solve a cross-DB visibility problem.

## But there is a way to lean on it anyway

Change *what the index is* rather than how carefully it is maintained.

**Make the index a database, not a set of hand-maintained objects.** A
per-node `alarms.sqlite` holding `(cell, next_alarm_ms)` for the cells
that node owns, replicated by litestream exactly like cell state:

- Index maintenance becomes a local SQLite write on the node that already
  owns the cell — the same failure domain as the writes it mirrors, and
  no bucket round trip on the arm path.
- Crash and fence recovery become litestream's problem, which is the
  problem it is good at and which is already tested here.
- Discovery becomes: for each node, read its (small) alarms DB. That is
  **O(nodes)**, not O(cells).
- The owner-death sweep collapses from "LIST `cells/` and GET every
  `own.json`" to "restore one small database". This directly retires the
  scale worry recorded in [alarms](alarms.md): today a rolling deploy of
  a 20-node fleet with 100k cells triggers twenty full-cell scans.
- The orphan class disappears by construction. There are no per-alarm
  objects to leak, because the index is a *replicated view of the owner's
  current state* rather than an accumulation of individually-deleted
  records.

The at-least-once semantics do not change: a stale row (cell moved
nodes) costs one spurious wake, exactly as a stale entry does today.

Estimated mechanism count for the same property: write the row, replicate
it, read the rows. Eleven collapses toward three — the same shape as the
ownership core, which is the part that converged.

## It does not violate decision 1

[alarms](alarms.md) decision 1 is an invariant: *"No future design may
move alarm truth out of the cell's database."* The proposal keeps that
intact, and the distinction matters.

- **Truth stays in the cell.** `setAlarm` still commits atomically with
  the cell's storage writes inside its own transaction domain. Nothing
  about the ported workerd rollback behaviour changes.
- **Only the index changes medium** — from ownerless bucket objects to a
  replicated database. Decision 1 already says the index is the
  centralized thing; it does not say what the index must be stored in.
- **It is not a fleet-central database**, which is the specific shape
  decision 1 argues against. The index is *per node*, owned by the node
  that owns those cells, with the same lifecycle and failure domain. It
  recreates no owner, fencing, or shared-fate problem, because it shares
  the node's existing ones.

The dual-write concern decision 1 raises is real and does not go away:
the cell's alarm row and the node's index row are still two writes.
What changes is that the second write becomes a local SQLite write whose
durability is litestream's problem, instead of a bucket object whose
consistency is ours to maintain by hand across eleven mechanisms. That
is the entire argument.

## The honest counter-argument

The current design works. It is simulated, verified end to end in both
directions against real minio and litestream, and its gate has teeth. A
rewrite has its own new bug surface, and this subsystem has already
consumed a great deal of attention.

So the case for changing it is **not** "the current one is broken." It is
that the current one has required a new mechanism every single time
anyone looked hard at it, and that this week's two additions were found
by inspection rather than by any failure — which means the ones not yet
found are also not going to announce themselves.

There is also a real risk in the new shape that must be checked before
committing: two databases per node (cell state + index) doubles the
litestream stream count per node, and [replication-density](replication-density.md)
records the density ceiling as a measured constraint. If the index DB
costs a full replication slot per node, the arithmetic may not survive.
**That is the first thing to measure, not the last.**

## Suggested next steps, in order

1. **Do not add a twelfth mechanism.** If a hole appears in the current
   design before this question is settled, that is evidence for the
   rewrite, not a reason to patch again.
2. **Deploy-scale test of the death sweep** (cheap, and independently
   necessary — see the open worry in [alarms](alarms.md)). It either
   validates the current approach at scale or kills it, and the answer
   changes the urgency of everything below.
3. **Prototype the per-node alarm index in p0f first.** The method now
   works: the model is faithful, the gate exits non-zero, and the
   sabotage features bite. Model the index-as-database design and compare
   *mechanism count and invariant count* against the current design. If
   it collapses eleven toward three while keeping I5–I7, that is the
   answer, and it will have been established before a line of runtime
   code is written.
4. **Measure the second litestream stream per node** against
   [replication-density](replication-density.md) before committing.
5. **Independently of all of the above**, build the model-vs-code diff
   process. All three model divergences found this week
   ([test-vacuity-2026-07-25](test-vacuity-2026-07-25.md)) came from the
   model being written from the design document rather than the code, and
   nothing structurally checks it. That is failure class 7 and it applies
   to whichever design wins.

## The generalizable claim

The parts of this system that lean on a single strong primitive — CAS for
ownership, litestream for durability — converged quickly and have stayed
converged. The part that maintains its own derived state across failure
boundaries has needed a new mechanism every time it was examined.

That is a reasonable rule to design by: **when a subsystem's mechanism
count is growing under scrutiny rather than shrinking, the problem is
usually that it is maintaining state some other component could own.**
