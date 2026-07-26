# stub-storage case ledger

Upstream:

- `src/workerd/api/tests/stub-storage-test.js` (vendored verbatim as
  `stub-storage-test.js`)
- `src/workerd/api/tests/stub-storage-test.wd-test`
- commit `191a27f941300dd8956f2afeb66c10a651108c0b`

The upstream `.wd-test` binds one Durable Object namespace (`MyActor`,
in-memory storage with SQL) and reaches everything else through
`ctx.exports`. Its `allow_irrevocable_stub_storage` flag names Workerd's
consent to persisting live capability channels that can never be revoked.
Cells does not model that flag because it does not store live channels at
all: a stored stub persists as *durable identity* — a loopback service stub
as entrypoint name + props, a Durable Object stub as its HMAC'd id + class —
and is re-minted from the row on read. Nothing irrevocable is created, and a
transient handle (a received RPC stub / RpcTarget entry id, which dies with
its isolate) is refused with a DataCloneError instead of being persisted as
a dangling reference.

## Vendored groups (`workerd_stub_storage_suite_runs_through_raw_v8`)

Both groups run verbatim and are known failures — each dies at Cells'
missing facet surface, after or before exercising the storage half:

- [~] `storeServiceBinding` — the first half (store a
  `ctx.exports.Greeter({ props })` service stub in DO KV, read it back, call
  `greet()` with `ctx.props` intact) passes before the group reaches
  `ctx.exports.MyFacet`: an exported but unconfigured `DurableObject` class
  is Workerd's first-class `DurableObjectClass` value, which exists only to
  feed `ctx.facets`; Cells has neither. Ledgered pending a facets decision;
  do not build facets as a side effect of a storage port.
- [~] `bindingsInProps` — fails on its first expression for the same reason
  (`ctx.exports.MyFacet` is undefined without facet support). The
  Greeter/props half it would exercise is asserted by the Cells-side mirror
  below.

## Cells-side mirrors

`stored_stubs_round_trip_through_do_kv` (web_platform.rs) re-runs the
facet-free halves in the upstream shape:

- [x] `storeServiceBinding` half: a `ctx.exports` service stub with props is
  stored via DO RPC and revives on every read surface — async `get`,
  multi-key `get`, `list`, sync `kv.get`, and the sync `kv.list` iterator —
  each revived stub calling back into `Greeter` with its stored props.
- [x] `bindingsInProps` half: service stubs nest inside `ctx.props`, the
  carrying stub crosses an RPC hop (nested markers — Workerd's nested
  channel tokens), and the received `ctx.props.Greeter` is stored and used
  from inside a `WorkerEntrypoint`.
- [x] `transientStubsRejected` (Cells-specific): storing an RpcTarget-backed
  stub rejects with `DataCloneError` naming the durable-identity rule, and
  nothing is written.

`workerd_stored_stubs_survive_isolate_restart` (actor_sqlite_runtime.rs)
asserts the property Workerd's in-memory `.wd-test` cannot: the storing
isolate is dropped, a fresh isolate reads the rows, and both a service stub
(props intact, call works) and a Durable Object stub (id and name round-trip
against `idFromName`) revive from bytes alone.

## Implementation notes

- Write path: storage put ops serialize exactly as before; only after the
  plain clone throws does the wrapper run `__storedLift` (svc/DO markers
  only, recursing through props; transient handles throw) and write
  `0x01 + clone(marker tree)` through `__storage_*_put_serialized`. Plain
  values never walk.
- Read path: `deserialize_stored` returns tagged rows as
  `[sentinel, tree]`; the sentinel is a closure-private object handed to the
  op by the storage wrapper, so no user value can be spoofed into reviving
  (user bytes can never decode to the sentinel's identity). Maps are wrapped
  as a whole only when they contain a tagged row, so plain multi-gets and
  lists are never walked.
- The RPC envelope's `__celld$svc` marker now lifts/revives its props
  recursively (needed for stubs nested in props); previously a stub-bearing
  props object would have failed the clone at the hop.
