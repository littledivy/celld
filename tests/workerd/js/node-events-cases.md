# node:events case ledger

`node-events-test.js`, run through [`web_platform.rs`](web_platform.rs).
All 25 groups pass; no known failures.

## Provenance

Workerd has **no node:events test** at the pinned commit
`191a27f941300dd8956f2afeb66c10a651108c0b` — `src/workerd/api/node/tests/`
covers every other module family, but its EventEmitter
(`src/node/internal/events.ts`) is a port of Node's `lib/events.js` and leans
on Node upstream for behavioral coverage. (The only events test anywhere in
Workerd's history is a 15-line `events-init-test.js` on the unmerged
`dlapid/moreNodeCompat2` branch.)

So, unlike the other suites in this directory, `node-events-test.js` is not
vendored verbatim: its groups are ported from Node's own corpus —
`nodejs/node` `test/parallel/test-event-emitter-*.js` and
`test-events-once.js` / `test-events-on-async-iterator.js` /
`test-events-capture-rejections.js` (condensed) — reshaped into the Workerd
suite form (named `{ test() }` exports, `node:assert`, a local
`common.mustCall` stand-in), plus the `node:events` export-surface assertions
from Workerd's `node-compat-v2-test.js`. Each group cites its source file.

## What it drove

The suite replaced the first hand-rolled `EventEmitter`
(`cells/crates/celld/prelude/node_events.js`) with a port of Workerd's
`src/node/internal/events.ts`. Gaps the port closed:

- **Node-compatible internals.** `_events` (null-prototype object, bare
  function for a single listener, array beyond), `_eventsCount`,
  `_maxListeners`. Real bundles poke at these; the tests assert the collapse
  back to a bare function when an array shrinks to one.
- **`newListener` / `removeListener` meta-events**, with Node's exact
  ordering: `newListener` before the add (so a handler adding a listener for
  the same event lands ahead), `removeListener` after the remove, LIFO with
  `removeListener` itself last under `removeAllListeners()`.
- **Function-style constructor.** `EventEmitter.call(this)` and
  `Object.setPrototypeOf(Sub, EventEmitter)` inheritance work; a shared
  prototype emitter does not leak listeners across instances.
- **Unhandled `'error'` semantics**: rethrow an `Error` argument as-is;
  otherwise `ERR_UNHANDLED_ERROR` with Node's inspected message (quoted
  strings, one-level object literals, `String()` fallback when a custom
  inspect throws) and the raw value on `.context`.
- **`errorMonitor`**: observes `'error'` emits without consuming them.
- **Statics**: `once()` (promise, `AbortSignal`, EventTarget-agnostic),
  `on()` (async iterator with queueing, error and abort propagation,
  `return()` cleanup), `getEventListeners`, `getMaxListeners`,
  `setMaxListeners` (default + per-target, EventTarget symbol path),
  `addAbortListener` (disposable), `listenerCount`, `captureRejectionSymbol`,
  `usingDomains`, `init`, `EventEmitterAsyncResource`, and validated
  accessors for `defaultMaxListeners` / `captureRejections`.
- **`captureRejections`**: constructor option and static toggle;
  a rejecting async listener routes to `[captureRejectionSymbol]` or an
  async `'error'` emit with capture disabled during delivery.
- **Node error codes** on validation failures: `ERR_INVALID_ARG_TYPE`
  (TypeError, Node's message shape), `ERR_OUT_OF_RANGE` (RangeError),
  `ABORT_ERR`.

## Deliberate divergences (match Workerd, not Node)

- `getEventListeners(eventTarget, type)` returns `[]` for EventTargets —
  Workerd does not expose EventTarget listener lists.
- The max-listeners leak warning is a `console.log`, not
  `process.emitWarning` (Workerd only emits the warning object under
  `enable_nodejs_process_v2`).
- `Symbol.dispose` falls back to `Symbol.for("nodejs.dispose")` when V8's
  explicit-resource-management symbol is absent.
- `EventEmitterAsyncResource` uses a stand-in resource whose
  `runInAsyncScope` runs synchronously — Cells' `node:async_hooks` is a shim.
