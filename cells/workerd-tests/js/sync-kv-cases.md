# Synchronous KV case ledger

Upstream:

- `src/workerd/api/tests/sync-kv-test.js`
- `src/workerd/api/tests/sync-kv-test.wd-test`
- `src/workerd/api/tests/sync-kv-instrumentation-test.js`
- commit `191a27f941300dd8956f2afeb66c10a651108c0b`

- `[x]` behavior is asserted against Cells through raw `rusty_v8`
- `[ ]` not yet ported

## Functional contract

- [x] synchronous missing/present `get()`, structured-clone `put()`, and
  boolean `delete()`.
- [x] forward and reverse ordered iteration.
- [x] `prefix`, `limit`, `start`, exclusive `end`, and `startAfter` ranges.
- [x] starting a new `list()` invalidates the previous iterator with Workerd's
  error contract.
- [x] writes participate in `transactionSync()` and roll back atomically when
  the callback throws.
- [x] values returned by `get()` are independent structured clones.
- [x] corrupt structured-clone errors retain the actor scope and key.

## Observability

- [ ] `sync-kv-instrumentation-test.js` — Cells does not yet emit Workerd's
  streaming-tail KV spans and tags. This is an observability/runtime gap, not a
  storage-semantics skip.

## Performance note

Each `get`, `put`, and `delete` is one direct V8-to-Rust call. `list()` executes
one ordered SQLite query and crosses into V8 once, then iterates the resulting
Map synchronously. This minimizes crossings and is fast for fully-consumed
small and medium result sets, but materializes the complete result eagerly.
Workerd retains a live SQLite cursor and deserializes each row lazily. Cells
should add an owned native cursor before claiming bounded-memory behavior for
large unbounded lists.
