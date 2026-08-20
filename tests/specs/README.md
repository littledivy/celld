# TLA+ specifications — vendored snapshot

**Provenance.** Written by Heyang Zhou (losfair) against celld at v0.1.0; vendored 2026-08-06 from
`losfair/celld` branch `tla-lease-safety-final`, commit `a5443ef8`. His model-checking found BUG-1
through BUG-4 and the split-brain acked-write loss, all fixed in the lease/EC landing of 2026-08-06
(`fix(celld,logic): lease safety
and storage-write external consistency`, and the tracker at
`wiki/designs/coordination-hardening.md`).

**These specs are a dated snapshot, on-demand by design.** They are not in CI: a spec must be
hand-synced with a moving implementation, and a silently stale gate is worse than none. The deal
instead: run `./check.sh` after any change to the lease, ownership, restore, or gate protocol
(`./check.sh --full` for the exhaustive big configs), and extend the delta ledger below when the
protocol moves past what the model describes. DST (`tests/dst/`) remains the per-commit ratchet;
these are the exhaustive-small-config complement.

**Delta ledger — protocol changes the specs do not yet model:**

- _Epoch seals_ (2026-08-06, DELETED 2026-08-16): the seal and its model (`SealOnRestore`,
  `sealHas`/`sealCut`, `NoResurrectionPastSeal`, `SealedRestore.cfg`/`UnsealedRestore.cfg`) are gone
  — finding 2 of `wiki/designs/spec-driven-simplification.md`. The verdicts showed the seal defended
  only never-acked resurrection, which is not a promise celld makes, and under the log tier its
  permanent cut turned late-healed acked rows into permanent loss. Stale-upload closing remains the
  head CAS (`wiki/designs/write-ack-fencing.md`), not the seal.
- _Authority freshness_ (2026-08-06): `node_authoritative` compares the monotonic clock against the
  lease anchor at ask time; the model keeps serving decisions tied to the fence timer alone. The
  model's `ServingWithinPublishedLease` is the property the predicate enforces, so the model is
  weaker, not wrong.
- _Alarm-consume ordering_ (2026-08-06): the FireAlarm path proves the consuming commit durable
  (plus the ownership re-read) before the core settles the alarm. Alarms are outside the model's
  scope entirely.
