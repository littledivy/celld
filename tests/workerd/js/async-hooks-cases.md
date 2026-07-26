# node:async_hooks case ledger

Upstream at commit `191a27f941300dd8956f2afeb66c10a651108c0b`, vendored
verbatim and run through [`web_platform.rs`](web_platform.rs):

- `src/workerd/api/tests/als-test.js` → `als-test.js` — 1 group
  (`customthenable`: async-context propagation into custom thenables,
  both awaited directly and through a resolving Promise), passing.
- `src/workerd/api/node/tests/als-gc-test.js` → `als-gc-test.js` — 1
  group (the store survives GC pressure inside `run()`), passing.
- `src/workerd/api/node/tests/async_hooks-nodejs-test.js` →
  `async_hooks-nodejs-test.js` — 2 groups (`executionAsyncId` /
  `triggerAsyncId` / null-prototype `executionAsyncResource` /
  `createHook` stubs; `AsyncLocalStorage` `{defaultValue, name}`
  options), passing.

Unblocked by implementing `node:async_hooks`
(`cells/crates/celld/prelude/node_async_hooks.js`, replacing the old
eager `__asyncHooks` boot-script shim): `AsyncLocalStorage` and
`AsyncResource` over V8 continuation-preserved embedder data — the same
primitive Workerd's `jsg::AsyncContextFrame`
(`src/workerd/jsg/async-context.c++`) rides. The current frame is a Map
from ALS instance to store held in CPED; `run()` clones it and enters a
new frame; V8 captures/restores the value around every promise reaction
and thenable job natively, so there are **no promise hooks** and a
worker that never imports `async_hooks` never sets the value. The
native surface is two ops, `__als_get`/`__als_set`. As in Workerd,
`enterWith()`/`disable()` throw "not implemented", `exit(cb)` is
`run(undefined, cb)`, and `AsyncLocalStorage.bind`/`snapshot` capture
the current frame. Injected lazily (`LAZY_MODULES`), so an isolate that
never imports it pays nothing; isolate-load A/B was a wash (parent
4324/4339us vs changed 4314/4338us medians).

## Known failures / not run

- [~] `bound-als-test.js` — vendored verbatim, not wired to a test: its
  module-scope assert requires the
  `bind_asynclocalstorage_snapshot_to_request` compat flag, and the
  behavior it pins (a snapshot/bound function created inside request A
  throwing when invoked from request B) needs per-request IoContext
  identity carried through the async context. Cells does not model a
  per-request IoContext, and marking every dispatch in CPED would make
  all workers pay for a niche validation — deferred until a real bundle
  needs it.
- [~] `als-only-test.js` (`src/workerd/api/tests/`) — not vendored. It
  asserts the `nodejs_als`-without-`nodejs_compat` mode where
  `AsyncLocalStorage` exists but `node:assert` must fail to resolve.
  Cells does not model that compat split; `node:*` availability is
  uniform.
