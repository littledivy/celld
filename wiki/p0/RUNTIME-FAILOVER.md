# Runtime failover: ownership validated, replication is the gap

First test of the ownership protocol running _inside celld_ (not the p0d
harness), two real nodes against one bucket. 2026-07-23.

## Setup

Node A (`:8080`) and node B (`:8081`), same cell `counter`, TTL 10s, one MinIO
bucket. The Counter DO increments `n` in SQLite per request.

## Result 1 — ownership + fencing: PASS

- A acquired at epoch 1 and served; **B correctly waited** (did not acquire, did
  not serve) — exactly-one-writer holds.
- SIGKILL A. **B took over at epoch 2** — the fencing epoch incremented.
- **Failover time: 10.73s at TTL=10s.**

This **validates the spec-sheet failover claim**: failover ≈ lease TTL +
restore, and since restore is small the TTL dominates → _the failover number is
a policy choice, not a physical limit_ ([[spec-sheet]] §4). At TTL 10s → ~10.7s;
a customer wanting faster failover sets a shorter TTL.

## Result 2 — state integrity across failover: **PASS** (after wiring LTX)

**Update 2026-07-23, same session**: wired LTX replication + restore-on-acquire
(`crates/celld/src/replication.rs`) and re-ran. A counted to **n=5**, its writes
replicated to `cells/counter/ltx/e1/`, then A was SIGKILLed. **B took over at
epoch 2, restored from e1 (`from_epoch=1 to_epoch=2`), and resumed at n=6** —
picking up exactly from A's committed n=5. **Zero committed-write loss on
failover, in the real runtime.**

This validates the last open failover row: state survives node death, restored
from the highest non-empty epoch prefix (the p0/P0C Finding 5 rule), with the
epoch in the prefix acting as the data-path fence.

### (original gap, now closed — kept for the record)

A had incremented to **n=2**; after takeover B served **n=1**. B started from an
empty local SQLite because **LTX replication is not wired**: each node has its
own `/tmp/cell{A,B}.db` and nothing streams A's committed writes to the bucket
for B to restore on acquire.

**This is not a spec-sheet contradiction** — it is an unbuilt mechanism. The
zero-committed-write-loss invariant was proven for litestream in isolation
(p0/P0C, P0D) but is **not yet integrated into celld**. The "restore" term in
"failover = TTL + restore" currently has no implementation.

⇒ **Next build (most-risky-first): LTX replication + restore-on-acquire.** Each
cell's SQLite replicates to `cells/<cell>/ltx/e<epoch>/` (epoch in the prefix =
the fencing data-path guard, p0/P0C Finding 3); a node restores from the highest
non-empty epoch prefix on acquire (p0/P0C Finding 5). Until then, celld failover
preserves _ownership_ but not _state_, and the zero-loss claim stays a p0-level
result, not a runtime-level one.

## Honest status of the nameplate

| spec-sheet row                            | runtime status                                             |
| ----------------------------------------- | ---------------------------------------------------------- |
| failover time ≈ lease TTL (policy choice) | **validated** — 10.73s @ TTL 10s                           |
| fencing epoch increments on takeover      | **validated** — epoch 1→2                                  |
| exactly-one-writer under contention       | **validated** — B waited while A held                      |
| committed-write loss == 0 on failover     | **NOT YET** — needs LTX replication (next)                 |
| self-fence on renewal failure             | built (monotonic), not yet failure-injected in the runtime |


