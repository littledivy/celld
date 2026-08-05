# One isolate, many in-flight requests

**Status: DESIGNED, NOT STARTED (2026-08-05).** The measured defect, how
workerd solves the same problem, and what celld would have to change. The
fleet numbers are in `wiki/log.md` under the W2 entry.

## The defect, measured

A slow handler occupies a worker isolate for its whole wall-clock duration,
so a node's stateless throughput collapses when concurrent slow requests
reach `CELLD_WORKERS`:

| CELLD_WORKERS | baseline | 2 slow | 8 slow | 32 slow |
|---------------|----------|--------|--------|---------|
| 4             | 9,662    | 11,080 | **110**| **30**  |
| 16            | 9,994    | 8,975  | 10,673 | **126** |
| 64            | 11,168   | 10,268 | 10,978 | 10,002  |

~99% loss, p99 27 ms to 4 s, success rate 1.000 throughout — the failure is
unbounded latency, not errors. The slow route waits on `scheduler.wait`; it
burns no CPU. Sixteen such requests take a default node to zero.

## celld today

`runtime.rs:967` spawns `CELLD_WORKERS` OS threads, each owning one V8
isolate, each looping: take one job off a shared
`Mutex<Receiver<WorkerJob>>`, then run `fetch_and_reply_id` **synchronously**
to completion. Inside, `js.rs:961` `run_loop_then` enters a V8 scope, and at
`js.rs:1188` blocks the thread on `region.join_next_with_id()` — a `JoinSet`
scoped to that one handler — resolving each completed op with
`resolve_res(tc, id, res)` inside the scope it never leaves.

So the isolate is held for the request's wall-clock life, including every
await. Concurrency is the thread count, and each lane costs an OS thread
plus a V8 isolate.

## How workerd does it

Verified against `~/src/workerd` at `191a27f`. The whole mechanism is that
**the isolate lock is scoped to one synchronous JS turn, and every async
boundary is a release point.**

- `Worker::Lock` is a stack object — `kj::requireOnStack(this, "Worker::Lock
  MUST be allocated on the stack.")` (`io/worker.c++:2327`) — constructed in
  `runInLockScope` (`io/worker.h:831`) and destroyed when the lambda
  returns. `IoContext::runSingle` (`io/io-context.h:1288`) awaits a
  `kj::Promise<Worker::AsyncLock>`, runs one turn, and drops the lock with
  the continuation. The header says it outright: *"You must never store an
  `AsyncLock` long-term. Use it in a continuation and then discard it."*
  (`io/worker.h:843`), and the limit enforcer treats "exiting JavaScript"
  and "releasing the isolate lock" as the same event
  (`io/limit-enforcer.h:73`).

- `awaitIo` (`io/io-context.h:1417`) is the release point. It mints a JS
  promise + resolver, hands the KJ promise to the event loop via `addTask`,
  and **returns to JS immediately**. The handler's turn ends, the lock
  drops, and the next waiter in the isolate's FIFO
  (`Worker::AsyncWaiter`, `io/worker.c++:2800-2862`, an intrusive list whose
  destructor fulfills the next waiter) enters. When the KJ promise
  completes, its continuation calls `run(...)` and **re-queues for the lock
  from the back of the line**. Timers take the same path
  (`io/io-context.c++:810`).

- The design intent is stated where the awkward-looking `func` parameter of
  `awaitIo` is explained (`io/io-context.h:565`): passing the continuation
  in avoids *"releasing the isolate lock just to immediately acquire it
  again, which was wasteful."* Releasing at an await is the norm; the
  optimization is only about not doing it twice.

- Per-request state lives in `IoContext`, which is long-lived and
  thread-pinned (`KJ_REQUIRE(threadId == getThreadId(), "IoContext cannot
  switch threads")`, `io/io-context.c++:1274`), while *"the JS isolate ...
  can move between threads, bringing all garbage-collected heap objects with
  it"* (`io/io-context.h:216`). `IoContext::current()` is a thread-local set
  for the duration of a turn (`io/io-context.c++:26,1277`), and `IoOwn<T>`
  throws if dereferenced from the wrong context — deliberately, so that
  *"simultaneous requests"* cannot *"interfere with each other"*
  (`io/io-context.h:221-231`). That sentence is the clearest statement that
  many live requests per isolate is the assumed normal case.

