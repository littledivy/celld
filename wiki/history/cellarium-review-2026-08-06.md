# Cellarium v1.8 — Yusuke's parallel design, reviewed against celld

**Dated report, 2026-08-06.** Yusuke Tanaka (magurotuna) worked on the
early cells codebase and, before celld went public, independently wrote
a full design for the same problem: "Self-hostable Durable Objects — a
full design from first principles", v1.8, frozen 2026-08-02. The source
is ingested verbatim at
[`raw/2026-08-06-cellarium-design-v1.8.md`](../../raw/2026-08-06-cellarium-design-v1.8.md)
(2,769 lines). It went through fourteen external review rounds (eight
prose rounds to v1.7.1, six more for v1.8), accumulated 30+ named
counterexample interleavings as acceptance criteria for an executable
model, and completed one measured milestone (a four-candidate SQLite
change-capture spike). It is a design document with an M0-stage model,
not a shipped system.

Provenance caveat: its "private reference implementation" measurements
are cells v1 — active ≈ RAM/3MB, restore 40–62ms for a 500-row db,
sidecar ~2.5MB RSS/db, the external-checkpoint data loss. Where the two
designs agree on those grounds (in-process capture, per-node lease
economics, hibernation = eviction, the CAS provider matrix,
`check-bucket` as a product subcommand, rejecting Raft), the agreement
is shared ancestry, not independent replication. The genuinely
independent work is the coordination layer, and that is where the
lessons are.

## The one structural difference: where write safety comes from

Both designs hold acks behind an output gate. They differ on what
*releases* it.

- **celld**: gate release = `celld-ltx` proves the write's position
  durable in the bucket. The LTX data PUTs are **unconditional**
  (`crates/ltx/src/client/object_store.rs`, default `PutOptions`);
  fencing is epoch-prefix isolation (`cells/<cell>/ltx/e<epoch>/`) plus
  lease timing. A partitioned old owner is excluded because it
  self-fences before the lease TTL lets anyone take over.
- **Cellarium**: every commit ends in a conditional CAS on one
  per-cell `head.json` pointer, and *that CAS succeeding is the gate
  condition*. A zombie's PUTs land harmlessly in its dead prefix, but
  its head CAS gets a 412, so it structurally cannot ack — under any
  clock skew. Its §5.4 names the distinction precisely: the epoch in
  the path protects the new owner's **data**; the epoch in the head CAS
  protects the **promise to the client**. celld has the first and not
  the second.

Consequence: celld's write-ack safety rests on the timing inequality
`t_fence < t_take` (self-fence on the monotonic clock beats the
earliest takeover), the same class of assumption Cellarium accepts only
for *read* authority and deliberately removes from writes. Cellarium
§6.8 spells out what "within TTL" must mean for the inequality to be
checkable — who stamps `expires_ms`, the pairwise skew bound, renewal
round-trip delay, equality boundaries resolved toward fencing, VM-pause
resume checks. celld's self-fence has not been audited against that
list. Adopting the head-CAS shape wholesale would add a conditional PUT
to every commit batch (it can ride the existing sync-loop batching, not
each write), and it would also close the next item for free.

## Findings against current celld

1. **Empty-epoch resurrection (§5.6) — the shape is present.** Restore
   selects `highest_nonempty_epoch` (`crates/celld/ltx_repl.rs:138`);
   takeover writes no marker into the new epoch and nothing seals the
   old one. Cellarium's counterexample: B takes e2 but dies before
   replicating anything (e2 empty), zombie A keeps writing e1
   unconditionally, C takes e3 and "highest non-empty" restores e1 —
   the zombie's post-takeover writes resurrect. Its fix is cheap and
   twofold: takeover makes the new epoch non-empty immediately, and
   takeover seals the old epoch, with GC treated as part of the restore
   rule (relevant to our known no-GC-of-dead-prefixes open item in
   [[replication]]). Whether the full interleaving is reachable through
   celld's acquire path needs a DST scenario; the restore rule alone
   matches the vulnerable pattern exactly.
2. **Reads are outputs (§6.8, invariant 10).** A zombie serving
   read-only requests, WS pushes, or authorization decisions from stale
   state violates the observable single-activation contract even when
   no write is lost. Cellarium gates *every* output on lease authority
   judged by monotonic time since the last successful renewal — a
   leader lease, zero extra RTT. Worth an explicit check: does celld's
   gate hold read responses and WS sends when the lease is past
   renewal, or only writes? If only writes, a partitioned owner is a
   readable ghost for up to a TTL.
