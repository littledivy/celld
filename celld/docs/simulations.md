# Simulations

Confidence in celld comes from several places. Most of it is built in: a large
test suite exercises the ownership, fencing, and replication logic
deterministically, down to injected process faults and adversarial event
orderings. This page is about a different, complementary layer — end-to-end
simulations on live fleets, where real nodes coordinate through a real object
store under real workloads, and we observe what actually happens when things
go wrong.

Simulations do not replace the tests; they corroborate them at a scale and
realism the tests cannot reach. A deterministic test proves a transition is
correct in isolation. A simulation proves the whole system, running on many
machines with real storage latency and real network partitions, holds the same
guarantees. This page records those runs in broad strokes and grows as we run
more of them, across larger fleets, denser cell populations, longer partitions,
and more varied failure modes.

Every result shares the same substrate: a fleet of celld nodes coordinating
only through one S3-compatible bucket, one SQLite database per Durable Object,
continuous replication, and a single authoritative writer per cell fenced by an
epoch in the object-store path. Each scenario attacks that substrate at a
different seam. Faults are injected between verification passes that fetch cells
through arbitrary nodes and check their durable state exactly — status, body,
and full message ledger — so every run has a clean before-and-after. A cell may
go briefly unavailable while ownership moves, but its committed state must
survive intact and be served again from a live node.

## What survives

**A hard process crash loses nothing.** Kill a node's process outright and its
resident cells are orphaned instantly. Every one is re-acquired and served from
its replicated state by a surviving node, with a bounded time-to-availability
measured as a distribution.

**A returning partitioned owner cannot corrupt state.** Freeze a node so it
still believes it owns its cells, write to those same cells through peers, then
thaw it. It discovers its lease has moved and refuses to serve stale data
rather than resurrect it. The peer writes land exactly once, the original state
is intact, and ledgers stay consistent — at most one writer per epoch, enforced
through the bucket, even against an owner that comes back to life.

**A node that cannot replicate stops owning.** Kill a node's replication
process and it detects that it can no longer prove durability, then self-fences
rather than accept writes it cannot replicate. "I can't replicate" is treated
as "I must stop owning," not as a degraded-but-serving state.

**Losing a whole host is a non-event for the data.** Halt an entire node at the
provider level, mid-workload, and its cells move to survivors; when the host
returns it rejoins cleanly with no duplicate residency.

Across these scenarios, no committed cell state has been lost or corrupted, and
between every fault the verification sweeps return zero body, status, or
missing-message failures.

## The failure edges we intend to find

Confidence also means knowing where a policy stops holding, so those edges are
recorded rather than tuned away. The clearest one is reserve headroom: a fleet
packed to its hard resident ceiling has nowhere to place cells displaced by a
node loss, so simultaneous multi-node failure at the ceiling degrades where a
fleet with headroom does not. Measuring both sides of that line — healthy
restoration with reserve, and the red case without — is part of the work, not
an embarrassment to hide.
