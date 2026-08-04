# Client disconnects stop at the pool/cell boundary

**Status: RESOLVED (2026-08-04) — and the title is wrong.** They do not. The
engine's cancellation is fine; the test starved. Kept because the harness it
describes is reusable and five wrong theories are worth not repeating.

## Resolution

`4329d55` moved the Worker entry into the pool. The cancellation test parks a
handler for up to 10s and then polls a *second* path to observe it. With
`CELLD_WORKERS: "1"`, the parked entry holds the only pool lane, so every poll
times out at ingress **without ever reaching the actor** — visible in the trace
as an `ingress` event with no matching `do_call`. Nine timed-out polls, then a
failed assertion.

Before `4329d55` the entry was routed round-robin to a resident cell, so the
test's two prewarmed buddies bought it a free entry lane. The test says exactly
this in its own comment, which is how the assumption became visible once the
trace showed polls never reaching the actor.

**Fix: `CELLD_WORKERS: "4"` for that suite, and correct the two now-false
comments.** With it, the pool path passes and the abort count drops from nine to
six — one per mode-pass, identical to the landing-cell run. No engine change.

The engine behaviour is correct by design: a Worker handler that blocks holds
its pool worker, and that is what `CELLD_WORKERS=1` means. But note the product
consequence, which is real and new: with the entry always in the pool,
`CELLD_WORKERS` now bounds concurrent ingress entries in a way it did not when
entries could land on cells, so one slow request can head-of-line block ingress
on a small pool. Worth remembering when sizing it.

## Theories that were wrong (five)

Recorded because each cost real time. In order: (1) celld answers the dead
connection with a 500 — impossible, a dropped future writes nothing; (2) the
actor never observes the abort — `aborted: false` is identical on the
known-good binary; (3) making the host-side cancel guard unconditional —
implemented, measured, strictly worse, reverted; (4) parent/child request-id
linkage — unnecessary; (5) pool starvation *ruled out* by a `CELLD_WORKERS=4`
run — that run edited the wrong one of the file's forty `CELLD_WORKERS`
settings and was a no-op, so a correct theory was discarded on a bad
measurement. The lesson that generalises: verify the knob moved before trusting
a negative result.

## What broke

`assertWorkerdRequestCancellation` fails: a client opens a request to a handler
that hangs until its own signal aborts, aborts the request, and the client's
`fetch` promise is expected to reject. It resolves instead.

Measured, same test code and machine, only the engine binary differing:

| engine | `runtime_modes … dispatch` |
| --- | --- |
| celld 0.0.2 (published) | passes |
| celld 0.1.0 (drafted) | fails |

Bisected over the 25 commits in `v0.0.2..HEAD` that touch `celld/`, holding
`tests/` at HEAD and rebuilding only the engine. Monotone across seven probes —
`v0.0.2` good, `49a85c7` good, `05a31c0` good, **`4329d55` bad**, `1ee9760` bad,
`98c0699` bad, `HEAD` bad. First bad commit: `4329d55 perf(celld): Worker entry
always runs in the pool, not a landing cell`.

## Why that commit exposed it

`4329d55` is right about routing and should not be reverted. A cell serves one
fetch at a time, so an entry Worker routed to a "landing cell" to make
`env.NS.get(id)` resolve inline missed that inline path under any real
concurrency and paid two routing round-trips instead of one.

But the inline path it removed was also what carried cancellation. The
before/after is not "one hop versus two" — it is **one run loop versus two**:

- **Before.** Entry ran on the landing cell. `doFetch` saw `__cell.owned[scope]`
  and took `__dispatchTo(…)` — the actor ran *in the same isolate, inside the
  same run loop, under the same `RequestId`*. `abort_request(js_request)` marks
  one id; `take_request_cancellation` sees it on the next loop turn and unwinds
  entry and actor together, because they were never separate.
- **After.** Entry runs in the pool. `__cell.owned[scope]` is false, so the call
  goes out through `__do_call` to the cell's own thread, where the actor runs
  under a **different** `RequestId` in a **different** run loop. Marking the
  entry's id unwinds the entry and nothing else.

So cancellation was never propagated across dispatch. It only ever appeared to
work because the two ends were the same run loop.

## The machinery that exists, and the gap

Cancellation is per-`RequestId` and thread-agnostic: `abort_request` inserts
into a global `PENDING_ABORTS` set, and each run loop polls
`take_request_cancellation` for *its own* id. There is no parent/child relation
between ids, so an abort never fans out.

There is already a cancellable dispatch path — `__do_call_cancellable` mints a
DO-side `request_id`, registers a oneshot in `do_call_cancels()`, and
`dispatch_do_call` queues `Fetch` then `AbortFetch` in order so even a cold
actor observes a request whose signal is already aborted. It is well built. It
is simply **not selected here**, because `harness.js` chooses on
`req._signalForSubrequests`, and for an ingress request that is deliberately
null:

