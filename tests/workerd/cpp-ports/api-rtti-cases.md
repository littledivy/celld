# `api-rtti-test.c++` case ledger

Upstream:
`src/workerd/api/api-rtti-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b`.

Workerd builds a C++ RTTI graph of the JSG API types and asserts specific
types appear in it. Cells has no generated type graph; the observable analog
of "the type exists" is the JS API surface itself. Only the Durable Object
assertion is a DO-contract target (see `wiki/workerd-tests.md`).

- `[x]` portable behavior is asserted against Cells
- `[~]` Workerd-internal mechanism absent from Cells, with reason

## Cases

- [x] `ServiceWorkerGlobalScope` — the type graph exposes
  `workerd::api::DurableObjectId`. Translated as a JS API-surface assertion
  (`exerciseDurableObjectIdSurface` in `../js/actor-sqlite-runtime.js`,
  asserted by `workerd_api_rtti_durable_object_id_surface_is_exposed`):
  every id the runtime hands out (`newUniqueId()`, `idFromName()`,
  `idFromString()`, `ctx.id`) exposes the DurableObjectId contract
  (`toString`, `equals`, `name`, `jurisdiction`), all four share one
  prototype — i.e. the type exists and is what the DO surface returns — and
  `equals()` links ids across construction paths.
- [~] `WorkerGlobalScope` — the graph exposes `workerd::api::Event` and does
  not resolve an obviously wrong name. This asserts the RTTI builder's
  resolve/miss mechanics on a non-DO type; the `Event` global itself is
  conformance-tested by the ported `events-test.js` suite
  (`../js/events-cases.md`).

Both upstream cases are classified: 1 translated, 1 skipped.
