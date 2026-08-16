# Folding the node log record into the node lease record

**Design record, open — deliberately NOT taken with finding 1. Author: Claude
for ry, 2026-08-16.** The stronger version of per-session log identity
([spec-driven-simplification.md](spec-driven-simplification.md), finding 1):
instead of keying `log/<node>/<generation>.json` beside the lease, put
`{state, epoch, ensemble, tiered, active}` INTO `nodes/<node>.json`, which is
already CAS-renewed every TTL/3 by exactly one writer and already carries the
generation.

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
