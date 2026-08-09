# DO-call dispatch: the real cap is the single core loop, and the DST only guards the core

**Status: RESEARCH (2026-08-04).** Answers "can we cut the DO-call round-trip, and
would the DST catch it if we got it wrong?" before writing code.

## The measurement

DO hello-world (Worker `fetch` → `env.HELLO.get(id).fetch()` → `"hello"`, no DB),
mac localhost, after the always-pool entry change (4329d55):

| path | rps | note |
| --- | ---: | --- |
| stateless worker | ~90k | one routing round-trip skipped entirely |
| DO hello, W=4 | ~30k | one routing round-trip, through the core loop |
| **DO hello, 100 DOs / 100 isolates** | **~26k** | **no better than one DO** |

The 100-DO result is the key one: throughput does **not** scale with the number of
cells. The ceiling isn't the isolates — it's that **every DO call routes through
the single main event loop** (`do_call_rx` → `dispatch_do_call` → `app.request` →
`Event::Request`), which is one thread processing routes serially.

## Why the round-trip exists — it is the eviction/fence interlock

`app.request` is not just "which node owns this cell." Handling `Event::Request`,
the logic core mints a `RequestId` and records it in `active_requests`
(`celld-logic` State) — an **eviction pin**: while it is held, the cell cannot be
evicted or have its epoch retired out from under an in-flight call. `gate_pinned`
does the same for a write's output-gate window. The `activity` guard releases the
pin (another core event) when the call finishes.

So the serial core round-trip *is* the mechanism that makes a DO call safe against
a concurrent eviction/fence. It is not incidental serialization.

## What the DST guards — and what it would miss

`simulate(seed, bug)` drives **one** `State` per seed under seeded random arrivals,
releases, evictions, ownership CAS, and injected faults, across many cells and
nodes. It asserts exactly the races that matter here:
- `a_gated_write_blocks_eviction_until_released` — a pinned cell is not evicted;
- `fencing_fails_an_inflight_output_gate` / `fencing_bypasses_an_inflight_durability_proof`;
- `failed_durability_proof_cancels_eviction_and_keeps_routing`.

But it drives the **core's decisions only**. It models the core deciding to pin,
fence, evict, route. It does **not** model the runtime's threads, the isolate
dispatch, or any pin taken *outside* the core.

**Therefore the naive fast-path is a trap.** If `dispatch_do_call` skips
`app.request` and instead checks the runtime's published-cell registry and
dispatches directly, its "pin" lives in the runtime, not `active_requests`. The
core's eviction logic never sees it, and — critically — **the DST would stay green
while a real eviction raced the fast-path dispatch**, because the DST never models
a pin the core didn't issue. We would ship an RPO-class bug with a passing DST.
This is the concern, confirmed: *the guardrail cannot catch a safety decision moved
out of the core.*

## The rule this yields

Any faster DO-call path must **still mint and release its pin through the core**
(`active_requests`/`gate_pinned`), so the existing DST races transfer unchanged.
The speedup has to come from somewhere other than bypassing the core's pin.

## Refinement: the core is a *separate* single-threaded task

`run(self, rx)` (main.rs:930) is its own task and the sole owner of the core
`State`; the dispatch loop (main.rs:4993) is a different task. So the round-trip is
a genuine **cross-task** `Message::Request` to a serialized core — not a
collapsible self-hop — and the DO call first detours through the dispatch task
(`DO_CALL_TX` → spawn `dispatch_do_call`) before it even reaches the core. Per DO
call the core task handles **two** messages: `Message::Request` (route + mint the
`active_requests` pin) and, on the activity guard's drop, the pin **release**. At
~30k DO/s that is ~60k serialized core messages/s — the core task is the ceiling
(`fetch_cell` goes straight to the cell isolate, not through the core).

So "#1" is really *reduce the core task's per-DO-call load*, and it's more
architectural than "cut a few awaits."

## Options that keep the pin in the DST-covered core

1. **Cheapen the core's per-DO-call load (keep it serial).** Concrete levers, each
   DST-covered (they only change *how* the core is invoked, not its decisions):
   (a) route the DO call *directly* as a core message instead of detouring through
   the dispatch task's `DO_CALL_TX` + `app.request`, removing one task hop; (b)
   fold the pin **release** into the routing reply's lifecycle so a resident-local
   call costs one core message instead of two (the core auto-releases when the
   dispatched fetch reports done, rather than waiting for a separate drop message);
   (c) trim per-message allocation in `handle_message`/`drive` on the resident hot
   path. Bounded — still one core thread, so a few×, not orders — but safe and
   immediate. **Caution:** do not move fetch-awaiting onto the core task; keeping
   it lean (routing only, `fetch_cell` off-task) is why it sustains 60k msg/s.

2. **Shard the core by cell — FUTURE IDEA, not scheduled.** The scalability answer
   if per-node DO throughput ever needs to scale past what one core thread gives
   (well beyond today's needs): run N logic-core `State` shards, each single-
   threaded and *individually* DST-coverable, partitioned by cell id, so DO calls
   to different cells route in parallel with `active_requests`/eviction staying
   per-shard. The cost is real: cross-shard ownership handoff, node-wide
   pressure/lease spanning shards, shed/evict accounting — and, non-negotiably,
   **extending the DST to drive multiple shards and their interleavings before the
   split lands** (the guardrail must be able to fail first). Parked here as a
   direction to revisit, deliberately not started; option 1 covers current needs.

3. **Core-issued pin leases with runtime reuse (middle path, risky).** The core
   grants a short-lived pin *lease* for a (cell, epoch) that the runtime may reuse
   for a window without a round-trip; the core revokes on eviction/fence. This
   keeps the *authority* in the core but puts a coherence window in the runtime —
   which is exactly the kind of thing the DST does not model today. Only viable
   with new DST coverage of lease grant/reuse/revoke interleavings. Higher risk
   than sharding for less clarity; deprioritize.

## Option 1 attempts — measured, and it's structural (2026-08-04)

Two levers tried, both DST-safe, both **null**:

- **(b) Fold the two release messages into one.** The activity drop sent
  `AlarmObserved` + `ActivityFinished` (plus `Request` = 3 core msgs/call); folded
  the alarm observation into `ActivityFinished` for 2/call. DO hello unchanged
  (W=4 30k→29.5k, noise). **So the core task is not message-bound** — reducing its
  message count did nothing. (Kept anyway: it's a correct simplification.)
- **(c) Trim `dispatch_do_call`'s hot path.** Inspected: `Dispatcher` is a
  two-boolean stack struct (no heap, touched only on redispatch-failure) and the
  upgrade-header scan is a few string compares. Nothing meaningful to trim — the
  change would be a no-op.

Conclusion: the ~30k DO ceiling is **structural**, not micro-cost. Per call the
single dispatch path pays a boxed future + two oneshots (route reply, fetch reply)
and one **mandatory** core round-trip — mandatory because it mints the
`active_requests` pin, and the invariant forbids pinning outside `celld-logic`.
None of that is trimmable while keeping the pin in the DST-covered core. Option 1
is exhausted; the only lever left that respects the invariant is parallelism
(option 2).
- **Future: option 2** (shard the core) — parked, not scheduled; revisit only if
  per-node DO throughput must scale past one core thread, and only after extending
  the DST to model multi-shard interleavings.
- **Invariant for both:** never take a DO-call pin outside `celld-logic`. That is
  the one line the DST cannot police, so it is the line neither option crosses.