- _One output gate_ (2026-08-19): the implementation now mirrors the model's shape rather than only
  its verdicts. `Channel` in `celld-logic` has one variant per element of `Channels`, every egress
  enters `State::output` carrying it, and the core never branches on it — the Rust reading of
  quantifying one guard over the set instead of writing one guard per channel. The refinement
  argument lives in `celld/crates/logic/output_gate.rs` as a module doc, so a reviewer checks one
  statement against `ExternalEffect` rather than three that drift (#146). `alarm` is still absent
  from both the enum and `Channels`, and stays absent: its consuming commit now opens a barrier of
  its own (`GateOwner::Alarm`, #159/#181) and concurrent outputs trail it like any other, but its
  settlement is a replay into the core rather than an egress, so it is a second owner of the barrier
  mechanism and not a seventh channel. A streamed response body still passes the gate once rather
  than per chunk; both boundaries are recorded at that module doc.
- _Hibernatable WebSocket gate_ (2026-08-19): the runtime held hibernatable frames behind a
  websocket-only queue that only a `webSocketMessage` handler's own write ever filled, so a write
  from HTTP, RPC, or a peer did not hold them (#145). The model always forbade this —
  `ws_hibernatable` is a gated channel in `Proposed.cfg` — but no config could express the shape, so
  the checker had nothing to lose when the runtime diverged. `BreakWsGateUsesEventDelta` and
  `BrokenWsEventDelta.cfg` are that tooth, the `ws_hibernatable` analogue of
  `BreakResponseGateUsesEventDelta` for #138.
- `CelldPersistence.cfg`'s README table below predates the proposal-stage invariants: the default
  config models the **pre-C1/C2/C3** protocol and now fails `FailedIsNotServed` by design (that is
  C3's bug). `Proposed.cfg` / `ProposedSplitBrain.cfg` are the configs that model what shipped. The
  four `Broken*` self-tests were rebased (2026-08-06) onto the fixed base so each isolates its own
  break — as vendored they were missing the newer constants and "failed" on a TLC config error, a
  tooth that had already fallen out. `BrokenPreviousEpochReuse` now **passes**, demonstrating
  upstream's analysis that the `took_over` snapshot guard is belt and braces, not load-bearing.

`check.sh` pins every config's expected verdict (44 fast configs; `--full` adds two exhaustive ones,
minutes to much longer) and fails on any drift from the table.

## CelldWriterGeneration.tla — eviction writer lineage (2026-08-19)

This focused model covers issue #158, which `CelldPersistence.tla` cannot express because that model
represents each epoch prefix as one replaceable database image. The LTX object layout is a
transaction-ID-keyed chain instead: eviction preserves `db.sqlite`, deletes its local LTX metadata,
and a same-epoch wake therefore starts a second transaction-zero lineage in the first lineage's
remote prefix.

`EpochHasOneWriterLineage` requires every non-empty remote epoch to contain objects from at most one
activation. `CelldWriterGeneration.cfg` advances the epoch on every wake and passes.
`BrokenEvictionReusesEpoch.cfg` keeps the epoch, overwrites transaction 1 from a new activation, and
leaves the old transaction 2 tail; TLC must reject that configuration.

## CelldAckFence.tla — a design-stage spec (2026-08-13, ours)

The cell-layer companion to CelldLogTier: which mechanism stops a stale owner from acknowledging a
write once the log tier makes acks fast (`wiki/designs/optimizing-writes.md`, "The ack fence plan";
`wiki/designs/write-ack-fencing.md` is the older record it resolves). One cell, its owner, one
successor; the node log abstracted to the guarantee CelldLogTier proves. The rule under
verification: a fleet-proof ack needs no ownership read — the ensemble arbitrates, because a
takeover seals a member first — while a bucket-proof ack keeps C1's read verbatim
(`BrokenBucketAckSkipsRead` is the tooth that keeps it there).

`AckFenceV0.cfg` pins the 2026-08-13 research finding as an 8-state counterexample: with C1 on
_every_ proof (v0 as first committed), the resume-vs-release race still loses an acked write — a
dormant cell resumes at its old epoch while its `ReleaseOwner` CAS is in flight, fleet-acks a write,
the release blanks the record, and the released-record takeover path (no liveness check, no
interlock) restores without it. C1's argument assumed uploads precede the read; write-behind broke
that. The fix under verification (`CelldAckFence.cfg`) now matches issue #158's stronger rule: every
eviction wake re-claims epoch+1 by CAS. `AckFenceBeltAndBraces.cfg` records the alternative
(released takeovers also recover, needing `released_by` on the record), which preserves durability
while abandoning the released-means-complete contract.

## CelldLogTier.tla — a design-stage spec (2026-08-12, ours)

Unlike the modules above, this one models a **proposed** protocol, not shipped code: the in-fleet
replicated log tier of `wiki/designs/optimizing-writes.md`. One node's log against candidate
followers — append, write-all/ack-all, the tiering CAS, force-tiered reconfiguration with the empty
join, seal-then-certify recovery, the record lifecycle (CAS-created before the first fleet-durable
ack, never deleted), and the takeover rule. S3 is linearizable; cell-level mutual exclusion is
CelldLease.tla's job and out of scope.

Invariants map to the design's proof obligations: `AckedCovered` is obligation #3's budget verbatim
(every acked frame is in the bucket or on _every_ member of the current ensemble), `SealedComplete`
is obligation #1's endpoint (a sealed record means the bucket is complete through the cut),
`RecordGate`/`TakeoverComplete` are the mixed-fleet rule (no record proves no fleet-durable acks).
_The per-cell/bundle split_ (2026-08-13): **now modeled** — the module's `bucket` split into `pcell`
(the keyed per-cell layout, the only coverage a takeover reads), `bep` (retained bundle objects with
epoch tags), and `bcred` (the flush-credit latch, the gate's monotone durable counter). Bundle
flushes are unconditional PUTs whose CREDIT requires the record still Open at the flushing leader's
epoch; followers truncate behind credited coverage; bundle GC deletes only per-cell-covered bundles;
fragment GC collects only closed-epoch fragments; recovery gathers every retained bundle.
`SealedComplete` is tightened to per-cell coverage — the conflation this split removes is exactly
what hid two acked-write-loss holes in the shipped tier. The set-typed layout grows the space, so
the log-tier configs check exhaustively at Peers = 2, MaxOffset = 2, MaxEpoch = 2 (562k distinct
states for the healthy config); eleven `BrokenLog*` configs are the teeth, including
`BrokenLogAckLocal` (the gate-off seal trap, the doc's E1) and the four bundle-era rules
(`BundleCreditNoCheck`, `BundleGcBlind`, `RecoveryEpochFilter`, `FragmentGcOpen`), each mirrored
one-to-one by a DST tooth in `tests/dst/src/log_ship.rs` driving the same production decisions.

_The graceful seal_ (2026-08-13, from the layer-correspondence audit): **now modeled** —
`SealGraceful` is the shutdown's seal, the only seal producer besides recovery, and it demands the
PER-CELL layout: credited bundle coverage must not satisfy it, because a sealed record tells every
future recovery there is nothing to gather. `BrokenLogGracefulSealBundleOnly.cfg` accepts credited
coverage and `SealedComplete` produces the orphaned-bundle-tail counterexample. The production guard
is `celld_logic::log_tier::graceful_seal_allowed` (twin-gated), driven by the DST's
`GracefulSealBundleCredit` tooth.

_Follower amnesia, the activation fence, and the loss record_ (2026-08-14, from the same audit):
**now modeled** — `WipeFollower` destroys a follower's disk (fragment and seal mark both), `ract` is
the record's `active` flag (CAS'd TRUE before an epoch's first fleet ack credits, reset when a fresh
epoch opens), and recovery gains the no-witness branch: an all-amnesiac ensemble at an INACTIVE
epoch seals the gather it has, and at an ACTIVE epoch the seal must carry the loss declaration
(`lost`) — loss is a record, never a silent gap. The environment's bookkeeping set `amn` tracks
which acked frames physics destroyed, so `AckedCovered` charges the protocol only with what any
protocol could hold (write-all makes ONE surviving member a complete witness), and `SealedComplete`
accepts a destroyed frame only under a declared loss. `BrokenLogSealAmnesiac.cfg` drops the
active-flag check from the no-witness branch and `SealedComplete` produces the silent-seal
counterexample.

_Restarted incarnation_ (2026-08-13): **now modeled** — `ReviveAndReopen` steps a Sealed record to
Open at the next epoch with a fresh ensemble joining at the bucket's end, the executor's
`maintain()` reopen. The guard is the tooth: `BrokenLogReopenOpen.cfg` reopens past a still-open
predecessor record (the `owned_epoch` recover-first rule removed) and `AckedCovered` produces the
orphaned-tail counterexample.

Not yet modeled, delta-ledger style: divergent leader views (reconfiguration and reopen are
leader-only here, so follower view changes and record changes are one atomic step — the
implementation must preserve that by adopting views only from the record, never from the leader's
stream; `FollowerStore::adopt` is that rule's enforcement point); the self half of the activation
gate (`self_activation_gate` — cell-layer, reachable only through the reboot-reclaim composition the
fleet battery exposed; a cell-layer model would live beside the resume/release race in
CelldAckFence); **the recovery epoch pin** (`recovery_still_justified`: a recovery justified against
one observed epoch abandons itself when the record moves past it — availability only, a live revived
leader is never fenced; DST unit); **the maintain retry and the repair backoff** (a `Recovering`
record found at startup retries the self-recovery; posture repair backs off 1s→10s — both
availability, both invisible to a spec where `FinishRecovery` is always enabled for someone); **the
eviction policy** (`log_evict` decides WHEN and WHICH member to swap; the spec's `Reconfigure` picks
ensembles nondeterministically, so every eviction choice is subsumed — the policy is an availability
layer with its own unit suite); **the bundle credit window** (the executor's `put_bundle` reads the
record AFTER the unconditional PUT; spec and DST collapse PUT+check into one step, and the ordering
argument — any recovery that fences later must LIST after the PUT completed — is prose in
`node_log.rs`); S3 unavailability (a liveness/availability question, and this module checks safety
only).

Heyang's original README follows.

---

# TLA+ specifications

Formal models of celld's distributed coordination. Scope is the fleet protocol only — node leases,
cell ownership, and the ordering between them. Local JavaScript execution is deliberately out of
scope.

**S3 is assumed correct.** Every `get`/`put_cas` in the model is a linearizable atomic step. What is
verified is everything celld does around it: when a node believes it still holds authority, when a
peer concludes an owner is dead, and how those two decisions interleave.

Clocks are modelled as perfect and shared. This is deliberately generous to the implementation — any
violation found needs no clock skew to occur.

## Running

TLC is not vendored. Fetch `tla2tools.jar` from
[tlaplus/tlaplus releases](https://github.com/tlaplus/tlaplus/releases) into this directory, then:

```sh
java -cp tla2tools.jar tlc2.TLC -workers 6 -deadlock -config SmallFixed.cfg CelldLease.tla
```

## CelldLease.tla

Node-lease authority and per-cell ownership takeover.

Three boolean constants select protocol variants, so the spec doubles as a regression harness:
setting them all `FALSE` reproduces the shipped behaviour and the counterexamples below.

| Constant                  | Meaning                                                                                                               |
| ------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `AnchorFenceAtWriteStart` | Anchor the local fence deadline to the instant `expires_ms` was sampled, not to the CAS completion.                   |
| `FenceInclusive`          | Stop serving at `now - last_ok >= ttl`, matching the peer's `expires_ms > now_ms` liveness test, rather than `> ttl`. |
| `RenewMustPrecedeExpiry`  | A renewal landing at/after the prior lease's expiry fences instead of holding.                                        |

Configurations:

- `CelldLease.cfg` / `SmallShipped.cfg` — shipped behaviour; **violates**
  `ServingWithinPublishedLease` and `MutualExclusion`.
- `CelldLeaseFixed.cfg` / `SmallFixed.cfg` — all fixes on.

### Invariants

- `MutualExclusion` — no two nodes serve one cell at once. This is the headline guarantee:
  "compare-and-swap ensures that exactly one node owns a cell at a time".
- `ServingOwnerAgrees` — a serving node is the node the ownership record names, at the epoch it
  thinks it holds.
- `ServingWithinPublishedLease` — a node only serves while the authority record it published is
  still valid to everyone else reading the bucket.
- `EpochUniqueOwner` — no epoch ever has two claimants. See below.
- `NeverInstallExpiredLease` (action property) — a lease may only be _installed_ while it still has
  time left.

### Why no multi-object transaction is needed

S3 has no multi-object transactional write, so `cells/<c>/own.json` and the LTX objects under
`cells/<c>/ltx/e<epoch>/` can never be written together. There is therefore always a window in which
a node that has lost its lease is still writing LTX — bounded by nothing, since an in-flight
`Replica::sync` can land whenever the store gets round to it.

celld does not close that window. It makes it harmless: the epoch is part of the LTX key, so if each
epoch has at most one claimant _for all time_, two writers can never address the same object. A
stale owner writes into a key space nobody will read again.

That argument is worth exactly as much as `EpochUniqueOwner`, which is why it is checked rather than
asserted. The ownership compare-and-swap serialises epoch allocation — a second claimant of the same
epoch would need a guard ETag the first one already consumed — and TLC confirms it exhaustively,
including through the ambiguous-acquire reconcile path.

It holds even in the **shipped, split-brain** configuration. That is the useful part: under
BUG-1/BUG-2 two nodes really do serve one cell, but at _different_ epochs, writing to _different_
prefixes. The damage was divergent state and lost unacknowledged writes — never two writers on one
object.

### Counterexamples found

**BUG-1 — the fence deadline outlived the published lease.** `hold_node_lease` anchored
`last_ok_mono_ms` and both timers to the instant the lease CAS _completed_, while `expires_ms` was
sampled _before_ the round trip. The node therefore kept serving for the entire duration of the
write past the deadline every peer reads — an unbounded window, since the store is under no
obligation to answer quickly. A separate off-by-one (`> ttl` where peers use `expires_ms > now_ms`)
added a further millisecond.

**BUG-2 — an expired node lease could be renewed.** The renewal CAS is guarded on the lease record's
own ETag, which nobody else contends, so it succeeded even when the lease it replaced had already
expired. A peer that had already, correctly, read that record, judged the owner dead, and begun a
takeover was not retracted by it: the peer's ownership CAS is guarded on the _ownership_ record's
ETag, which a resident owner never touches. Both nodes then served the cell.

**BUG-3 — an initial acquisition could install an already-expired lease.** Found by review of the
BUG-1/BUG-2 patch, then reproduced in the model. The initial acquisition is _two_ round trips — the
self-lease read and the compare-and-swap — and `expires_ms` is sampled before both. The continuity
check added for BUG-2 only ran when a prior lease existed, so an initial acquisition slower than the
TTL installed a lease already dead to every peer. That is not cosmetic: `hold_node_lease` drains the
parked requests _inline_, so the past-due fence timer it arms cannot preempt them — the drained
request has already been handed an ownership read. An initial acquisition that lands expired now
fails its waiters instead of being installed; there is nothing to fence, because the node owns
nothing and serves nothing.

The `NeverInstallExpiredLease` action property captures this directly: a lease may only be
_installed_ while it still has time left. `RefuseExpiredInstall =
FALSE` (`ReviewGap.cfg`)
reproduces the violation with the BUG-1 and BUG-2 fixes otherwise in place.

All three are reproduced against the real decision core in `crates/logic/tests/lease_safety.rs`.

**#89 — a throttled renewal buys no serving grace.** `denoland/celld.dev#89` asks whether a renewal
refused by a store that _answered_ (S3's `503 Slow Down`) should be told apart from one refused by a
store that is simply gone: the first says the write path is alive and busy, the second says nothing
is known. `BreakFenceWhileStoreAnswers` (`BrokenLeaseFenceOnLiveStore.cfg`) models the proposal at
its weakest — a refused renewal pushes the node's own fence deadline out by _one tick_, the smallest
serving grace the model can express, and touches nothing else.

TLC violates `ServingWithinPublishedLease` in ten states: `lease[n1].expires = 2`, `clock = 2`, so
the record every peer reads is dead, while `fenceAt[n1] = 3` and `cst[n1] = "resident"`. The node
serves a cell at an instant when any peer is entitled to seize it. The counterexample does not
depend on how much grace is granted, because the grace is one tick; it depends only on the fact that
the store's answer does not move `lease[n].expires`, which is the number the peers read. No
distinction between a throttling response and an unavailable one can license serving past that
number. The model does not claim that the process must terminate at that instant if the node has
already stopped serving.

The model gained `LeaseWriteRefused` for this — an abstraction of the transient-failure path in
which an ambiguous write and an inconclusive readback lead `resume_node_lease_after_failure` to keep
the prior authority and arm a retry without adopting a record. Its arrival needed one refinement to
`NeverInstallExpiredLease`: the property fired on any `writing -> held` step, and a refusal takes
that step while installing nothing. The property now identifies an install by a changed shared
lease-record version and checks the expiry published in that record. `ReviewGap.cfg` still
reproduces BUG-3, so the property kept its tooth. The extra transition roughly triples the state
space (`SmallFixed`: 6.2M distinct states before, 16.9M after).

`SmallFixed` still completes exhaustively with no error. The larger `CelldLeaseFixed` and
`ThreeNodeFixed` configurations require separate resource-intensive runs, so this change assigns
them no updated completion figures.

## CelldPersistence.tla

The S3-backed persistence layer: the per-epoch LTX replica prefixes (`cells/<cell>/ltx/e<epoch>/`),
the restore-source choice on activation, local hibernation snapshots, and the output gate.

Verifies the other headline promise — an acknowledged write is durable (RPO=0). Mutual exclusion is
verified in `CelldLease.tla` and _assumed_ here. That assumption is load-bearing, not a convenience
— see below.

The layout fact it rests on is established empirically, not assumed:
`crates/ltx/tests/epoch_handoff.rs::report_epoch_prefix_txid_ranges` shows each epoch prefix
restarts at TXID 1 and its first sync writes a full snapshot of the restored-plus-new state, so a
prefix is self-contained. (The replica is seeded from `db.pos()` on a freshly restored path, which
is 0 — not the restored position that `LtxRepl::activate`'s comment describes.)

### Invariants

- `AckedSurvives` — with nobody resident, whichever node activates next loads every acknowledged
  write, from whichever source `LtxRepl::activate` would choose.
- `ResidentHasAcked` — the live owner holds every acknowledged write.
- `FreshOnlyWhenEmpty` — a fresh (epoch-1, conditionally created) activation never discards existing
  durable data.

Result: exhaustive, no error found.

### Testing the checkers

`docs/testing.md`: "a suite that stays green against a broken protocol is a broken suite." Four
constants deliberately break the protocol; each has its own `Broken*.cfg`.

| Break                                                                                     | Caught? |
| ----------------------------------------------------------------------------------------- | ------- |
| `BreakOutputGate` — acknowledge before the replica proves durable                         | yes     |
| `BreakRestorePicksLowest` — restore from the oldest non-empty epoch                       | yes     |
| `BreakReuseAnySnapshot` — reuse the newest local snapshot at any epoch                    | yes     |
| `BreakEpochPrefixFence` — one shared prefix per cell instead of one per epoch             | yes     |
| `BreakMutualExclusion` — a stale owner keeps serving after a takeover                     | yes     |
| `BreakPreviousEpochReuse` — ignore `took_over` when reusing the previous epoch's snapshot | **no**  |

The last one is not a checker gap. A local snapshot at epoch _j_ exists only if this node was the
epoch-_j_ owner, and only one node owns an epoch, so a snapshot at `claim_epoch - 1` can never be
stale with respect to another node's writes. `previous_epoch_reusable`'s `took_over` guard is
therefore redundant under epoch monotonicity — belt and braces rather than load-bearing, and worth
keeping as such.

### Durability depends on mutual exclusion

**During split brain a script can receive a confirmed commit that is then lost.**
`BreakMutualExclusion = TRUE` (`SplitBrain.cfg`) lets a stale owner keep serving after a takeover —
i.e. assumes `CelldLease.tla`'s guarantee away — and both `ResidentHasAcked` and `AckedSurvives`
fail immediately.

TLC's counterexample, at `MaxEpoch = 4`:

1. n1 owns the cell at epoch 1 and takes a write.
2. n2 takes over at epoch 2 while n1 is still resident, and restores an _empty_ database — n1 has
   not synced yet.
3. n1 syncs; the write is now durable in `e1/`.
4. n1 **acknowledges** the write. The output gate is satisfied and it is right to be: the write
   genuinely is durable, in n1's own epoch prefix.
5. Both hibernate. n2 preserves a local snapshot of its empty epoch-2 lineage, and its next
   activation reuses it. The acknowledged write is gone.

The mechanism generalises past this trace. The output gate proves durability _within the writing
node's epoch prefix_ and never checks that the prefix is still the live lineage. Once a higher epoch
exists, the lower prefix is orphaned, and durability in an orphaned lineage is not durability. Any
write the stale owner acknowledges after the new owner's restore is lost.

So the two headline promises are not independent. "Exactly one node owns a cell at a time" is a
_precondition_ for "an acknowledged write is durable", and the lease fence is what carries both.
This is the concrete cost of BUG-1 and BUG-2: not merely divergent state, but acknowledged writes
that the fleet loses.

### The control-plane / data-plane race

Fencing is a control-plane decision, but the data plane is already in motion: a `Replica::sync`
issued before the fence can still land afterwards, writing into the epoch prefix that node owned. By
then another node may have taken over, restored from that very prefix, and be serving. `StaleSync`
models exactly this.

Durability survives it — exhaustively, 2.29M distinct states — and `BreakEpochPrefixFence` shows
_why_. Replicating to one shared prefix per cell instead of one per epoch violates `AckedSurvives`
immediately. "Epoch-in-prefix is the data-path fence" (`crates/celld/replication.rs`) is therefore
load-bearing, not decorative: it is the single thing that makes a late write from a fenced owner
harmless.

The residual case is narrow and safe: a takeover that has not yet synced leaves no higher prefix, so
a stale write into the _previous_ epoch is what the next owner reads. It can only resurrect the
stale owner's **unacknowledged** writes; every acknowledged write was already in that prefix,
because the output gate put it there before releasing the response.

## CelldNodeLifecycle.tla

The `NodeAuthority` state machine, and the only module here that checks **liveness**.

`CelldLease.tla` proves a node never serves without valid authority. That is a safety property, and
safety alone is satisfied by a node that never serves anything ever again. This module covers the
other half: a process that is _up_ must not be permanently unable to serve.

Halting is an acceptable outcome — a process that exits is restarted by its supervisor and comes
back with a fresh acquisition. A process that stays up and cannot serve is not.

### Properties

- `NoZombieNode` — `[]<>(auth ∈ {held, halted})`. The node keeps reaching a state where it can
  serve, or it halts.
- `NonServingIsTransient` — every non-serving state is eventually left.
- `FenceIsTerminal` — authority is never resurrected after a fence.
- `RenewalOnlyWhileInFlight` — `hasPrior` marks an outstanding renewal only.

Failure steps carry no fairness and are bounded by `MaxFailures`, which is the formal statement of
"the bucket eventually cooperates". Without that bound no liveness property holds of any lease
protocol, and the check would be vacuous.

### Counterexample found

**BUG-4 — a permanently dead but running node.** `StartNodeLease` is emitted exactly once, at
process start. A continuous node whose _first_ acquisition failed sat in `NodeAuthority::Failed`
forever: alive, holding no lease, answering every request `NodeUnavailable`, with nothing anywhere
that would ever ask again. One rate-limited bucket response at startup cost the node its whole
lifetime. A lazy node already recovered, because its next request re-acquires from `Inactive`.

TLC's counterexample is three states: start, one failed read, stutter forever. `ZombieNode.cfg`
(`BreakNoRetry = TRUE`) reproduces it.

`fail_initial_node_lease` now arms a retry at the renewal cadence and parks in
`NodeAuthority::Retrying`. Reproduced in
`crates/logic/tests/lease_safety.rs::failed_initial_acquisition_retries`, with
`expired_initial_acquisition_retries` covering the path BUG-3 added.
