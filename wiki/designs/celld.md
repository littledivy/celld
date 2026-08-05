# celld: clean-sheet core, reused adapters

> **Status: SHIPPED at `377ba9b` (2026-08-03) — the deterministic core was
> promoted to the in-tree engine.** The activation/residency/ownership core
> now drives the real V8, SQLite, ltx, S3, peer, deployment, CMCP, alarm,
> asset, service-binding, Worker Loader, HTTP, and WebSocket adapters, and
> the private deterministic and process corpora plus the release lab
> exercise the same binary. Current architecture is documented in
> [`../engine/decision-core.md`](../engine/decision-core.md); this page
> keeps the hypothesis and the laws that drove the rewrite.

## Hypothesis (validated)

Starting the daemon around an authoritative deterministic core is simpler
than trying to extract purity from an executor whose maps, atomics,
registries and tasks already own lifecycle state.

This was not a rewrite of V8, SQLite, bindings, HTTP or WebSocket
implementation — those were proven adapters, copied and reshaped around
effects. It was a rewrite of who owns decisions and coordination state.

The architectural contract is exact:

```text
State + Event -> State + Effects
```

- `celld/crates/logic` owns every behavioral transition.
- `celld/crates/celld` performs effects and turns completions into events.
- `tests/dst` performs the same effects with virtual, faulted adapters.
- adapter state may represent concrete resources, but may not independently
  decide lifecycle policy.

## Laws

1. **One authority.** A fact such as resident, published, waiting, fenced,
   hibernating or remotely owned exists once in core state. Adapter registries
   are materialized effects, not a second truth.
2. **All nondeterminism is input.** Time, randomness, storage results, task
   completion, cancellation, peer answers and resource closure arrive as
   events.
3. **Every asynchronous effect is versioned.** An operation ID identifies the
   state generation which requested it. Obsolete completions cannot advance a
   newer phase.
4. **Ambiguity is explicit.** A timeout is not a definite failure. Effects
   report definite versus ambiguous completion, and the core reconciles or
   compensates.
5. **Invalidation has cleanup.** Ignoring a stale completion is insufficient
   when the effect may have created a runtime or published a route. Retired
   start/publish operations produce idempotent compensating stop effects.
6. **State advances serially.** Production may execute effects concurrently,
   but completions re-enter one transition boundary. Locks protect adapter
   resources; they do not compose policy.
7. **Every production slice has two teeth.** Deterministic tests revert the
   state/effect rule; a process conformance test proves the copied adapter
   performs and reports the effect faithfully.

## What was copied and what was not

Copied: adapter implementation, fixtures and compatibility behavior — V8
isolate creation and workerd-compatible shims, bindings and deployment
metadata parsing, SQLite storage, replication lifecycle and replica restore,
HTTP/streaming/WebSocket codecs, peer auth and S3 client construction.

Not copied: the old orchestration container — `Ctx` as the authority for
lifecycle state, `ensure_cell`'s imperative decision tree, independent
residency/activation/wake/routing maps, maintenance tasks deciding policy
while performing I/O, and caches whose invalidation rules lived only at call
sites. An adapter can keep handles, channels, sockets and cached bytes; the
core owns whether those resources should exist and which generation they
serve.

## Lessons the bring-up recorded (kept; the step-by-step narrative is not)

- A boolean node-liveness result could not produce a real remote route; the
  event now carries the verbatim lease record plus sampled time, leaving
  both liveness and routing decisions in the core.
- The first process executor awaited effects inline, which would have
  recreated the 2026-08-01 partition bug. It was replaced, not papered over:
  one actor serializes core events while its mailbox and independent effect
  futures are polled together, in owned `FuturesUnordered` sets — no Tokio
  task per effect or request.
- Renewal and fencing are versioned `ScheduleTimer` effects, not a `Clock`
  trait or a generic tick; a fake-S3 tooth leaves renewal HTTP unresolved
  and proves the monotonic fence still exits with code 3 near its TTL.
- The first JS hello-world was a performance gate: a hard floor of 50k
  requests/second (design target 90k) for the prewarmed stateless release
  build, so the state/effect actor could not silently become a warm-path
  bottleneck. Publication stays separate from isolate startup so a started
  runtime cannot imply residency.
