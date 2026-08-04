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

## Options that keep the pin in the DST-covered core

1. **Cheapen the round-trip (keep it serial).** Cut async hops per `Event::Request`
   (the `do_call_rx` → future → `app.request` → `Message::Request` → oneshot chain
   is several awaits). Real but bounded — still one thread, so a few×, not orders.
   Fully DST-covered; no new modeling. Good first step, not the endgame.

2. **Shard the core by cell — the scalability answer.** Run N logic-core `State`
   shards, each single-threaded and each *individually* DST-coverable, partitioned
   by cell id. DO calls to different cells land on different shards and route in
   parallel; `active_requests`/eviction stay per-shard, so each shard keeps every
   current DST guarantee. The hard parts are cross-shard: ownership handoff between
   shards, node-wide pressure/lease that must see all shards, and the shed/evict
   accounting. **This must not ship before the DST is extended to drive multiple
   shards and their interleavings** — otherwise we are back to an un-guarded
   safety change. Extending the DST is the prerequisite, not an afterthought.

3. **Core-issued pin leases with runtime reuse (middle path, risky).** The core
   grants a short-lived pin *lease* for a (cell, epoch) that the runtime may reuse
   for a window without a round-trip; the core revokes on eviction/fence. This
   keeps the *authority* in the core but puts a coherence window in the runtime —
   which is exactly the kind of thing the DST does not model today. Only viable
   with new DST coverage of lease grant/reuse/revoke interleavings. Higher risk
   than sharding for less clarity; deprioritize.

## Recommendation

- Land option 1 first (cheapen the serial round-trip): safe, DST-covered, immediate.
- Treat option 2 (shard the core) as the real fix, and **do the DST extension
  first** — teach `simulate` to drive multiple shards, cross-shard ownership moves,
  and node-wide pressure spanning shards, and add the eviction-races-a-cross-shard-
  dispatch scenario. Only then implement the shard split. The order is deliberate:
  the guardrail must be able to fail before the change that could break it lands.
- Never take a DO-call pin outside `celld-logic`. That is the one line the DST
  cannot police.
