# fetch / transform-streams / streams-js case ledger

Upstream `fetch-test.js`, `transform-streams-test.js` and `streams-js-test.js`
at commit `191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run
through [`web_platform.rs`](web_platform.rs).

These three need no bindings, so they were portable without the service-binding
work described in [[service-bindings]].

## Harness changes this port forced

- **One dispatch per group.** The runner previously ran every group inside a
  single RPC, so one stalled or actor-aborting group took the whole suite down
  with a single opaque error and no attribution. Each group now gets its own
  dispatch, and a failure reloads the worker so later groups still run. This
  turned two unreadable suite-level failures into 50 precisely attributed ones.
  The reload has to drop the old isolate *before* creating the replacement —
  V8 requires isolates to be dropped in reverse order of creation.
- **The stubbed-import guard now checks bare specifiers.** It only inspected
  `node:`-prefixed imports, so `fetch-test`'s `import ... from 'assert'` would
  have slipped past unchecked.

## Fixed by this port

- [x] **`globalThis.Cloudflare` did not exist.** Bundles read
  `Cloudflare.compatibilityFlags` at module scope, so its absence is a
  load-time TypeError, not a graceful degradation. Only flags Cells actually
  honours are reported. It is built through the V8 object API rather than by
  compiling a snippet — see Performance below.
- [x] **Unknown HTTP methods were accepted.** Workers upper-cases every method
  but rejects anything outside the known set, reporting the original casing
  (`Invalid HTTP method string: patchy`). Cells upper-cased anything.

## Not implemented

`fetch-test`:

- [~] `fetchGen` — `Request`/`Response` bodies built from async iterables, sync
  iterables, arrays of views, or boxed strings. Cells stringifies them.

`transform-streams-test` (15 groups): all but two need
**`IdentityTransformStream`**, a Cloudflare stream extension Cells does not
implement. The exceptions are real bugs:

- [~] `sizeCallbackErrorDoesNotUAF`, `sizeCallbackErrorAndThrowDoesNotUAF` — a
  promise that must reject fulfills when the queuing strategy's size callback
  throws.

`streams-js-test` (35 groups) clusters into:

- [~] **No BYOB/byte streams** — `ReadableByteStreamController` is undefined
  and reader mode `'byob'` is rejected outright (~11 groups). This is the
  single largest gap in Cells' streams implementation.
- [~] **WritableStream semantics** — abort timing, abort-while-writing,
  double-close, promise resolution order, release-lock-while-aborting (~9
  groups).
- [~] **Default-stream details** — `highWaterMark` default and validation,
  queuing strategies, `desiredSize`, tee (which stalls rather than failing),
  constructability checks.

The passing groups are still protected: the harness fails if a listed failure
starts passing, so landing byte streams forces this ledger to be updated.

## Performance

`inject_compatibility_flags` initially compiled a small script per isolate,
which cost roughly 100 us per worker load — a separate `Script::compile` is
not cheap even for four lines. Rebuilt with the V8 object API, recovering
about 50 us; isolate load median across five rounds of 60 loads is ~4258 us
against ~4212 us for the previous iteration.

The HTTP method check was also hoisted to a single `Set` created once per
isolate rather than an array literal allocated and scanned on every `Request`
construction, which is the request hot path.