- Nothing caps in-flight requests per isolate. `getCurrentLoad()`
  (`io/worker.h:441`) exposes the lock-attempt gauge for observability only;
  no code rejects on it. What bounds a request is CPU time — accounted
  *only while the lock is held*, so awaiting costs nothing — and memory.
  The one way to hog the isolate is genuinely synchronous JS, which the
  source accepts explicitly: *"A script that does `while(1)` will always
  block I/O, so why should a script in a promise loop not?"*
  (`io/io-context.c++:1330`).

- Actors differ *orthogonally*, not by serializing the isolate. All requests
  to one actor share an `IoContext` and may overlap
  (`io/io-context.h:60-72, 211-214`); consistency comes from the input gate
  (`io/io-gate.h:6-21`), and only actor **storage** awaits hold it
  (`awaitIoWithInputLock`, used from `api/actor-state.c++`). A plain fetch
  inside a DO releases the gate like any other await.

The pattern in one line: **the request is a long-lived context; the isolate
is a briefly-borrowed lock.** celld has these fused.

## What celld would change

The thread-per-isolate arrangement is not itself the problem — workerd's
server has one thread total. The problem is that celld's thread stays
*inside* the V8 scope across `block_on`. The change is to make the worker
thread an isolate event loop that services many requests, entering and
leaving the V8 scope once per turn.

Encouragingly, the resolution path is already request-agnostic: `PROMISES`
(`js.rs:840`) is an op-id → resolver map, so `resolve_res` does not care
which request an op belongs to. Four things are genuinely request-scoped and
must move off the thread stack into a per-request context — celld's
`IoContext`:

1. **The op region.** `JoinSet` per handler becomes one per isolate, holding
   every in-flight request's ops; the loop resolves whichever completes.
2. **Completion.** `on_fulfilled` fires when *the* promise settles; it needs
   per-request tracking, with the reply `oneshot` already in hand.
3. **Region thread-locals.** `WS_PULL_REGION` (`js.rs:610`) and the
   output-gate capture stack (`js.rs:767`) are stacks meaning "the region
   currently on this thread"; they become per-request, with a thread-local
   *current request* set for the duration of a turn — exactly workerd's
   `threadLocalRequest`. `asyncrt::SPAWNS` is drained right after the JS
   turn that created the ops, so it can stay thread-local if draining moves
   into the turn boundary.
4. **Budget and cancellation.** `handler_budget` and region-drop-aborts-all
   become per-request deadlines and per-request abort.

Two properties must survive, and both are stronger constraints than
workerd's:

- **Cells stay one-request-at-a-time.** The DO contract serializes a cell's
  fetches, and `celld-logic` pins request lifecycle. This change is for the
  stateless pool only; the cell path keeps its current shape until the
  stateless one is proven.
- **The output gate.** Held writes pin their request. Multiplexing must not
  let a second request's frames land in a first request's capture buffer —
  which is precisely why the capture stack has to become request-keyed
  rather than thread-scoped.

## What celld-logic must own

Today the core models **nothing** about stateless workers: `worker_request`
is the orphaned landing-cell machinery from `4329d55`, dead-coded and slated
for removal, and `fetch_worker` dispatches straight to the pool. That was a
deliberate hot-path win (the core round-trip cost 6-8%), and it is also why
there is no admission decision anywhere on the stateless path.

Multiplexing forces the question, because two properties break:

**The accidental memory bound disappears.** `CELLD_WORKERS` currently bounds
in-flight stateless work at one request per isolate. Multiplexing removes
that bound by design, so in-flight requests — and the response buffers they
hold — become unbounded. Without an explicit limit this converts the W2
throughput collapse into an OOM. workerd is candid that per-isolate
concurrency is bounded only by memory and CPU accounting, enforced by an
`IsolateLimitEnforcer` that is an abstract interface upstream: the real
policy lives in Cloudflare's closed embedder. We have to write ours.

