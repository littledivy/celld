# Is the distributed-systems problem converging?

> **RESOLVED 2026-07-26, and the answer changed.** This page originally
> concluded that alarm discovery was *diverging* and needed replacing.
> That conclusion was tested by building the replacement and it did not
> hold: the rival design lands at the same mechanism count. Discovery is
> **at its floor, not diverging**. The subsystem is now considered close
> enough to correct to leave alone — see "Where this landed" below.
> Evidence: [designs/wake-index-per-node-p0f](designs/wake-index-per-node-p0f.md).

ry, 2026-07-26: *"I broadly consider this work the hard distributed
systems problems — which we largely hope to lean on Litestream to avoid.
I'm a little suspicious this is growing deeper rather than converging."*

The suspicion was reasonable and worth the week it cost to answer. The
answer is that two subsystems converged because their problems have small
solutions, and the third is large because **its problem is large** — not
because it is being solved badly.

## Score the subsystems separately

| subsystem | mechanisms | last structural change | verdict |
| --------- | ---------- | ---------------------- | ------- |
| Ownership & fencing | 3 — CAS acquire, node lease, monotonic self-fence | 2026-07-23 | **converged** |
| State durability | 1 — litestream/LTX | adopted, not designed | **converged** |
| Alarm discovery | ~11 (below) | 2026-07-26 | **at its floor** |

The ownership core has taken adversarial simulation for a week and needed
nothing added. Three of v1's six failure classes are structurally deleted
by it and have not recurred ([v1-failure-modes](v1-failure-modes.md)).
Durability is litestream's problem and litestream solves it.

Alarm discovery needs: entries-follow-truth, the reconcile sweep,
replica-verified fail-closed eviction, tier-1 resident scheduling, tier-2
heap wake, boot scan, SIGTERM drain, tier-3 advisory waker,
deletion-only-on-completion, entry adoption with a verified flag
(2026-07-25), the owner-death sweep (2026-07-26), and owed-activation
retry (2026-07-26).

For a while the natural reading of that list was that it kept growing
because it was wrong. **The test of that reading was to build the rival
and count.** A per-node replicated index — the strongest available shape,
leaning on litestream exactly as this page argued for — was modelled
against the current design under an identical adversary. It needs **ten**
discovery mechanisms against today's nine, and every rule it claimed to
delete had to be added back, one at a time, each discovered by an alarm
going missing.

So the growth was not a symptom. The two mechanisms added on 2026-07-25
and 2026-07-26 were not a bad smell; they were the last two holes. **A
mechanism count that stops growing once you stop finding holes is a
converged subsystem that happens to be big.**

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

**And this is the part that explains why litestream cannot absorb it.**
litestream owns durability, and durability was never the hard part here —
it will happily replicate any database you hand it, including an index.
What it has no opinion about is *which node is responsible for waking
cell X right now, and how that responsibility is handed over when a node
dies.* That is coordination, and coordination is the part you build
yourself. Changing where the index is stored moves the problem; it does
not dissolve it. That is the lesson the per-node prototype actually
taught, and it is more useful than the one this page originally drew.

Litestream does not solve this *as posed*, and it is worth being precise
about why: **litestream replicates one database**, while the index
problem is cross-database — cell A's alarm must be visible without
opening cell A.

But that is an argument about the posing, not about litestream. Verified
in v0.5.15 ([[litestream]]): `ltx` and `restore` both accept a
`REPLICA_URL`, so **any node can read any node's replicated database
straight from the bucket without talking to its writer.** Give each node
a small index database on the path it already replicates and the
cross-database visibility problem is exactly what litestream solves —
see [designs/wake-index-per-node](designs/wake-index-per-node.md)
variant B. The original framing here was too pessimistic.

## But there is a way to lean on it anyway

