# DO-dispatch throughput — research + fix plan (2026-07-24)

**Goal:** raise single-cell DO-routed RPS from **~12k** to **≥90k** on a 2 vCPU /
8 GB exe.dev box, matching the reference-runtime basis (Deno 147k / Bun 131k on
the same loopback-inflated setup, [`REMEASURE-2026-07-24.md`](REMEASURE-2026-07-24.md)).

## The measurement that reframes the problem

celld on the box (`knight-spin`, HEAD build with streamed responses), bombardier
loopback:

| path                                         | c=20    | c=50    | what it exercises                                          |
| -------------------------------------------- | ------- | ------- | ---------------------------------------------------------- |
| `hello` — worker isolate returns directly    | 52.0k   | —       | 1 isolate, 1 mpsc hop, no DO                               |
| `/` through `router` — full DO path          | 12.2k   | 12.6k   | **worker isolate → `__do_call` → tokio → cell → back**     |
| **`/__do/Bench:b1` — direct to cell isolate** | **62.8k** | **64.4k** | axum → `run_do` → 1 mpsc hop → cell isolate → oneshot     |

**The cell isolate is not the bottleneck.** Reached directly it serves **64k**,
*faster* than the worker tier's own hello (52k), and it scales with concurrency.
The full DO path is **pinned at ~12.6k regardless of concurrency** — a serial
ceiling. The entire 52k→12k collapse is the **worker-tier `__do_call` round
trip**, nothing else.

### Why the round trip costs ~65 µs/request

For a local DO call the current path is (`crates/celld/src/{main,js}.rs`):

1. axum `handle` → `WorkerJob::Fetch` over std::mpsc → **worker isolate** thread.
2. worker runs `export default fetch(req, env)`; `env.NS.get(id).fetch()` builds
   a JS `Request`, JSON-stringifies headers, and calls the **async op
   `__do_call`**.
3. `__do_call` sends a `DoCallReq` over a **tokio unbounded mpsc**; the worker
   isolate returns a **pending promise** and parks in its event loop.
4. the main loop `recv()`s and does **`tokio::spawn(run_do)`** — a task spawn per
   request.
5. `run_do` → `ensure_cell` (registry lock) → `CellJob::Fetch` over **std::mpsc**
   → **cell isolate** thread → `__dispatchTo` builds *another* JS `Request` →
   DO `fetch` runs → `read_response`.
6. oneshot back → `run_do` returns → op future resolves → **worker isolate
   re-entered** to settle the promise → `JSON.parse` → `new Response(Uint8Array
   .from(bodyBytes))` → worker `fetch` returns → oneshot → axum.

Per request that is **two isolates**, **two full Request/Response
constructions**, **a JSON header round-trip on each side**, **a JSON
byte-array-encoded response body**, **three channel systems** (worker std::mpsc,
`DO_CALL_TX` tokio mpsc, cell std::mpsc), **one `tokio::spawn`**, and — most
expensively — the **worker isolate parking on an async promise and being
re-entered**. The direct-to-cell path skips every one of those and hits 64k.

## The base worker path (no DO) — the real 90k target

The hello worker path (`ingress → worker isolate → fetch → response`, no DO) is
itself below target, and it is the ceiling every DO request also sits under.

**Concurrency sweep** (bombardier loopback, `CELLS_WORKERS`):

| workers | c=25  | c=50  | c=100 |
| ------- | ----- | ----- | ----- |
| 1       | 51.7k | 52.7k | 53.7k |
| **2**   | 55.9k | 64.6k | **68.5k** |
| 4       | 51.7k | 61.7k | 66.0k |