```js
this._signalForSubrequests = init.__celldIncomingSignal
  ? null                                    // ingress: do not auto-forward
  : suppliedSignal ? this.signal
  : (prior ? prior._signalForSubrequests : null);
```

That null is not a bug. It is Workers semantics: a client disconnect does not
implicitly cancel your subrequests, and a Worker that wants that must forward
the signal explicitly. Whatever we do must keep that true at the **JS** level.

The gap is that celld's *own* resource cleanup — the actor still hanging, the
cell still pinned — was riding on JS-visible signal forwarding, which is the
wrong layer for it.

## What is NOT the mechanism (two disproved theories, 2026-08-04)

Both recorded because each cost real time and the next person should not repeat
them.

**Theory 1 — celld answers the dead connection with a 500.** Wrong: a dropped
future never writes a response.

**Theory 2 — the actor never observes the abort.** Also wrong, and this one was
briefly written into this document as the finding. Instrumenting the assertion
gives, on the 0.1.0 binary:

```
PROBE standalone: rejected
PROBE standalone: actor state {"aborted":false,"reason":null}
```

`aborted: false` looks damning until the same probe runs against the **known-good
published v0.0.2 binary**, which passes the suite and reports `aborted: false`
for all six mode-passes. So `aborted` does not discriminate at all — the
handler's `ctx.waitUntil(setTimeout(…, 1))` never completes before teardown, in
good and bad alike. Any fix validated against that flag is validated against
noise.

**The only signal measured to discriminate is the suite-level pass/fail of
`assertWorkerdRequestCancellation`.** Under instrumentation both binaries report
`rejected`, which means the probe itself perturbs the timing enough to change the
outcome. That is the core difficulty: the failure is a race, the obvious
observable is constant across good and bad, and observing it disturbs it.

