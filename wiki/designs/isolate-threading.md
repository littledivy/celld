# Isolate threading: how stateless workers and cells run

This is the authoritative page for how JS execution is threaded in celld.
It collapses `stateless-worker-concurrency.md`, `stateless-workers-at-scale.md`
and `stateless-workers-and-cells.md`, and the runtime half of
`no-blocking-io.md`. Where those disagree with this page, this page wins.

**The design is D1: one multi-threaded tokio runtime, isolates reached by
`v8::Locker`.** D2 — an accept thread with isolate threads and connection
handoff — was built, benchmarked against D1, and dropped. It is described
among the rejected designs below, because the reasoning that produced it
still explains why D1 is shaped the way it is.

## The two constraints, and which one we removed

**rusty_v8 exposes no `v8::Locker`.** workerd's `jsg::Lock` is exactly two
members (`jsg/jsg.h:3239`):

```
  v8::Locker locker;
  v8::Isolate::Scope isolateScope;
```

`Locker` is V8's cross-thread isolate lock. Verified in V8's own source:
`Locker::Initialize` takes `thread_manager()->Lock()` and calls
`RestoreThread()` (`v8threads.cc:46`), which reaches `InitThread`
(`:124`) and so `isolate_->stack_guard()->InitThread(lock)` (`:89`), plus
`RestoreStackGuard` (`:138`). **`Locker` is what installs a thread's
per-isolate stack-guard state.**

Stock rusty_v8 binds only `enter()`/`exit()` — the `Isolate::Scope` half.
An isolate entered on a foreign thread therefore keeps the creating
thread's stack limit, and V8 reports the resulting false overflow as an
exception object that stringifies to empty. That is precisely what a
pooled-isolate toy produced on Linux, and it is why every design that
predates the `Locker` work is contorted around isolates being immovable.

