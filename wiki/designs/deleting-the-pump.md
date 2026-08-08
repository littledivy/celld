# Deleting the pump

> **Status: DONE (2026-08-07).** Steps 1-7 landed first; step 8 landed at
> `3a9f4248` and cells run on the turn model on the isolates stateless
> requests use. Step 6 of step 8 — re-enabling the in-isolate fast path —
> is deliberately **not** done and should not be; see "The in-isolate fast
> path is not an optimisation".
>
> **Four bugs were found after it landed, all by measurement and none by
> reading**, which is the part of this page worth keeping. The input gate
> was consulted before the turn instead of inside it (`35dafb70`); a failed
> critical section handed its queue to the reset cell rather than refusing
> it (`d4596ea0`); an RPC stub op never passed the gate at all, so
> `blockConcurrencyWhile` excluded everything except calls on stubs the
> actor had handed out (`ff317b9c`); and delivery in send order, which the
> job channel had been holding, was silently lost with the channel
> (`53edf834`). Three of the four were invisible on an idle machine and
> obvious under repetition.
>
> The plan below is kept as written, with outcomes recorded against each
> step. What it got wrong is marked where it was wrong rather than edited
> out — step 3 in particular was built on a false premise and has since
> been reversed.

The implementation plan for the last piece of D1
(`isolate-threading.md`). Everything else has landed: `WorkerIsolate`
holds a `SharedIsolate`, `celld_logic::isolate` decides placement and
lifecycle, and `crates/celld/pool.rs` owns the isolates and counters.

What remains is the request path. Today it belongs to a pump thread; it
has to belong to the requests.

## The shape it becomes

This is `runtime.rs::drive`, and it is worth keeping it readable as its own
specification — if the loop stops looking like this, something has been put
in the wrong place:

```rust
let slot = pool.admit(shedding)?;           // celld-logic, one snapshot
let _affiliation = slot.affiliate();        // held while suspended too

let entry = { let turn = slot.enter().await;    // gate, then Locker
              turn.turn_begin(job) };           // → in flight + ops started

while !entry.finished() {
    match wake(&mut ops, &entry, budget).await {   // nothing held at all
        Wake::Op(op, result) => { let turn = slot.enter().await;
                                  turn.turn_deliver(&mut entry, op, result) }
        Wake::Cancelled      => { let turn = slot.enter().await;
                                  turn.turn_cancel(&mut entry) }
        Wake::Expired        => { entry.time_out(budget); break }
        Wake::Idle           => { entry.stuck(); break }
    }
}
```

**`wake` is the only place a request waits**, and it holds no isolate while
it does. Everything else either holds the isolate for one turn or is
arithmetic. That is the whole of D1's claim expressed as control flow: an
awaiting handler occupies memory and nothing else.

The four wakes are the complete set of things that can move a suspended
request — its own op finishing, its client hanging up, its budget running
out, or nothing at all. `Wake::Idle` is not a defensive branch: a handler
can await a promise only some *other* request could resolve, which the pump
concealed by settling every entry on every turn.

The pump is not ported. Its job is redistributed to the requests, and
most of its machinery has no counterpart.

## What disappears, and why

**`region: JoinSet` and `idmap: HashMap<task::Id, u64>`.** They exist to
multiplex every request's ops onto one thread and attribute completions
back. A request that awaits its own ops needs neither.

**`inflight: Vec<InFlight>`.** Becomes one `InFlight` owned by the
request. `finished()` and the `retain` sweep go with it.

**`arrived: Notify` and the jobs channel.** There is no queue to be
notified about. `WorkerPool` goes entirely.

**The budget sweep.** A `tokio::time::timeout` around the request's own
loop replaces scanning every entry for an expired deadline.

**`pump_stateless`, and the worker threads that ran it.**

## Cells share an isolate, and each gets its own context

Decided (ry): cells sharing an isolate is enough isolation, and per-cell
contexts are how it is expressed. `js.rs:3` still says "One isolate per
cell" and `WorkerIsolate` holds a single `context`, so this is real work
and not a rename:

- `WorkerIsolate.context` becomes a **map from cell to
  `Global<Context>`**, with the stateless entry keeping one of its own.
- What is shared is the isolate, its heap, and the **compiled script**.
  What is separate is each cell's globals and object graph. A cell must
  never observe another cell's state, and that is the whole correctness
  requirement here.
- Every call site that reaches `self.context` picks the context for the
  cell it is serving.

**Step 3 has landed as a pure refactor.** `WorkerIsolate` no longer holds
one `context` and one `fetch`; it holds `realms: Mutex<HashMap<String,
Realm>>`, where a `Realm` is a context and the entry `fetch` that lives in
it. `fetch` moved into the realm because a function is a value in the
realm that created it — one entry per context, not one per isolate. Seven
of the ten cell-facing `Worker` methods already took `scope: &str`, so
naming the realm cost almost nothing; the other three are entry paths and
use `DEFAULT_REALM`. Nothing creates a second realm yet, so behaviour is
unchanged and the suite stays green. Step 5 is what fills the map.

What remains for real sharing is the part the map does not give you: a
function that builds a *second* realm inside a live isolate. Today the
context, the prelude, the harness, the module compile/instantiate/evaluate
and the `fetch` extraction are one block inside `load_config_owned`
(`js.rs:2826` onward). It has to be factored out to take an entered
isolate and return a `Realm`. `ScriptCompiler::CachedData` belongs there
too, so realms after the first deserialise compiled code rather than
re-parsing.

## The first isolate is built eagerly, and that is not a compromise

The pool is lazy and an idle node holding no isolates is the point, but
the *first* stateless isolate is built at startup. Laziness cannot serve
two things:

- **A script that does not load must fail at startup.** With purely lazy
  growth a bad script stops failing once and starts failing on every
  request forever, and `StatelessRuntime::start` loses the error it used
  to return.
- **The first request must not pay to compile the script.** It did, and
  `waitForBody` (`modes_shared.ts:489`) reads that as a node that never
  came up: it polls with a 200 ms per-request timeout, which a debug-build
  compile exceeds on every attempt until the 20 s deadline expires. The
  node was healthy and the whole mode suite failed at its first probe.

Growth past the first isolate stays lazy. Separately, `Pool::grow` still
compiles on whichever tokio worker calls it, which blocks that worker for
the duration; it belongs on `spawn_blocking`.

**This makes hibernation much cheaper**, which is a larger prize than it
first looks. celld's hibernation is storage-side today (`storage.rs:9`,
open on activate and close on hibernate), but evicting a cell also tears
down its isolate and its thread. With shared isolates it drops a
*context*, and waking creates a context in an isolate that already has the
script compiled rather than building an isolate and compiling from source.
The resident cost of a cell falls from an isolate, a heap and a thread to
one context — so more cells simply stay resident, and hibernation is both
rarer and cheaper when it happens.