3. **Epoch-per-activation conflates three generations (§5.2).** celld
   bumps the fencing epoch on every activation including local wake —
   for a real measured reason (the replicator resuming a non-empty
   prefix silently dropped writes) — but it is the same workaround
   Cellarium v1.0 had and v1.1 removed by splitting **OwnerEpoch**
   (bucket, per authority transition) from **ActivationId** (local
   only, free warm wakes) from **ObjectIncarnation** (delete/restore/
   fork). The split is the principled fix: warm wake stops paying a
   bucket round trip, and dead-prefix accumulation becomes bounded by
   ownership transitions instead of wake churn.
4. **ObjectIncarnation and `deleteAll` (§8.3).** With restore =
   highest non-empty epoch and no incarnation dimension, delete →
   recreate of the same object ID risks resurrecting deleted state,
   and old alarms/dedupe receipts leaking into the new object.
   Cellarium threads incarnation through every path, token, and key.
   Check what celld's `deleteAll` does to the bucket lineage; add a
   conformance case (delete, recreate, observe empty).
5. **Attempt-unique wake tokens (§7.7).** Its P0: "a monotonic counter
   is only monotonic once committed" — any identifier that leaves the
   process at precommit time (wake hints published before the commit
   they describe is durable) must be attempt-unique, or an orphan from
   a failed attempt can match a later legitimate generation and fire
   early. Check [[wake-index-cell]] / wake-entry consume against this;
   also its rule that wake entries are deleted only after the
   *completion* commit, never at claim (a crash between claim-delete
   and handler start silently loses the alarm).
6. **Tier 2 is our planned fast-durability tier — take the rules.**
   [[rpo-zero]] follow-up #2 (ack from a regional NVMe quorum, flush
   to R2 asynchronously) is exactly Cellarium's Tier 2 relay ladder,
   and its hard-won constraints transfer directly: the witness set is
   recorded atomically with the epoch and is immutable within it;
   degrading to bucket-only is *never* an unconditional fallback, only
   a CAS switch after proving `acked ≤ archived` (v1.0's unconditional
   fallback was its first P0 — it loses acked writes); takeover
   collects from the old epoch's recovery quorum and seals before
   opening; owner + all relays lost together is declared outside the
   fault model. Adopting these from day one avoids rediscovering them.
7. **SQLite capture hazards worth checking.** From its measured spike:
   `PRAGMA wal_autocheckpoint` silently re-registers SQLite's own
   WAL hook over any registered one; plain `VACUUM` is implemented via
   an internal `ATTACH` whose authorizer tuple is indistinguishable
   from user `ATTACH ''`; WAL sector-padding duplicates a commit frame
   so frame streams can double-count commits. celld-ltx owns
   checkpointing and celld maintains a workerd-derived SQL allowlist —
   verify the pragma surface cannot perturb replication state, and that
   `VACUUM`'s behavior under the allowlist is deliberate, not
   incidental.
8. **Verification techniques to steal.** A ~200-line TLA+/Quint spec
   of own/lease/takeover with exhaustive TLC checking in CI (its M0
   gate) is cheap and would pin celld's acquire/release/self-fence
   state machine; stateright can model-check the same machines in Rust
   without duplicating the spec. For DST search evolution: typed
   decision tapes (record the choice sequence, replayable across code
   changes) → choice reduction (shrink choices, not seeds) → PCT. The
   standing meta-test "same seed, run twice, byte-compare the trace"
   is nearly free and measures that determinism itself still holds.
   Its 30+ accumulated counterexample interleavings (esp. the wake
   bucket-close family and the takeover head-CAS race loop) are a
   ready-made scenario shopping list for `tests/dst/`.

## What the comparison says in celld's favor

The document is coordination-deep and execution-thin: its execution
layer (M3) is unstarted, while celld ships Workers compat, WebSocket
hibernation, deploy/assets, a measured ten-node fleet, and the private
conformance corpus. Its serial-turn default deliberately pays the gate
hold on every turn and defers DO's pipelined overlap as an unadopted
"gated optimization"; celld reproduces the pipelined behavior today.
And its central premises — bucket as sole authority, no
consensus/membership/gossip, fail closed, output gate as the product
contract — are celld's stated principles, independently re-derived and
then stress-tested through fourteen review rounds. That is corroboration
of the architecture from the strongest available reviewer: someone who
knew cells v1's failures firsthand and tried to design past them.

The single change with the highest correctness-per-line is #1's pair
(non-empty new epoch + seal on takeover). The single biggest
architectural question to decide deliberately — not by default — is
whether celld's write acks should keep resting on lease timing or move
to a per-batch conditional head write.
