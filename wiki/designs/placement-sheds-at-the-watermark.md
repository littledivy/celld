# A full node sheds a resident to accept a placement it should decline

**Status: FIXED (2026-08-05), by the residency/RSS split — with a mechanism
correction.** The test is green. The shed-after-admit this doc traces was NOT
`activate_or_wait`'s demand-shed branch (the fix sketched below was aimed one
branch too low): it was the resident-pressure latch. Filling to
`CELLD_MAX_RESIDENT_CELLS` crossed `resident_high`, latched pressure
shedding, and the walk-down toward the low watermark evicted the just-admitted
cell with `rebalance` — publishing it unowned. The split (residency = hard cap
at admission, pressure = RSS/CPU only) removes that trigger, and the A/B is
clean: main's engine fails `3 !== 4`, the split engine passes, deterministic
both ways. Landing the split against the conformance suites then surfaced two
adjacent defects in demand shedding — shed-per-trigger nomination and the
rescue permit leak — both fixed with DST cases; see the 2026-08-05 log entry.
The methodology notes below remain the durable part of this document.

## The failure

`concurrentCapacityHandoffsReserveBeforeActivation` in
`tests/runtime/runtime_modes.ts` (suites `capacity`, `capacity-admission`):

```
AssertionError: target A must stop at its four-cell resident watermark
3 !== 4
```

Deterministic. Reproduce with:

```
deno run -A tests/runtime/runtime_modes.ts <celld> capacity-admission
```

## What the test sets up

Four nodes, each `CELLD_MAX_RESIDENT_CELLS=4`. Target A holds three real
residents — one genuinely free slot — but its advisory record is rewritten to
claim **zero** residents. Full target B claims one; spare target C claims two.
So two simultaneous burst placements both choose A first. The test's own
statement of intent:

> Exactly one may reserve A's final slot; the other must reject stale A and B
> before reaching C instead of becoming a 500 or oversubscribing either full
> target.

Expected end state: A=4, B=4, C=1.

## What actually happens

The ownership map after the burst, with the cells still totalling thirteen:

```
{"capacity-target-b":4, "capacity-target-a":3, "": 1,
 "capacity-ingress":4, "capacity-target-c":1}
```

One `own.json` reads `{"node":"","epoch":1}`. A blank owner is written only by
`ownership_store::release_owner`, asked for only by `Effect::ReleaseOwner`,
raised only from `StopCause::Evict { rebalance: true }`.

So A **does** win and activate the first burst cell and reach four. The second
burst request then arrives at a node where `occupied() < max_resident` is
`4 < 4`, and `activate_or_wait` takes its last branch (`crates/logic/lib.rs`):

```rust
cell.phase = Phase::WaitingCapacity;
cell.waiting_for = Some(activation);
self.capacity_waiters.push_back(id.to_string());
self.shed_one(effects);          // evicts an LRU resident to make room
```

`shed_one` evicts with `rebalance = self.rebalances()`, which raises
`ReleaseOwner`, which publishes the shed cell unowned. A ends at three.

That is the churn the test exists to forbid: at its watermark the node trades
one cell for another and drops *below* the watermark doing it, instead of
declining so routing carries the request to C.

Note both gates in `has_capacity()` are the same number — `resident_high` is set
from `CELLD_MAX_RESIDENT_CELLS` (`main.rs:5243`) and `may_admit` compares
`owned + pending < high`. So there is no separate early-close threshold here;
admission is open at three and closed at four, as intended. The bug is what
happens *after* it closes.

## Why this commit

Bisected to **`ea41761 feat(celld): default to the in-process celld-ltx
replicator`** — parent `f9c6d79` good, `ea41761` bad. Seven probes over the 83
commits in `abd60ac0..dcb88d5` that touch `celld/`, with `tests/` pinned at HEAD
and only `celld/` moving.

`ea41761` is four lines in `runtime.rs` and touches no capacity code. It does
not introduce the bug; it makes activation fast enough to reach it. Its own
message says why: under ltx there are "no cold-start refusals, since the managed
Db registers a cell in-process the instant it activates." The external
replicator was slow enough that the second placement resolved before A filled.

## The gap (read this before writing the fix)

The seed arithmetic does not reconcile. C is seeded with two cells and the
assertion expects it to end at **one**, which is also what it does end at. If
seeding is what I think it is, C should be at two before the burst even starts.
Either the seeds are not all becoming owned records, or something sheds on C
too, or the counting is subtler than "one `own.json` per seeded cell." That
unknown is why the fix is not written here: the ownership/eviction core is what
the DST exists to guard, and `do-fast-path.md` is explicit that the DST cannot
police a safety decision taken on a model its author does not hold.

Resolve the arithmetic first. It is cheap — dump the ownership map immediately
*before* the burst as well as after, and the answer is immediate.

## The fix, as far as it is understood

`activate_or_wait` cannot currently distinguish two situations that want
opposite answers when the node is full:

- **A cell this node already owns and must serve.** Demand shedding is correct:
  something has to give, and the node is the only place the cell can run.
- **A placement of an unowned cell.** Declining is correct: the fleet has other
  candidates, and shedding to accept is a strictly worse trade — it evicts a
  live cell, publishes it unowned so it must be placed again elsewhere, and
  leaves the node below its watermark.

The change is that distinction, plumbed to the branch above. **A DST case must
fail first**: a node at its resident ceiling, offered an unowned cell, must
reject rather than shed. Without that, the guardrail cannot catch a regression
in either direction.

## Investigation harness that works

Rebuild it rather than reinventing; both pieces earned their keep.

**One-variable switch.** For a regression traced to a routing/default change,
gate the old path behind an env var so good and bad are **one binary** rather
than two builds. Used successfully for the sibling cancellation bug.

**File-backed trace.** The suite discards celld's stdout, so `tracing` cannot
carry a probe out. Append to a file named by an env var instead. In-band
assertions perturb the races under test; this does not.

## Methodology rules, learned expensively

Four wrong conclusions in one day, every one from measuring something other than
the thing under test. Each was specific and confident enough to be written down
and pushed, and one entry in `wiki/history/log.md` had to be retracted outright.

1. **Assert the binary under test is the one you meant.** A bisect probe left
   `target/debug/celld` built at an older commit; the follow-up investigation ran
   against it and produced a detailed, entirely fictional mechanism
   (`DurabilityUnproven`). The tell was there — the error string did not exist in
   HEAD's source. Check a version or commit string the binary reports, not that a
   build was attempted.
2. **Assert the edit applied.** A probe patch silently no-op'd on an indentation
   mismatch and produced a clean-looking run that measured nothing.
3. **Assert the knob moved.** A `CELLD_WORKERS=4` experiment edited one of forty
   such settings in the file — the wrong one — and a *correct* theory was
   discarded on the strength of it.
4. **`set -o pipefail` in probe scripts.** A build failure was swallowed by
   `| tail`, so a stale binary was tested and reported as a result.

The generalisation: a negative result is only as good as the proof that the
intervention happened. Prove the intervention, then trust the result.
