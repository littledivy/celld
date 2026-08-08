> Superseded by [isolate-threading.md](isolate-threading.md), which
> collapses these notes. Kept for the measurements and the reasoning that
> produced the decision.

# One isolate, many in-flight requests

**Status: DESIGNED, NOT STARTED (2026-08-05).** The measured defect, how
workerd solves the same problem, and what celld would have to change. The
fleet numbers are under the W2 entry of the retired log
(`git show 1100d816:wiki/history/log.md`).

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

## Parallelism and concurrency are different axes

Multiplexing fixes concurrency and does nothing for parallelism. The pool
must stay; what changes is what it is *for*.

**JS execution inside one isolate is serialized.** That is true in workerd —
the isolate lock is exclusive, *"multiple workers sharing the same script
cannot execute concurrently. Worker::Lock takes care of this"*
(`io/worker.h:337`) — and it is true for celld, where a thread owns its
isolate outright. So one isolate can saturate at most one core, however many
requests it multiplexes. Parallelism comes from **having several isolates**;
in a multi-threaded embedder, N threads contend for M isolates, each
request's `IoContext` pinned to the thread that created it while the isolate
itself migrates.

For a single celld process on a 32-core, 256 GiB machine that means roughly
32 isolates of the deployed script for 32-way parallelism, *and* multiplexing
inside each so an awaiting request does not consume one of those 32 slots.
Neither alone is sufficient: threads without multiplexing is today's
collapse at `CELLD_WORKERS`; multiplexing without threads would cap the box
at one core.

Today one knob means both things. `CELLD_WORKERS` already defaults to
`available_parallelism()` (`main.rs:4543` — the public docs saying 16 are
stale), so the parallelism default is right; the problem is that the same
number is also the concurrency ceiling, which is why a 32-core box collapses
at 32 slow requests. After the change they separate:

| axis | knob | sized by |
|------|------|----------|
| parallelism — JS threads, one isolate each | `CELLD_WORKERS`, default `available_parallelism()` | cores |
| concurrency — in-flight requests per isolate | new admission bound | memory, per V11 |

Two consequences worth planning for.

**Dispatch stays the queue we already have.** A stateless request may run on
any isolate, so with N isolates something must choose — but the choice must
not cost anything, because this is the hello-world path (see below).
Least-loaded dispatch is the wrong answer: it puts a scan or a lock where
today there is a single `recv`. The cheap answer keeps the existing shared
`Mutex<Receiver<WorkerJob>>` and makes *the worker decide when to ask*: a
thread at its in-flight cap simply does not call `recv` again until it drops
below. The queue then routes to threads with capacity for free, with no
scanning, no load table, and no policy engine on the hot path. What
`celld-logic` owns is the predicate for "am I at my cap", not a dispatcher.

**Memory divides unevenly.** N isolates is cheap: the cost is per-isolate
baseline heap, and 32 of those on a 256 GiB box is nothing. What actually
consumes the machine is in-flight requests and their buffers — which is the
axis that just became unbounded. Sizing the admission bound (V11) is
therefore the load-bearing measurement for large machines specifically: on a
4-core box the accidental bound of 4 was doing real work, and on a 32-core
box with multiplexing there is nothing between a burst and the OOM killer
except the policy this design adds.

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

## The hello-world path must not get longer

Stateless hello-world throughput is a vanity metric and also a real one:
it is the first number anyone measures. The current path is already short —
ingress, `fetch_worker`, one mpsc send, a worker `recv`, run to completion,
reply — and the last round of work on it (`4329d55`, `05a31c0`) deleted a
core round-trip and per-request logging to reach ~94k rps on a laptop and
~18k on a 4-core fleet node. This design must not spend that back on
queues, locks, or bookkeeping.

Three rules follow, and they constrain the whole design:

**Pay only when you await.** A handler with no awaits — hello-world exactly
— must complete in its first turn, with the multiplexing machinery
untouched. Enter the scope, run, resolve, reply: the same sequence as today.
Parking state, registering in an isolate-wide op region, and re-entry all
engage *only* when a handler actually suspends. If the no-await path grows a
single allocation, that is a design failure, and V4 is the experiment that
catches it.