## Four hazards, in the order they bite

**1. `IoContext` is `Rc` and its interior is `RefCell`
(`js.rs:6640`, `:6695`).** A request task on a multi-threaded runtime must
be `Send`; `Rc<IoContext>` is not.

This page used to say the answer was to keep the context **in the isolate**,
in a map keyed by request id, so the task carried only the id. That was
wrong, and worth recording as wrong: a live map keyed by request id *is*
`idmap`, the demultiplexing table this whole refactor exists to delete.

The actual answer was to make `IoContext` `Send + Sync` — `Rc` to `Arc`, the
three `RefCell` interiors to `Mutex` — so the request simply owns its own
context. `Global<T>` is already `Send + Sync` (`handle.rs:357`), so nothing
else stood in the way. The locks are uncontended by construction, since only
the isolate's holder can reach a context, and they are taken about twice per
request. **Done**, with a compile-time assertion so it cannot regress.

**1b. Thread-locals that are really isolate state — the hazard this page
missed.** `IoContext` was not the only one. `PROMISES` (`js.rs:838`), the
map of JS promise resolvers awaiting an async op, was a `thread_local!`.
Under the pump every turn of a request ran on the one pump thread, so that
was invisible; under D1 turn 1 registers a resolver on one tokio worker and
turn 2 looks it up on another, finds nothing, and `resolve_res` **returns
silently** (`js.rs:860`). The handler then awaits a promise nothing will
ever settle.

It is now a process-wide `Mutex<HashMap<..>>`, which is sound because op ids
come from one process-wide counter, so an id names exactly one resolver in
exactly one isolate's heap.

**Finding one at a time was the mistake.** Here is the whole audit of
`js.rs`, which should have been done before step 4 rather than during it.
The question to ask of each is *what is this actually scoped to* — the
thread was only ever standing in for something else:

| thread_local | really scoped to | outcome |
|---|---|---|
| `PROMISES` | the process (ids are globally unique) | global `Mutex` |
| `CANCELLED_REQUESTS` | the process | global `Mutex` |
| `ZLIB_STREAMS` + `_NEXT` | the process | global `Mutex` + `AtomicU64` |
| `TEXT_DECODERS` + `_NEXT` | the process | global `Mutex` + `AtomicU64` |
| `MODREG` | **one isolate** | `v8` isolate slot |
| `WS_CAPTURE` | one cell | left; step 5 moves it |
| `CURRENT` | one turn | correct as a thread-local |
| `HTTP`, `HTTP_MANUAL`, `DO_ID_KEYS` | one thread | correct |

Three severities, and they are worth telling apart. `PROMISES` **silently
no-ops** — the worst, because nothing fails where the bug is. The two
`_NEXT` counters are worse than a lost lookup: a per-thread counter hands
*the same id to two different requests*, so one request's
`CompressionStream` answers another's push. And `MODREG` is the only one
that is not merely wrong: it holds `Global<Module>` handles into one
isolate's heap, so two isolates entered from the same tokio worker shared a
table where `register_stubs` could clear a live isolate's stubs and
`dynamic_namespace` could localise another isolate's handle. That belongs
to the isolate, and now lives in an isolate slot beside `runtime_state`.

The general lesson: **before moving any path off a thread, audit its
`thread_local!`s** — and note that "make it global" is the right answer only
when the state really is process-wide. For `MODREG` it would have swapped a
silent bug for a louder one.

**2. Ops must become per-request.** `adopt_spawns` currently pushes into
the shared `region`. It becomes: return the started ops from `begin`, and
have the request await them (a `FuturesUnordered` per request, or a plain
await when there is one). The op ids in `InFlight.ops` stop being an
attribution mechanism and become just the request's own bookkeeping.

**3. `deliver` must be re-entrant against concurrent requests.** Several
requests now share an isolate and each takes the gate per turn. Anything
that assumed "one pump, one turn at a time, therefore no interleaving"
must be re-read — in particular the `background`/`waitUntil` path, which
outlives the response and must not be attributed to whichever request
happens to be entering next.

## The cell half of the pool was deleted, not kept waiting

`place_cell`, `shed_from`, `Pool::for_cell`, `release_cell`, `shed_target`,
`IsolateType` and `PoolLimits::max_cell` are gone, with the twelve DST tests
that exercised them. They modelled cells sharing isolates, which step 5 has
not built, so nothing in production could reach them — and the twin gate's
allowlist made that look deliberate rather than dead.

The rule this follows (ry): **either celld-logic is used in production or it
goes.** Code that is modelled and tested but unreachable is worse than
absent, because the tests passing reads as the behaviour being verified.
`retire` is the case in point — it was allowlisted alongside these, and the
thing it was hiding was a pool that only ever grew. Wiring it took an
afternoon; the allowlist entry had been making that invisible.

Step 5 reintroduces this deliberately, with its tests, when cells actually
share isolates. The design is recorded in `isolate-threading.md`, so nothing
is lost but the code.

## Resolved: the reentrant dispatch never gated its writes

The durability failure below was real, and the cause was not the pool.
**`call_dispatch_to` — the reentrant `CellJob::Fetch` path — never sampled
the committed-write position at all**, so it answered with
`write_position: None` and `dispatch_do_call`'s gate acknowledged a write
it had never proved durable. `call_dispatch_ws`, twenty lines below it in
the same file, does exactly the sampling that was missing, which is how
the omission is best seen.

It was reachable before only when a cell called itself while one of its
handlers was in flight — rare enough that nothing caught it. Once
stateless requests run concurrently, a burst at one cell is serviced
almost entirely through the reentrant path, so it stopped being a corner
and became the common one. That is why 19 of 21 dispatches skipped the
gate.

Fixed by sampling before and after, as the other two dispatch paths do:
21 of 21 now gate and the test passes. Two things are worth keeping in
view from the diagnosis:

- **RPC never gates at all**, reentrant or not. `dispatch_rpc_call`'s
  `Route::Local` arm returns the result with no gate, and
  `call_dispatch_rpc` has nowhere to carry a position because it returns
  `RpcData`. Pre-existing, not caused by D1, and a real hole: an RPC that
  writes is acknowledged unproven.
- **The reentrant `WorkerFetch` arm reschedules to `WorkerPool`**
  (`js.rs:1446`), which step 7 deletes. It has to be redirected to the
  isolate pool in the same commit, or a nested Worker event goes nowhere.