**Pressure already measures what it cannot control.** `Load.rss_bytes` is
process-wide (`/proc/self/statm`), so it includes every worker isolate and
every in-flight response body. But `occupied()` counts only cells and
`shed_candidate` only nominates cells. A node whose memory pressure comes
from stateless traffic therefore sheds *durable cells* — which does not
reduce the actual consumer and destroys working set, producing cold restores
and more load. W3 makes this concrete: megabyte responses at concurrency put
real memory in worker isolates, and the core's only lever is the wrong one.

So the core must own, for stateless requests:

1. **Admission** — an in-flight bound, and refusal rather than an unbounded
   queue when it is reached. This is the backpressure gap W2 exposed, and
   the same decision the saturated-fleet run left open.
2. **Pressure participation** — a shedding node must throttle or refuse new
   stateless work, not only stop admitting cells. Symmetrically, stateless
   load must be visible to the pressure decision rather than only to the
   sample.
3. **Resume fairness** — which parked request re-enters next. workerd uses a
   strict FIFO (`asyncWaiters`); starvation-freedom is exactly the property
   `capacity_admission_never_reorders_arrivals` already proves for cells.
4. **Deadlines and cancellation** — `handler_budget` is a thread-local
   `Instant` today; as core state it becomes a timer the DST can drive.

What stays in the executor: V8 scope entry and exit, promise resolution, op
completion, microtask checkpoints. Those are how the isolate is driven and
carry no safety content.

The hot path constrains the shape. Routing every stateless request through
the core loop would reintroduce the round-trip `4329d55` deleted. The way
out is the pattern `pressure.rs` already uses: express the policy as **pure
predicates in `celld-logic` that the shell calls inline** — as
`may_pin_outbound` is called — rather than as messages through the core
loop. That earns DST coverage and twin-gate protection at no mpsc cost, and
it keeps the decision from becoming a second implementation in the shell,
which is the failure `finding-parallel-implementations.md` exists to
prevent.

## Interfaces worth lifting from workerd

workerd has no load shedding in celld's sense, and the reason is structural:
it is one node serving isolates, with placement and eviction decided by a
supervisor above it. The comment on `limitDrain()` says so — actors "are
evicted when the supervisor decides to evict them, not on a timeout basis."
celld is runtime, placement tier, and supervisor in one binary, so the layer
Cloudflare keeps closed has nowhere to live except `celld-logic`. There is
no shedding design to copy. What is worth copying is the **shape of the
limit surface**, because it is the vocabulary a supervisor needs.

### `LimitEnforcer` — a per-request limit surface (`io/limit-enforcer.h:131`)

An abstract interface, implemented in open-source workerd only as
`NullIsolateLimitEnforcer` (`server/server.c++:3143`, `getCreateParams()`
returns `{}` and `customizeIsolate()` is empty). The methods are the
interesting part, and each maps to something celld either scatters or lacks:

| workerd | celld today |
|---------|-------------|
| `enterJs(lock, context)` / `exitJs()` — CPU accounted only while the lock is held | `handler_budget`, a thread-local wall-clock `Instant`; counts time spent awaiting |
| `newSubrequest(isInHouse)` — throws when a request has made too many outbound calls | nothing; an outbound fetch is unbounded per request |
| `newKvRequest(op)` — per-operation-class limits | not applicable yet |
| `getBufferingLimit()` — byte cap on operations that materialize a body in memory | nothing, and W3 measured why it matters: megabyte responses at concurrency |
| `limitDrain()` / `limitScheduled()` / `getAlarmLimit()` — separate deadlines for post-response work, scheduled events, alarms | one budget for everything |
| `getLimitsExceeded()` / `onLimitsExceeded()` — a queryable status and a promise that rejects when a limit trips | the handler is killed with `handler exceeded {n}s budget` |
| `hasExcessivelyExceededHeapLimit()` (`IsolateLimitEnforcer:112`) | `CELLD_V8_HEAP_LIMIT_MB` at isolate creation; no runtime query |

