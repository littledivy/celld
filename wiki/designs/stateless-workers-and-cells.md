> Superseded by [isolate-threading.md](isolate-threading.md), which
> collapses these notes. Kept for the measurements and the reasoning that
> produced the decision.

# Stateless workers and cells on pinned isolates

The runtime shape is settled: one multi-threaded tokio runtime, isolates
pinned to threads. This is how stateless workers and cells sit on it.

## The constraint that decides everything

Two facts, both measured rather than assumed, and neither negotiable.

**rusty_v8 has no `v8::Locker`.** workerd's `jsg::Lock` is exactly two
members (`jsg/jsg.h:3239`):

```
  v8::Locker locker;
  v8::Isolate::Scope isolateScope;
```

`Locker` is V8's cross-thread isolate lock. It registers the calling thread
with V8's thread manager and installs that thread's per-isolate state,
including the stack limit. rusty_v8 exposes only `enter()`/`exit()` — the
`Isolate::Scope` half. Entering on a foreign thread therefore leaves the
creating thread's stack limit in place, and V8 reports a stack overflow as
an exception object that stringifies to empty. That is the failure toy2's
decoupled mode produced on Linux, and it is why isolates cannot migrate.

**tokio has no thread affinity.** A task cannot be directed to a chosen
worker. Work-stealing is structural, not a policy that can be switched off.

Together these invert workerd's design for us. workerd pins the *request*
to a thread and moves the *isolate* to it under a `Locker`. We cannot move
the isolate, so we must move the work: isolates sit still and turns are
delivered to them.

That describes workerd's locking machinery, not the binary people run.
**workerd as shipped is single-threaded.** Every `kj::Thread` in non-test
code is the inspector or a dev fallback service, `server.c++:5041` states
"we are single-threaded here" outright, and there is no `fork()` or
`SO_REUSEPORT`. One thread runs all JS and all I/O for every tenant.
`Script` privately owns one `Isolate` (`worker.h:309`) and
`Server::makeWorkerImpl` mints exactly one of each per configured service,
so a tenant is one isolate. The only parallelism in the process is V8's
own background pool, which `defaultPlatform(0)` sizes to the core count
for GC and optimizing compilation.

So `takeAsyncLockWithoutRequest` — the FIFO of "threads interested in
locking this isolate" — is inert in this repo. It exists for Cloudflare's
edge runtime, which is multi-threaded and is not open source. Two things
follow. Nothing about workerd's shape has been validated at N threads in
public, so it is a design to learn from rather than a baseline to match.
And a stock workerd on a 32-core box serves roughly one core of JS and
I/O, which is the gap celld is built to close.

## What a turn needs

A turn is either interchangeable or addressed, and that distinction is the
whole design.

**Interchangeable.** Any isolate can serve it, because every isolate runs
the same script. This is a stateless request's first turn, and only its
first turn. It can run inline on whatever worker is already polling.

**Addressed.** Exactly one isolate can serve it, because the JS state is
there. A cell turn is addressed: the cell's JS object lives in one
isolate and nowhere else.

A resumption after an await is addressed in principle — the promise lives
in the isolate that created it — but this design never has to arrange for
it. A `current_thread` runtime polls its tasks on one thread, so the
request is already where its isolate is. The requirement is satisfied
structurally rather than by a mechanism, which is why only cells need a
forward.

A context does not soften this. A `v8::Context` is allocated in an
isolate's heap and a `Global<Context>` is isolate-bound, so a context is
precisely as pinned as its isolate. Contexts buy isolation *between cells
within* an isolate, not mobility across threads.

## The shape

**One thread class, and only one.** N threads. Each owns a `current_thread`
tokio runtime, its own `SO_REUSEPORT` listener on the shared port, one V8
isolate, and the cells placed on it. A request is accepted, parsed, run and
answered on a single thread. There is no second thread pool and no I/O
runtime behind the isolates.

