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

## Open question (do this first)

Why does the client see a *resolved* response rather than a rejection? A
cancelled run loop yields `Err("The client has disconnected")`, which the
ingress boundary turns into a 500. The theory is that celld **answers** the
aborted connection and the client resolves with that 500 before its own abort
lands, where previously the connection was dropped. That is inferred from
reading, not measured.

**Experiment:** instrument the ingress path to log what is written on
cancellation, run the scenario against 0.1.0 and against `05a31c0`, and diff. If
confirmed, "do not write a response to a connection whose client is gone" is a
second, independent defect worth fixing on its own merits — it turns a
disconnect into a spurious 500 in logs and metrics.

Resolve this before choosing among the options below; it may change which one is
sufficient.

## Options

### 1. Link ids in the core: an abort fans out to descendants — recommended

Give a dispatched call a recorded parent: when `dispatch_do_call` mints the
DO-side `request_id`, record `(parent = ingress js_request, child)`. Have
`abort_request` walk that map and mark descendants too, then drop the edge when
the call answers.

- Fixes it at the layer that owns the problem (celld's own cleanup), leaving JS
  `signal` semantics untouched — `_signalForSubrequests` stays null for ingress.
- Reuses the existing `AbortFetch` delivery, including its cold-actor ordering.
- Composes with the peer hop, which already has `AbortPeerFetchOnHangUp` and the
  `/__abort/` endpoint: a remote child is aborted the same way, so same-node and
  cross-node cancellation stop being separate stories.
- Cost: one map insert/remove per cancellable DO call, off the core task. Must
  be bounded — an entry that dispatches in a loop must not accumulate edges —
  and removal has to be on a guard, not a happy path.

### 2. Always dispatch cancellably

Drop the `signal`-conditioned choice and always use `__do_call_cancellable`,
letting the host cancel channel — not the JS signal — carry celld's cleanup.

Simpler, and arguably where the design was heading. But it makes every DO call
pay the cancel-channel registration, and it conflates "the JS caller asked for
cancellation" with "the connection died," which is exactly the conflation that
made this bug invisible. Acceptable as a fallback if option 1's map proves
awkward to bound.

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

The existing `assertWorkerdRequestCancellation` is the acceptance test and
already discriminates — it passes on `05a31c0` and fails on `4329d55` with no
flakiness across seven probes. Beyond it:

- A test that the actor observes the abort **and** that the cell is released,
  not merely that the client's promise rejects. The current assertion would pass
  if celld dropped the connection while the actor hung for its full 10s, which
  is the state we are actually trying to prevent.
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
