# Client disconnects stop at the pool/cell boundary

**Status: DESIGN (2026-08-04).** Blocks the v0.1.0 release. Written after
bisecting a `runtime_modes` regression to `4329d55`; the cause commit is
measured, the final step of the mechanism is inferred and has a named
experiment to confirm it before any code is written.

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

**Before any further attempt**, get an observable that discriminates without
perturbing: something the engine records (a counter or log of dispatched-fetch
abandonment) read *after* the run, rather than an in-band probe that adds an
await into the race.

## How workerd does it: ownership, not identity

Worth settling before choosing a mechanism. workerd does **not** link request
ids. An incoming request gets an `abortSignal` (`global-scope.c++`), but
propagation is kj structured concurrency: the request runs inside an
`IoContext`, a subrequest to a Durable Object is a promise owned by that tree,
and a client disconnect tears the context down so every promise in it dies by
destruction. Cancellation follows **ownership**.

celld cannot inherit that for free on this hop, because the DO call crosses a
thread boundary through channels — the entry's future is dropped while the actor
keeps running on another thread. That severed ownership chain *is* the bug. The
fix should restore ownership, not rebuild the relationship by identity.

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
