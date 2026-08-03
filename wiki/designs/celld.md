# celld: clean-sheet core, reused adapters

> **Status: promoted in-tree engine candidate, 2026-08-03.**
> The deterministic activation/residency/ownership core now drives the real V8,
> SQLite, Litestream, S3, peer, deployment, managed-control-plane, alarm, asset,
> service-binding, Worker Loader, AI, HTTP, and WebSocket adapters. Private
> deterministic and production-process corpora plus the existing release lab
> exercise the same binary. Pressure, lazy owner release, and a few
> fault/lifetime audits remain active work; this is not yet a release
> candidate. The unified private gate now stops at the real
> `CELLD_ACTIVATIONS` parity gap rather than maintaining a separate experimental
> lane.

## Hypothesis

Starting the daemon around an authoritative deterministic core is simpler than
trying to extract purity from an executor whose maps, atomics, registries and
tasks already own lifecycle state.

This is not a rewrite of V8, Litestream, SQLite, bindings, HTTP or WebSocket
implementation. Those are proven adapters which can be copied from `celld/`
and reshaped around effects. It is a rewrite of who owns decisions and
coordination state.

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

## Scaffold

The public-shaped workspace mirrors `celld/`:

```text
celld/
  crates/logic/   zero dependencies; the real state machine
  crates/celld/   thin Runtime + EffectSink shell
tests/dst/ private deterministic executor and invariants
```

The first vertical slice owns:

- request-to-cell coalescing;
- owner resolution outcomes;
- explicit owner reads, foreign-node liveness reads, conditional create/takeover
  CAS, rejection and ambiguous-CAS reconciliation;
- a bounded residency budget and FIFO capacity queue;
- acquire → restore → runtime start → publish ordering;
- explicit cleanup after failed publication and eviction;
- local/remote/error reply completion;
- node fencing, in-flight invalidation and late-runtime compensation.

The seeded executor uses a modeled CAS store, delays, reorders and duplicates
completions, and injects definite and ambiguous failures at every activation
stage. Its current invariants are:

- occupied residency never exceeds the configured ceiling;
- a request receives at most one completion;
- no local route is returned before publication;
- capacity moves to waiters in arrival order and only after cleanup;
- stale operation IDs cannot skip an activation phase;
- fencing makes all prior operations unable to serve;
- a runtime which finishes starting after a fence is stopped compensatingly;
- an ambiguously completed ownership CAS is read back and never advances its
  epoch twice;
- under bounded injected failures and continued eviction, every request
  completes.

## What gets copied and what does not

Copy adapter implementation, fixtures and compatibility behavior:

- V8 isolate creation, module loading and workerd-compatible JS shims;
- bindings and deployment metadata parsing;
- SQLite storage implementation;
- Litestream configuration, lifecycle and replica restore;
- HTTP, streaming and WebSocket codecs;
- peer authentication and S3 client construction.

Do not copy their current orchestration container:

- `Ctx` as the authority for lifecycle state;
- `ensure_cell`'s imperative decision tree;
- independent residency, activation, wake and routing maps;
- maintenance tasks which decide policy while performing I/O;
- caches whose invalidation rules live only at call sites.

An adapter can keep handles, channels, sockets, processes and cached bytes. The
core owns whether those resources should exist and which generation they serve.

## Bring-up order

1. **Ownership and node authority — landed.** Owner GET,
   node-lease GET, conditional create/takeover CAS, rejection and ambiguous
   read-back are explicit and execute through the AWS SDK. The core receives a
   verbatim lease record plus sampled time, decides liveness, and retains the
   peer address/protocol in its remote route. Self-node lease acquisition,
   renewal, exact-generation reconciliation, and monotonic fencing use the same
   core. Renewal and fence deadlines are explicit, independently scheduled
   timer effects.
2. **Runnable scripted cell — landed.** An HTTP process executes
   the real effects against in-memory ownership/runtime adapters. Process tests
   prove publish-before-route, warm reuse, cleanup-before-capacity-release and
   retry after failed publication. Its serial core actor polls concurrent HTTP
   commands, storage futures, and timers in owned `FuturesUnordered` sets. It
   does not allocate a Tokio task per effect or request.