> The two sections that follow are **superseded and kept for the
> reasoning, not the conclusion**. The estimates in them ("eleven
> collapses toward three") were made before either design was built; the
> per-node one was then built and landed at ten. Read them as the case
> that was argued, and
> [designs/wake-index-per-node-p0f](designs/wake-index-per-node-p0f.md)
> for what happened when it was tested.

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

## Better: make the index a *cell*

ry, same session: *"What if the wake index was literally a sqlite
database? What if the waker was a special kind of system cell?"*

This is the stronger form of the idea above, and it should be the one
prototyped. A system cell — say `system:wake` — owns a table of
`(cell, next_alarm_ms)` for the fleet.

**It inherits solved problems instead of restating them.** A cell
already has an owner (CAS), fencing (epochs), replication (litestream),
restore, and a single-writer guarantee. An index that *is* a cell gets
all five for free, which is exactly what the per-node variant above does
not: that one needs a second litestream stream per node, and the density
ceiling in [replication-density](replication-density.md) was the risk I
said to measure first. **A single index cell retires that risk
entirely** — it is one more cell in a fleet built to hold millions.

**The waker stops being a poller.** Today tier-3 is a leased role that
LISTs every tick forever, ~$0.44/fleet-mo whether or not anything is
due. An index cell can call `setAlarm` for the fleet's next due time and
then sleep. The alarm system's scheduler becomes an alarm — the system
eating its own dog food, and idle fleets stop paying for polling at all.

The bootstrap objection has a clean answer: the index cell is **pinned
resident**, never hibernates, so its own alarm is tier-1 and needs no
index to wake it. One always-resident cell per fleet is a rounding error
against the RAM budget, and the circularity disappears.

**Mechanisms it deletes**, not defers: the waker's advisory CAS lease
(becomes cell ownership), wake entries entirely (minute-bucket keys,
adoption, the verified flag, the deletion rules), the boot scan (becomes
the index cell's own restore), and the tier-3 polling loop. Kept: tier-1
and tier-2 local scheduling, fail-closed hibernation — where the gate
becomes an RPC ack rather than a PUT plus a replica check, which is
simpler and synchronous — and the owner-death sweep as the backstop for
a lost index write. Roughly eleven down to five.

### v1 already tried this — read the archaeology first

**`old-v1` shipped exactly this in PR #14 (2025-05-21)**: a
`global_alarms` table in the `_system` tenant's database, with its own
litestream replica, written through a scheduler leader. It needed a
dedicated `system_cell_takeover.rs`, it polled every second, and its
alarm processor deadlocked on recursive alarms (#106) badly enough to be
"fixed" by adding worker threads (#117).

It was not a panacea, and the reasons are specific enough to design
against. **Do not act on this section without reading
[designs/wake-index-cell](designs/wake-index-cell.md)**, which scores
each v1 failure mode as avoided-by-construction, must-be-designed-
against, or accepted. Short version: v2 avoids three of them only
because it first deleted membership, leader election and hash
relocation — and the fourth, re-entrancy deadlock, is not avoided at all
and becomes the single thing this design must get right.

### What to check before believing it

- **Write contention.** Every arm in the fleet touches one cell. Batch
  it: the node's existing sweep already coalesces, so send one RPC per
  tick carrying all changed alarms, never one per `setAlarm`. If that is
  not enough, shard by cell-hash (`system:wake-0..N`) — sharding is
  natural here and needs no coordination.
- **Shared fate.** One cell holding fleet-wide state is a blast radius.
  The mitigating fact is that it is an *index*: rebuildable from truth by
  scanning cells, unlike alarm truth itself. Any design must keep that
  rebuild path real and tested, not theoretical.
- **Degradation direction.** If the index cell is unreachable, arms
  cannot be acknowledged, so cells fail closed and stay resident. That
  degrades toward cost, not toward lost alarms, which is the correct
  direction — but it should be asserted in the simulator, not assumed.
- **Decision 1**, below, applies unchanged and is worth re-reading: the
  reason a *cell* is not the "fleet-central alarm database" that decision
  forbids is subtle and load-bearing.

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
- **It is not the fleet-central database decision 1 argues against.**
  That objection is specifically that such a database "recreates the cell
  problem one level up (owner, fencing, replication, restore, shared-fate
  corruption)". A per-node index shares the node's existing lifecycle; an
  index *cell* goes further and **inherits** every one of those solutions
  rather than recreating them, because it is a cell. The objection lands
  against a bespoke fleet database, not against reusing the primitive the
  whole system is made of.
- **Shared-fate corruption is the one part of decision 1 that still
  bites**, and it is the reason the rebuild-from-truth path has to be
  real: an index can be reconstructed by scanning cells, alarm truth
  cannot be reconstructed at all.

The dual-write concern decision 1 raises is real and does not go away:
the cell's alarm row and the node's index row are still two writes.
What changes is that the second write becomes a local SQLite write whose
durability is litestream's problem, instead of a bucket object whose
consistency is ours to maintain by hand across eleven mechanisms. That
is the entire argument.

## Where this landed

The case for changing it was never "the current one is broken" — it is
simulated, verified end to end in both directions against real minio and
litestream, and its gate has teeth. The case was that it had required a
new mechanism every time anyone looked hard at it.

That case was tested and it failed. The rival needs ten mechanisms where
today's needs nine, and two of its headline claims are false: a
wholesale-rewritten publication still needs a deletion protocol, because
a restarted node has forgotten what it owned and republishing that
ignorance erases its own record of live alarms; and a dead node still
costs a scan, because it can commit alarm truth and die before its index
row replicates, which no publication can reveal. Full evidence, with the
seed for each lost alarm:
[designs/wake-index-per-node-p0f](designs/wake-index-per-node-p0f.md).

**Decision, 2026-07-26: keep the current design and stop working on
this.** Alarm discovery is treated as close enough to correct until other
areas of the system are further along. The two candidate designs stay in
the wiki as evaluated alternatives, not as pending work —
[designs/wake-index-per-node](designs/wake-index-per-node.md) and
[designs/wake-index-cell](designs/wake-index-cell.md).

Kept on the shelf, in priority order if this is ever reopened:

1. **Publish at the arm, not on the sweep.** The one change that carried
   the prototype's entire quality gain — crash-window orphans 259 → 43,
   worst uncovered window 17.4 s → 3.4 s. It works because a local
   durable write costs nothing where a bucket PUT per `setAlarm` costs
   ~$2,160/mo at 10k cells arming once a minute. It needs a local durable
   record, **not** the index redesign, and it is the cheapest available
   improvement to this subsystem.
2. **Deploy-scale test of the death sweep**, and backoff for
   `owed_activations` — the two open worries in [alarms](alarms.md).
   These were previously deferred as "arguments for the rewrite"; with no
   rewrite coming they are simply open items, and both are cheap.
3. **The model-vs-code diff process.** This is now the highest-value item
   on the page and the one that generalizes beyond alarms. Every model
   divergence found here came from the model being written against the
   design document rather than the code
   ([test-vacuity-2026-07-25](test-vacuity-2026-07-25.md)), and the
   prototype produced one more: modelling the tier-2 heap from the cell's
   in-memory alarm rather than from `WakeFlusher::flushed` silently
   disarmed the shipped fail-closed gate, which then survived 20,000
   seeds of sabotage without complaint. **A model that quietly agrees
   with you is a worse threat to this subsystem than any index design.**

## The generalizable claim, corrected

The original claim on this page was: *when a subsystem's mechanism count
grows under scrutiny rather than shrinking, it is probably maintaining
state some other component could own.* That rule sounded good and it sent
a week of effort at a rewrite that does not pay. The corrected version:

**Mechanism count is evidence about the problem, not only about the
solution.** Before concluding that a subsystem is badly factored because
it is large, build the smallest honest rival and count. If the rival
lands in the same place, the count is the problem's floor and the right
move is to stop.

And the sharper lesson about delegation, which survives intact:
**delegating to a strong primitive works when the primitive owns the hard
part.** litestream owns durability, and ownership arbitration is the
bucket's compare-and-swap — both genuinely gone. Discovery is a
*coordination* problem wearing a storage problem's clothes: who is
responsible for waking this cell, and how does that responsibility move
when a node dies. No storage primitive answers that, so no storage
primitive was ever going to collapse it.
