# celld

celld runs Workers and Durable Objects on your own machines, backed by an
S3-compatible bucket. A cell is a Durable Object: a JavaScript isolate with a
private SQLite database, owned by exactly one node at a time, replicated
continuously to the bucket by Litestream.

## Architecture

A deterministic core owns every behavioral decision. The contract is:

```text
State + Event -> State + Effects
```

`crates/logic` is zero-dependency, synchronous, and deterministic. It owns
request coalescing, capacity reservations, activation state, routing outcomes,
cleanup, and fencing. Clocks, randomness, storage, replication, V8, sockets,
and task completion enter as events. Every asynchronous effect carries an
operation ID, and a completion advances state only when that ID is current, so
a delayed reply from a superseded operation cannot resurrect state the core
has moved past.

`crates/celld` is the executor shell. It owns no lifecycle policy: it feeds
events into the core and submits the resulting effects to production adapters —
S3 ownership, V8, bindings, SQLite, Litestream, alarms, HTTP/WebSocket ingress
and egress, static assets, service bindings, deployment loading, and Managed
Control Plane enrollment. Those adapters do I/O; they do not decide when a cell
becomes routable, consumes capacity, retries ownership, or stops.

The executor is a serial core actor, not a task-per-effect runtime. It owns a
`FuturesUnordered` set and polls its mailbox, storage futures, accepted HTTP
connections, and explicit `ScheduleTimer` effects together. Long-lived optional
agents, such as managed deployment polling, pay for their own low-frequency
task.

## Ownership

One request against a cold cell walks the whole path:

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

Ownership is a conditional write against the bucket, fenced by an epoch. Cells
compete for a bounded residency budget in FIFO order. A failed activation never
publishes a route, and a failed publish runs explicit runtime cleanup. Node
fencing invalidates every in-flight operation and stops serving residents; for
a black-holed lease renewal the original monotonic fence deadline still fires
and the process exits with code 3 rather than serving unfenced.

## Configuration

`CELLD_BUCKET` (with `S3_ENDPOINT` for non-AWS buckets) selects the bucket
holding the fleet's immutable deployment and backs the S3 ownership adapter.
`celld deploy` writes the same bucket protocol the runtime consumes. Ordinary
ingress then serves the deployment's Worker, Durable Objects, assets, and
co-hosted service-binding graph.

`CELLD_WORKER_LOADER` names the `env` binding permitted to create dynamic
Worker isolates for Code Mode; it is absent by default. `CELLD_AI_URL`
installs the Workers AI adapter at `env.AI`, and `CELLD_AI_BINDING` renames it.
A binding declared by deployment metadata takes precedence over both.

`--control-plane` (or `CELLD_CLOUD=on`) enables Managed Control Plane
enrollment. `connect`, `token`, `credentials refresh`, and `disconnect` share
one installation record. Issued temporary storage credentials override the
ambient AWS chain and are passed explicitly to Litestream. A credential refresh
persists its two-phase handoff and then re-execs the process with the same node
session and diagnostic signer, rebuilding S3, the lease pool, Litestream,
deployment polling, presence, and the explorer from one credential version; on
non-Unix platforms an external supervisor handles the equivalent exit. Presence
is projected directly from `celld-logic`, so only published runtimes appear,
with their exact epochs, and fencing withdraws serving status and inventory
together. The remote SQLite explorer reads through that same projection — it
copies an active epoch or restores a replicated snapshot, never claims
ownership, and never loads Worker code. Schema and row previews are read-only
and bounded, and a stuck inspection is killed without blocking ingress.

## Local checks

```sh
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
```
