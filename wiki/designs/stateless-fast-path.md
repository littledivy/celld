# Stateless worker fast path — skip the core routing round-trip

**Status: PLAN (2026-08-04).** For a separate agent. Found while re-measuring the
landing throughput number.

## Problem (measured)

Every worker request — including a purely stateless deployment — makes two
serialized channel round-trips in `fetch_worker` (`celld/crates/celld/main.rs`):

1. `worker_route().await` → `Message::WorkerRequest { reply }` over the `self.tx`
   mpsc to the **single core event loop**, which runs `self.drive(Event::
   WorkerRequest)` and replies with `WorkerRouted { request, route }` over a
   `oneshot`. For a deployment with no cells, `route` is always `None`.
2. Dispatch to a JS worker (`fetch_worker_pool` for `None`) → V8 → `oneshot` back.

Round-trip 1 is a **global serialization point**: all requests cross the one core
loop. Measured on an M-series mac, localhost, `worker-bench /worker/noop`:

| config (c100) | rps |
| --- | ---: |
| `CELLD_WORKERS=1` | 56.5k |
| `CELLD_WORKERS=4` | 78.6k |
| `CELLD_WORKERS=8` | 78.2k (plateau) |

Throughput plateaus at ~78k with **12 idle cores** and one thread pegged at 98% —
the core loop. (mac loopback also caps absolute numbers vs a linux node, but the
plateau-below-cores signature is the architecture, not the OS.)

## Why the bypass is safe

In `fetch_worker`, the two branches already diverge:
- `Some(route)` → builds an `activity(routed.request, cell)` guard, then
  `fetch_worker_on_cell(...)`.
- `None` → `fetch_worker_pool(url, method, body, headers, js_request)` — note it
  uses **`js_request`** (from `celld::js::next_request_id()`, obtained locally),
  **not** `routed.request`. So for the stateless path the core's `request` id is
  never used, and no activity guard is created. The entire `worker_route()` call
  exists only to *learn* that `route == None`.

Therefore, when celld already knows the deployment has no cells, it can call
`fetch_worker_pool` directly and skip round-trip 1 with no behavior change.

## Plan

1. **Signal.** Track "current deployment has zero DO/cell classes" as an
   `AtomicBool` (or a cheap read off the loaded deployment) updated whenever a
   deployment is (un)loaded. The HTTP handler can read it lock-free.
2. **Bypass.** In `fetch_worker`, if that flag is set, skip `worker_route()` and go
   straight to `fetch_worker_pool(url, method, body, headers, js_request)`.
   Keep the `IngressAbortGuard::new(js_request)` arming exactly as today.
3. **Mixed deployments** (workers + DOs) keep the routing round-trip — a path may
   resolve to a cell. A later, larger change could make routing itself
   lock-free/parallel or cache path→route, but that is out of scope here.
4. **Also worth checking** while in this path: `fetch_worker_pool`'s own channels
   (js.rs has several `tokio::sync::*channel` hops per request — LoaderJob, body,
   tx1/tx2 sized 16, writer/receiver). Count them for a stateless noop and see if
   any are avoidable; the plateau above is the *core loop*, but the per-request
   channel count in js.rs is the next layer once the core loop is out of the path.

## Validation
- Re-run the sweep above: `CELLD_WORKERS=1/4/8` should rise, and the multi-worker
  plateau should move up toward the worker/IO ceiling (no longer core-loop-bound).
- Confirm on a linux fleet node too (localhost), since that is the 2vcpu/8gb
  reference the landing row claims — the mac understates absolute rps.
- Conformance: stateless worker requests behave identically; a mixed
  worker+DO deployment still routes DO paths to cells. `deno task test:private`
  green; the runtime worker + DO routing conformance tests must pass.
- Then update `landing/src/App.tsx` `SPEC.rps` / `p50ms` / `p99ms` with the node
  localhost number and note the method (stateless worker-bench, one JS thread).