The lesson in the split is **CPU accounted per JS turn rather than per
wall-clock request**. celld cannot express that today because the budget is
a wall-clock `Instant` measured across awaits — so an awaiting handler burns
its budget doing nothing. Once the isolate is released at each await, the
budget must become turn-accumulated or every slow-I/O handler dies
spuriously. That is a correctness consequence of the multiplexing change,
not a nicety.

celld's equivalents exist but are scattered across `main.rs` env reads
(`CELLD_V8_HEAP_LIMIT_MB`, `CELLD_FETCH_TIMEOUT_S`, `CELLD_MAX_COHOSTED`,
`CELLD_MAX_OUTBOUND_WEBSOCKETS`) with only the websocket bound reaching
`celld-logic` (`Config::max_outbound_websockets`, used by
`pressure::may_pin_outbound`). That one is the model to follow: a limit
expressed as a pure predicate in the core, called inline by the shell.

### `evictStale` — eviction as a pre-lock step (`io/worker.c++:3900`)

Before taking the isolate lock for an actor, workerd calls
`actorCache->evictStale(now)`, and if that returns backpressure it awaits it
*before* entering JS. Two ideas worth taking:

- **Eviction runs at a natural boundary** — the moment before execution —
  rather than from a sampler on its own schedule. celld's `evict_idle` runs
  off `LoadSampled`, so idle reclamation is tied to the pressure tick rather
  than to activity.
- **Backpressure is awaited, not refused.** The caller waits for the cache
  to come down before it runs. celld has no equivalent: `pump_capacity`
  queues, `shed_one` evicts, but nothing makes an admitting path *wait* on a
  reclamation it triggered.

Note what is evicted: **clean cache entries, not actors**. `softLimit` (16
MiB in the OSS default) evicts cached values; `hardLimit` (128 MiB) is where
"operations should start failing and actors should be killed"
(`io/actor-cache.h:1036-1041`). The distinction celld lacks — shed the
*cache* before shedding the *tenant* — is worth having, and celld's
hibernation snapshot cache is the natural place for it.

### `OVERLOADED` — one exception type, mapped to 503 (`io/worker-entrypoint.c++:729-739`)

kj has an exception *type* for overload, and the entrypoint maps it to HTTP
503 while everything else becomes 500. In the whole IO layer it is thrown
once (`io/worker.c++:3741`, a 30 s DO storage timeout that resets the
object), so it is plumbing waiting for a policy rather than a rich shedding
mechanism — but the plumbing is exactly what celld's saturated-fleet run
found missing. Today a celld node with no admissible capacity leaves the
request in `capacity_waiters` until the client's own deadline: no response,
no refusal, connection held. A typed overload error mapped to 503 at the
ingress is the smallest honest version of that, and it is the same shape as
`RequestError::NodeFenced`, which already exists and already surfaces.

### What to lift, concretely

1. **A limit surface in `celld-logic`**, gathering the scattered env knobs
   into one place with pure predicates the shell calls inline: in-flight
   admission, buffering cap, subrequest bound, per-class deadlines.
2. **Turn-accumulated CPU budget** instead of wall-clock, forced by
   multiplexing.
3. **A typed `RequestError::Overloaded`** surfaced as 503, so saturation is
   visible rather than silent.
4. **Cache-before-tenant eviction**, and eviction at an activity boundary
   rather than only on the sampler tick.

Not lifted: workerd's supervisor split. celld is one binary; the decisions
stay in the core.

## Staging

1. A DST or unit-level pin for the invariant: an awaiting handler must not
   prevent another request from entering the same isolate.
2. Introduce the per-request context and thread-local current-request, with
   the thread-locals moved onto it — no behaviour change yet, one isolate
   still runs one request.
3. Turn the run loop inside out: scope per turn, isolate-level op region,
   many in-flight requests.
4. Re-run W2. The collapse must disappear: slow requests should cost memory
   and their own latency, and leave fast-path throughput flat.
5. Then decide whether cells can adopt the same loop, which is where the
   real density win lives (one thread per resident cell is the standing
   debt) — separate design, gated on this one landing.

Not in scope: admission control. It is worth having anyway as a backstop —
a refusal is better than an unbounded queue — but it treats the symptom, and
this document is the cure.
