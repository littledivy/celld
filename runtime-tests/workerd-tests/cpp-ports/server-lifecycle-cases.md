# `server-test.c++` Durable Object lifecycle case ledger

Derived from Cloudflare Workerd
`src/workerd/server/server-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b` (Apache-2.0), especially
`Server: Broken DO stays broken until stub replaced`, plus the abort/storage
case in `src/workerd/api/tests/sql-test.js`.

The executable raw-V8 translation is in `../js/actor_sqlite_runtime.rs`, with
its Worker fixture in `../js/actor-sqlite-runtime.js`.

- [x] `DurableObjectState.abort(reason)` rejects the active event with the
  supplied reason.
- [x] V8 termination is uncatchable by user JavaScript; code after `abort()`
  does not execute.
- [x] A subsequent event constructs a fresh in-memory actor instance.
- [x] Previously synchronized SQLite state survives the reset.
- [x] A storage write issued immediately before `abort()` but not awaited or
  flushed is discarded.
- [x] Calls through the already-broken stub keep rejecting with the abort
  reason, while obtaining a replacement stub permits a fresh actor.

Implementation constraint: a JavaScript `throw` is insufficient because user
code can catch it, and deleting the instance alone is insufficient because the
current async storage surface commits native writes synchronously. The port
must pair V8 execution termination with an output-gate/pending-write mechanism;
it must not add per-write undo reads or hold a SQLite write transaction across
external awaits.
