# http-test case ledger

Upstream `http-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs), mirroring the `.wd-test`'s first
service: `SERVICE` bound to the suite itself and `CACHE_ENABLED` as a
`json = "false"` binding (the harness injects `.wd-test` json bindings onto
the suite's env verbatim).

The upstream config declares a second service,
`http-test-cache-option-enabled`, which re-runs the same script under the
`cache_option_enabled` compatibility flag with `CACHE_ENABLED = true`. Cells
does not implement the cache option (there is no Cache API), so that
configuration is an explicit skip, not a port target — running it would fail
on its first assertion (`'cache' in Request.prototype`) and test nothing
else.

## Status

3 groups, 1 passing.

## Fixed by this port

- [x] **`Request` accepted a `cache` init field silently.** Workerd's
  cache-disabled path throws
  `The 'cache' field on 'RequestInitializerDict' is not implemented.` from
  the `Request` constructor (and therefore rejects from `fetch()`); Cells
  ignored the field. This is what `cacheMode` asserts, including that
  `'cache' in Request.prototype` is false and `req.cache` is undefined.

## Not implemented

- [~] `__defaultSuite` (the module's own `test()` export) — first assertion
  needs a `FixedLengthStream` request body to arrive with
  `Content-Length: 3`. Cells stringifies `ReadableStream` request bodies
  (the `fetchGen` gap in [`streams-cases.md`](streams-cases.md)) and does
  not compute `Content-Length` from a known-length body. Behind that, the
  group also calls `env.SERVICE.scheduled()` — Workerd's
  `service_binding_extra_handlers` flag exposes non-fetch handlers on
  service bindings, which Cells' binding surface (fetch + entrypoint RPC)
  does not.
- [~] `test` — asserts Workerd's exact `util.inspect` rendering for `URL`,
  `FormData`, `Request`, `Response`, `WebSocket` and `MessageEvent`.
  Cells' `node:util` inspect has no custom inspect hooks for these
  platform objects (a `URL` renders as `URL {}`). Behind that, the group
  drives a WebSocket upgrade through the service binding. Structural:
  needs per-class inspect hooks matching Workerd's field order and
  formatting.
