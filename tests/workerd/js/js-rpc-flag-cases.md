# js-rpc-flag case ledger

Upstream:

- `src/workerd/api/tests/js-rpc-flag.js` (vendored verbatim as
  `js-rpc-flag-test.js`)
- `src/workerd/api/tests/js-rpc-flag.wd-test`
- commit `191a27f941300dd8956f2afeb66c10a651108c0b`

The upstream `.wd-test` sets `js_rpc`, `fetcher_has_get_put_delete`, and
`fetch_legacy_url`. Cells models the first two as `js::Compat` switches; the
third needs no switch because Cells' `Request` never normalizes its URL
string, which is exactly the legacy behavior the suite depends on
(`'GET http://foo'`, no trailing slash).

Flag on (the vendored suite, `workerd_js_rpc_flag_suite_runs_through_raw_v8`):

- [x] with `js_rpc`, RPC dispatches to a Durable Object class that does not
  extend `DurableObject` (`obj.foo()` → 123) through the reentrant routing
  harness.
- [x] with `fetcher_has_get_put_delete`, the stub keeps the deprecated
  `get()` HTTP helper, which wraps `fetch()` and shadows RPC lookup
  (`obj.get('http://foo')` → `'GET http://foo'`).

Flag off (Cells-side counterpart,
`js_rpc_off_requires_the_durable_object_base_class`; upstream leaves this
half to js-rpc-test, still open in the ledger):

- [x] without `js_rpc`, RPC on a non-extending class rejects with Workerd's
  canonical TypeError (worker-rpc.c++ getTargetInfo()).
- [x] the gate is RPC-only: `fetch()` on the same class still dispatches.
- [x] `extends DurableObject` enables RPC without any flag.
- [x] under `fetcher_no_get_put_delete` (the modern default), `stub.get()`
  is not an HTTP helper and RPC-dispatches to a user-defined `get()` method.

Implementation notes:

- The base-class check is decided once at instance construction
  (`state._rpcOk`); `__dispatchRpc` reads a boolean, mirroring Workerd's
  per-call feature-flag read without per-call prototype walks.
- The helpers implement Workerd http.c++ semantics: `get(url, type?)` maps
  404/410 to `null`, throws `HTTP GET request failed: <status> <text>` on
  non-2xx, and parses by `type` (text default, `json`, `arrayBuffer`,
  `stream`); `put(url, body, {expiration, expirationTtl}?)` appends the
  options as query parameters and throws on non-2xx; `delete(url)` throws on
  non-2xx. Only Durable Object stubs grow the helpers; plain service
  bindings never surfaced them in Cells, and no vendored suite exercises
  that combination.
- Production derives both switches from the manifest in `worker_compat`:
  `js_rpc` is an obsolete opt-in with no enabling date;
  `fetcher_no_get_put_delete` turns the helpers off for compatibility dates
  >= 2024-03-26, with the explicit enable/disable flag pair winning.
