# Folding the node log record into the node lease record

**Design record, TAKEN 2026-08-17 (ry) and EXECUTED the same day (branch `lease-fold`).
Author: Claude for ry, 2026-08-16.** Definition-of-done drills, episode
`lease-fold-drills-20260817`: a released-v0.2.1 fleet rolled node-by-node onto the folded
candidate with 2,295 ledgered acked writes and zero missing; a SIGKILL restart recovered its
predecessor session's log BLOCKING at boot before the lease installed (738 ms, gathered and
sealed) and opened a fresh generation. Every pinned TLC verdict holds, BUG-1..4 included, with
recovery as a lease writer and the two new vacuity teeth. The honest size note from the engine
commit stands: mechanisms shrank (two objects to one, two deadness judgments to one, no gate
outside the DST's sight), raw lines did not. The stronger
version of per-session log identity
([spec-driven-simplification.md](spec-driven-simplification.md), finding 1), deferred past the
#101 merge and now executed: the log record's fields move INTO `nodes/<node>.json`, which is
already CAS-renewed every TTL/3 by exactly one writer and already carries the generation.

## The pinned shape

- `nodes/<node>.json` gains an optional `log` object: `{state, epoch, ensemble, tiered,
  active}`. Absent until the session's first fleet open — absence keeps its meaning: this
  session never acked past the bucket.
- ONLY the record folds. Bundle objects stay at `log/<node>/<generation>/bundle/...` and loss
  records at `log/<node>/<generation>.e<epoch>.loss.json` — the lease record points at data, it
  does not carry it.
- A predecessor's Open log state gates the successor's acquisition: the initial lease CAS may
  land only after the acquirer recovers the predecessor state it read — recovery-before-install,
  by construction, replacing the startup recovery spawn and its latch.
- Recovery of a dead session CASes the LEASE record (state -> recovering, then sealed), so a
  revived owner's next renewal fails its guard and self-fences: "recovered while alive" is
  impossible rather than argued.
- The takeover gate reads nothing new: `Phase::ReadingNodeLease` already fetches the owner's
  lease on every foreign-owner resolution, and the folded `log.state` rides along. The gate
  becomes a core decision with a recover-first effect the DST drives.
- Dead-lease GC retires the folded log state with the record; #102's sealed-session GC shrinks
  to bundle cleanup.

## The write set (what must stay true, and the spec proves)

The merged record has exactly four writers, and the ack path is NOT one of them:

| writer | cadence | authority fields | log fields |
| --- | --- | --- | --- |
| renewal | TTL/3 | advances expiry | carries through unchanged |
| open / reconfigure | rare (ensemble change) | carries through unchanged | steps epoch/ensemble |
| activation flag | once per epoch, before the first fleet credit | carries through | sets active |
| recovery | only on an EXPIRED lease | never extends expiry | state -> recovering/sealed |

Steady-state acks ride follower fsyncs and write nothing. So the S3-outage bound is unchanged:
during an outage the merged record is unwritable, the ensemble freezes exactly as the frozen
log record froze it, acks keep flowing on followers, and the lease watchdog caps the ride at
the lease tolerance as it always did. What was "true by partition" (two objects) becomes a
verified write discipline on one object — each writer must carry the other concern's fields
through unchanged, and CelldLease.tla gains recovery as a writer and must keep BUG-1..4 intact.

## What it buys

- **One "is N dead" judgment.** Recovery's `open -> recovering` CAS lands on
  the lease record itself, so it fences the owner's next renewal (guard
  mismatch -> self-fence) and "recovered while alive" halts by construction
  rather than by the sweep's generation comparison.
- **A zero-cost takeover gate.** The core already reads the owner's lease on
  every foreign-owner resolution (`Phase::ReadingNodeLease`); the gate's
  record read becomes that same read, and the gate can move into the decision
  core where the DST drives it. Today it lives in `ltx_repl::activate`,
  invisible to the sim — the shape of every executor-wiring loss this
  project has found.
- **Startup recovery at lease install.** An initial acquisition over a
  predecessor's Open state recovers it before readiness — the principled
  version of what `recover_self` does detached today.

## What it costs

- The lease record grows, and every lease write carries log-tier state it
  mostly does not change.
- `CelldLease.tla` — the most exhaustively checked module in the corpus —
  must be re-verified with the merged record and with recovery as a NEW
  lease writer. The four lease timing rules (BUG-1..4) were hard-won;
  adding a writer to that CAS chain reopens their proofs.
- The design's stated separation of authority from durability goes. That
  separation is why an S3 outage today fences via the lease path while the
  write path keeps acking on followers; a merged record must show the same
  composition survives.

## Why not now

