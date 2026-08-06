# No blocking I/O, and no thread per cell

**Status: DECIDED, NOT STARTED (2026-08-05).** The end state the stateless
multiplexing work is a half-step toward. Nothing in celld should block a
thread except SQLite.

## The shape we are building

Single-tenant, and deliberately the boring version:

- **N single-threaded tokio runtimes**, one per thread. No work-stealing.
- **Isolates pinned to threads.** No migration, so no `DeleteQueue` and no
  `unsafe` handle crossing. Both stateless workers and cells live on these
  same threads.
- **Sockets pinned to the thread that accepted them.** A cell request that
  lands on the wrong thread sends its *request* to the owning thread over a
  channel and gets the response back — which is exactly what celld does
  today (`CellJob` plus a oneshot), and the same shape as the existing
  inter-node peer proxy. Moving sockets between runtimes was measured to
  work (`into_std`/`from_std`, 2,000 sockets, served correctly from the
  other thread) and is not worth the complexity: it costs a reactor
  re-registration and breaks down on keep-alive when a connection's second
  request targets a different cell.
- **Nothing blocks except SQLite**, which stays on `spawn_blocking`.

Multi-tenancy is the condition that would reopen isolate migration — many
customer scripts per node with unpredictable per-tenant load, which is the
problem workerd is solving. Worth watching; not worth building for now.


## What blocks today

| site | what it parks |
|------|---------------|
| `js.rs:1185` `run_loop_then` | the JS thread, for a whole request |
| `js.rs:2238` the multiplexing pump | the JS thread, between turns |
| `js.rs:1140` cell `rx.recv_timeout` | the cell's thread, waiting for events |
| `js.rs:2207` pool `jobs.recv()` | a worker thread, waiting for jobs |
| `runtime.rs:1019, 1096` | worker and cell threads, waiting for jobs |
| `ltx_repl.rs:403` `block_on(replica.sync())` | a `spawn_blocking` thread — **legitimate**, SQLite is sync |

Every op celld runs is already async and already spawned onto a runtime.
Nothing above blocks because it must; it blocks because the request loop was
written as a straight line. The pump fixed *isolate* occupancy — an awaiting
handler no longer holds its isolate — and left *thread* occupancy alone.

The visible cost is `runtime.rs:579`: one OS thread per resident cell. The
tenk run measured the consequence directly — 1,000-1,200 threads and
3.6-3.8 GiB RSS per node at ~1,000 residents, thread count tracking
residents exactly.

## Isolates DO move between threads (measured, 2026-08-05)

An earlier draft of this document claimed they could not, reasoning from
`OwnedIsolate` being `!Send`. That was wrong, and the correction changes the
design for the better. `!Send` is Rust being conservative about a raw
pointer; V8's actual rule is weaker — *"An isolate can be entered by at most
one thread at any given time"* (`v8-152.0.0/src/isolate.rs:797`). At most one
at a time, not one forever.

A `Mutex` supplies exactly that exclusion, and rusty_v8 exposes the handover:
`Isolate::enter()` and `Isolate::exit()` (`isolate.rs:1289`, `1304`). The
quirk that makes this non-obvious is in rusty_v8's own note: *"Unlike in the
C++ API, the isolate is entered when it is constructed and exited when
dropped."* So an isolate is entered on its constructing thread, and handing
it over means exiting there first.

Measured, not assumed. Four isolates, forty tasks, a four-worker
multi-threaded tokio runtime, each isolate behind a `Mutex` in an
`unsafe impl Send` wrapper:

```
isolate 0: entered from 4 distinct threads {ThreadId(2..5)}
isolate 1: entered from 4 distinct threads {ThreadId(2..5)}
isolate 2: entered from 4 distinct threads {ThreadId(2..5)}
isolate 3: entered from 4 distinct threads {ThreadId(2..5)}
all 40 tasks computed 42 correctly
teardown clean
```

Every isolate was entered from every worker thread and every result was
correct. No `Locker` was needed; the mutex is the synchronization the C++
docs refer to.

