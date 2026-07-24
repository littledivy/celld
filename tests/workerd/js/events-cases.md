# events / settimeout case ledger

Upstream `events-test.js` and `settimeout-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs). Both suites are fully green.

Unblocked by implementing `node:test` (the `mock` surface) and
`node:timers/promises`. Both are injected lazily into the generated stub
module, so an isolate that never imports them pays nothing.

## Fixed by this port

`events-test` reported 10 failing groups on first run; all are fixed.

- [x] **`stopImmediatePropagation()` and `stopPropagation()` were no-ops.**
  Remaining listeners ran anyway.
- [x] **`CustomEvent` did not exist.**
- [x] **`ExtendableEvent` did not exist**; it must be a function that throws on
  construction.
- [x] **The global scope was not an `EventTarget`.** `globalThis.addEventListener`
  was undefined.
- [x] **`Event` had no phase constants**, `eventPhase`, `composedPath()`,
  `isTrusted`, `timeStamp`, `returnValue` or `cancelBubble`.
- [x] **`Event` accepted invalid construction.** `new Event()` with no
  arguments, a `Symbol` type, and a non-object `init` must all throw. Note
  `String(symbol)` does *not* throw — template interpolation is required.
- [x] **`Event` members were writable.** All are read-only accessors except
  `cancelBubble`.
- [x] **Re-dispatching an in-flight event was allowed**; it must throw
  `InvalidStateError`.
- [x] **`addEventListener` accepted a non-callable**; a non-function without
  `handleEvent` must throw, and duplicate callbacks must be ignored.
- [x] **`capture`/`passive` were silently accepted.** Cells dispatches only at
  the target, so honouring them would change ordering; Workerd throws, and now
  so does Cells.

Workerd divergence from the DOM standard, matched deliberately: `currentTarget`
stays set after dispatch rather than being nulled. Only `eventPhase` resets.

## Performance

`Event` members are accessors, which needs backing storage. The first cut used
a side `_state` object installed with `Object.defineProperty` — one extra
allocation and one defineProperty per event, on the WebSocket message path.
Replaced with private class fields: stored in the object itself, no side
allocation, no defineProperty. `composedPath`'s array is created at dispatch
rather than at construction.

Isolate load median across five rounds of 60 loads: ~4155 us, unchanged from
the ~4154 us baseline.
