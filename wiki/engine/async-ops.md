# The async-op layer: an event loop for the cell isolate

**Summary.** Built 2026-07-23 (`celld/crates/celld/asyncrt.rs`, `js.rs`).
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
   request; no bookkeeping leaks. The JoinSet *is* the pending set;
   there is no separate counter or completion queue to desync.

The JS thread stays single-threaded — the input gate is untouched
([[spec-sheet]] §single-threaded) — but it is no longer *blocked*: while
a handler awaits, the loop runs the reactor instead of burning a core.

## Hazards (from the 2026-07-23 asupersync review)

The layer was reviewed against asupersync's structured-concurrency
invariants the day it was built. Most of what that surfaced is now
**closed by construction**, not patched: the panic-hang (an op future
that panicked skipped its completion push and parked `run_loop`
forever), orphan tasks outliving their request, the
`PENDING`/`COMPLETIONS` desync, and the `unsafe Send` assertion all
died when the JoinSet region replaced the global-counter design; the
handler budget is a structural `timeout` (30 s, policy); the per-call
`reqwest::Client` became one thread-local client.

**The one hazard that remains open, and that the code neither fixes nor
mentions: a cancelled cross-node hop is an at-least-once ambiguity.**
`env.DO.get(id).fetch()` on a remotely-owned cell proxies a possibly
mutating request to the owner. If the local request is cancelled (region
close, budget expiry, client abort) after the peer has committed, the
effect is real and remote while the local side has no record of it — no
region abort can undo it. asupersync's reserve/commit discipline
prevents local half-sends only; the distributed half needs **idempotency
keys / explicit at-least-once semantics on the proxy hop**, and there
are no idempotency keys anywhere in the engine (verified by search,
2026-08-04). Alarms already lean at-least-once explicitly; the proxy
path must never *silently* treat a cancelled hop as "didn't happen."
This is a protocol property, not a structural one, so it cannot be
closed by the region.

Meta-lesson kept from that review: every hazard above is a schedule- or
failure-path bug invisible to happy-path tests. The invariants belong as
binary gates — a panicking op yields a rejection, never a hang; no
completion resolves a promise whose request has returned.

## What it unblocks

- **Outbound `fetch`** — HTTP and **HTTPS via rustls**. The DO idiom
  `await fetch("https://api…")` works; measured against `example.com`
  it returns the real 559-byte body, byte-identical to workerd.
- **Timers** — `setTimeout` is `__op_timer(ms).then(cb)`; `await new
  Promise(r => setTimeout(r, n))` resolves after ~n ms.
- **Cross-node `env.DO.get`** — `__remote_fetch` became async: the proxy
  hop is awaited off-thread instead of blocking the isolate (removes
  [[dispatch]] edge #1). Routing re-validated after the change.

## Validated, 2026-07-23 (road-crib)

`async` fixture — a DO that awaits a timer, an outbound fetch, and
storage. Differential against workerd (`wrangler dev`), byte-identical:

| path            | celld                    | workerd                  |
| --------------- | ------------------------ | ------------------------ |
| `/timer`        | `{waitedMs:31}`          | `{waitedMs:30}` (±1 ms)  |
| `/fetch` HTTPS  | `{status:200,len:559}`   | `{status:200,len:559}`   |
| combined+state  | `n` increments, no loss  | (same contract)          |

## Sources

deno3 `src/async_rt.rs` + `src/runtime.rs` event loop (read 2026-07-23,
ry's own runtime — the model this follows); celld
`crates/celld/asyncrt.rs`, `crates/celld/js.rs`; asupersync README
(github.com/Dicklesworthstone/asupersync, read 2026-07-23) for the
hazard review. Cross-ref [[dispatch]], [[compat-differential-testing]]
(the workerd oracle), [[v1-failure-modes]] class 6, [[spec-sheet]]
(single-threaded contract intact).
