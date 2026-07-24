# ActorIdImpl case ledger

Upstream:
`src/workerd/server/actor-id-impl-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b`.

These assertions run through Cells' raw-`rusty_v8` Durable Object namespace
surface in `workerd-tests/js/actor_sqlite_runtime.rs`. Cells derives a stable
factory `uniqueKey` from the deployment's script name and Durable Object class
name. This isolates equal class names in different scripts while retaining IDs
across ordinary redeploys. Class rename/transfer migration of that identity is
tracked separately because Cells does not yet execute namespace migrations.

- `[x]` portable behavior is asserted against Cells
- `[~]` Workerd-internal mechanism absent from Cells, with reason
- `[ ]` not translated yet

## Equality

- [x] `ActorIdImpl equals test` — equality depends only on the 32 ID bytes and
  ignores the optional name. A name-derived ID equals the same ID reconstructed
  by `idFromString()`, even though reconstruction drops `.name`; independently
  generated IDs do not compare equal.

## Parsing and authentication

- [x] `ActorIdImplFactory idFromString test` — strings of the wrong length and
  32-byte IDs with an invalid HMAC are rejected, while a valid namespace ID
  round-trips as lowercase 64-digit hex without retaining its name.

## Cells lifecycle extension

- [x] namespace identity is stable across redeploys of one script, while the
  same class and object name in another script produces a different ID and
  cannot authenticate the first script's ID.
- [x] name-derived identity survives `deleteAll()`, SQLite close/reopen, and a
  fresh V8 isolate, then remains available as `ctx.id.name` in an alarm
  handler. The name is stored as internal cell metadata, carried across
  fetch/RPC forwarding, and authenticated against the name-derived ID before
  it is accepted.

All 2 upstream C++ cases are translated.