**A fix attempt that failed.** Making the host-side cancel guard unconditional
(so a vanished caller's dropped sender cancels the dispatched fetch) plus
treating that drop as cancellation in `fetch_cell` — the recommendation below —
was implemented and measured. It moved the instrumented probe from `rejected` to
`RESOLVED`, i.e. strictly worse, with `aborted` still false. Reverted. The idea
may still be right in principle; it is not supported by evidence, and it did not
fix the acceptance test.

**An unresolved anomaly in that probe.** The suite uses `node:assert/strict`,
where `assert.rejects(promise)` is valid and "Missing expected rejection" means
precisely *the promise resolved* — so the assertion is legitimate and the
earlier dismissal of it was wrong. But in the instrumented run, awaiting
`request` printed `rejected` and then `assert.rejects` on that same promise
reported a missing rejection. That combination does not reproduce in isolation
(an already-rejected promise passes `assert.rejects`). Until it is explained, no
in-band probe here can be trusted.

## The investigation harness (built, works, reproduce it)

Both prerequisites below were built and used. Neither is committed — the switch
would ship publicly and the logging is scaffolding — but both are small and
worth recreating rather than reinventing.

**One-variable switch.** In `AppHandle::fetch_worker`, gate the pre-`4329d55`
landing-cell branch (`worker_route` + `fetch_worker_on_cell`, both still present
under `#[allow(dead_code)]`) behind an env var. ~30 lines. It works and it is the
right harness: on **one binary**, `CELLD_ENTRY_LANDING_CELL=1` passes and the
default pool path fails. Every earlier measurement compared two builds, which
confounded the routing change with the rest of the diff.

**Out-of-band observable.** The harness discards celld's stdout, so `tracing`
cannot carry a probe out — this is why the earlier attempts resorted to in-band
assertions that perturbed the race. Append to a file named by an env var
instead. Instrumenting `abort_request`, `take_request_cancellation`,
`fetch_cell`'s cancel arm, `abort_fetch`, and each `op_do_call` dispatch was
enough to see the shape of a cancellation end to end.

## What the harness showed

**Good (landing cell) — a clean cascade.** Exactly one `abort_request` per
mode-pass, observed by the entry's run loop two events later, which then cancels
the DO call it made:

```
abort_request              …0016
run_loop_observed_cancel   …0016
fetch_cell_cancel_arm      …0019 ok
run_loop_observed_cancel   …0019
```

**Bad (pool) — a burst of nine aborts** with distinct ids, each observed ~10
events later. Tempting to read as starvation, and the test's own comment invites
it: the prewarm exists to "keep the hang entry off … the single pool worker,"
which is an assumption `4329d55` invalidated by moving every entry into that
worker.

**But that read is wrong, and the harness disproved it.** The burst is exactly
nine with `CELLD_WORKERS=1` and still exactly nine with `4` (the harness
hard-codes the count at `runtime_modes.ts:651`), and the run fails both times. A
count independent of pool size is not starvation; the burst is most likely the
teardown of an already-failed run. Entry capacity is **not** the mechanism.

So the harness is sound and the mechanism is still open. What it has ruled out
now numbers four: the 500-to-a-dead-connection theory, the actor-never-aborts
theory, the guard-on-drop fix, and entry-pool starvation.

**Next probe with this harness:** the good trace shows the ingress abort
cascading into the DO call's cancellation. Compare that cascade directly against
the bad trace for the *same* logical request — the question is whether the
cascade is absent, late, or present-but-ineffective, and the existing
instrumentation can already answer it if the two runs' ids are correlated by
request rather than read as aggregate counts.

**Before any further attempt**, two things:

1. **An out-of-band observable.** Something the engine records — a log or counter
   for dispatched-fetch abandonment and ingress abort — read *after* the run,
   rather than a probe that adds an await into the race it is measuring.
2. **A one-variable experiment.** `4329d55` left the landing-cell machinery in
   place under `#[allow(dead_code)]` (`worker_route`, `fetch_worker_on_cell`).
   Put the choice behind a temporary env switch so good and bad are **the same
   binary with the same instrumentation**, differing only in which path the entry
   takes. Comparing two builds — as every measurement so far has done — confounds
   the routing change with everything else in the diff and with build-to-build
   timing.

## How workerd does it: a cancellation-propagating call edge

Worth settling before choosing a mechanism, and worth stating precisely because
the obvious summary is wrong in a way that matters.

workerd does **not** share one `IoContext` between the Worker and the Durable
Object. A DO gets its own context, routinely in another process and often
another machine; sharing one is no more available to workerd than to us. It also
does not link request ids.

What it has is cancellation that propagates **along the call edge**. The caller's
`IoContext` owns the outgoing RPC; a client disconnect destroys that context,
which drops the capability, and capnp propagates cancellation to the callee,
which tears down its own context and everything under it. Not a shared context —
a connection whose severance *is* the cancellation.

That is the property to reproduce, and celld already has every piece of it: a
per-request run loop with a `RequestId` is our `IoContext`, and `AbortFetch`,
`remote_aborts`, and `abort_fetch` are the propagation primitives.

**The decisive observation: the peer hop already works this way.** A cross-node
DO call is covered by `AbortPeerFetchOnHangUp` firing on drop plus the
`/__abort/` endpoint. The same-node hop is the *only* call edge in celld without
cancellation propagation. That asymmetry is the bug — `4329d55` did not create
it, it just routed ingress traffic across the one edge that lacked it.

So the design goal is not "restore ownership" (celld's transport is channels and
threads, so ownership does not chain across the hop the way kj promises do). It
is: **give the local DO-call edge the same cancellation-propagating shape the
peer edge already has, so local and remote stop being different stories.**

## Options

### 1. Restore ownership: the host-side cancel guard is unconditional — TRIED, FAILED

The mechanism already exists. `DoCallCancelGuard` fires the cancel oneshot when
dropped, and `dispatch_do_call` already turns that into an ordered
`Fetch`-then-`AbortFetch` so even a cold actor sees an aborted signal. It is
simply gated on `cancellable`, which is gated on a JS signal — and for an
ingress request `_signalForSubrequests` is deliberately null.

Create the host-side guard **unconditionally**, independent of the JS signal.
Dropping the entry's dispatch future then cancels the child by ownership, which
is workerd's model rebuilt across the thread boundary that broke it.

- No map, no id linkage, nothing to bound or garbage-collect — so no accumulation
  risk from an entry that dispatches in a loop.
- No measurable per-call cost: a guard that is already constructed on the
  cancellable path becomes constructed on every path. Still measure DO
  hello-world before and after; the claim is "no new allocation on the hot path,"
  which should be checked rather than asserted.
- JS `signal` semantics untouched: `_signalForSubrequests` stays null for
  ingress, so a Worker still does not see its subrequests implicitly aborted.
  The separation is the point — the **host** cleans up by ownership, while
  **JS-visible** cancellation remains opt-in via an explicit signal.
- Composes with the peer hop, which already cancels by drop
  (`AbortPeerFetchOnHangUp`) plus the `/__abort/` endpoint.

**Outcome: implemented, measured, reverted.** See the disproved-theories section.
It made the instrumented probe worse (`rejected` → `RESOLVED`) and did not fix
the acceptance test. Two things it did surface and that any future attempt needs:
`fetch_cell` aborts only on an explicit `send(())` (`cancelled.is_ok()`), so a
dropped sender is silently ignored today; and `dispatch_do_call` is a **spawned
task**, so it outlives the caller's future — the caller vanishing is not by
itself observable there. `abort_fetch`'s own doc comment states the general
problem: "`fetch_cell`'s own cancellation needs someone still awaiting it, which
is exactly what a dropped connection does not leave behind."

### 1b. Same shape as the peer edge: a hang-up guard that aborts directly

The refinement of option 1, and the one the peer hop already validates in
production. The failed attempt tried to make cancellation flow through the
existing `cancel` oneshot, which does not work because `dispatch_do_call` is a
spawned task: it outlives its caller, so nobody observes the caller's
disappearance at the point where the oneshot is selected on.

`AbortPeerFetchOnHangUp` solves exactly this for the remote hop and its doc
comment states the principle:

> `fetch_cell`'s own cancellation needs someone still awaiting it, which is
> exactly what a dropped connection does not leave behind: the future carrying
> the `select!` dies in the same instant as the signal. A caller that learns
> about the hang-up in a destructor has to say so directly.

So the local edge wants the same: a guard held by **the caller's** future — the
one that actually dies when the client disconnects — whose `Drop` calls
`abort_fetch(scope, request_id)` directly, exactly as the peer path does.
`abort_fetch` is synchronous and needs no awaiting task: it records a tombstone
in `remote_aborts` and pushes `AbortFetch` onto the cell's channel, so it works
from a destructor and is immune to the spawned-task lifetime problem.

Open questions this must answer before implementation:

- **Which future is the caller's?** The ingress path already arms
  `IngressAbortGuard` at the dispatch boundary; the DO call is issued from inside
  V8 via `op_do_call_impl`, whose `asyncrt::enqueue`d future is the thing dropped
  when the isolate tears the request down. Establish which of those actually dies
  on a client disconnect, by measurement, not by reading.
- **Does the tombstone race matter?** `remote_aborts` exists because a peer abort
  can arrive before the forwarded fetch. The same ordering question applies
  locally and the same mechanism should cover it.

### 2. Link parent/child request ids

Record `(parent = ingress js_request, child)` when the DO-side id is minted, and
have `abort_request` walk the map to mark descendants.

Rejected in favour of option 1. It rebuilds by identity what option 1 gets from
ownership, costs a map insert/remove on the ~30k rps path, and needs bounding so
a dispatch loop cannot accumulate edges. Keep it in reserve only if some path
turns out to need an abort to reach a child whose future the parent does not own
— which would itself be worth understanding before adding the map.

### 3. Revert `4329d55`

Restores the passing test by restoring the single run loop. Rejected: it
reinstates a routing round-trip the commit correctly removed, gives back the
measured DO hello-world gain, and leaves cancellation still unpropagated for
every case where the entry legitimately is not co-resident — which is most of
them under concurrency. It hides the defect rather than fixing it.

## Invariant this must not cross

`do-fast-path.md` establishes the rule: never take or release a DO-call pin
outside `celld-logic`, because the DST cannot police a safety decision moved out
of the core. Nothing here needs to. Option 1 adds a parent/child edge for
*abort delivery*; the `active_requests` pin is still minted and released by the
core exactly as today, and the abort is delivered through the existing
`AbortFetch` job. If an implementation finds itself releasing a pin from the
abort path, that is the signal it has crossed the line.

## Test plan

`assertWorkerdRequestCancellation` discriminates at the suite level — it passes
on `05a31c0` and fails on `4329d55` across seven probes — but its headline
assertion is the wrong one and should be replaced, not built on:

- **Assert `aborted: true`, not `assert.rejects`.** The client's promise rejects
  either way; `assert.rejects` was reporting a failure whose cause is elsewhere,
  and it reported "missing rejection" for a promise measured rejecting. Assert
  that the actor observed the abort, with the expected reason.
- A test that the cell is **released**, not merely that the actor's flag flips.
  The state we are preventing is a cell pinned for the handler's full timeout.
- Assert the JS contract explicitly, so a future fix cannot "solve" this by
  forwarding the ingress signal into JS: a Worker that does *not* forward
  `request.signal` to a subrequest must still see that subrequest's own signal
  un-aborted from JS, while celld reclaims the cell underneath.
- Re-enable and look at the `…/forwarded-cancellation` cases currently skipped
  as "flaky under load on constrained CI." They cover the neighbouring path, and
  a skipped test next to a real hole is worth re-examining once this lands.

## Why this was not caught

The private `full-tests` nightly has been red since 2026-08-02 (`aac8b27a` green
→ `abd60ac0` red, four consecutive failures), so the signal that would have
flagged this was already down when `4329d55` landed. Both commits in that
window are ancestors of v0.0.2, so the nightly's red and this regression are
almost certainly different faults — but the first one masked the second for two
days. Fixing the nightly is a prerequisite for trusting any of this, and is
tracked separately from this document.
