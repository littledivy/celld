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

`crates/celld` is the executor shell. It owns no lifecycle policy: it feeds events into the core and
submits the resulting effects to production adapters. AWS S3 ownership, V8, bindings, SQLite,
Litestream, alarms, HTTP/WebSocket ingress and egress, static assets, service bindings, deployment
loading, and Managed Control Plane enrollment are now real. The copied adapters do I/O; they do not
decide when a cell becomes routable, consumes capacity, retries ownership, or stops.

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

Use `CELLD_BUCKET` (and optionally `S3_ENDPOINT`) to load the fleet's current immutable deployment
and select the real S3-compatible ownership adapter. `celld2 deploy` writes the same bucket protocol
as celld. The `CELLD2_*` spellings remain development overrides for private process fixtures;
ordinary standalone operation uses celld's public environment shape. The process tests drive
signed GETs, conditional creates/takeovers, live remote routing, ambiguous-write reconciliation,
concurrent in-flight effects, and a hung node-lease renewal against a fake S3 server.

Set `CELLD2_SCRIPT_PATH` to load a JavaScript module directly for a private process fixture;
optionally set `CELLD2_WORKERS`. Normal ingress loads the current deployment from the bucket and
serves its Worker, Durable Objects, assets, and co-hosted service-binding graph.

Set `CELLD_WORKER_LOADER` to the `env` binding name which may create dynamic Worker isolates for
Code Mode. The binding is absent by default. Loaded workers retain celld's copied size, environment,
compatibility, egress, lifetime, and named-entrypoint behavior.

`CELLD_AI_URL` installs the copied Workers AI adapter at `env.AI`; set `CELLD_AI_BINDING` to choose
a different name. A binding declared by deployment metadata takes precedence over both environment
fallbacks, matching celld.

Set `CELLD2_DO_CLASSES` to a comma-separated list of exported Durable Object classes and
`CELLD2_DATA_DIR` for direct-fixture cell databases. With exactly one class configured, `/do/<id>`
expands to the full `Class:id` scope. Restore selects replicated or same-host crash state,
`StartRuntime` opens SQLite and loads a cell-owned isolate, `Publish` exposes its handle, and
`StopRuntime` removes that exact epoch from the live registry.

`--control-plane` (or `CELLD_CLOUD=on`) runs the copied managed enrollment flow. `connect`, `token`,
`credentials refresh`, and `disconnect` share celld's installation record. Issued temporary storage
credentials override the ambient AWS chain for the SDK and are passed explicitly to Litestream;
the deploy agent writes the same immutable bucket artifacts before the runtime loads them. Managed
credential refreshes persist their two-phase handoff, then the running Unix process re-execs with
the same node-session and diagnostic signer. The new image rebuilds ordinary S3, the isolated lease
pool, Litestream, deployment polling, presence, and explorer from one credential version; an
external supervisor handles the equivalent exit on non-Unix platforms.
presence is projected directly from `celld-logic`: only published runtimes appear, with their exact
epochs, and fencing atomically withdraws both serving status and inventory. The remote SQLite
explorer uses that same projection to copy an active epoch or restore a private replicated snapshot;
it never claims ownership or loads Worker code. Schema and row previews are read-only and bounded,
and a stuck Litestream inspection is killed without blocking ordinary ingress.

The executor is a serial core actor, not a synchronous effect loop. It owns a
`FuturesUnordered` set and polls its mailbox, storage futures, and explicit
`ScheduleTimer` effects together. Accepted HTTP connections are polled the same way. There is no
Tokio task per effect, timer, connection, or request; the core actor is long-lived, and optional
process agents such as managed deployment polling pay for their own low-frequency task. For a
black-holed renewal, the original monotonic fence deadline still fires and exits with code 3.

The copied parity surface is now broad: the complete cell-job vocabulary, the private Workerd
corpus, real Litestream restore/fencing, peer routing and cancellation, native deployment, managed
enrollment and live deployment reload, alarms, assets, service bindings, Worker Loader/Code Mode,
AI, and HTTP/WebSocket paths all run through celld2. The highest-risk remaining boundaries are the
separately owned multi-node capacity/pressure work, lazy node-lease/owner-release lifecycle, the
deterministic cold-activation budget behind `CELLD_ACTIVATIONS`, and a systematic
silent-degradation audit. Those are state/effect or explicit shell-outcome slices, not reasons to
move lifecycle decisions back out of `celld-logic`.

The existing production lazy-authority corpus is exposed as
`deno task test:celld2:lazy-process`. It is intentionally outside the green aggregate gate until
celld2 models idle non-acquisition, lease reacquisition, alarm and WebSocket pins, and active-node
self-fencing; the published celld binary passes the focused suite while celld2 currently fails its
first shadow-release tooth.

Serving JavaScript hello world remains a performance gate after every high-risk adapter import.
Benchmark both direct warm V8 dispatch and the complete keep-alive HTTP/core/V8 response path at
several concurrency levels, with cold activation measured separately. Compare throughput, p50/p99
latency, CPU per request, and task/allocation behavior with celld. A prewarmed stateless hello-world
Worker in a release build has a hard floor of 50k requests/second and a design target of at least 90k
requests/second on the recorded reference machine. Missing the floor blocks further subsystem
imports.

## Local checks

```sh
cargo test --manifest-path celld2/Cargo.toml --locked
cargo clippy --manifest-path celld2/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path tests/celld2-dst/Cargo.toml --locked
cargo clippy --manifest-path tests/celld2-dst/Cargo.toml --all-targets --locked -- -D warnings
deno task test:celld2
```