Two rules the experiment surfaced, both of which will bite anyone who skips
them: an isolate must be `exit()`ed on its constructing thread before
another thread may `enter()` it, and at teardown it must be re-entered and
dropped in reverse creation order, which rusty_v8 asserts. Skipping the
first segfaults; skipping the second panics in a destructor.

So workerd's model is available to us after all: the isolate is a
briefly-borrowed lock rather than a thread assignment, and a request's
context can live wherever the runtime schedules it.

## The shape

One multi-threaded tokio runtime. Isolates are resources behind async
mutexes, not thread property. Every request and every cell event is an
ordinary `tokio::spawn` task, scheduled on whichever worker is free.

(The earlier draft proposed N threads each with a `LocalSet`, forced by the
belief that isolates could not migrate. That is still a viable fallback if
cross-thread entry proves costly in practice — the handover is two FFI
calls plus a mutex — but it is no longer the only option, and it gives up
work-stealing for nothing if the cheap version holds.)

- A **turn** is a synchronous span: lock the isolate, `enter()`, run JS
  until it returns or suspends, `exit()`, unlock. Exactly `Worker::Lock`'s
  stack discipline, and what the pump already does minus the handover.
- **Between turns the task awaits.** No `block_on`, no parked thread. The
  thread's runtime drives whatever else is ready — another request, another
  cell, an op completion.
- `block_on` is called **once per thread, at startup**, to drive the
  `LocalSet` for the thread's life.
- SQLite stays on `spawn_blocking`. It is genuinely synchronous and that is
  the one exception.

Consequences:

- **No thread per cell.** A thousand cells become a thousand isolates with
  no threads of their own, served by a runtime sized to the cores. This attacks the
  standing density debt directly — though only the thread part: the tenk
  decomposition put ~3.7 MB/cell in the workerd isolate plus actor SQLite,
  common to both replicators, so the isolate memory does not move.
- **One mechanism for cells and stateless workers.** Both become tasks
  whose turns borrow an isolate. Today they are two loops with different
  blocking behaviour.
- **Ingress can collapse into it.** With the request's execution already a
  task on a thread that owns the isolate, per-thread accept
  (`SO_REUSEPORT`, which load-balances on Linux) puts accept, parse,
  execute, and reply on one thread with no handoff — the 9% the toy
  measured, plus the wakeups.

## Proven end to end (2026-08-05)

A second toy models the whole shape — stateless workers and cells sharing
one multi-threaded runtime, with an IoContext — and asserts the properties
rather than reporting them. 5 isolates, 4 runtime threads, 90 requests:

```
P1 isolate released while suspended: 58 of 60 requests saw another thread
   use their isolate mid-await
P2 IoContext isolation: every request's waitUntil work was its own
P3 cell serialization: no cell served two requests at once
P4 no blocking: peak 90 requests in flight on 4 runtime threads
   worker isolate 0: entered from 3 threads   cell-1: entered from 4 threads
```

P1 is the W2 fix at the architectural level; P4 with P3 is the prize — 90
concurrent requests on 4 threads where celld today would want a thread per
cell plus a worker pool.

Two findings that change the design as written above.

**Our `IoContext` must be `Send`; workerd's is not.** workerd pins a context
to its creating thread (`KJ_REQUIRE(threadId == getThreadId(), "IoContext
cannot switch threads")`) because KJ's event loop is per-thread, and lets the
isolate migrate instead. tokio steals work between workers, so a suspended
request resumes on whatever thread is free and its context travels with it.
This costs nothing: the context is host-side data plus `v8::Global` handles,
which are not tied to a thread the way `Local`s are to a scope. It does mean
`Rc` anywhere in per-request state fails to compile, which is how the
constraint announces itself.

**The isolate lock does not give the DO contract.** The isolate is released
at every await, so two requests to one cell would interleave inside it. A
cell needs a second lock held *across* awaits — which is exactly workerd's
input gate (`io/io-gate.h:6`), arrived at from the other direction. The
distinction to keep: the isolate lock is per turn, the cell gate is per
request.

