# DO hello-world fast path — cut the core round-trips on a resident-local DO call

**Status: PLAN (2026-08-04).** Fencing-critical core; needs DST, not a blind
hot-patch. Found while optimizing the DO hello-world request cycle.

## Measured (mac localhost, after the stateless-path fixes 05a31c0)

Fixture: Worker `fetch` → `env.HELLO.get(idFromName("h")).fetch()` → DO returns
`"hello"`, **no storage ops**. `oha`.

| path | W=1 c20 | W=4 c20 | p50 |
| --- | ---: | ---: | ---: |
| stateless worker | 90k | 92k | 0.2 ms |
| **DO hello** | **13k** | **26k** | **0.7–1.9 ms** |

~7x slower, ~10x latency, for a DO that does nothing but return a string. Under
load one thread is pegged (~74%) — the single main event loop.

## Where the time goes

A DO call to a resident, locally-owned cell pays **two** core round-trips plus two
cell dispatches, all cooperatively serialized on the one main loop:

1. **Worker-entry route.** `fetch_worker` → `worker_route()` (mpsc→core→oneshot)
   picks a landing cell. `worker_request` (logic) skips *active* cells, so with one
   hot cell "h" the entry falls to the **pool** under concurrency — which forfeits
   the inline DO path.
2. **DO-call route.** From the pool isolate, `env.HELLO.get("h")` can't resolve
   in-isolate, so it takes the host path: JS op → `DO_CALL_TX` → main loop
   (`do_call_rx`) → `dispatch_do_call` → **`app.request(scope)`** (another
   mpsc→core→oneshot) → `fetch_cell` → "h" isolate → oneshot back.

The inline fast path (`CellJob::WorkerFetch`, js.rs:465) already avoids all of this
*when the worker entry runs in the target cell's isolate* — but a single isolate
runs one fetch at a time, so under concurrency the entry can't be on "h", and the
host path is unavoidable. So the win is making the **host** DO call cheap, not
forcing inline.

## The optimization: skip `app.request` for a resident-published local cell

`fetch_worker_on_cell` already dispatches **directly** to a cell's `tx` pulled from
`runtime.cells.lock().published.get(&cell).filter(|h| h.epoch == epoch)` — no
`app.request`. `dispatch_do_call` should do the same on the common case:

1. Cheap check: is `scope` in the published registry at a known epoch, owned local?
   If yes, dispatch `CellJob::Fetch` straight to its `tx` and await the oneshot —
   skipping the `app.request` core round-trip entirely.
2. Fall back to the full `app.request` routing loop for anything not
   resident-local (remote, cold, mid-move, being evicted).

## Correctness constraints (why this needs DST, not a quick edit)

`app.request` is not just routing — it returns a core `request` id that:
- **pins the cell** (`app.activity(request, scope)`) so it can't be evicted or have
  its epoch retired mid-call; and
- feeds the **output gate** (`gate_write`) for writes — RPO=0 depends on it.

A direct dispatch must preserve both:
- Take an activity/pin on the published handle *before* dispatching, and hold it
  across the call, so an eviction/hand-off can't race the in-flight fetch (the
  `CellActivityGuard` mechanism `fetch_worker_on_cell` already threads).
- Re-check the epoch at dispatch and **fail closed** (fall back to `app.request`,
  or `NodeFenced`) if the handle moved — never dispatch to a retired epoch.
- A DO call that *writes* still has to reach the gate. The hello path has no
  writes, but the fast path must route write-bearing responses through
  `gate_write` exactly as the `Route::Local` arm does (2236–2247), or refuse the
  fast path when a write is possible and defer to `app.request`.

## Validation
- DST: fencing/eviction races against in-flight DO calls must stay green — an
  evicted/moved cell must never serve a fast-path call, and no acked write may be
  lost. This is the whole point of the gate; the fast path cannot weaken it.
- `deno task test:private` (the co-hosted + peer-forward + truncated-response
  conformance tests exercise exactly this path).
- Re-bench the DO hello: expect it to move from ~13–26k toward the stateless
  ceiling minus the single-"h"-isolate serialization (one isolate still runs every
  DO fetch, so the ceiling is that isolate's rate, not 90k).
- Also worth trying: let `worker_request` prefer landing the entry on the cell the
  request will call so the inline path triggers at low concurrency — but that
  needs the target cell known before the worker runs, which it isn't; deprioritize.
