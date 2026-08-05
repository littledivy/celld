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
