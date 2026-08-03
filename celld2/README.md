# celld2

An experimental clean-sheet celld architecture which reuses proven adapters from `../celld` as they
become necessary, while making the decision core the only owner of behavioral state.

The contract is:

```text
State + Event -> State + Effects
```

`crates/logic` is zero-dependency, synchronous, and deterministic. It owns request coalescing,
capacity reservations, activation state, routing outcomes, cleanup, and fencing. Clocks, randomness,
storage, replication, V8, sockets, and task completion enter as events. Every asynchronous effect
carries an operation ID, and a completion advances state only when that ID is current.

`crates/celld` is the executor shell. It owns no policy: it feeds events into the core and submits
the resulting effects to adapters. It can now execute ownership effects through the same AWS S3 SDK
and conditional object protocol as celld. The production V8, bindings, SQLite, async-runtime, and
wake implementations are copied and compile as part of the normal build. Litestream, deployment
loading, and the remaining HTTP/WebSocket surface can move without preserving the current
coordination shape.

Private deterministic coverage lives in `../tests/celld2-dst`; nothing under this directory depends
on the private monorepo.

## First vertical slice

The initial state machine covers one request from routing through activation:

```text
acquire and renew the self-node lease
  -> schedule independent monotonic renewal/fence timers
  -> resolve owner
  -> read foreign node lease
  -> remote reply
  -> reserve capacity
  -> conditionally create/take over ownership (when needed)
  -> restore
  -> start runtime
  -> publish
  -> local reply
```

Cells compete for a bounded residency budget in FIFO order. Failed activation never publishes a
local route. Publish failure performs explicit runtime cleanup. Node fencing invalidates every
in-flight operation and stops serving residents. Delayed completions are ignored when harmless and
compensated when they may have created a runtime.

Set `CELLD2_BUCKET` (and optionally `CELLD2_S3_ENDPOINT`) to select the real S3-compatible ownership
adapter instead of the in-memory one. `CELLD2_NODE`, AWS credentials and region use the same shape
as celld. The process tests drive signed GETs, conditional creates/takeovers, live remote routing,
ambiguous-write reconciliation, concurrent in-flight effects, and a hung node-lease renewal against
a fake S3 server.

Set `CELLD2_SCRIPT_PATH` to load a JavaScript module into the stateless V8 pool; optionally set
`CELLD2_WORKERS`. `GET /js` currently exercises the real copied Worker loader and response surface.
This is the first adapter tooth, not the final ingress API.

Set `CELLD2_DO_CLASSES` to a comma-separated list of exported Durable Object classes and
`CELLD2_DATA_DIR` for cell databases. With exactly one class configured, `/do/<id>` expands to the
full `Class:id` scope. Restore creates the epoch directory, `StartRuntime` opens SQLite and loads a
cell-owned isolate, `Publish` exposes its handle, and `StopRuntime` removes that exact epoch and
shuts it down. `CELLD2_DO_BINDINGS` accepts comma-separated `NAME=Class` bindings while deployment
metadata loading is still being connected.

The executor is a serial core actor, not a synchronous effect loop. It owns a
`FuturesUnordered` set and polls its mailbox, storage futures, and explicit
`ScheduleTimer` effects together. Accepted HTTP connections are polled the same way. There is no
Tokio task per effect, timer, connection, or request; the only executor task is the long-lived core
actor. For a black-holed renewal, the original monotonic fence deadline still fires and exits with
code 3.

This is deliberately not feature-complete. Per-cell V8/SQLite activation and eviction are real, but
restore does not yet consult Litestream and configuration still comes from environment variables
rather than the deployment bucket. Admission across peers, eviction selection, alarms, replication,
cross-cell host routing and the remaining resource lifetimes are subsequent state/effect slices,
not imperative code to add to the shell.

Serving JavaScript hello world is a performance gate. Before importing Litestream, benchmark both
direct warm V8 dispatch and the complete keep-alive HTTP/core/V8 response path at several
concurrency levels, with cold activation measured separately. Compare throughput, p50/p99 latency,
CPU per request, and task/allocation behavior with celld so orchestration pathologies are fixed while
the architecture is still small. A prewarmed stateless hello-world Worker in a release build has a
hard floor of 50k requests/second and a design target of at least 90k requests/second on the recorded
reference machine. Missing the floor blocks further subsystem imports.

## Local checks

```sh
cargo test --manifest-path celld2/Cargo.toml --locked
cargo clippy --manifest-path celld2/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path tests/celld2-dst/Cargo.toml --locked
cargo clippy --manifest-path tests/celld2-dst/Cargo.toml --all-targets --locked -- -D warnings
deno task test:celld2
```