2 workers saturate the 2 vCPU box (4 don't help). During a c=100 run the box is
~95% busy — celld ~1.4 cores, the rest lost to bombardier + an elevated **~27%
sys+softirq** (the mpsc-wakeup/context-switch tax).

**c=1 round-trip** (pure per-request latency, RPS = 1/latency; server on core 0,
load on core 1):

| runtime      | c=1 RPS | p50    | p99   |
| ------------ | ------- | ------ | ----- |
| **celld hello** | **20.8k** | **43 µs** | 99 µs |
| deno         | 55.7k   | 15 µs  | 38 µs |
| bun          | 57.4k   | 14 µs  | 39 µs |
| node         | 45.2k   | 17 µs  | 54 µs |

**This is the decisive number.** celld's per-request path is **43 µs vs Deno's
15 µs** — a ~28 µs tax that is the `tokio → std::mpsc → worker thread → oneshot →
back` handoff (two context switches + futex wakeups) plus eager `make_request`.
Deno/Bun run the handler **in-thread** and never pay it. **Hello cannot reach 90k
while every request crosses that thread boundary**; removing it (Stage 2) is what
pulls 43 µs toward ~15 µs where 90k+ lives.

## What the reference runtimes do (and celld doesn't)

Both `~/src/deno3` and `~/src/deno` avoid the per-request cross-thread handoff
entirely. The isolate and the HTTP server share a thread; the request handler is
invoked **synchronously**, in-thread, with typed args and lazy field access.

**deno3** (`src/async_rt.rs`, `src/ops.rs`, `src/runtime.rs`) — the clean model:

- **One `current_thread` tokio per isolate**; `block_on` drives the reactor and
  V8 lives on the same thread (`V8_ISOLATE_PTR` thread-local).
- **`call_js_direct(cb, &[CallArg])`** invokes the JS handler synchronously with
  typed args (`Str`/`Num`/`Bytes`/`Bool`) — **no JSON, no CString, no channel**.
- **`submit_sync`** pushes a synchronously-settled op result straight to
  `COMPLETIONS`, **bypassing `tokio::spawn`** — a sync handler pays no task spawn.
- **Response by thread-local struct**: `op_set_http_response` writes
  `HttpResponseParts` into a thread-local, read back with **zero parsing**;
  `op_set_http_response_str(status, body)` is a fast path for
  `new Response(string)` that skips the headers JSON entirely.
- **Lazy request headers**: `op_get_request_headers` returns them only if the JS
  actually reads `.headers` (sentinel `""` until then).

**deno** (`ext/http/http_next.rs`) — same idea at scale: a per-connection driver
(`serve_http11_raw`) on the isolate's thread calls a `ServerCallback` that maps
the request to a response via a **slab** of request/response slots (the JS gets
an index and reads fields lazily via `op2` **V8 fast-API** ops), never
serializing the request across a thread boundary.

The common ceiling-setter celld hits and they don't: **a per-request
`tokio → mpsc → dedicated JS thread → oneshot` handoff.** That is what caps even
hello at 52k; Deno has no such hop and hits ~85–147k on the same box.

## The fix — staged, each stage measured

### Stage 1 — collapse the worker→cell double-hop for local cells  ⟶ target ~60k

The cell isolate **already loads the full worker `src`** (`spawn_cell` →
`Worker::load(src, …, owned=&[scope])`) and **already records its owned scopes**
(`inject_routing` sets `__cell.owned[scope] = true`). So a cell isolate can run
the worker's `export default fetch`, and `env.NS.get(id)` where `id` is the
isolate's own scope can call the DO **in-isolate** — no op, no second isolate, no
`tokio::spawn`.

Two changes:

1. **JS** (`makeNamespace.get(id).fetch`): if `__cell.owned[scope]`, call
   `__dispatchTo(scope, …)` **directly in-isolate** instead of the async
   `__do_call`. (`__dispatchRpc` gets the same shortcut.)
2. **Ingress**: dispatch the request to a **cell isolate** running the worker
   `fetch` (new `CellJob::WorkerFetch`), not to the stateless worker pool, when a
   local resident cell can serve it. For a single-cell app every request lands
   on that cell and resolves fully in-isolate; for a request whose
   `env.NS.get(id)` targets a *different* scope, the code falls back to today's
   `__do_call` host hop (one cross-thread hop, ≈ the 64k direct path — still 5×
   better than 12k).

Expected: the single-cell DO path stops paying the worker round trip and
approaches the measured 64k direct-cell ceiling.

### Stage 2 — remove the remaining per-request cross-thread hop  ⟶ target ≥90k  ✅ PROTOTYPED

**Implemented** behind `CELLS_INPROC` (hello/worker path only, `crates/celld/
src/main.rs`): each worker isolate runs **its own hyper server on the shared port
via `SO_REUSEPORT`** (`inproc_worker` + `inproc_serve_one` on a `LocalSet`, so a
`!Send` V8 isolate serves its own connections). A request is parsed and
dispatched into V8 **on the same thread** — no `WorkerPool`, no `mpsc`, no
`oneshot`, no cross-thread handoff. hello resolves synchronously, so `fetch`
never nests a runtime (`js::run_loop` only `block_on`s if a promise is still
pending). Correctness verified; async handlers + DO/ws/rpc are out of this
probe's scope (they need the deno3-style cooperative event loop).

**Measured on the box (hello, 2 vCPU):**

_c=1 round-trip, 1 core (isolates the per-request path):_

| model                | c=1 RPS | p50    |
| -------------------- | ------- | ------ |
| base (mpsc handoff)  | 18.6k   | 48 µs  |
| **inproc (in-thread)** | **31.0k** | **27 µs** |

The **28 µs mpsc tax dropped to ~12 µs** — 48→27 µs/request. (The residual 12 µs
over Deno's 15 µs is eager `make_request`; Stage 3.)

_aggregate, both cores, load-gen sharing the box:_

| model                | c=50  | c=100 | c=200 |
| -------------------- | ----- | ----- | ----- |
| base mpsc (2 workers) | 58.5k | 64.9k | 65.9k (ceiling) |
| inproc w=2           | 72.7k | 77.3k | 83.9k |
| **inproc w=4**       | **80.2k** | 81.9k | **86.1k** |

The mpsc model plateaus at ~66k (every request funnels through the channel);
**in-thread serve reaches 86k** — at the 90k target once the co-located load
generator's ~0.5-core theft is accounted for (same handicap the Deno anchor
carries). More threads than cores helps here because `SO_REUSEPORT` spreads
connections with no channel to serialize them.

**Verdict: the restructure works.** Removing the intermediate — not optimizing it
— closes the gap. Next: Stage 3 marshaling to take the 27 µs toward Deno's 15 µs
(clears 90k outright), then extend the in-thread serve model to cells with the
cooperative event loop so async handlers and the DO path get the same treatment.

### Experiment: single tokio + thread-local isolate pool (V8 inline)

Tests the "one multi-thread tokio, run V8 inline on the worker thread that picked
up the request, thread-local isolate (no channel, no migration, no unsafe)"
model. Flag `CELLS_POOL`; `CELLS_TOKIO_THREADS` sweeps the worker count.

| model                          | c=1        | c=50  | c=100 | c=200 |
| ------------------------------ | ---------- | ----- | ----- | ----- |
| base (mpsc handoff)            | 16.4k/53µs | 55.6k | 70.4k | **71.7k** |
| **pool (thread-local inline)** | 22.2k/**36µs** | 61.8k | 57.5k | 57.2k |
| inproc (per-thread reactor)    | 29.9k/28µs | 79.2k | 77.1k | **76.9k** |

pool tokio-thread sweep (2 vCPU): c=200 = 66k (2t) / 63k (4t) / 69k (8t) / 62k
(16t) — **flat; more threads don't help.**

**Findings:**

1. **Removing the channel cuts latency** — pool c=1 is 36 µs vs base's 53 µs. The
   mpsc/oneshot handoff was ~17 µs of the path, gone. The instinct is confirmed
   at c=1.
2. **But inline V8 on a *shared* multi-thread reactor doesn't scale under load** —
   pool plateaus at ~66k, *below* the mpsc base (72k), and adding tokio threads
   doesn't move it. Running V8 inline **blocks the tokio worker thread**; with
   only 2 cores, when both threads are in V8 there is nobody left to accept
   connections or drive I/O — the shared reactor starves. The mpsc model, for all
   its per-request cost, keeps I/O threads and V8 threads *separate*, so it
   pipelines better at high concurrency. Extra tokio threads just add more
   thread-local isolates fighting over 2 cores (context-switch thrash), which is
   why 16 threads is the *worst*.
3. **Per-thread reactors win** — inproc (each thread its own hyper accept loop via
   `SO_REUSEPORT`) is best on *both* latency (28 µs) and load (77k), because each
   core runs the whole accept→parse→V8→respond pipeline for its *own* connections
   with **no shared reactor to starve and no cross-thread coordination**.

**Conclusion — the "each thread has its own tokio" shape is not a smell; it is the
answer, and the measurement proves it.** The single-multi-thread-tokio hope dies
on reactor starvation: you cannot run CPU-bound V8 inline on the same small pool
of threads that must also drive I/O. The right architecture is **one event loop
per core**, each owning its isolate(s) and its own accept loop — workerd's and
Deno's shape — reached here via `SO_REUSEPORT`. The thread-local pool's value is
narrow (it proves the channel is pure latency cost); it is not the production
model. Productionizing = the inproc per-core-reactor model + the cooperative
`run_loop` (no `block_on`) so async handlers ride the same loop.

### Stage 3 — cooperative event loop (no `block_on`), async on the reactor  ✅ PROTOTYPED

The per-core reactor only served *sync* handlers because celld's `run_loop`
drives async ops with `asyncrt::block_on` — which would park a reactor thread.
Fixed behind `CELLS_COOP`: a poll-driven dispatch that never blocks the loop.

- `Worker::fetch_begin` runs the handler and `settle`s it; a **synchronously
  resolved** promise returns `Done` with **no op spawn and no await** (the hot
  path — hello, sync-storage DOs). A pending promise returns `Pending(Global)`.
- `coop_drive` (on the reactor) then spawns the handler's ops **onto the same
  runtime** and `.await`s their completions, feeding each to `fetch_pump` until
  the promise settles. No `block_on`.
- `asyncrt` now holds its runtime as `Rc` so the reactor `block_on`s serving on
  one clone while ops spawn onto the same runtime via `handle()` — **one runtime
  per thread**, killing the redundant-second-runtime bug.
- A per-isolate `tokio::Mutex` **input gate** serializes requests so the
  per-thread op queue is never shared between concurrent handlers (this *is* the
  DO input gate); concurrency comes from the multiple reactor threads.

**Correctness (async worker, `CELLS_COOP`):** `GET /` → `sync-ok` (sync path),
`GET /timer` → `{"waitedMs":31}` (a real `setTimeout(30)` awaited), `GET /chain`
→ `{"ticks":5}` (five sequential awaits). Async handlers work with **zero
`block_on`**, driven entirely on the reactor runtime.

**Sync hot path is barely touched** (hello, INPROC w=4):

| path              | c=1        | c=50  | c=200 |
| ----------------- | ---------- | ----- | ----- |
| inproc (sync only) | 28.6k/30µs | 74.1k | 81.8k |
| inproc + coop     | 28.3k/**30µs** | 69.1k | 78.2k |

c=1 is **identical** — the sync fast path adds no op spawn, no await, no region.
The ~5% under load is the input-gate mutex (refinable: skip the gate for
requests that settle synchronously). Async requests hold their isolate across the
await (the acknowledged cost — the isolate is the gate), so async throughput is
bounded by isolate count × handler latency; that's what more isolates in the pool
are for.

**This closes the loop:** per-core reactor (Stage 2) + cooperative dispatch
(Stage 3) = the full workerd/Deno shape — no channels, no cross-thread handoff,
no blocking, sync fast and async correct — on celld's own runtime.

### Stage 2 (original note) — remove the remaining per-request cross-thread hop

64k is the ceiling of *one mpsc hop + oneshot per request*. To pass it we adopt
deno3's in-thread serve for the hot path: the cell's own thread runs the HTTP
connection handler and calls the DO **synchronously** (à la `call_js_direct`),
so an owned-cell request never crosses a channel. Concretely:

- give each resident cell thread its own accept path (SO_REUSEPORT on the listen
  port, or an ingress that hands the raw connection to the owning cell thread),
- replace the `CellJob::Fetch` → oneshot round trip with a synchronous in-thread
  dispatch for the common owned-cell case,
- carry the request as **typed args + lazy fields** (no JSON headers, no
  byte-array response body — return the body as a V8 string/ArrayBuffer),
- add a `new Response(string)` **sync fast path** mirroring
  `op_set_http_response_str`.

This is the change that takes the single cell from ~64k to Deno territory.

### Stage 3 — marshaling cleanups (compounds with 1–2)

- Response body currently crosses as a **JSON array of byte values**
  (`Uint8Array.from(r.bodyBytes)`); switch to a V8 string / external
  ArrayBuffer. Cheap and helps every non-trivial body.
- Headers cross as JSON on both sides; make them lazy (deno3's
  `op_get_request_headers` sentinel) so the hello/trivial path never touches
  them.

## Prototype status — Stage 1 landed (flag-gated), 3.4× measured

Implemented behind `CELLS_INLINE_WORKER` (default off, zero behaviour change
otherwise):

- `CellJob::WorkerFetch` + `Worker::worker_fetch_and_reply` run the worker
  `export default fetch` **inside a resident cell isolate**, pumping that cell's
  job receiver so nested dispatch resolves in-thread.
- JS `env.NS.get(id).fetch()` / `.rpc()` take an **in-isolate `__dispatchTo` /
  `__dispatchRpc`** branch when `__cell.owned[scope]` — no `__do_call` host hop.
- Ingress routes a plain request to a resident cell isolate (falls back to the
  stateless worker pool when none is resident or on WS upgrade).

**Measured on the box (`knight-spin`, cellbench single cell):**

| path                        | c=20   | c=50   |
| --------------------------- | ------ | ------ |
| baseline (`__do_call` hop)  | 11.5k  | 11.9k  |
| **inline worker (Stage 1)** | **35.8k** | **40.6k** |

**3.1–3.4×**, p50 1.46 ms → 0.49 ms, p99 5.9 ms → 1.5 ms. Correctness verified:
cellbench returns correct bodies; the `router` multi-cell fixture increments
`alice` 1→4 and keeps `bob` independent with **zero errors** — a request whose
`env.NS.get(id)` targets a *different* resident cell correctly falls back to the
`__do_call` hop.

### Why 40k and not the 64k direct-cell ceiling

Running the worker `fetch` in-isolate still constructs the request **three
times** (worker `make_request` → `env.NS.get().fetch` re-wraps → `__dispatchTo`
`__makeRequest`) and pumps **two** event contexts (worker + DO) in the one
isolate. The direct `/__do` path does one of each. Stage 3's marshaling cleanups
(single request object, string/ArrayBuffer body, lazy headers) close most of
this; Stage 2 (in-thread serve, drop the ingress→cell mpsc hop) is what takes it
past 64k toward the 90k target.

### Next

- Stage 3 marshaling cleanup is cheap and stacks on Stage 1 — do it next and
  re-measure (expect ~50–60k).
- Stage 2 (in-thread serve) is the larger change that reaches ≥90k; scope it
  against the WS/alarm reentrancy paths before implementing.

## Reproduce

```
# T2 full DO path
bombardier -c 50 -d 10s http://127.0.0.1:8080/
# T1 direct-to-cell (skips worker + __do_call)
bombardier -c 50 -d 10s -m POST -f dobody.json \
  -H 'content-type: application/json' http://127.0.0.1:8080/__do/Bench:b1
```
where `dobody.json` = `{"url":"http://cell/","method":"GET","body":"","headers":[]}`.