The original diagnosis follows, kept because the reasoning it records —
that serialisation was hiding the defect rather than preventing it — is
the part that generalises.

## Was: step 4 loses the output gate under real concurrency

**`celld cold-restores every acknowledged write after a SIGKILL` fails on
the pool path and passes without it** (3 of 3 each way, so it is not a
flake). 53 of the 54 tests in `tests/runtime/celld.ts` pass; this is the
one, and it is the one that matters most, because it is a durability
claim: 18 of 20 acknowledged writes did not survive a cold restore.

What the instrumented run shows, for 20 concurrent writes to one cell:

- `dispatch_do_call` ran **21** times, as expected;
- the cell's gated dispatch (`complete_fetch_event` with a
  `critical_scope`, `js.rs:3063`) ran **2** times;
- `gate_write` therefore ran **2** times.

So 19 DO calls never reached the path that samples
`writes_before`/`write_position` and holds the response until durable, yet
all 20 answered with correct counts 1..20. The acks are real and the gate
is absent.

**The cause is concurrency, not the pool itself.** Before this change the
stateless path served one request per worker thread, so 20 writes to one
cell arrived spread out; the pool runs them genuinely concurrently and they
arrive as a burst. Two things follow that the serialised path never
exercised: the co-hosted inline route disappears (the Worker entry used to
run *on the cell's isolate* via `fetch_worker_on_cell`, where
`env.NS.get(ownScope).fetch()` resolved in-isolate and gated through
`dispatch_gate`), and whatever routing the burst takes instead is not
reaching `Route::Local` for 19 of 21 calls.

