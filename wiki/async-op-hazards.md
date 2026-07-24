# Async-op hazards: lessons from asupersync for celld's event loop

**Summary.** ry, 2026-07-23, after we built the async-op layer
(`crates/celld/src/asyncrt.rs`, `js.rs` `run_loop`): "I'm slightly
afraid of spawning futures randomly — maybe `tokio::spawn` is a mistake?"
Read against
[asupersync](https://github.com/Dicklesworthstone/asupersync) — a small
Rust runtime whose whole thesis is that task lifecycle should be
**structural, not conventional**. We are not adopting it (too small to
depend on), but its invariants name real footguns in what we just wrote.
One is a live bug. `tokio::spawn` is not the mistake; the **unstructured,
obligation-leaking shape** around it is.

## asupersync's thesis, compressed

> "Cancellation can abandon partial effects, detached tasks can outlive
> their owner, cleanup may be best-effort, and schedule-dependent
> failures can be difficult to reproduce."

Its answer: every task is owned by a region that waits for its children
to quiesce; cancellation is an explicit state machine
(`Running → CancelRequested → Cancelling → Finalizing → Completed`);
channel sends are two-phase (`reserve` then `send`) so a cancel drops
cleanly; outcomes form a severity lattice `Ok < Err < Cancelled <
Panicked`; six invariants are Lean-checked, notably **single-owner**,
**region-close quiescence**, and **no obligation leaks**.

We do not need regions or Lean. We need the one property those exist to
guarantee: **an in-flight future can never leak its bookkeeping.**

## The live bug — a panicked op future hangs the handler

`submit_future` (`asyncrt.rs`) decrements `PENDING` and pushes the
`Completion` *after* `fut.await`:

```rust
tokio::spawn(UnsafeSendFut(async move {
    let (ok, s) = match fut.await { Ok(v) => (true, v), Err(e) => (false, e) };
    PENDING.with(|p| ...saturating_sub(1));      // ← skipped on panic
    COMPLETIONS.with(|c| c.push(Completion{..})); // ← skipped on panic
    WAKE.get().unwrap().notify_one();
}));
```

If `fut` **panics** (or the task is aborted), tokio unwinds the task,
neither line runs, and because we drop the `JoinHandle` (fire-and-
forget) the panic is *silently swallowed*. `PENDING` stays > 0 forever.
`run_loop` then observes `pending() > 0`, keeps calling `tick_block()`,
and **parks forever** — the promise never resolves, the request never
returns. This is precisely
[[v1-failure-modes]] class 6 (`poll_fn` hang) and asupersync's "no
obligation leaks" invariant. It is invisible to every happy-path test —
exactly the shape [[ci]] calls the highest-value CI to guard.

**FIXED 2026-07-23** (`asyncrt.rs`, commit after `5988060`): the
obligation is now a `Drop` guard; validated on road-crib — a fetch to a
refused port rejects in 12 ms (not a hang) and the *next* request
succeeds, proving `PENDING` returned to zero. See "Status" below.

**Fix (structural, ~15 lines): make the obligation a `Drop` guard.**
The decrement and the "did it finish?" check must run on *every* exit
path, not just the normal one:

```rust
struct Obligation { id: u64, done: bool }
impl Drop for Obligation {
    fn drop(&mut self) {
        PENDING.with(|p| *p.borrow_mut() -= 1);          // always
        if !self.done {                                   // panic/cancel path
            COMPLETIONS.with(|c| c.borrow_mut().push(
                Completion { id: self.id, ok: false, value: "op aborted".into() }));
            WAKE.get().unwrap().notify_one();
        }
    }
}
```

The spawned future owns an `Obligation`, pushes its real `Completion`
and sets `done = true` on the normal path, then the guard drops. A panic
now becomes a **promise rejection**, not a hang — asupersync's
`Panicked` outcome, achieved with a destructor instead of a lattice.

## The structural footguns (not yet bugs, but latent)

1. **Fire-and-forget = orphan tasks.** `run_loop` returns when the
   *top-level* promise settles, but futures it spawned (a slow outbound
   `fetch`, a pending `setTimeout`) keep running and will push
   completions *after* the request is done — resolving a stale `PROMISES`
   entry or leaking it. asupersync's "region close waits for all
   children." **Recommendation:** give each handler invocation a
   request-scoped set of `JoinHandle`s; on `run_loop` exit, `abort()`
   any still pending and purge their `PROMISES` ids. Minimal region, no
   framework.

2. **No handler budget.** `run_loop` has no wall-clock ceiling; a future
   that never completes with `pending() > 0` parks indefinitely. asupersync
   "publishes explicit cancellation responsiveness bounds."
   **Recommendation:** a per-request deadline; on expiry, abandon
   in-flight ops (via #1), reject the promise, log. Publish the bound as
   a spec-sheet row.

3. **Cancellation after a cross-node send is a partial effect.**
   `op_remote_fetch` proxies a mutation to another node
   ([[worker-do-dispatch]]); if the request is abandoned after the peer
   committed, we have an effect with no local record — asupersync's
   reserve/commit motivation. We already lean at-least-once for alarms;
   **make the same explicit for `env.DO.get` proxy hops**: idempotency
   keys, and never *silently* treat a cancelled proxy as "didn't
   happen."

4. **Ambient global state invites the desync.** The layer is scattered
   statics/thread-locals (`RT`, `PROXY_TX`, `PENDING`, `COMPLETIONS`,
   `PROMISES`). asupersync threads an explicit `&Cx` so authority is
   visible and mis-threading is a type error. Full `Cx` is overkill;
   **the cheap win is to fold the four into one owned struct** created on
   the JS thread and passed to the loop, so single-thread affinity is
   structural and `PENDING`/`COMPLETIONS`/`PROMISES` cannot be mutated
   from the wrong place.

5. **`UnsafeSendFut` is an unproven assertion.** `unsafe impl Send`
   claims "runs only on the JS thread." True *only* while the runtime
   stays `new_current_thread`. If anyone ever makes it multi-thread, or
   captures a V8 handle across an `.await`, that becomes UB with **no
   compile error**. Write the invariant next to the `unsafe`; the type
   system stopped enforcing it the moment we wrote that line.

6. **`reqwest::Client::new()` per call** (`op_fetch`) rebuilds the TLS
   stack every outbound request — no connection pooling, FD churn,
   invisible until p99 moves. Use one thread-local client. **FIXED** —
   one thread-local `HTTP` client, cloned per fetch.

## Status — the region, adopted (2026-07-23)

ry asked the sharper question: *can we structurally avoid this class, not
patch each one?* Yes — and it took one asupersync idea, not its
machinery: **a task cannot outlive the scope that owns it.** celld's
natural scope is one handler invocation; `run_loop` is the region. It now
**owns a `tokio::JoinSet`** of the ops spawned during the handler; every
exit path drops it (aborting survivors) and purges their resolvers. The
Drop-guard patch, the global `PENDING` counter, the `COMPLETIONS` queue,
and `UnsafeSendFut` are **deleted** — the `JoinSet` *is* the pending set,
`join_next_with_id` *is* the completion stream, a panic *is* a
`JoinError` → rejection. Net: less code, and the failure modes are gone
by construction rather than guarded.

Closed **structurally** (impossible, not patched): #0 panic-hang, #1
orphan tasks, the `PENDING`/`COMPLETIONS` desync, #5 `unsafe Send`.
Enforcement of **#2** is structural (a 30 s budget via `timeout`; drop
aborts on expiry) — the number stays policy, publish it as a spec-sheet
row. **#4** substantially addressed (three globals gone; `PROMISES` +
one HTTP client remain, both thread-local). **#6** fixed (thread-local
client). Validated on road-crib: reject-fast (12 ms, with the *real*
reason now), no leak, routing/timer/HTTPS intact.