Finding 1 delivered the deletions (the restart cluster) without touching
`CelldLease` at all. The fold's remaining benefit is one read and a
structural home for the gate — real, but it rides a change to the one
record every safety argument leans on, in the release week. The
optimizing-writes doc's last open question ("whether the lease cadence
itself should ride the log stream") points the same direction as the fold,
so decide them together, after 0.3.0, with the lease spec re-verification
budgeted as its own work item.

## The cold review (2026-08-17) and what it changed

An adversarial context-free review of the first implementation found
four blocking defects, three of them real, all in mechanisms the engine
relied on and the model did not contain. All are fixed on the branch:

1. **The publish/nudge/await protocol was unsound**: the applied-write
   confirmation re-read the publish slot instead of naming the body it
   serialized, and a nudge during an in-flight renewal was swallowed. A
   false confirmation could credit fleet acks while the bucket still
   said `log: none` — the loss class the fold exists to close. Fixed by
   construction: one publish outstanding at a time (a write lock),
   snapshot-once serialization, a sequence-tagged confirmation that
   names the body that landed, and a queued renewal for mid-write
   nudges. The spec's atomic `OpenLog` carries a REFINEMENT NOTE
   stating exactly which engine properties justify the atomicity; any
   change to that protocol voids the note and must be modeled.
2. **A failed boot recovery was swallowed and the install erased the
   predecessor's Open state.** Recovery-before-install is now FATAL on
   failure (three bounded attempts, then exit — systemd retries while
   the predecessor's followers return), runs in EVERY posture, and the
   decision core refuses an install over a foreign-generation unsealed
   record as a structural belt. The spec gained the gate on
   `LeaseWriteStart` and `BrokenLeaseInstallOverOpen` as its tooth.
3. **Recovery re-judges deadness at the fence CAS** (the spec's
   enabling condition, now enforced at the step), and the
   ambiguous-renewal readback treats any folded-log difference as
   authority loss, with a DST tooth driving that path.

**Rollout constraint (review B4):** the fold must ship in the same
release as the log tier itself. 0.2.x has no log tier, so no released
binary carries the pre-fold layout; mixing the fold with UNRELEASED
pre-fold 0.3.0 builds in one fleet is unsupported, because neither
side reads the other's record location.

**The process rule this bought:** when the engine implements a spec
action non-atomically, the mechanism gets its own model — or must be
correct by construction in a way a reviewer can check (confirmations
carry the identity of what they confirm), with the refinement argument
written beside the action it justifies. Spec-first is not spec-once.

## The second cold review (2026-08-16) and what it changed

A second context-free review of the fixed branch found that the fix
commit's message claimed three fixes its diff did not contain — the
boot recovery ladder, the ship-batch ordering, and the lazy-mode
refusal had been written by patch scripts whose success output was
trusted without verifying the diff on disk. All three are now actually
landed, and the process rule is: **a fix claim is verified against
`git show` of the commit that claims it, never against patch-script
output.** The review also found two new blockers:

1. **The dead-lease GC destroyed the folded record.** `dead_node_gc`
   predates the fold: its tombstone dropped the `log` object and its
   unconditional delete removed the record — the fleet log's root of
   truth — before or even after a peer's recovery, re-opening the
   tail-loss class the fold closes. And because object_store has no
   conditional delete, ANY delete of the lease key can land arbitrarily
   late, over a successor generation's fresh record. The fix: a folded
   record is never deleted. Its terminal state is a full-wire tombstone
   (expiry zero, every other field carried through), gated on a sealed
   log. Node keys are stable across restarts, so retained tombstones
   number the decommissioned nodes, not the restarts. The spec gained
   `GcTombstone` (shipped) and `GcDelete` behind
   `BreakGcDeletesOpenLog` (the pre-fold behavior; `NoTailLoss` fails).
2. **The core never learned its own folded state.** The shell stamps
   the log into every lease body at serialization time, after the core
   chose `desired`, so the core's held record said `None` while the
   bucket said `open` — and the first review's readback rule then read
   the node's OWN body as a foreign fence: every ambiguous renewal in
   steady-state fleet posture self-fenced the node. Fixed by carrying
   the stamp with the outcome: the CAS completion event now reports the
   log state the shell serialized into that attempt (written through an
   out-parameter before the transport await, so a timed-out attempt
   still reports it), the core adopts it into the held record on
   Applied and into the readback comparison on Ambiguous. A DST tooth
   drives the resume path and fails without the fix.

Two smaller findings from the same review: a queued log publish is now
drained on the resume-after-transient-failure path, not only on the
renewal path; and the boot-only self-recovery arm in the spec carries
the `nWrites = 0` bound that makes it engine-faithful.