**Admission is an atomic, not a message.** The in-flight bound and the
pressure check are a relaxed atomic load and a compare on the accept path.
They must not be an mpsc round-trip to the core loop — that is the hop
`4329d55` deleted — and they must not take a lock. This is why the policy is
a pure predicate in `celld-logic` that the shell calls inline with numbers
it already has, exactly as `pressure::may_pin_outbound` is called today.

**Contention machinery costs nothing when uncontended.** This is workerd's
own pattern: `AsyncWaiter`'s constructor checks the isolate's waiter list
and, if it is empty, the lock is `READY_NOW` — the queue exists but a lone
request never touches it (`io/worker.c++:2800-2832`). celld should hold the
same property: with one request in flight, the isolate-wide op region, the
in-flight table, and the resume queue must all be empty-fast-path, never a
per-request allocation or a scan that grows with capacity.

The measurable form of all three is V4: same node, same generator, `noop` at
c=50/200/600 within 5% of 8,262 / 12,861 / 17,541 rps. A regression there
stops the design regardless of how well the collapse curve flattens, because
the fix for a rare pathology must not tax the common case.

### Per-thread accept (SO_REUSEPORT)

The cheapest accept-to-dispatch path is no dispatch: give each JS thread its
own listening socket with `SO_REUSEPORT`, let the kernel distribute
connections, and run the request on the thread that accepted it. nginx and
envoy have done this for years. celld binds one listener today
(`startup.rs:152`, `set_reuseaddr` only) and hands work to the pool over an
mpsc; per-thread accept deletes that hop and keeps a connection's data on
one core.

This is the design to aim for, and multiplexing is what makes it safe.
The objection to per-thread accept is normally that it trades work-stealing
for a kernel hash: a connection is committed to a thread before the
application sees it, so a busy thread cannot hand off and an idle one cannot
help. That objection is about threads being *blocked*. After multiplexing,
in-flight is not blocked — an awaiting request costs its thread memory, not
CPU, so a thread holding fifty suspended requests still answers a new one
promptly. The imbalance that remains is genuinely CPU-bound handlers, and no
dispatch strategy fixes those; they need the CPU budget, which is a
different limit.

Single tenancy is the other half. One deployed Worker means every isolate is
fungible, so a connection can be served wherever it lands, with no affinity
to respect and no tenant whose noisy neighbour it might become.

What it requires — and this is the same admission machinery the rest of this
document already argues for, not an extra mechanism:

- **Per-worker state in `celld-logic`.** Each worker's in-flight count and
  its memory share are core state; the predicate a worker asks is "may I
  take another connection", and it must be answerable from numbers the
  worker already holds.
- **A worker that is over its limit stops calling `accept`.** Not a handoff
  and not a queue — it simply stops taking work while it recovers.
- **Refusal when every worker is over.** With nowhere to steal to, saturation
  must surface as a fast 503 rather than a connection held to the client's
  deadline, which is the gap the saturated-fleet run found. This is where
  the typed `Overloaded` error earns its place.

Two things to watch, neither disqualifying:

- **Keep-alive balances connections, not requests.** The kernel hashes the
  4-tuple once, at accept, so a generator with few long-lived connections
  against many threads can skew. It is a real effect at low connection
  counts and washes out as connections exceed threads; V4 and V12 should be
  run at both c=50 and c=600 for exactly this reason.
- **Backlog behaviour while a worker is not accepting.** Connections hashed
  to a paused worker sit in its accept queue rather than migrating. The
  admission decision has to fire early enough that this is brief, and the
  refusal path has to be reachable without accepting — otherwise a paused
  worker turns a fast 503 into a silent wait, which is the failure being
  fixed.

Only the stateless path benefits: a DO call still routes to the thread
owning the cell, and a peer-proxied request still routes to the owner node.
That is true today as well, so per-thread accept does not add a second
ingress path, it shortens one of the two that already exist.

## How we prove it works

Every experiment below names a falsifiable threshold, because "looks better"
is how the driver-limit numbers survived a whole night. Two standing
methodology rules apply to all of them: **compare on the same node** — the
fleet spans 1.76x in raw CPU (n1 169,212k/s to n3 96,101k/s, r = 0.935 with
throughput), so a before/after across different boxes measures the hardware
— and **drive from the generator fleet**, never the working-set driver,
which paces itself and cannot saturate anything.

### The property