**Stateless requests never leave their thread — including across awaits.**
This is the property that removes almost all message passing. A
`current_thread` runtime polls its tasks on exactly one thread, so a
request that awaits an outbound fetch resumes on the same thread, in the
same isolate, holding the same promise. Affinity is not arranged; it is
structural. An earlier draft of this design had such resumptions submitted
through a channel, which was only necessary because a work-stealing
runtime could move the task.

**Cells are placed on a thread and reached by one forward.** A cell's JS
object lives in exactly one isolate, and a connection lands on whichever
thread the kernel chose, so the two coincide once in N. The remaining case
forwards the request to the owning thread. That forward already exists:
today every cell request is handed to that cell's dedicated OS thread
through `do_call_rx`, with `runtime.rs:579` spawning a thread per resident
cell — 1,000-1,200 threads per node in the tenk run. This design keeps the
forward and deletes the threads, so it is strictly cheaper than the status
quo rather than a new cost.

The forward is also not a reason to prefer another shape, because every
shape pays it. Submitting a cell turn to an isolate thread is the same hop
under another name. It can only be removed by steering the *connection*
rather than the request — per-thread listeners on distinct ports, with
placement-aware peers dialling the owning thread directly. That works for
intra-cluster traffic, since the routing layer already knows which node
owns a cell and would only need to learn a thread. It is additive, and it
is not needed now.

**One epoll per thread.** tokio's multi-threaded runtime builds a single
I/O driver per runtime (`driver.rs:48` calls `create_io_stack` once) and
its workers take turns driving it: whichever worker is about to park blocks
in `epoll_wait` while the others park on a condvar. Readiness for every
connection therefore funnels through one thread at a time. N
`current_thread` runtimes give N independent epoll instances instead.
Since roughly 94% of a request is kernel and network work, that is the
parallelism worth having.

**Isolates never move, and nothing is shared across threads.** An isolate
is created on its own thread and destroyed there, so no V8 handle crosses a
thread boundary and no `unsafe impl Send` appears anywhere in the design.

## What the measurements did and did not decide

Three shapes were built in toy2 and measured on n8 (4 cores, four remote
generators): per-thread `SO_REUSEPORT`, isolates inline in a multi-threaded
runtime's thread-locals, and turns submitted to dedicated isolate threads.
Three repeats each at four threads:

| shape | rep1 | rep2 | rep3 | mean |
|-------|--------|--------|--------|--------|
| reuseport | 86,809 | 89,540 | 93,114 | 89,821 |
| inline, multi-threaded | 92,420 | 91,298 | 87,795 | 90,504 |
| submitted | 86,913 | 82,312 | 86,769 | 85,331 |

Run-to-run spread within one configuration is 5-7%, which is wider than
the gaps between configurations. **Throughput does not distinguish these
shapes**, and an earlier single-run table that appeared to rank them was
reading noise — a 217ms p99 attributed to one shape reappeared under
another on a later repeat. The architecture was therefore chosen on
simplicity and on which cases it can express at all, not on speed. That it
must not be *slow* remains true, and is item 1 below.

The cost of a hop is small in any case. With JS removed entirely the same
server goes from 92,968 to 99,652 rps at four threads, so **V8 is 5-7% of
a request** and the kernel network path is the rest. This is also why
per-thread accept matters more than isolate pinning: pinning parallelises
the 6%, per-thread accept parallelises the 94%.

## N is fixed at startup, and that is the point

The tempting move is to start with one thread and add more under load, so
an idle node runs one isolate. It does not survive contact with cells.

**A dynamic N breaks deterministic cell placement.** With N fixed,
placement is `hash(cell) % N`: pure, stable for the life of the process,
and testable under DST. Make N dynamic and it becomes consistent hashing
plus live migration — a distributed-systems problem re-implemented inside
a single process, complete with a rebalancer and a window in which a cell
exists in two places.

