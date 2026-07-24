# The async-op layer: an event loop for the cell isolate

**Summary.** Built 2026-07-23 (`crates/celld/src/asyncrt.rs`, `js.rs`).
celld's first cut drove a handler with a busy-loop —
`while promise.state()==Pending { perform_microtask_checkpoint() }` —
which only ever settles a *synchronous* promise chain. Any DO that
`await`s real async work (a timer, an outbound `fetch`, a cross-node
hop) would spin forever: nothing progresses the host future, so the
promise never resolves. The async-op layer replaces that busy-loop with
a real event loop, modelled closely on deno3's `async_rt`. It is the
unblock the routing work named as edge #1, and the thing that lets
arbitrary DO code — including the motivating case, **a DO calling an LLM
API over HTTPS** — actually run.

## The mechanism (op → promise → completion → resolve)

1. An **async op** (`__op_fetch`, `__op_timer`, `__remote_fetch`)
   `enqueue`s its future (returning a `u64` id), creates a
   `PromiseResolver`, stores it under that id (`PROMISES`), and returns
   the **promise** to JS. The op never blocks and never spawns —
   spawning is the region's job (below).
2. **`run_loop`** (replacing the busy-loop in `fetch`/`dispatch_to`/
   `fire_alarm`) **owns the region**: a per-request `tokio::JoinSet`.
   Each pass it drains newly-enqueued ops into the JoinSet, runs the
   microtask checkpoint (firing `.then` continuations, which may enqueue
   more), checks whether the top-level promise settled, and otherwise
   blocks on `join_next_with_id()` (bounded by the handler budget) to
   resolve the next completed op. A completed op resolves its promise; a
   panicked/aborted op arrives as a `JoinError` and *rejects* it.
3. **Region close**: any exit path drops the JoinSet — aborting every
   still-pending op — and purges their resolvers. No task outlives the
   request; no bookkeeping leaks. This is the structural guarantee
   ([[async-op-hazards]]): the failure class is gone by construction, not
   patched. The JoinSet *is* the pending set; there is no separate
   counter or completion queue to desync.

The JS thread stays single-threaded — the input gate is untouched
([[spec-sheet]] §single-threaded) — but it is no longer *blocked*: while
a handler awaits, the loop runs the reactor instead of burning a core.

## What it unblocks

- **Outbound `fetch`** — HTTP and **HTTPS via rustls**. The DO idiom
  `await fetch("https://api…")` works; measured against `example.com`
  it returns the real 559-byte body, byte-identical to workerd.
- **Timers** — `setTimeout` is `__op_timer(ms).then(cb)`; `await new
  Promise(r => setTimeout(r, n))` resolves after ~n ms.
- **Cross-node `env.DO.get`** — `__remote_fetch` became async: the proxy
  hop is awaited off-thread instead of blocking the isolate (removes
  [[worker-do-dispatch]] edge #1). Routing re-validated after the change.

## Validated, 2026-07-23 (road-crib)

`async` fixture — a DO that awaits a timer, an outbound fetch, and
storage. Differential against workerd (`wrangler dev`), byte-identical:

| path            | celld                    | workerd                  |
| --------------- | ------------------------ | ------------------------ |
| `/timer`        | `{waitedMs:31}`          | `{waitedMs:30}` (±1 ms)  |
| `/fetch` HTTPS  | `{status:200,len:559}`   | `{status:200,len:559}`   |
| combined+state  | `n` increments, no loss  | (same contract)          |

## Honest edges (next layers)

- **Headers and streaming bodies** are not yet forwarded through `fetch`/
  the proxy — request/response are status + full text. Streaming is the
  next op family (chunked read/write ops, as deno3's `op_fetch_body`).
- **`waitUntil`** (background work after the response) is unmodelled —
  `run_loop` returns as soon as the top-level promise settles, so a
  dangling promise is dropped. Fine for request/response; needed before
  fire-and-forget patterns.
- One current-thread runtime **per cell**; at high cell density a shared
  pool may be better. Not measured yet.

## Sources

deno3 `src/async_rt.rs` + `src/runtime.rs` event loop (read 2026-07-23,
ry's own runtime — the model this follows); celld `asyncrt.rs`, `js.rs`.
Cross-ref [[worker-do-dispatch]] (edge #1), [[compat-differential-testing]]
(the workerd oracle), [[spec-sheet]] (single-threaded contract intact).


