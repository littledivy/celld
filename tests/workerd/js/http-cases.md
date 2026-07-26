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

3 groups, all passing.

## Fixed by this port

- [x] **`Request` accepted a `cache` init field silently.** Workerd's
  cache-disabled path throws
  `The 'cache' field on 'RequestInitializerDict' is not implemented.` from
  the `Request` constructor (and therefore rejects from `fetch()`); Cells
  ignored the field. This is what `cacheMode` asserts, including that
  `'cache' in Request.prototype` is false and `req.cache` is undefined.
- [x] **`__defaultSuite`** (the module's own `test()` export). Three gaps,
  all closed: `ReadableStream` request bodies are real now (see
  [`streams-cases.md`](streams-cases.md)); a service-binding subrequest
  with a stream body advertises its length the way the HTTP layer would —
  `Content-Length` when the stream declares one (`FixedLengthStream`, a
  source/transformer `expectedLength`), `Transfer-Encoding: chunked`
  otherwise (`IdentityTransformStream`); and `env.SERVICE.scheduled()`
  exists — Workerd's `service_binding_extra_handlers` surface — for
  same-script bindings whose target exports a `scheduled` handler, with
  `ctrl.scheduledTime`/`cron`/`noRetry()` and an `{outcome, noRetry}`
  result.
- [x] **`test`** — asserts Workerd's exact `util.inspect` rendering for
  `URL`, `FormData`, `Request`, `Response`, `WebSocket` and `MessageEvent`.
  Cleared by the real `node:util` port (see
  [`node-util-cases.md`](node-util-cases.md)) plus the runtime gaps it
  exposed, all fixed:
  - A `Response` crossing a service binding was the callee's own object;
    it is now a fresh fetch-shaped Response (immutable-marked headers,
    default reason phrase — `statusText: 'Not Found'` — the request URL,
    and a body stream even for a buffered/empty body).
  - `FormData` stored a raw `Blob`; per spec it now wraps non-`File` blobs
    in a `File` named `"blob"` (or the supplied filename).
  - `Event.isTrusted` was hardwired false; runtime-delivered WebSocket
    events are now trusted, user-dispatched ones are not.
  - `WebSocket` gained `binaryType` (`"arraybuffer"`).
  - An upgraded `WebSocketPair` served over a same-script service binding
    had no message path (the host connection seam only reaches external
    clients); the two in-isolate ends are now linked directly.