**`write_position` is still a weak signal** even with the reentrant path
fixed (`main.rs:4899`: it is `sqlite3_total_changes` on the connection, and
"must become the per-request delta of committed app writes before
default-on"). Making cells interleave in step 5 puts more load on this
seam, so correcting it is worth doing before, not after.

## Cell requests interleave, which needs an input gate celld lacks

Decided (ry): **one-fetch-at-a-time per cell is not a contract to keep.**
It is not how Durable Objects work, and two requests to one cell must be
able to overlap — one suspended on a timer while another completes.

That guarantee exists today only by accident: each cell owns a thread
running a blocking loop, so requests queue behind each other
(`main.rs:621`, "a cell runs one fetch at a time"). Nobody wrote a lock;
the thread is the lock. Deleting the thread deletes the guarantee, which
is what we want — **there must be no per-cell mutex** replacing it.

But it exposes something. workerd allows the same concurrency and makes
it safe with an **input gate**: `io-gate.h` — "An InputGate blocks
incoming events from being delivered to an actor while the lock is held"
— held across anything that must not be interrupted. In workerd that is
storage, because its async KV API can suspend on a cache miss
(`actor-state.h:49`); its SQL API is synchronous (`sql.h:41`) and does
not gate.

**In celld storage never gates**, because every path is local SQLite
underneath and completes inside the turn that started it — even the
async-shaped one, whose `await Promise.resolve()` drains in the same
microtask checkpoint. The gate's user here is **`blockConcurrencyWhile`**
(`harness.js:1001`), which holds across arbitrary user code including real
awaits. Today it is a JS promise chain serialising blocks against each
other while the per-cell thread supplies the actual exclusion — so it is
another guarantee the thread was providing by accident.

**celld has an output gate and no input gate** (`main.rs:267`,
`ltx_repl.rs:251` hold a response until its writes are durable; nothing
gates delivery). Today that is fine because one-fetch-at-a-time makes it
unreachable. Once cells interleave it is reachable, and celld's cell
semantics become weaker than a Durable Object's.

### Done, and smaller than the plan

`celld_logic::gate::InputGate` is the decision half and it is now four
methods: `is_open`, `acquire`, `release`, `abandon`. All four are called
from production.

The plan above asked for `may_deliver`, `park`, FIFO waiters and a
`release` returning who to wake. All of that is gone, and deleting it is
what made the thing work. Two corrections:

**The queue was a twin.** An event the gate refuses stays on the cell's
job channel in arrival order until a later delivery attempt takes it.
That channel is a queue the shell already owns, so the `VecDeque` here was
a second copy of it, and the two could disagree. Parking is now "do not
take the job", which needs no structure at all.

**Acquiring must be synchronous.** The first wiring made
`__gate_acquire` return a promise. That leaves a window between a block
starting and the gate shutting, and a cell that delivers an event in that
window deadlocks: reentrant delivery runs an event *nested inside* the
current one, so the new event waits on a gate held by an event suspended
beneath it on the stack. Nothing can release it. Shutting the gate in the
same JS call that asks removes the window — and makes acquiring
infallible, because a block runs inside an event and an event runs only
because a delivery point found the gate open. `acquire` panics if that is
ever untrue.

So the shell owes the gate two things, not three. **Ask at every delivery
point** — three in `run_loop_then`: `service_reentrant`, the due-alarm
check, and the alarm-bounded `recv_timeout`. And **`abandon` when a
holder dies without running JS**, from `finish_terminated_actor_event`;
every other exit from a block reaches the `finally` in `harness.js`. No
per-event id from the shell is needed: the id identifies the block, and
`_blockDepth` already collapses concurrent blocks within one event.

`harness.js` keeps `_gate` for one narrower job. `_ready()` awaits it so
an event whose constructor takes a block does not proceed past it — the
host gate stops *other* events, and a constructor block runs inside the
very event being delivered.

Verified end to end, not by unit test: see `concurrentBlockConcurrencyWhileStaysAtomic`
in `tests/runtime/runtime_modes.ts`, and the 2026-08-06 log entry for the
measured before/after. The gate's own unit suite passed while the feature
deadlocked, so it is the black-box test that holds this down.

## Order of work

Each step ends with a buildable tree. Tests may fail in the middle; the
build must not.

1. **Make `IoContext` `Send + Sync`** so a request can carry its own —
   **done**. No behaviour change, still under the pump. (Superseded the
   original "move it into the isolate" — see hazard 1. It landed much
   smaller than planned: `Rc`->`Arc`, `RefCell`->`Mutex`, and a
   compile-time assertion to keep it that way.)
2. **Split `turn()` into `begin` and `deliver`** — **done**, and `turn`
   itself is now gone with the pump (step 7). The split into `begin`,
   `deliver`, `cancelled`, `cancel`, `settle`, `finish_turn` and `adopt` is
   what `drive` calls; `finish_turn` owns the ordering, including the
   second microtask checkpoint that step 4 discovered was needed.
3. **Give `WorkerIsolate` a context per cell** — **done, found unnecessary,
   and now reversed.** The step was built on a wrong premise. A cell does
   not need a realm: the harness already keys instances by scope
   (`__cell.instances[scope]`), and Durable Objects **share** a context per
   script rather than getting one each. A context per cell would also
   duplicate the compiled module per cell, defeating most of the memory
   saving that sharing an isolate is for.

   So `realms: Mutex<HashMap<String, Realm>>` is one `realm: Realm`, and
   `realm()` no longer takes a cell to look up or a lock to take. Nothing
   had ever put a second entry in the map. It cost no throughput either —
   an uncontended mutex over a one-entry map is close to free — so this is
   a simplification and not an optimisation, and it is worth saying which:
   26 lines gone, and a reader no longer has to work out which realm a turn
   enters when the answer was always the same one.
4. **Route stateless requests through the pool** — **done**, replacing
   `fetch_worker_pool`'s send-and-await with the per-request loop.

   **This step is larger than the sentence above suggests, and the plan
   under-scoped it.** The send-and-await *is* thin; what sits on the far end
   of the channel is not. `fetch_and_reply_inner` runs `run_loop_then`, which
   also owns the op region, a `CellJob` receiver for reentrant dispatch,
   request-cancellation polling, alarm deadlines, socket regions, execution
   termination, and a resolver purge on exit. The per-request loop has to
   account for each of those or lose it silently. Two were found by running
   the suite rather than by reading: the missing second microtask checkpoint
   after a response is marshalled (a streaming body registers its pump ops
   only then — `run_loop_then` does this at `published_this_turn`), and the
   `PROMISES` thread-local of hazard 1b.

   Still no flag: the old path goes in the same commit rather than being kept
   beside it (ry).
5. **Route cells through the pool** — **done**, replacing the per-cell
   thread at `runtime.rs:579`. This is where the 1,000-1,200 threads per
   node from the tenk run go away, and where cells begin sharing isolates.

   **Thread-per-isolate, not the turn model.** The plan assumed cells had
   to be ported to `begin`/`deliver` first. They do not. Every `CellJob`
   already carries its own `scope` and `handle_reentrant_job` dispatches on
   it, so nothing binds a run loop to one cell: one blocking loop can serve
   N cells, interleaving them through `service_reentrant` exactly as it
   already interleaves concurrent requests to one cell. That reaches both of
   this step's goals — the threads go away, cells share isolates — and
   leaves the pump for step 7, which is where it was always going to die.

   Cells get their own set of isolates rather than joining the stateless
   pool, because the two are *entered* differently: a stateless turn takes
   an isolate and gives it back, a cell's blocking run loop holds it. Step 7
   merges them. `celld_logic::isolate::place_cell` decides for both.

   **Cells of one class then share module scope**, which is the observable
   change and the reason it is pinned by a test before the thread goes.
   Cloudflare: "A given instance of a Durable Object may share global memory
   with other instances defined in the same Worker code... Two different
   instances of Counter will each have their own separate memory for
   this.value, but might share memory for the global variable value"
   (durable-objects/reference/in-memory-state/). Confirmed against workerd
   through wrangler: three distinct object ids reported one module
   instantiation and one shared counter, while `this` state stayed separate.

   celld is *stricter* than Cloudflare today, and that is the wrong
   direction — code that passes locally would fail in production. The
   surprise belongs on the developer's machine.

   Two things this forces:

   - **`__cell.owned` has to move with placement.** It is baked in at load
     today, when an isolate served one cell for its whole life. The failure
     is asymmetric: a missing cell still works (the dispatch goes out to the
     host, which routes it back, costing a round trip), a wrongly-present
     one does not. So the shell sets it when it takes a residency and clears
     it when the residency ends.
   - **The input gate becomes per-job.** `service_reentrant` checks the
     *running* event's scope, which was the only scope an isolate had. With
     N cells per loop, a block held by cell A would wrongly hold off cell B.
     The check has to name the job's own cell as it comes off the channel —
     more correct than what step 6 landed.

   ### Teardown is the hard half, not startup

   Startup is straightforward: place the cell, open its SQLite and watch its
   alarm on the caller, send `CellJob::Adopt`, register the handle against
   the isolate's channel. Nothing there is subtle.

   Stopping a cell is. Today `CellJob::Shutdown` ends the cell's thread and
   `handle.stopped` awaits that exit, and the exit is a **real barrier**: the
   loop cannot break mid-handler, so by the time `stopped` fires every
   handler that could touch this cell's storage has finished. `storage::close`
   is safe because of it.

   A shared isolate cannot be shut down for one cell, so the obvious
   replacement is `Adopt { owned: false }` and then `storage::close`. **That
   is not equivalent, and the difference is a use-after-close.** Reentrant
   dispatch means `service_reentrant` can take the `Adopt` off the channel
   and run it *while a handler for that same cell is suspended* inside
   another job's run loop. The reply arrives, the caller closes the SQLite,
   and the suspended handler resumes against a closed database.

   So the barrier has to be rebuilt, not assumed. Two candidates:

   - **A second channel for lifecycle jobs**, read only by the outer loop.
     `service_reentrant` never sees an `Adopt`, so its reply means the loop
     was between jobs — the same guarantee the thread exit gave. Costs a
     channel and a `try_recv` in the loop.
   - **Defer it.** Let `service_reentrant` take the job and hand it back to
     the outer loop rather than running it. Fewer moving parts, but it
     threads a deferred queue through `run_loop_then`, which is the function
     this design is trying to stop growing.

   The first is cleaner and is the one to build. Either way the invariant to
   hold is: **a cell's storage closes only when no handler for that cell can
   run again**, and today that is bought by a thread exit that is about to
   stop existing.

   ### Built, and the invariant is narrower than it looks

   Deferral, and the emphasis above turned out to be exact: *no handler for
   **that cell***, not no handler at all. Both halves were learned by
   breaking them, and both breaks were caught by `actor lab self and cycle
   paths`.

   Deferring the *take* deadlocks cold start. Cell A fetches cell B, B is
   cold, so B's `Adopt` arrives while A is mid-flight; deferred, B waits for
   A to finish and A waits for B to start. Only a release needs to wait —
   opening a database endangers no one.

   Deferring a release behind *any* running handler deadlocks eviction. A
   four-hop waterfall nests four handlers, and the evicting task waits for a
   loop that cannot go idle until the waterfall it is blocking completes.

   So `CELLS_IN_FLIGHT` tracks which cells have a handler on the stack, and
   a release waits only on its own. Which is the same correction the input
   gate needed: **per-cell, not per-isolate** — the same mistake made twice
   in one day, in two mechanisms, because an isolate used to have exactly
   one cell and the distinction did not exist.
6. **Wire `blockConcurrencyWhile` to the input gate.** **Done, ahead of
   step 5** — cells already interleave, so this was a live defect on
   `origin/main` and not a D1 prerequisite. Concurrent blocks wedged a
   Durable Object permanently, 39 of 40 requests answering 500.

   The correction the earlier attempt needed was not the parking model but
   the *acquire*: it has to be synchronous, so there is no window between a
   block starting and the gate shutting. See the section above for what
   that deleted, and the retired log's 2026-08-06 entry for the measured
   before/after (`git show 1100d816:wiki/history/log.md`).
7. **Delete `pump_stateless`, `WorkerPool` and the worker threads** —
   **done**. Not quite "mostly deletions": entrypoint RPC had to move
   first, and it could not simply be rerouted. `dispatch_entrypoint_rpc`
   ended in `run_event_value`, which *blocks* while the handler awaits, and
   a blocking call cannot hold a pool slot without parking a tokio worker
   on V8. So RPC got the turn model too, and `InFlight` grew an `Answer`
   enum because a fetch answers a response and an RPC answers bytes while
   everything between them is identical.

   `fallback_workers` became a `Reschedule` closure — the cell isolate
   hands the event back rather than knowing what a pool is.

   Cells still run a blocking `run_loop_then` on one thread per isolate.
   That is the remaining pump, and porting it to the turn model is what
   would let `service_reentrant`, the deferral queue and `CELLS_IN_FLIGHT`
   go, since delivery would become "start a drive" instead of "recurse
   inside the current event".

Steps 1 to 3 are refactors under the existing pump and should stay green
throughout — deliberately, so the two risky moves (`IoContext`, per-cell
contexts) each happen alone and verifiably. Step 4 onward is where tests
legitimately go red.

**Steps 1 to 7 are done.** The plan was right about the order and wrong
about two sizes and one premise, all recorded above: step 4 was much larger
than a channel swap, step 7 was not "mostly deletions" because RPC had to be
ported before anything could be deleted, and step 3 solved a problem that
does not exist. Step 8 is the remaining pump, which cells still run.

**Steps 5 and 6 ideally land together**, because the moment the per-cell
thread dies `blockConcurrencyWhile` stops blocking and nothing says so.
The decision is to get the shape working first and close the gap after
(ry), which is the right call for momentum — but between those two commits
a cell can interleave through a block, so **neither is a place to stop**,
and no fleet run in that window means anything about cell consistency.

**Not in scope, deliberately.** Heap limits stay per-isolate at their
current default. A node-level budget divided across live isolates is
probably right eventually (a 32-core box could otherwise reach 64
isolates times 128 MB of ceiling), but it is a separate change and not a
prerequisite (ry).

## The disabled tests cover exactly what this changes

`runtime_modes.ts:95` sets `SKIP_FLAKY_UNDER_LOAD = true`, which disables a
handful of tests whose stated reason is "high-concurrency reentrant dispatch
and cross-cell response streaming/cancellation" — the fan-out being too slow
under load, and a reader-cancellation race returning a wrong body. That is a
precise description of the ground D1 moves.

Two consequences worth stating. **The suite is quieter than it looks**: a
green mode matrix does not currently cover reentrant dispatch under
concurrency, which is the path that hid the output-gate bug. And the skips
are worth revisiting *after* step 5 rather than before — if the flakiness
came from hundreds of concurrent cold activations queueing behind
one-fetch-at-a-time cells, sharing isolates may remove the cause rather than
aggravate it. Neither guess should be trusted; flip the flag and measure.

## What to verify, not assume

- **A suspended request holds no isolate.** The shape of the check is
  toy4's: with N isolates and a d-second handler delay, throughput above
  `N/d` proves interleaving. Assert it, do not infer it from the code.
  `/c/slow` is the live version — 64 concurrent requests to one cell
  sleeping 50ms run at 1,206 rps, where serialised delivery would give 20.
- **`waitUntil` still binds to the right dispatch.** The conformance
  corpus pins this against workerd and it is the thing hazard 3 breaks.
- **Cell requests overlap.** Two requests for one cell must be able to be
  in flight together, one suspended while the other runs — the property
  the per-cell thread accidentally forbids today. And a cell suspended on
  I/O must not block a different cell sharing its isolate.
- **Cells of one class DO share globals, and `this` state stays private.**
  The reverse of what this line said before step 5, and the reverse was
  wrong. Cloudflare: cells "may share global memory with other instances
  defined in the same Worker code"; workerd creates one context per
  *script* (`worker.c++:1424`) and every actor takes the same `Worker`
  (`server.c++:3862`). celld was stricter, which is the wrong direction —
  code that passes locally must not fail in production. Pinned by
  `cellsOfOneClassShareModuleScope`, which asserts the guaranteed half
  (private `this`) separately from the observable half (colocated cells
  share).
- **Counters return to zero.** `turns` and `requests` are the input to
  every placement decision, so a leak silently corrupts placement forever.
  `Turn` and `Affiliation` are RAII for this reason; a test should drive
  errors and cancellations and assert the pool settles empty.

## Step 8: cells on the turn model, and what it deletes

Step 5 gave cells one thread per isolate instead of one per cell, and left
`run_loop_then` blocking. That is the remaining pump. Porting cells to the
same `drive` loop stateless already uses is the last structural change, and
it is overwhelmingly a deletion.

### The difference in one line

Stateless concurrency is N tokio tasks each taking the isolate for one turn:

```
enter -> turn_begin -> leave -> await ops (holding nothing)
enter -> turn_deliver -> leave -> await ops ...
```

Cell concurrency is **stack depth**. One thread runs `for job in rx`, each
job blocks in `run_loop_then`, and other jobs are serviced *inside* it by
`service_reentrant` -> `handle_reentrant_job`. Cell B's handler runs in a
stack frame within cell A's handler.

**workerd does not do this.** Its actor events are kj coroutines on one
event loop — independent promise chains interleaved at await points, the
same shape as tokio tasks. The nesting is ours, an artefact of a blocking
run loop, not something inherited from the model being copied.

### What deletes

| exists only because delivery nests | becomes |
|---|---|
| `service_reentrant` | spawn a drive |
| `DEFERRED_CELL_JOBS`, `is_reentrant_safe` | nothing: no "inside another event" to defer out of |
| `CELLS_IN_FLIGHT`, `InFlightCell` | a count of live drives per cell |
| the gate checked at three delivery points | one check, where a drive starts |
| `run_loop_then`'s cell half | `drive`, about forty lines |
| `CellIsolates`, one thread per isolate | cells join the stateless `Pool` |

Both deadlocks step 5 hit were nesting artefacts and cannot be expressed
without a stack: cold start (A waits for B while B's `Adopt` waits for A to
finish) and eviction (a release waiting for a loop that cannot go idle
under a four-hop waterfall). The barrier machinery that fixes them is not
carried forward; it is deleted along with the thing it defends against.

`Pool::place_cell` and `Residency` come back. They were written for this,
deleted as orphans when step 5 built `CellIsolates` instead, and are in the
history at the commit that removed them.

### What it should win back

Cells cost about **2x a stateless invocation** today
(`engine/load-under-pressure.md`), which is the host round trip left in
place when the in-isolate fast path was disabled. That path was disabled
because `A->B` runs B's handler nested inside A's. Under drives, `A->B` is
"start a drive for B" — no nesting — so the fast path becomes safe and the
round trip goes away.

### The one real hazard: ordering

Today a cell's events are FIFO off one channel. Independent drive tasks
carry no such guarantee, and WebSocket frames must be delivered in order.

**workerd's answer is per-stream, not global.**
`legacy-hibernation-manager.c++:301`:

```cpp
kj::Promise<void> LegacyHibernationManagerImpl::readLoop(HibernatableWebSocket& hib) {
  auto& ws = *KJ_REQUIRE_NONNULL(hib.ws);
  while (true) {
    kj::WebSocket::Message message = co_await ws.receive();
    ... dispatch the event ...
    co_await promise;   // await THIS event before receiving the next frame
  }
}
```

One read loop per socket that does not pull the next frame until the
current event completes. Ordering falls out of the loop; sockets are
concurrent with each other, frames within a socket are sequential by
construction. No sequencer, and nothing about ordering in the gate.

So celld needs a per-socket task shaped the same way — await the drive,
then read again — and nothing else. Storage needs none of it: every path is
synchronous and completes inside its turn.

### What comes back that step 6 deleted

`InputGate` lost its waiter queue in step 6, on the argument that the cell's
job channel already *was* the queue. That was true of the code as it stood
and stops being true here: under drives there is no channel, so a refused
event needs somewhere to wait. workerd keeps exactly this —
`kj::List<Waiter, &Waiter::link> waiters`, FIFO — and celld will need it
again. The deletion was correct then and must be reversed now; it is in the
history, with the FIFO reasoning intact.

### The blocker the plan missed: a cell's host state is thread-local

A drive is a tokio task, so its turns run on whichever worker holds the
isolate at that moment. A cell's host state does not follow: eleven
thread-locals hold it, and each is correct only because a cell isolate
*is* a thread today.

`storage.rs` — `DBS`, `ACTIVE_ALARMS`, `ALARM_WATCHERS`,
`ALARM_DIRTY_TRANSACTIONS`, `SYNC_LIST_CURSORS`, `SQL_CURSORS`,
`SQL_STATEMENT_CACHES`, `SQL_CRITICAL_ERRORS`.
`js.rs` — `WS_CAPTURE`, `EGRESS_GATE`, `WS_DEFERRED`, the output gate.

This is not a prediction. Step 5 hit its failure mode directly: `storage::open`
called from a tokio worker gave `no db for <scope>`, because the connection
went into that worker's map and the cell's thread could not see it. Every
storage call in a driven cell fails the same way.

So the state has to move before anything is driven, and where it moves is
decided by what serialises it. The isolate lock does: a cell lives in one
isolate, and one turn runs there at a time. So the state belongs to the
isolate — `storage::Cells`, one per `WorkerIsolate`, installed for the
duration of a turn by `WorkerIsolate::lock`, which takes the V8 lock and
installs the cells together so no call site has to remember both.

The three kinds of state move differently. Storage is per *cell* and lives
for as long as the cell does, so it belongs to the isolate. `WS_CAPTURE` and
`EGRESS_GATE` are per *event* — stacks pushed when an event starts and
popped when it ends — and an event will span many turns on many threads, so
they belong to the entry. `WS_DEFERRED` is per *socket*, because what it
orders is one socket's frames.

`WS_DEFERRED` was not a future problem. It was already broken, and the
audit is what found it: the queue is filled inside the isolate and drained
by an op, and an op runs on the host runtime. A thread-local queue was
therefore filled on one thread and taken, empty, on another, so a frame the
output gate held **never left the process** — and because the queue stayed
non-empty on the isolate's thread, every later frame joined it. Measured
before and after with a cell that writes and then sends on a socket it
opened itself: before, the peer received nothing; after, it received the
frame. Nothing covered this, which is why it survived; `outbound-ws` now
has the case.

The lesson generalises past this bug. Thread-local state is only safe here
while the thread that fills it is the thread that reads it, and an op
already breaks that today — so every thread-local these steps touch has to
be judged against *where its readers run*, not against whether the cell
model is still blocking.

### Order of work

0. **Cell storage moves from the thread to the isolate.** Nothing is driven
   yet, so this changes no behaviour; it removes the reason a cell cannot
   be. Verify: the whole private corpus, which drives storage directly.
   *Done.*
1. **Per-socket read loops**, still under the blocking run loop. Ordering
   stops depending on the channel before anything else moves. Verify: the
   WebSocket suites, unchanged. *Done — and it needed no code: the read
   loop already awaited each dispatch before reading the next frame. Only
   the test that says so was missing.*
2. **The output gate moves off the thread**, for the same reason and with
   two different answers about where. *`WS_DEFERRED` done, keyed by socket,
   and it was a live bug rather than preparation. `WS_CAPTURE` and
   `EGRESS_GATE` move with step 4: they are per event, and only under
   drives does an event outlive the turn that started it.*
3. **Restore `InputGate`'s waiter queue** and gate at a single point.
   *Done, in the shell rather than in the core: what waits is a tokio task
   and `celld_logic` is sans-IO, so the core keeps the decision and the
   shell keeps the waking.*
4. **Drive cell events**, deleting `service_reentrant`, the deferral queue
   and `CELLS_IN_FLIGHT` together — they are one mechanism and removing
   them piecemeal leaves a half-guarded stack. *Done on a branch, private
   suite green. See "Where step 8 actually stands" below.*
5. **Cells join the stateless pool**; `CellIsolates` goes, `place_cell` and
   `Residency` return. *Done.*
6. ~~**Re-enable the in-isolate fast path**~~ — **do not**, see below. Make
   the request boundary cheap instead.

### The in-isolate fast path is not an optimisation, and workerd says so

Step 6 above used to read "re-enable the in-isolate fast path and measure
it". That instruction was wrong on its own terms, and the reason only
became clear after reading workerd rather than reasoning from our own code.

`__cell.owned[scope]` makes cell A's call to cell B run **B's handler
inside A's JS execution**, skipping the host round trip. It is disabled
today because with shared isolates it made `A -> B` nest inside A, and a
cycle back to A nested again until it timed out. Step 8 removes nesting, so
the obvious conclusion was that the fast path becomes safe.

It does not, because nesting was never the only thing it skipped.

**workerd has no such path.** Every Durable Object call goes through the
same route wherever the target lives:

```c++
// api/actor.c++ — the only dispatch there is
return actorChannel->startRequest({...});
```

An `ActorChannel` is a `SubrequestChannel` (`io-channels.h`: "ActorChannel
used to be its own type, but no longer is"), which yields a
`WorkerInterface`. Same isolate or another machine, a DO call is *a
request*. There is no same-isolate shortcut in the API or IO layers.

And the reason is one line in `io-context.h`:

> If `inputLock` is not provided, and this is an actor context, an input
> lock will be obtained

Each actor has its **own `IoContext`**, and entering it acquires **that
actor's input gate**. Actors sharing an isolate share the heap and the
compiled script; they do not share an execution context, and B's handler
cannot be reached without crossing that boundary.

So our fast path does not merely skip a round trip — it skips B's input
gate, B's IoContext and B's request accounting. A `blockConcurrencyWhile`
held by B would not hold off an inline call from A. That is a different
semantic wearing an optimisation's clothes, and it is why the nesting
showed up first: nesting was the *symptom* of bypassing the boundary, not
the disease.

**What to do instead.** The 2x is the cost of a request boundary that
workerd also pays, so the work is to make ours cheap rather than to remove
it. Deleting the pump already took out the thread hop. What remains per
cell event is a `tokio::spawn`, a oneshot, and — the likely dominant term —
a `v8::Locker` acquired *per turn*, where the old per-cell thread held the
isolate entered across the whole event. A spawned drive can also be stolen
by any worker, so an isolate's data no longer stays warm on one core.

None of that has been measured against the others yet, and it should be
before anything is optimised: the honest next step is a profile of
`/c/hello`, not a rewrite.

### Where step 8 actually stands

**Landed at `3a9f4248`**, squashed from the branch, with the private suite
green end to end — conformance, DST, clippy, and the black-box binary
suites. The account below of how it got there is kept because the way the
corpus depended on the mechanism being deleted is the most useful thing on
this page.

What landed with it was not the end of it. Everything after `3a9f4248` in
the log up to `2f471301` is step 8 settling: two per-request costs removed,
a resident-count pathology that made cells 24x cheaper at 1,500 resident,
the four correctness bugs in the status note at the top, and the tests that
now pin each of them. A design is done when the thing it describes works,
not when the branch merges.

#### The corpus routes cells through the reentrancy this deletes

This is the twelve hangs, and it is the discovery that matters most,
because it says the private corpus depends on the mechanism being removed.

The blocking dispatchers took a `&Receiver<CellJob>`, and `run_loop_then`
serviced that channel from *inside* the running event. A test that wanted
`A -> B` therefore did:

```rust
let (sender, receiver) = std::sync::mpsc::channel();
routes.insert(target_scope, sender.clone());
rpc_with_receiver(&mut worker, &scope, "exerciseIdName", &receiver);
```

The receiver looks like a dummy. It is the cell's job channel: the router
forwards the routed RPC onto it, and `service_reentrant` picks it up and
dispatches it back into the same isolate, nested inside the caller. One
worker plays both cells. Delete reentrancy and nothing reads that channel,
so every routed test blocks until the handler budget.

**It cost three wrong guesses to find, and only measurement found it.**
The stack sample said the caller was parked on an op that never resolved,
which is true and useless. What settled it was probing the same test on
both binaries: at `main` the router forwards the job (`ok=true`) *and* the
reply comes back `ok`, so something was reading a channel that appeared to
have no reader. That contradiction is what pointed at `cell_rx`.

The fix is in the corpus, not the engine, and `PeerCell` on the branch
already shows the shape: drain the route receiver and drive each job
against the worker, rather than threading the receiver into a dispatcher.

#### A cell no longer fires its own due alarm

This is the six alarm failures. `run_loop_then` polled `get_alarm` between
turns and called `service_due_alarm` inline, so an event could be
interrupted by its own cell's alarm. Under drives an alarm is an event like
any other, delivered by the host's alarm watcher — which is what production
does and what workerd does, and which no longer happens by itself inside a
handler. The corpus armed alarms and expected them to fire without anyone
dispatching them.

#### What the drives exposed, beyond the corpus

Getting the corpus green found five real defects in the turn model. They
are worth listing because every one of them was invisible until an event
became an entry, and each was named by a test rather than by reading:

- **Execution termination never failed its entry.** `abort()` and
  `process.exit()` kill a handler without settling its promise, so an entry
  that only watched the promise waited forever and then reported it was
  waiting on nothing. The blocking loop broke out on
  `take_execution_termination`; `finish_turn` does it now.
- **`Wake::Idle` was a verdict on the wrong evidence.** An empty op set was
  read as proof that nothing could move the entry. That is false once
  events are entries: a cell awaits the alarm it armed, and a Worker awaits
  a Durable Object it dispatched to in-isolate. Both used to resolve inside
  the caller's own run loop. Nothing wakes the waiting task when another
  entry settles its promise, so `wake` looks in on a tick and the *budget*
  reaches the verdict.
- **Cancellation never reached a cell's request signal.** `cancel` aborted
  by `active_request_id`, which a cell event leaves unset on purpose — the
  shell registers a stateless request only once it suspends, while a cell's
  dispatcher registers its own. The id existed and nothing used it, so the
  target's `request.signal` never fired while the caller was told the
  client had gone. It aborts by the job's own id now.
- **The poll path did not re-read the cancellation flag**, so a request
  with nothing outstanding could not notice a hang-up.
- **`schedule::route_worker_fetch` became dead**, with
  `tests/dst/src/actor_call.rs` and `designs/dst-actor-call.md`. It chose
  whether a Worker fetch could run on a cell isolate or had to be
  rescheduled, and that only mattered while delivery nested.
  WORKER-NEVER-NESTED is structural now. The DST `twin_gate` caught it the
  first time the corpus ran green — tested by the simulator, run by nobody.

#### The blocker that was not one

An earlier revision of this page recorded a blocker here: `celld.ts`'s
"celld drives the existing chatroom alarm through a core timer" hung, and
the evidence said the core's message loop had stopped serving — `/evict`
never reached `stop_cell`, and every tokio worker was parked.

**The private suite is green end to end, twice in a row.** The hang does
not reproduce, and most of it was self-inflicted: the probe added to
diagnose it printed on *every* cell request, into a stderr pipe the test
does not drain until it finishes, and that test polls every 20 ms for three
seconds. celld blocked in `write(2)`. That accounts for all of it — the
parked workers, the core that stopped serving, and `stop_cell`'s probe
never printing, because its own print was the thing blocking.

Two things are worth keeping rather than deleting:

- **The first occurrence predates those probes**, so this is not a closed
  root cause. If it returns, the shape to suspect first is output
  backpressure from a piped stderr nothing reads, not a scheduling bug.
- **Instrumentation on a per-request path is not free** when the harness
  pipes stderr. A probe there has to be rate-limited or written somewhere
  the test drains.

#### How it should land

Four commits, each green, along the seams the branch was built on:

1. `WS_CAPTURE` and `EGRESS_GATE` move to the `IoContext`.
2. `Answer` grows the cell reply shapes; `begin_cell`, `start_cell_event`
   and `Worker::turn_begin_cell` arrive beside the blocking dispatchers.
3. The corpus moves to a driver, and the routed tests stop threading a
   receiver into a dispatcher. **Before** anything is deleted, so the
   corpus proves the new path while the old one still exists.
4. `drive_cell` replaces the channel and the thread, and the reentrancy
   machinery goes.

Step 3 is the one the branch got out of order: it deleted the old path and
the corpus's routing mechanism in the same commit, which is why the
failures arrived in a heap instead of one at a time.

The five engine fixes above belong with the step they serve rather than in
a commit of their own — termination and `Wake::Idle` with step 4, since
neither is reachable until events are entries.

**Order of work from here**

1. Re-cut the branch as the four commits above, each green, and land it.
2. Then step 5 — cells join the stateless pool, `CellIsolates` goes, and
   `place_cell` and `Residency` come back.
3. Then step 6 — the in-isolate fast path returns and is measured against
   the 2x in `engine/load-under-pressure.md`. That measurement is the
   point of the whole exercise: the fast path was disabled because `A -> B`
   ran B nested inside A, and nothing nests now.

### What to verify, not assume

- **Frames within one socket stay ordered** under concurrent load to the
  same cell. The property the channel gave for free.
- **A cell's events still interleave**, and a cell suspended on I/O still
  does not block a different cell sharing its isolate.
- **`blockConcurrencyWhile` still excludes**, per cell rather than per
  isolate — `concurrentBlockConcurrencyWhileStaysAtomic` and its `/plain`
  control both matter, since a gate that shuts on everything passes the
  first assertion and destroys the concurrency the second one pins.
- **Cell cost falls.** The 2x is the reason to do the last step; if it does
  not move, the fast path is not the cost and the measurement said so.
- **A routed test still routes.** It is the corpus's own `A -> B` that the
  reentrancy served, so a green routed suite is the evidence that drives
  replaced it rather than that the test stopped exercising it.

### Ordering, revisited: the per-socket answer was only half of it

"The one real hazard: ordering" above concluded that a per-socket read loop
was needed "and nothing else", because storage completes inside its turn.
That is true of storage and wrong about calls. Two `stub.fetch()` calls
issued back-to-back on one Durable Object stub are delivered to the cell in
either order, and workerd delivers them in send order.

The guarantee was never designed away — it fell out of the channel, and the
channel went. A call now crosses three places that can reorder it, none of
which is the last word on delivery:

1. `op_do_call_impl` hands the request to `asyncrt::enqueue`, so two calls
   made in one JS turn become two tasks that race to the proxy channel.
2. The proxy polls `dispatch_do_call` in a `FuturesUnordered`, and route
   resolution inside it is async.
3. `cell_event` spawns `drive_cell`, and two of those race for the isolate.

`cellEventOrderingSurvivesConcurrency` asserted the property when it was
written, passed, and was reported green. It fails about two runs in three.
It now records the order rather than asserting it, and asserts the two gate
properties with their calls spaced so that what they measure is the gate.

**Fixed, as `js::CallOrder`.** Not a per-cell queue: keying admission by
cell serialises unrelated callers behind a straggler, and the resident-cell
pathology in `engine/load-under-pressure.md` is what that costs. The
guarantee is per-caller — workerd's is a property of the actor channel, one
pipe per stub — so the place is keyed by the calling context and the cell
together, taken synchronously in `op_do_call_impl` (the last point that
still runs in JS call order), carried on the `CellJob`, and released by
`drive_cell` once the event has *begun*. Not once it has finished: a
handler that waits must not hold up the next call, or cell events stop
interleaving and the Durable Object contract goes with them.

It is a chain of oneshots and not a counter. Each call leaves behind the
receiver its successor waits on and takes its predecessor's, so there is no
release to forget and no counter to leave stuck, and the chain's tail is
removed when its last link drops.

Two things about it were wrong when first written, and both were found by
looking at the failure paths rather than the working one:

- **The chain was a process-wide map** keyed by `(context, cell)`, so every
  Durable Object call in the node took one global lock to record something
  only its own caller could ever read. It lives on the `IoContext` now. No
  benchmark here shows the difference — a laptop has too few cores to make
  an uncontended mutex hurt — which is the argument for taking it on
  reasoning rather than waiting for a measurement this machine cannot make.
- **A call that died released its successor.** "Every failure path is free"
  was true of stranding and false of overtaking: with three calls in a
  chain, a middle one that fails before delivery lets the third reach the
  cell ahead of a first still in flight. Rare, since it needs a failure
  between two successes, and silent, since all three still answer. A dead
  call now hands the one behind it its own unfinished place rather than its
  release, so the survivor waits for what the dead call was waiting for.
  Runs of deaths collapse instead of nesting, because the handoff walks the
  chain.

`tests/p0/runtime/call_order.rs` drives the type directly for both, plus
the stranding cases and the tail bookkeeping. The two overtaking tests were
run against a build with the handoff removed and fail there, which is the
only reason to believe they test anything.

Delivery within one caller is local-only: a call routed to another node
crosses HTTP, where the place has nowhere to ride, and is dropped there.
Workerd has the same seam in a different place — a cell that moves
mid-flight reorders under both.

Measured, because that is the whole lesson here: 15 reorderings in 960
samples before, none in 1280 after, and no throughput change on any of
four load shapes (stateless, cell hello, cell write, and 64 concurrent
requests to one slow cell, which still interleave at 1206 rps).

Read points 1-3 as a warning about the whole design, not a list of three
bugs: a guarantee that lives in a data structure dies quietly when the data
structure is deleted, and nothing fails until something measures it.