**And a new thread cannot help the load that prompted it.** If the demand
comes from cells already resident on thread 1, adding thread 2 leaves them
exactly where they were. Cells cannot move: the isolate is pinned and the
JS state cannot migrate. Relocating one means deactivating and
reactivating it, which is the node-migration path run for a purely local
reason and at the cost of its in-memory state.

So **N is chosen at startup**, defaulting to the core count, and exposed as
a configuration knob. Listeners never leave the `SO_REUSEPORT` group,
which also avoids the retirement hazard: closing a socket in the group
resets the connections the kernel has already hashed into its accept
queue.

The idle-node cost is then a configuration decision rather than a runtime
mechanism. A small node runs `N=2`; an idle large node that cares sets
`N=4`. That is one integer instead of a control loop. The waste is bounded
in any case, because isolate count tracks core count and core count tracks
node size, so the ratio stays roughly constant on a box already
provisioned for its cores.

## Keeping multi-tenancy open without building it

celld is single-tenant and should stay that way for now, but the shape
must not foreclose the other thing. One discipline does it, and it costs
nothing today.

**Address an isolate by identity, never as "wherever I happen to be."**
Code that says *run on this thread's isolate* makes multi-tenancy a
rewrite. Code that says *run this turn on isolate X*, where X is merely
local today, makes it a placement policy. `submit(isolate, turn)` already
has this shape; the rule is to never add a shortcut around it.

The corollary: **isolate-to-thread is many-to-one, not one-to-one**, even
while N happens to equal the thread count. Multi-tenancy then becomes
"more isolates per thread", which is the same problem cells already pose —
many addressed entities partitioned across isolates. One mechanism, three
uses.

The real risk pinning carries into a multi-tenant future is load
imbalance: hot tenants stranded on one thread while others idle, with no
way to move an isolate. This is exactly why workerd lets isolates float —
it cannot predict which tenants are hot. The mitigation is unusually
cheap here, though: rusty_v8's missing `Locker` is a missing binding, not
a limit of V8, and the binding lives in a repo we control. If mobility
ever becomes necessary, exposing `v8::Locker` is bounded work rather than
a research problem. Pinning is safe to commit to on that basis.

## What an isolate costs

Measured on n8 with toy2, whose script is a single function — so this is
the floor, not the figure for a real script carrying the API surface:

| isolates | RSS | time to listen |
|----------|---------|----------------|
| 1 | 16.1 MB | 38 ms |
| 4 | 20.0 MB | 34 ms |
| 16 | 36.3 MB | 33 ms |
| 64 | 96.8 MB | 93 ms |

About 1.3 MB per isolate, dead linear across all three intervals, and
time-to-listen flat until 64. Re-measure against the real script before
sizing anything: the API surface is the part not represented here.

`ScriptCompiler::CachedData` should still be used so that every isolate
after the first deserialises compiled code rather than re-parsing it,
which is most of the 93 ms measured at 64. That matters for startup time
at large N, not for steady state.

## What celld-logic owns

The decisions stay in the pure core, and the shell keeps only mechanism:

- **admission** — `worker::may_admit` already refuses on `WorkerFull` and
  `NodePressured`; in-flight is now per isolate rather than per thread;
- **placement of a cell onto an isolate** — which isolate hosts a cell, so
  the choice is testable under DST rather than hidden in a hash, and the
  same predicate places a tenant later;
- **shedding** — an isolate is a resource with an RSS share, so pressure
  can name which isolate to shed from instead of treating the node as one
  pool.

## What must be proven before this ships

1. Linear scaling across isolate threads on the fleet, with a named
   saturated resource at the knee. The current ingress caps at one core
   (`main.rs:5036`), so this is the change that makes the criterion
   reachable at all.
2. The W2 collapse gone: a slow client must not stall unrelated requests
   once turns are submitted rather than owning a thread.
3. Cell turn latency under load — the submission hop measured here carried
   no cell state, and a cell turn also touches SQLite.
4. Memory per isolate with many resident cells, against the thread-per-cell
   baseline it replaces.