**This constraint has since been removed** by adding `Locker` to rusty_v8
(denoland/rusty_v8#2044). It is recorded here because it is the reason the
rejected designs look the way they do, and because the failure mode — a
thrown exception with an empty message — is worth recognising if a build
ever runs against a rusty_v8 without it.

**tokio has no thread affinity.** A task cannot be directed to a chosen
worker; work-stealing is structural and cannot be switched off. `Builder`
has no such option — `disable_lifo_slot` removes the slot that keeps a
woken task on its waker's worker (making locality worse),
`global_queue_interval` and `event_interval` tune polling, and
`worker_threads(1)` merely leaves nobody to steal from.

Together they said: **you cannot move an isolate to the work, and you
cannot direct work to a thread.** Every rejected design below is an answer
to that sentence. `Locker` deletes the first half, and with it the need for
any of them — which is the whole reason D1 is so much smaller. tokio's lack
of affinity remains true and simply stops mattering, because nothing needs
a particular thread any more.

## What a turn needs

**Interchangeable.** Any isolate can serve it, because every isolate runs
the same script. A stateless request's first turn.

**Addressed.** Exactly one isolate can serve it, because the JS state is
there. A cell turn — the cell's JS object lives in one isolate. Also, in
principle, any resumption after an await, because the promise lives in the
isolate that created it.

A `v8::Context` does not soften this. A context is allocated in an
isolate's heap and `Global<Context>` is isolate-bound, so a context is
exactly as pinned as its isolate. Contexts buy isolation *between cells
within* an isolate, not mobility across threads.

## D1: one runtime, isolates reached by Locker

A turn is addressed to an *isolate*, and any worker can enter it, because
`v8::Locker` installs the entering thread's per-isolate state. Nothing is
bound to a thread, so the sentence that generates every constraint above
loses its first half and most of the machinery disappears with it: no
accept thread, no connection handoff, no connection placement, no cell
forward, no per-thread affinity to arrange. Work-stealing balances.

**Affinity and occupancy are different, and conflating them is the easy
mistake.** A request runs its first turn on some isolate and its promise
then lives in that heap, so every later turn must come back — affinity is
per request and fixed at the first turn. But the isolate is *released*
across an await, exactly as workerd releases its lock in `awaitIo`, so
occupancy is per turn. An isolate holding a thousand suspended requests
and running no JS is idle and should be given work.

Two numbers follow, and they answer different questions:

- **turns** — JS running right now. CPU. This is what placement balances.
- **requests** — affiliated requests, running or suspended, each pinning a
  promise and its closures in that isolate's heap. Memory. This is what
  admission and shedding care about.

**The blocking lock must be gated.** `SharedIsolate::lock()` blocks until
the holder releases, and blocking a tokio worker is the one thing this
codebase refuses to do. An async permit is taken first, so the blocking
lock is always uncontended.

**Isolates grow and shrink with demand**, with no relation to thread
count. An idle node holds none.

## What D1 depends on

`v8::Locker` in rusty_v8: `SharedIsolate` (`Send + Sync`) built by
`OwnedIsolate::into_shared()`, and `lock()` returning a guard that derefs
to `Isolate` so the existing scope APIs work unchanged from any thread.
The hard part is not the binding but deferred handle drop — Rust drops
`Global<T>` at arbitrary points and an unlocked drop corrupts the handle
table — which the patch solves with a deferred queue drained on the next
`lock()`, the same job workerd's `DeleteQueue` does.

Its documented limitations do not bind on celld, which uses none of them:
`v8::Weak` is unsupported on shared isolates, snapshot-creator isolates
cannot be shared, cppgc is unsupported, and cloning a `Global` requires
holding the lock.

Tracked as denoland/rusty_v8#2044. Until it is released, celld builds
against a local checkout.

## Designs considered and rejected

**D2 — an accept thread, isolate threads, and connection handoff.** Built
in full and benchmarked head to head against D1 with everything else held
identical. One accept thread owning the only listener and holding no
isolate, plus isolate threads each running a `current_thread` runtime with
one pinned isolate; connections handed off once via `into_std`/`from_std`.
Its appeal was that it needed no `Locker`, and that a request never left
its thread even across awaits, so only cells needed a forward.

Dropped because D1 is both simpler and faster. Local A/B, three repeats,
four isolates: D1 averaged **169,242 rps** against D2's **159,867**, about
6% ahead with tighter variance (0.4% against 1.9%) and using one fewer
thread. Everything D2 carries — the accept thread, the handoff, connection
placement, the cell forward, a lease that lasts a whole session — exists
only to work around not being able to reach a thread, which is precisely
what `Locker` removes. A symptom worth recording: wiring D2's lease
release produced a type-alias cycle, because the handoff message must
carry a handle to the slot that owns the channel. D1 had no equivalent
knot.

The benchmark did not exercise awaits, cells, or real lock contention, so
the 6% is provisional — but the simplicity argument does not depend on it.

**Isolates in tokio worker thread-locals, turns run inline.** Fastest on
paper and the shape most people reach for. Fatal: there is **no delivery
mechanism at all** for addressed turns, because tokio cannot poll a task on
a chosen worker, so cells are unimplementable. Also forces isolate count to
equal worker count, and defeats laziness — work-stealing sprays requests
across every pre-spawned worker, so a node at two requests a second still
materialises every isolate within a minute.

**A pooled isolate migrating between threads via `enter()`/`exit()`.**
Tested. Unsound without `Locker`: creating the pool on the main thread and
entering on a worker throws an empty exception, and even with the pool
built on a worker it stayed nondeterministic — four isolates threw where
sixteen served. Performance was a wash, so the risk bought nothing.

**A multi-threaded I/O runtime submitting every turn to dedicated isolate
threads.** Works, and measured competitive. Rejected as inelegant: two
thread pools and a channel on every request, including hello-world, to
work around an affinity problem that `Locker` removes outright.

**N `current_thread` runtimes with per-thread `SO_REUSEPORT`, one isolate
each, fixed N.** Very nearly D2, and attractive: N independent epolls, no
handoff at all. Rejected because isolate count is then pinned to thread
count with no way to grow or shrink. Retirement is also hostile — closing a
socket in a `SO_REUSEPORT` group resets the connections the kernel already
hashed into its accept queue — and the kernel's placement cannot be
corrected afterwards.

**The same with dynamic N, growing listeners under load.** Rejected for two
reasons. It breaks deterministic cell placement: `hash(cell) % N` becomes
consistent hashing plus live migration inside a single process. And a new
thread cannot serve the load that prompted it, since cells already resident
elsewhere cannot move to it.

**workerd's own model — requests pinned to threads, isolates migrating to
them.** Not available: it is `Locker`, which is D1.

## What this does to the cost of a resident cell

Cells stop owning an isolate and a thread; they own a `v8::Context`
inside a shared isolate. That reaches two things
[cell-memory-optimization](../engine/cell-memory-optimization.md) records
as settled: the 1,188 KB "bare V8 isolate + context" row it calls
immovable (only the context half stays per-cell now), and the 1,000 OS
threads per node it lists as untouched.

**The measurement that matters is the split between "isolate" and
"context" in that 1,188 KB**, which has never been separated. Everything
about the new ceiling follows from it, and the page's conclusion — that
this is headroom work and the 4 MB nameplate does not move — was written
when the isolate was per-cell and should be re-derived rather than
assumed.

The consequence is not only cheaper eviction. Hibernating a cell today
tears down an isolate and a thread; here it drops a context, and waking
instantiates one against an already-compiled script. Once the resident
cost falls that far, the useful question stops being "how few bytes per
resident cell" and becomes "how many cells can stay resident at all" —
which is the figure the deferred node-level heap budget will need.

## What celld-logic owns

Mechanism stays in the shell; these are decisions and belong in the pure
core, testable under DST:

- **admission** — `worker::may_admit`, refusing on `WorkerFull` and
  `NodePressured`, with in-flight counted per isolate;
- **placement of a connection onto an isolate**, and whether to grow —
  one predicate over observed load, returning an existing isolate or a
  request to grow;
- **which isolate to retire**, and therefore which cells must migrate;
- **placement of a cell onto an isolate**, the same predicate that would
  later place a tenant;
- **shedding** — an isolate is a resource with an RSS share, so pressure
  can name which isolate to shed from rather than treating the node as one
  pool.

## Measured facts this design rests on

- **V8 is 5-7% of a hello-world request.** Removing JS entirely moved a
  4-thread server from 92,968 to 99,652 rps. The rest is the kernel network
  path. This is why per-thread accept matters more than isolate pinning:
  pinning parallelises the 6%.
- **Throughput does not distinguish these shapes.** Three ingress shapes
  measured within 5-7% run-to-run noise of each other on a 4-core node.
  An earlier single-run ranking was reading that noise. The architecture
  was chosen on simplicity and expressiveness; that it must not be *slow*
  is a validation item, not a selection criterion.
- **An isolate costs about 1.3 MB** and scales linearly (16.1/20.0/36.3/
  96.8 MB at 1/4/16/64). That script is a single function, so this is a
  floor; re-measure against the real API surface before sizing anything.
  `ScriptCompiler::CachedData` should be used so isolates after the first
  deserialise compiled code rather than re-parsing.
- **workerd as shipped is single-threaded.** Every `kj::Thread` in
  non-test code is the inspector or a dev fallback service,
  `server.c++:5041` says so outright, and there is no `fork()` or
  `SO_REUSEPORT`. `Script` privately owns one `Isolate` and
  `makeWorkerImpl` mints one of each per configured service. Its
  cross-thread locking machinery serves Cloudflare's closed edge runtime,
  so workerd's threading is a design to learn from, not a validated
  baseline.

## Converting the shell: what is done and what remains

**Done.** `WorkerIsolate` holds a `SharedIsolate`; all eleven access sites
take its `Locker`. Handles are borrowed rather than cloned at each site,
which removed a `Global` clone and its deferred drop per call. celld
builds, serves JS, and passes its unit tests. `celld_logic::isolate`
carries `admit`, `place`, `place_cell`, `shed_from` and `retire`, and
`admit` is wired.

**Remains: delete the pump.** The step-by-step plan, with the hazards
found by reading the code rather than guessed at, is in
[deleting-the-pump.md](deleting-the-pump.md). `pump_stateless` owns `region: JoinSet`,
`idmap: HashMap` and `inflight: Vec<InFlight>` as thread locals, and
`turn()` borrows all three. There is no pump thread under D1, and the
replacement is smaller than the thing it replaces:

- **`region` and `idmap` disappear.** They exist to multiplex every
  request's ops onto one thread. Under D1 a request awaits its own ops
  directly on tokio, with no isolate held, so there is nothing to
  demultiplex.
- **`InFlight` becomes request-local** instead of an entry in a per-thread
  vector.
- **`turn()` splits into two**, exactly as toy4 modelled: `begin` runs the
  handler and returns the response promise plus the ops it started;
  `deliver` re-enters the isolate with one completion, drains microtasks,
  and reports whether the promise has settled.
- **`fetch_worker_pool` becomes the request loop**: `admit`, place,
  affiliate, `begin`, then await-and-`deliver` until settled, then
  release. The gate is taken per turn and never held across an await.
- **The worker threads and the jobs channel go away** with the pump.

toy4 was the rehearsal for this, and it demonstrated the property that
matters: 12,905 rps with four isolates and a 1ms delay per request, where
holding the isolate across the await would cap it at 4,000. The prototype
is deleted — the engine does this now — and it is in the history at
`b8a1eab0` if the model is ever worth re-reading.

The shipped engine shows the same property and is what to measure against
now: 64 concurrent requests to a *single* cell whose handler sleeps 50ms
run at 1,206 rps. Serialised they would manage 20.

## What must be proven before this ships

1. **Linear scaling across isolates on the fleet**, with a named
   saturated resource at the knee. The current ingress caps at one core —
   `main.rs:5036` is a single `select!` loop owning the listener and every
   connection in one `FuturesUnordered`, measured at 84% of a core while
   four JS workers idled at 34% — so this is the change that makes the
   criterion reachable at all.
2. **The W2 collapse gone**: a slow client must not stall unrelated
   requests.
3. **Cell turn latency under load.** The handoff measured in the toys
   carried no cell state, and a cell turn also touches SQLite.
4. **Memory per isolate with many resident cells**, against the
   thread-per-cell baseline it replaces.
5. **Lock contention under handlers that actually await**, and under cell
   traffic. The A/B that chose this design ran a trivial script with no
   awaits and no cells, so D1's async gate is the untested part.