**#3 cannot be structural** and stays open: a cross-node proxy that
commits on the peer, then gets cancelled locally, is a real remote effect
no local region undoes. asupersync's reserve/commit prevents *local*
half-sends (worth applying to our proxy channel), but the distributed
half needs **idempotency keys / explicit at-least-once** — a protocol
property. Next: idempotency keys on `env.DO.get` hops, then the three CI
assertions below as binary gates.

## The meta-lesson, and why this is a CI concern

asupersync's fifth footgun — "schedule-dependent bugs are impossible to
reproduce" — is the one we have the most defense against and the least
coverage of. Our deterministic simulator
([[deterministic-sim-testing]]) covers the ownership/lease core but
**not the JS event loop**. Every hazard above is a schedule- or
failure-path bug that passes functional tests. They belong as binary
assertions in [[ci]] (the "gate-liveness" row generalises): *`PENDING`
returns to zero after every request; no completion resolves a promise
whose request has returned; a panicking op yields a rejection, never a
hang.* Encode them once, replay forever ([[do-traps]]).

**Verdict on the question.** `tokio::spawn` is fine — deno3 ships the
same pattern and it is proven. What we copied without copying is the
*discipline* around it. Adopt exactly one idea from asupersync now — the
`Drop`-guarded obligation (fixes the live hang) — and schedule the
request-scoped region (#1) and handler budget (#2) as the next hardening
pass. Skip the rest; a Lean-checked capability runtime is not our
business.

## Sources

asupersync README (github.com/Dicklesworthstone/asupersync, read
2026-07-23) — problem statement, cancellation state machine, two-phase
send, outcome lattice, six model invariants. Mapped against
`crates/celld/src/asyncrt.rs` and `js.rs` `run_loop` as built this
session. Cross-ref [[v1-failure-modes]] class 6, [[ci]],
[[deterministic-sim-testing]], [[worker-do-dispatch]], [[do-traps]].