**V1. W2 re-run, the headline.** Same shape as the measured table: n8,
`CELLD_WORKERS` in {4, 16, 64}, fast `noop` at c=100, slow
`/worker/slow?ms=500` at concurrency {2, 8, 32}. **Pass:** fast throughput
at slow-concurrency 32 stays within 20% of its own baseline at every pool
size, against the 99% loss measured today. This is the experiment the whole
design exists to move.

**V2. The unit pin.** `celld serves a fast request while another awaits in
the same isolate` flips to `ignore: false` and passes. It is a four-second
deterministic version of V1 and it must go green before any fleet run is
worth doing.

**V3. In-flight beyond the pool.** With `CELLD_WORKERS=1`, drive 200
concurrent slow requests. **Pass:** all complete in roughly their own sleep
duration (not serialized), proving concurrency is no longer thread-bounded.
**Fail:** total time approaches 200 x sleep.

**V3b. Linear scaling across worker threads — the parallelism proof.** The
property multiplexing does *not* give, and the one a 32-core box lives or
dies by. On a fleet node, from generators on separate machines, sweep
`CELLD_WORKERS` = 1, 2, 4, 8 against hello world at a concurrency high
enough to keep every worker busy. **Pass:** throughput rises close to
linearly until it meets the node's CPU or NIC ceiling — 2 threads near 2x
one thread, 4 near 4x — and the knee is explainable by a saturated
resource (`vmstat` showing CPU at its limit, or the NIC at line rate),
not by an unexplained plateau. **Fail:** a flat or falling curve means
something in the ingress serializes, and the fix is that, not more
threads.

Two conditions this experiment must satisfy, both learned the hard way on
a laptop where the whole question was unanswerable:

- **Load must come from other machines.** Local loopback capped at
  ~160-170k with nothing saturated — 6.5 of 12 cores busy, 1.19 ms per
  request — because wakeup latency between contending processes dominated.
  A generator sharing cores with the server measures the harness.
- **Report the saturated resource, not just the number.** A scaling curve
  without a named ceiling is unfalsifiable: every plateau looks like
  "that's just the limit". Per rung, record node CPU (`vmstat` us/sy/id),
  network throughput, and the per-node CPU benchmark, since the fleet
  spans 1.76x in raw CPU and a sweep that wanders across nodes measures
  the hardware.

**V3c. Per-thread accept on Linux.** `SO_REUSEPORT` does not load-balance
on macOS, so the design's central claim is untested. On a fleet node, bind
one listener per thread and compare against the shared listener at the same
`CELLD_WORKERS`. **Pass:** per-thread accept scales at least as well as the
shared runtime and removes the cross-thread handoff; the toy measured that
handoff at 9%, so that is the floor of what there is to win. **Fail:** if
it does not beat the shared runtime on Linux either, the idea is dead and
the ingress cost is elsewhere — which the toy already suggests, since a
minimal hyper server reaches 167k where celld reaches 92k.

### Regressions the change could cause

**V4. Hot-path throughput.** Entering and leaving a V8 scope per turn is new
per-request overhead on the path that does ~18k rps today. Same node, same
generator, `noop` at c=50/200/600. **Pass:** within 5% of the recorded
8,262 / 12,861 / 17,541 rps. **Fail:** anything worse warrants measuring the
scope transition directly before proceeding — this path is the product's
headline number.

**V5. Isolate blast radius — the new failure mode.** Today a handler that
terminates its isolate (OOM, budget kill, `while(1)`) harms only its own
request, because it owns the isolate. Multiplexed, siblings share it. A
handler that is killed must not fail requests that merely shared its
isolate. **Pass:** with 10 concurrent healthy requests and one killed
handler, the 10 all answer 200. **Fail:** any sibling failure — and if it
fails, the design needs isolate-per-tenant or request-level termination
before it can land. There is no existing test for this; it must be written.

**V6. The budget change, both directions.** Turn-accumulated CPU is forced
by multiplexing (a wall-clock budget kills awaiting handlers). Both
directions need proof: a handler awaiting 30 s of I/O with a 10 s budget
**must survive**, and a handler spinning `while(1)` **must still be killed**
within the budget. The second is the one that silently rots — an infinite
loop that becomes immortal is worse than the bug being fixed.

**V7. Synchronous JS still blocks, boundedly.** workerd accepts that a
spinning handler blocks its isolate. Measure the blast radius: fast
throughput during one `while(1)` handler, and confirm it recovers when the
budget kills it. This is a *characterization*, not a pass/fail — the point
is to know the number and document it as a limitation.

