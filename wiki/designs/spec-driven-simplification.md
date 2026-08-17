# Spec-driven simplification: what the TLA+ verdicts say is not load-bearing

**Design record, EXECUTED 2026-08-16 (PR #101) and drilled on hardware. Author: Claude for ry,
2026-08-16.** Findings 2 and 1 are implemented on `spec-driven-simplification`; finding 3 and the
lease-fold are recorded ([write-ack-fencing.md](write-ack-fencing.md) decision,
[lease-fold.md](lease-fold.md)). Definition-of-done drills, episode
`simplification-drills-20260816`: a released-v0.2.1 fleet rolled node-by-node to the candidate
with 6,113 ledgered acked writes and zero missing; a SIGKILL restart recovered its predecessor
session's record as an ordinary dead session in 406 ms and opened a fresh generation; the mixed
window degraded safely (the #95 quarantine, PR #99, layers separately). All 37 remaining pinned
verdicts hold; the full private gate is green. A reading of `tests/specs/` against
`celld/crates/logic`, `celld/crates/celld/node_log.rs`, `ltx_repl.rs`, and `tests/dst/`, asking one
question: which mechanisms could be deleted or restructured so that the system — and therefore
the specs — gets smaller without weakening a claim anyone relies on. Verified 2026-08-16: all 40
pinned verdicts in `check.sh` hold against the pinned `tla2tools.jar`.

## The short version

Three findings, in order of payoff:

1. **Key the node log by process session, not node name** (or fold it into the node lease record,
   which already is the per-session object). This deletes the whole "restarted incarnation" cluster
   — `ReviveAndReopen`, `owned_epoch`, `self_activation_gate`, `maintain_step`'s Reopen/RecoverFirst
   branches, `recovery_still_justified`, the eager sweep's 3×TTL grace and wait-don't-poison, the
   reopen healing pass — and gives the takeover interlock one rule instead of a self half and a
   peer half. The 0.3.0 layout is untagged, so the rename is free today and a migration tomorrow.
2. **Delete seal-on-restore** (`read_or_seal`, `e<n>.seal.json`). The pinned verdicts already show
   it defends nothing checkable: `Proposed.cfg` (`SealOnRestore = FALSE`) passes `AckedSurvives`,
   `EscapedSurvives`, and `FailedIsNotServed`; only `NoResurrectionPastSeal` — a *never-acked* write
   reappearing — fails, and the spec's own comment says a failed proof is indeterminate. Under the
   log tier the seal is a hazard: it is the mechanism that made the posture-switch loss permanent
   ("seal-cut victims are permanent").
3. **Do not build the per-cell head CAS.** The log tier took its job. With the seal gone, C1 on
   bucket-proof acks is the whole remaining bucket-posture fence, and it is one GET.

Everything else the specs pin — write-all/ack-all, the per-cell/bundle split, the record gate, the
four lease timing rules, C1 on bucket proofs, the resume-vs-release fix — is load-bearing and should
stay. Details and the reasoning for each follow.

## Where the complexity actually is

| layer | spec | lines (logic / executor / dst / spec) | verdict |
| --- | --- | --- | --- |
| node lease + lifecycle | CelldLease, CelldNodeLifecycle | ~600 / ~440 / ~900 / 565 | minimal; keep |
| cell ownership + restore ladder | CelldLease, CelldPersistence | ~400 / ~1,800 / ~600 / 453 | one deletion (seal), one trivial |
| ack fence, resume/release | CelldAckFence | small / small / small / 301 | keep as is (checked the alternative) |
| log tier + bundles | CelldLogTier | 394 + 243 / 2,371 / 1,535 / 652 | one structural cut (identity), rest load-bearing |
| isolate pool | CelldIsolatePool | 315 / 469 / 687 / 112 | in-process; out of scope here |

The log tier is two thirds of the protocol surface, and every acked-write loss found after the
model landed (the two bundle holes, the epoch-156 P0, the three DRIFTED guard-input findings) was
executor wiring, not protocol — the specs were green throughout. The largest reliability lever is
therefore not a smaller protocol but fewer hand-wired guards in `node_log.rs`; finding 1 is the one
cut that removes guards rather than adding a decision function for each.

## 1. Per-session log identity

### What the node-name key costs

`log/<node>.json` is keyed by node name, so a restarted process finds *its own* record — possibly
Open, possibly mid-recovery by a survivor — and must decide whether it is the same incarnation.
Every mechanism below exists only to answer that:

- `owned_epoch` (the incarnation guard) and `self_clean` in `NodeLogManager`;
- `self_activation_gate` — the "self half" of the takeover interlock, run on every cold path,
  because a rebooted leader reclaims its cells through the named-me path with `takeover = false`;
- `maintain_step`'s `RecoverFirst`-on-own-record and `Reopen(epoch + 1)` branches, and the spec's
  `ReviveAndReopen` with the "only past a SEALED record" guard (`BrokenLogReopenOpen`);
- `recovery_still_justified` — the recovery epoch pin, because a sweep justified against epoch 7
  fenced a revived leader's epoch 9;
- the eager sweep's 3×TTL grace and "wait-don't-poison" (it fenced rolling restarts: the restarted
  node and the sweep contended for the same record);
- the reopen healing pass (`uncovered_bundle_rows` at `Reopen`).

The DST notes the self half "has no home here" — it is cell-layer, exercised only by the engine
and the fleet battery. That is the shape of a mechanism the model cannot see.

### The change

Key the record — and its bundles, fragments, and loss record — by `(node, generation)`; the lease
record already carries `generation` per process. Then:

- A restarted process is a new leader with a new record. Its predecessor's record is a dead
  session's record like any other, recovered by the sweep or by the interlock. `ReviveAndReopen`,
  `owned_epoch`, the Reopen branch, and the epoch pin disappear: no session ever steps another
  session's record.
- The interlock has one rule: before a cold restore of a cell last owned by node X, every log
  record of X's sessions other than the caller's own must be sealed or absent. `takeover_gate`
  covers the named-me path with `prior = self` — no self half.
- The sweep needs no grace: an Open record whose session's generation is superseded by X's current
  lease is provably dead. Recovering it can never fence the live session.
- Sealed records become deletable (absence proves completeness exactly as sealed does), so a dead
  session's whole subtree — record, bundles, loss record — is one GC unit.

Cost: one LIST of `log/<node>/` instead of one GET at the interlock, cacheable per node until its
lease generation changes; a follower keys fragments by `(leader, generation, epoch)`.

### The stronger version: fold the log fields into the lease record

`nodes/<node>.json` is already CAS-renewed every TTL/3 by exactly one writer and already carries
the generation. Putting `{state, epoch, ensemble, tiered, active}` in it collapses two "is N dead"
judgments into one CAS chain:

- Recovery's `open → recovering` CAS on an expired lease record fences the owner's next renewal
  (guard mismatch → self-fence), so "recovered while alive" halts by construction.
- The core already reads the owner's lease on every foreign-owner resolution
  (`Phase::ReadingNodeLease`). The takeover gate then costs zero extra reads and can become a core
  decision the DST drives — today it lives in `ltx_repl::activate`, invisible to the sim.
- Self-recovery moves to lease install: an initial acquisition over an Open predecessor record
  recovers it first (from local staged files after SIGKILL, from followers after a reboot). That
  is the principled fix for the lab's "lease returned before its log recovered" — readiness waits
  for the tail, once, at startup, instead of a gate on every activation.

Costs: the lease record grows; `CelldLease.tla` — the most exhaustively checked module — must be
re-verified with the merged record and the recovery CAS as a new lease writer; and the design's
stated separation of authority from durability goes. The doc's own last open question ("whether
the lease cadence itself should ride the log stream") points the same way. Recommendation: take the
per-session key now (before the 0.3.0 tag), and evaluate the fold as its own record.

## 2. Delete seal-on-restore

The seal fixes the TXID every restore of a prefix may read through, so a fenced owner's late
uploads into that prefix never reach a resident. The verdict table says what it protects:

| config | `SealOnRestore` | invariants |
| --- | --- | --- |
| `Proposed.cfg` | FALSE | AckedSurvives, EscapedSurvives, EscapedIsDurable, FailedIsNotServed, FreshOnlyWhenEmpty — **pass** |
| `UnsealedRestore.cfg` | FALSE | the same plus `NoResurrectionPastSeal` — **fail** |
| `SealedRestore.cfg` | TRUE | the same plus `NoResurrectionPastSeal` — pass |

`NoResurrectionPastSeal` is about writes nobody was ever acknowledged (`(mem[n] \ acked)`), and
`FailedProof`'s comment states the contract: "A failed proof means INDETERMINATE, not 'definitely
not durable'". A never-acked write reappearing later is the outcome every distributed store permits
and celld already documents. The seal buys "less surprising", not a checkable promise.

Under the log tier the seal is actively dangerous. Late arrival of *acked* rows into a per-cell
prefix is now normal — recovery gathers, the drain folds bundles, the healing pass repairs — and a
mechanism that permanently caps a prefix at its first restore turns any ordering slip into
permanent loss. That is exactly what happened: "the 2,017 posture-switch victims stay missing,
because bucket-window takeovers fixed epoch seal cuts below the orphaned rows — the bytes are back
in the prefix, but the lineage forked past them." Without the seal, the healed rows are simply
picked up by the next restore.

Deletes: `read_or_seal`, `seal_key`, the `e<n>.seal.json` family; `SealOnRestore`, `sealHas`,
`sealCut`, `staleAfterSeal`, `NoResurrectionPastSeal`, `SealedRestore.cfg`, `UnsealedRestore.cfg`;
`tests/p0/runtime/epoch_seal.rs`; the ledger entry. Item 1 of `coordination-hardening.md` reverts
to "recorded, not taken", with this page as the reason.

Small companion: `restore::previous_epoch_reusable`'s `took_over` guard is TLC-proven redundant
(`BrokenPreviousEpochReuse.cfg` passes) — belt and braces the README already labels as such. Fold
it or leave it; it is one line.

## 3. Head CAS: do not build

`write-ack-fencing.md` recommends the per-cell head CAS (mechanism C) as the target that subsumes
C1 and the seal. Since then the fleet ack made C1 a bucket-posture-only read, and finding 2 removes
the seal. What remains for C is one GET per bucket-proof ack, on a ~90 ms path, and the
`highest_nonempty_epoch` LIST. A head CAS would add a serial conditional PUT per sync batch, a
new object family, and a rewritten restore rule to save that. Not worth it. Close the decision.

## What the specs say to keep

- **Write-all, ack-all.** With write-all, sealing *any one* member fences the zombie and certifies
  acked data (`SealFollower` then `FinishRecovery` from one `p`). With a majority quorum a zombie
  can keep acking through the unsealed member, so recovery must seal *every* member before it can
  certify — strictly worse for recovery availability, plus quorum-intersection reasoning. The
  gray-follower eviction policy is the price of write-all and the right one.
- **The per-cell/bundle split.** The alternative — a bundle-aware restore path — makes a cell's
  durable truth "per-cell ∪ every former owner's retained bundles", an unbounded chain unless a
  drain runs at each takeover, which is what recovery is. Keep "recovery makes per-cell complete
  once"; the split's rules (`bundle_credit_allowed`, `bundle_deletable`, `graceful_seal_allowed`)
  are the modeled discipline for it.
- **The record gate.** Absence-is-proof is what makes a mixed fleet provable. Keep; per-session
  keying strengthens it (sealed records become deletable, absence stays a proof).
- **C1 on bucket proofs.** `BrokenBucketAckSkipsRead` is the tooth.
- **The lease timing rules and the retry state.** BUG-1..4; nothing to cut in `CelldLease` or
  `CelldNodeLifecycle`.
- **The resume-vs-release fix.** The alternative — park requests until the release outcome —
  needs `ReleaseOwner` on the operation-deadline list, and an expired release resolves to
  "ambiguous, re-read owner", which is the reclaim path. Same shape; leave the two-line fix.
- **`ract` (the activation fence).** Could go, at the price of spurious loss records when an idle
  epoch's followers are both amnesiac. Thirty lines; keep.

## Not spec-driven, worth a decision

The lazy/shadow node-lease mode (`NodeAuthority::Lapsed`, `node_lease_waiters`,
`node_wake_waiters`, the five `LeaseLifecycleShadow*` types, `lazy_node_lease.rs`,
`LifecycleLazy.cfg`) exists for hosted-product economics that are deferred, and
`optimizing-writes.md` records that fleet maintenance ticks already break its zero-idle-I/O
promise. It is a few hundred lines across core, DST, and spec. A product call, not a protocol
one; recorded here so it is not forgotten. **Outcome (2026-08-17): deleted** in cleanup
51343846 — net −1,600 lines, every `Lapsed` collapse mechanical, the sole non-lazy test in the
suite rescued into `modes_explorer.ts`.

## Spec hygiene

- Upstream's v1.8.0 asset is rebuilt from time to time and `check.sh` pins its SHA; a checkout
  holding an older download fails the checksum before TLC starts. Delete the local jar and let the
  script refetch it.
- After findings 1 and 2, `CelldPersistence` loses three variables, one constant, one invariant,
  and two configs; `CelldLogTier` loses `ReviveAndReopen`, `BreakReopenSkipsRecovery`, and the
  epoch-stepping half of `ract`. `CelldAckFence` and `CelldLease` are unchanged.
- The `*_TTrace_*` files are TLC output; they are untracked but not ignored.

## Sequencing

1. Delete the seal (finding 2). Contained, no layout change, one runtime test to retire.
2. Rename the log identity to `(node, generation)` before tagging 0.3.0 (finding 1); delete the
   restart cluster with it; extend `CelldLogTier.tla` by removing actions, not adding them.
3. Record the lease-fold as its own design page and decide it separately.
4. Close `write-ack-fencing.md`'s head-CAS decision as not taken.