The `CURRENT` thread-local remains correct under task migration, because a
turn is a synchronous span: no await occurs between installing the context
and restoring it, so no other task can observe it. That is the same reason
workerd's `threadLocalRequest` is safe.

## Which runtime shape, and the constraint that decides it

workerd is N single-threaded event loops, one per thread, sharing isolates
through a FIFO async lock — `AsyncWaiter` captures
`kj::getCurrentThreadExecutor()` and the waiter list is a `lockExclusive()`
mutex, so the handoff is explicitly cross-thread. The open-source server
runs N=1. In tokio terms that is N current-thread runtimes with a
`LocalSet` each, not one work-stealing runtime.

Both shapes were built into the toy and hold all four properties. With no
sleeps, so scheduling overhead is what is measured:

| threads | A: one work-stealing runtime | B: N per-thread runtimes |
|---------|------------------------------|--------------------------|
| 1 | 2,911 | 2,720 |
| 2 | 4,444 | 4,111 |
| 4 | 5,954 | 5,661 |
| 8 | 7,991 | 7,011 |

A is about 10% faster throughout, which was not the expected result. The
detail that explains it: at 1, 2 and 4 threads mode B recorded **zero**
cross-thread isolate entries — request-to-thread and request-to-isolate
indices aliased, giving accidental perfect affinity — and it was still
slower. So cross-thread entry is not the cost; the extra mpsc hop into each
thread's `LocalSet` is.

**The real limit was neither.** Both plateaued at ~2.7x on 8 threads, and
that was contention on eight isolate mutexes, not the runtime:

| isolates | 1 thread | 8 threads | scaling |
|----------|----------|-----------|---------|
| 8 | 2,939 | 8,144 | 2.8x |
| 64 | 2,984 | 20,465 | **6.9x** |

Same code, same threads, more isolates. 6.9x on eight cores is about as
linear as hardware allows, and the earlier 2.7x would have been blamed on
the runtime model by anyone who did not vary the isolate count.

Two consequences. **Provision isolates generously**: cells get one each by
construction, but a stateless pool sized to the core count recreates
exactly the eight-isolate contention measured here, so stateless isolates
should outnumber threads. And **the runtime shape is a second-order
choice** — pick A for work-stealing and simplicity unless a real ingress
measurement says otherwise. celld's own finding that twelve tokio threads
served fewer requests than one came from the HTTP path this toy does not
model, and remains unexplained; it is not evidence against A by itself.

### Work-stealing cannot be turned off (checked, tokio 1.4x)

Asked directly: can the multi-threaded runtime be made to not steal? No.
`Builder` exposes no such switch, and stealing is structural to that
scheduler rather than a policy on top of it. The three things that look
adjacent are not it:

- `disable_lifo_slot()` — unstable, and it removes the slot that keeps a
  woken task on the worker that woke it. It makes locality *worse*.
- `global_queue_interval` / `event_interval` — how often a worker checks
  the global queue and the reactor, not whether it raids its peers.
- `worker_threads(1)` — one worker has nobody to steal from, so this is
  shape B wearing the multi-thread API.

So "N threads, no stealing" has exactly one spelling: N runtimes of one
thread each, `new_current_thread()` or `worker_threads(1)`. That is the
shape already chosen, which means the preference costs nothing to hold —
but it is a property of the runtime we build, not a flag we set.

### The numbers above were measuring context construction

Corrected after the fact. Every turn in the first toy created a fresh
`v8::Context` and compiled its script from source, so the throughput
reported was mostly V8 setup: reusing one context per isolate — what celld
and workerd both do, the context living on `Worker::Impl` rather than on
the request — moved a single thread from **2,984 to 74,212 req/s**, about
25x. The relative A-vs-B comparison survives, since both paid the same
cost, but the absolute figures and the "6.9x scaling" claim were measuring
`v8::Context::New`, not the architecture.

### V8 handles cannot be created *or dropped* without the isolate lock

The finding that decides the shape, and it arrived as a V8 crash:

```
# Fatal error
# Check failed: node->IsInUse().
```

