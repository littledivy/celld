# Decision core

celld is decision-core-first: the deterministic core is the only owner of
behavioral state. The contract is exact:

```text
State + Event -> State + Effects
```

- `celld/crates/logic` (`celld-logic`) is zero-dependency, synchronous,
  sans-IO. It owns request coalescing, capacity reservations, activation
  state, routing, cleanup, and fencing. Clocks, randomness, storage,
  replication, V8, sockets, and task completion enter as events. Every
  asynchronous effect carries an operation ID; a completion advances
  state only when that ID is current.
- `celld/crates/celld` is the executor shell. It owns no lifecycle
  policy: it feeds events in and submits the resulting effects to real
  adapters (S3 ownership, V8, SQLite, the ltx replicator, alarms,
  HTTP/WebSocket, assets, service bindings, deployments, CMCP). Adapters
  do I/O; they never decide when a cell becomes routable, consumes
  capacity, retries ownership, or stops.

The executor is a **serial core actor**, not a synchronous effect loop:
one long-lived task owning a `FuturesUnordered` set, polling its
mailbox, storage futures, `ScheduleTimer` effects, and accepted HTTP
connections together. There is no Tokio task per effect, timer,
connection, or request. For a black-holed lease renewal, the original
monotonic fence deadline still fires and exits with code 3.

**Perf gate:** serving JavaScript hello world is re-benchmarked after
every high-risk adapter import — direct warm V8 dispatch and the full
keep-alive HTTP/core/V8 path, several concurrency levels, cold
activation separate. A prewarmed stateless hello-world Worker in a
release build has a hard floor of **50k req/s** and a design target of
**90k+ req/s** on the recorded reference machine. Missing the floor
blocks further subsystem imports.

The full design record — hypothesis, laws, slice history, adapter
inventory, open boundaries — is [../designs/celld.md](../designs/celld.md).
Local checks: `cargo test --locked` and
`cargo clippy --all-targets --locked -- -D warnings` inside `celld/`.