3. **V8, deployments and bindings — in progress.** The production V8,
   bindings, SQLite, async-runtime, and wake modules now compile in the normal
   celld build. A stateless pool loads a supplied module and serves a real JS
   response without a per-request core hop. Per-cell V8/SQLite handles now sit
   behind `Restore`, `StartRuntime`, `Publish`, and `StopRuntime`: starting
   retains a non-routable exact-epoch handle, publication exposes it, and stop
   removes it. A private counter tooth proves failed-publication cleanup,
   retry, warm dispatch, eviction, and SQLite-preserving reactivation. Next
   replace environment configuration with deployment metadata and route
   cross-cell calls through core events. Publication remains separate so
   isolate startup cannot imply residency.
4. **SQLite, Litestream and restore.** Copy replication and storage behind
   versioned restore/hibernate/sync effects. The core owns durability gates,
   deadlines and restore-source selection; the adapter owns file/process work.
5. **Peer routing and admission.** Add versioned load samples, reservations,
   distinct-peer traversal, owned activation debt, deadlines and shedding
   notifications to the same residency state—not a parallel router model.
6. **Alarms and maintenance.** Add alarm truth, wake-entry operations,
   hibernation and independent scheduled work as core events. Maintenance
   becomes effect scheduling, not a policy-bearing loop.
7. **Streams and WebSockets.** Copy codecs, but put registration, request-region
   ownership, pending/live publication, pins and cleanup generations in core
   state so abandoned and late resources are deterministically reclaimable.

Each step must leave a runnable vertical path. Avoid a bulk file-copy phase
which recreates `Ctx` before the relevant effect vocabulary exists.

## Decision point

The S3 ownership comparison is favorable. The adapter is a small translation
layer over the same SDK operations, and process tests prove the actual signed
requests use `If-None-Match`/`If-Match`, route live peers, take over expired
owners, and read back a write which committed before returning an error. It
did expose one underspecified core boundary: a boolean node-liveness result
could not produce a real remote route. The event now carries the lease record
and sampled time, leaving both liveness and routing decisions in the core.

The self-authority go/no-go point is also favorable. The first process executor
did await effects inline, which would have recreated the 2026-08-01 partition
bug. It was replaced rather than papered over: one actor serializes core events,
while its mailbox and independent effect futures are polled together by the
actor task.
The core emits versioned `ScheduleTimer` effects for renewal and fencing instead
of pulling from a `Clock` trait or polling a generic tick. A fake-S3 process
tooth leaves renewal HTTP unresolved and proves the monotonic fence still exits
with code 3 near its TTL. Fourteen deterministic tests cover the corresponding
transition, backward wall time, stale completions, and both outcomes of an
ambiguous renewal; eight process tests cover the real executor.

This is enough to proceed to the runtime adapters. Before a useful lab run the
process still needs a real deployment loader and V8 isolate behind
`StartRuntime`, request dispatch into that isolate, SQLite/Litestream restore,
and a focused subset of the existing runtime conformance corpus.

The first real JavaScript hello-world response is also a performance gate.
Before adding Litestream, compare direct warm V8 dispatch with the complete
keep-alive HTTP → core → V8 → HTTP path over a concurrency sweep. Cold isolate
activation is a separate benchmark. Throughput, p50/p99, CPU/request, and
task/allocation behavior must show whether the state/effect actor adds a warm
request bottleneck; benchmark evidence, not architectural preference, decides
whether that path stays serial, is sharded, or moves a safe fast path outside
the actor. On a recorded reference machine, the prewarmed stateless
hello-world release build has a hard floor of 50k requests/second and a design
target of at least 90k requests/second. The steady-state window excludes S3,
deployment loading, and isolate startup, uses keep-alive connections, verifies
response bodies, and records concurrency, core count, CPU, and p50/p99. Missing
50k blocks further subsystem imports; 50–90k passes the floor but remains an
explicit optimization target.

The V8/bindings copy has passed its second fail-fast boundary without importing
`Ctx`: it serves both stateless JavaScript and a SQLite-backed Durable Object
whose real isolate handle follows the shipping core lifecycle. The next
boundary is deployment metadata, followed by Litestream restore.