`v8::Global` is `!Send` (two raw `NonNull`s, no `Send` impl), so
per-request state holding handles — a `waitUntil` promise, the handler's
own promise — is `!Send` by default. Asserting `Send` on a wrapper makes it
compile and then corrupts V8's global-handle table: the toy's `IoContext`
dropped its handles on whichever thread finished the request, holding no
isolate lock, and V8 aborted the process.

This is why workerd has `DeleteQueue` (`io/io-own.h:71`), a
`MutexGuarded` cross-thread queue drained at the top of every
`runInContextScope`. `IoOwn<T>` is "safe to destroy from any thread"
*because* the destruction is deferred to the next time someone holds the
lock. It is not incidental plumbing; it is the mechanism that makes
per-request state safe to own from a task that migrates.

So the options are narrower than the throughput table suggests:

1. **Isolate affinity** — each isolate belongs to one thread, requests route
   to the owning thread, handles never cross. No `unsafe`, no delete queue.
   Closest to what celld does today, minus the blocking.
2. **Migration plus a delete queue** — workerd's answer, and it requires
   building the queue and routing every handle drop through it.

The ~10% throughput edge measured for shape A is not worth the second
option on its own. Affinity should be the default, and migration adopted
only if a fleet measurement shows work-stealing matters — at which point
the delete queue is a prerequisite, not a follow-up.

One trap in shape B worth recording if it is ever revisited: a `LocalSet`
drops pending tasks when `block_on` returns, so shutdown must drain the
spawned handles explicitly. It surfaces as "not every request finished",
which is a data-loss shape, not a crash.

## Why workerd migrates isolates, and why celld need not

Migration is not a load-balancing choice; it is forced, and workerd says so
(`io/io-context.h:216`):

> I/O objects are strongly tied to the KJ event loop, and thus must live on a
> single thread. The JS isolate, however, can move between threads, bringing
> all garbage-collected heap objects with it.

The chain: KJ's I/O objects are thread-bound, so a request's `IoContext`
cannot move, so a request is stuck on whichever thread accepted it. That
request needs one specific isolate — an isolate belongs to exactly one
customer and has exactly one context, and a customer may own many isolates —
which may be entered by another thread at that moment. **The request cannot
go to the isolate, so the isolate comes to the request.** Requests are
sticky; a thread therefore serves many customers, and any thread may need
any isolate.

celld has the option workerd lacks. tokio's reactor is not per-thread, so a
request's I/O is not bound to the thread it arrived on: we can move the
*request* to the thread that owns the isolate rather than moving the isolate
to the request. Same reconciliation, opposite direction — and it is the
direction that needs no `DeleteQueue` and no `unsafe` handle crossing,
because handles never leave their isolate's thread.

That also settles the cell case, which looked like the hard one. Cells are
many isolates over few threads, workerd's shape — but a cell serves one
request at a time by the DO contract, so it can never use more than one
thread's worth of CPU. Pinning a cell to a thread costs it nothing, and a
request for that cell is routed there. The only residual risk is hot cells
clustering on one thread, which is an assignment problem (reassign an idle
cell) rather than a reason to migrate live ones.

The condition that would flip this: celld becoming multi-tenant, with many
customer scripts per node and unpredictable per-tenant load. Then the
workerd calculus applies and the delete queue becomes worth building.

## What must not break

- **The DO contract.** A cell serves one request at a time, which the
  isolate lock alone does not provide (it is released at every await). The
  cell needs a gate held across awaits — workerd's input gate. Proven as P3.
- **The output gate.** Held writes pin their request for RPO=0. Per-request
  state already lives on `IoContext`; the capture stack is the piece still
  thread-scoped, and it moves as part of this.
- **Cancellation and budgets**, which become per-task rather than per-loop.

## Order

The stateless pump ships and is measured first — it is already written and
its fleet numbers are the evidence for going further. Then the pump's
`block_on` becomes a `LocalSet` task, which is contained now that
per-request state lives on `IoContext`. Cells adopt the same loop last,
because that is where the DO contract, the output gate, and the alarm path
all meet, and it deserves its own design rather than riding on this one.
