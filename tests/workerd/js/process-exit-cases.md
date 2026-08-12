# `process.exit()` lifecycle case ledger

Derived from Cloudflare Workerd
`src/workerd/api/node/tests/process-exit-test.{wd-test,js}` at
`191a27f941300dd8956f2afeb66c10a651108c0b` (Apache-2.0).

The executable raw-V8 translations are in `actor_sqlite_runtime.rs`, with
their Worker fixture in `actor-sqlite-runtime.js`.

- [x] `process.exit(code)` outside an active request warns and returns.
- [x] `process.exit(123)` inside a Durable Object rejects the active event with
  the canonical Node API prefix.
- [x] User JavaScript cannot catch the termination or continue past it.
- [x] The in-memory actor is discarded while synchronized SQLite state
  survives.
- [x] Same-turn unflushed async writes are canceled.
- [x] The proxy that observed the exit remains broken with the same reason.
- [x] Acquiring a replacement proxy activates a fresh actor instance.
- [x] `process.exit(123)` in a default Worker event rejects that event without
  exiting the host process or replacing the isolate.
- [x] V8 runs a surrounding JavaScript `finally`, and its module-state change
  remains visible because the isolate remains active.

Performance constraint: ordinary actor dispatch adds one array push/pop in
JavaScript so the native exit operation can identify the active actor. Exit
handling itself is exceptional-path-only; it does not add a host call, storage
read, registry scan, or allocation to ordinary event dispatch.