### Correctness that must not move

**V8. Output gate and RPO=0.** The capture buffer becomes request-keyed;
a mistake there puts one request's frames in another's response. Re-run the
rapid-kill conformance test and the fleet kill-under-peak drill with mixed
stateless and DO traffic. **Pass:** zero acked writes lost, zero frame
misattribution, `celld.ts` green.

**V9. Cells unchanged.** The DO contract serializes a cell's fetches. **Pass:**
conformance and DST green, and an explicit check that two concurrent
requests to one cell still serialize — because if the stateless loop is
later reused for cells, this is the invariant that will be at risk.

**V10. Cancellation isolation.** A client disconnect must abort exactly its
own handler. **Pass:** with 10 in-flight requests in one isolate, aborting
one leaves the other 9 completing normally, and the aborted one's ops stop.

### Sizing the admission policy

**V11. Memory per in-flight request.** Ramp in-flight count against a fixed
pool and measure RSS per additional request, at several payload sizes.
Produces the constant the pressure-aware admission bound needs, and answers
whether the accidental `CELLD_WORKERS` memory bound can be replaced by an
explicit one that is not simply guessed.

**V12. Fairness.** With in-flight far above the pool, per-request latency
distribution must have no starvation tail. **Pass:** p99.9 within a small
multiple of p50 for identical requests. workerd gets this from a strict FIFO
waiter list; if celld's resume order is not FIFO, this is where it shows.

**V13. Interference (W5).** Stateless load and a churning cell working set
on the same nodes, with RSS shedding active. **Pass:** worker latency does
not degrade beyond the V4 envelope, durability proofs do not slow, and
pressure sheds the resource actually consuming memory rather than evicting
cells under stateless load.

### Order

V2 gates everything. Then V4, V5, V6 locally, because a throughput
regression, a blast-radius failure, or an immortal infinite loop each stop
the design rather than adjust it. Then V1 and V3 on the fleet as the
headline. V8 through V10 before anything ships. V11 through V13 feed the
admission policy, which lands with or before the multiplexing change.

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

## Implementation note: `__eventStack` is the real blocker (2026-08-05)

Found while writing the pump, and it changes the shape of the work. The
design named `WS_PULL_REGION` and the output-gate capture as the
thread-stack state to move; both are real but neither is on every request.
`__eventStack` is.

`celld/crates/celld/js/harness.js:4352` holds one global stack per isolate:

```js
const __eventStack = [];
globalThis.__beginEvent = (props) => {
  const event = { waitUntil: [] };
  __eventStack.push(event);
  return { waitUntil: globalThis.__registerWaitUntil, ... };
};
globalThis.__endEvent = () => {
  const event = __eventStack.pop();
  if (!event || event.waitUntil.length === 0) return null;
  return Promise.allSettled(event.waitUntil);
};
```

Every request brackets its handler in `begin`/`end`, and
`__registerWaitUntil` attaches to `__eventStack[length - 1]`. Interleave two
requests and the stack discipline breaks: A begins, B begins, A completes
and pops **B's** event. `ctx.waitUntil()` from A would attach to B, and A's
`__endEvent` would return B's pending work as its own. `cloudflare:workers`
`waitUntil` reads the same stack (harness.js:3306).

So the stack is correct *within* a turn — the harness nests `begin`/`end`
pairs synchronously in several places (service-binding dispatch at 1423,
loopback stubs at 2396, DO construction at 3019) and those are balanced — and
wrong *across* turns, which is exactly the boundary multiplexing introduces.

This is workerd's `IoContext::current()` problem, and it takes workerd's
answer: **the stack belongs to the request, and the host installs the right
one when it enters a turn.** Concretely, `__eventStack` becomes a per-request
stack the host selects at the turn boundary — the JS keeps its nesting
semantics untouched, and only the host learns to swap. `IoContext::current()`
is a thread-local set for the duration of a turn
(`io/io-context.c++:26,1277`) for precisely this reason, and `IoOwn<T>`
throwing on a wrong-context dereference is the same invariant enforced one
level deeper.

Consequences for the plan: the pump cannot land before the event context is
per-request, so that becomes the first commit rather than a detail inside a
later one. It is also independently testable — a unit that begins two events,
ends the first, and asserts the second is still current fails today and
passes after — which is the right shape for a change this load-bearing.