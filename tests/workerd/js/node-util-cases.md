# node-util-test case ledger

Upstream `util-nodejs-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim as
`node-util-test.js`. Run through [`web_platform.rs`](web_platform.rs) with no
extra bindings (the upstream `.wd-test` declares none).

The module under test is the real `node:util` port in
`cells/crates/celld/prelude/node_util.js`: Workerd's `util.ts` +
`internal_inspect.ts` (itself Workerd's port of Node's
`lib/internal/util/inspect.js`) + `internal_comparisons.ts` +
`internal_utils.ts` + the validators/errors subsets they need, types
stripped, with Workerd's C++ `node-internal:util` builtin mapped onto the
`__util_*` host ops in `js.rs` (V8 type-check bitmask, proxy/promise
details, `PreviewEntries`, `GetConstructorName`).

Workerd's JSG layer generates per-resource-type inspect data from C++ class
registrations; Cells' platform classes are plain JS, so the equivalent
declaration is the registry stamped at the end of `node_util.js` (URL,
URLSearchParams, Headers, FormData, Blob, File, Request, Response,
AbortSignal, ReadableStream, WebSocket, MessageEvent), with field order
matching Workerd's inspect output byte-for-byte.

## Status

22 groups, 19 passing.

## Harness notes

Workerd invokes each group's `test()` from C++, so an `Error` constructed
inside a group has no harness frames and no `at async` continuation frames —
and several groups assert on stack shape (breakLength thresholds over
inspected Error stacks, frame-count checks). The runner therefore starts a
group without awaiting it (`startGroup`, a bound-function microtask
trampoline with no JS caller frames and no async awaiter) and collects the
result in a second RPC (`groupResult`).

## Fixed by this port

- [x] **`structuredClone` ignored the `transfer` option.** The prelude's
  clone now detaches transferred `ArrayBuffer`s (`ArrayBuffer.transfer()`),
  which `utilInspect`'s detached-buffer case observes
  (`ArrayBuffer { (detached), byteLength: 0 }`).
- [x] **`Buffer` had no custom inspect.** `Buffer.prototype.inspect` (the
  `<Buffer 48 65 6c 6c 6f>` form, `INSPECT_MAX_BYTES` 50) is stamped when
  `node:util` loads, ported from Workerd's `internal_buffer.ts`, and the
  class's public name is now `Buffer` rather than the internal `NodeBuffer`.
- [x] Upstream's JS `getOwnNonIndexProperties`/`isArrayIndex` helpers (which
  Workerd itself bypasses in favor of C++) missed two native behaviors the
  suite observes: element-index filtering for typed arrays, and `2**32 - 1`
  not being a valid array index.

## Not implemented

- [~] `getCallSitesTest` — asserts `scriptName === 'worker'` (Workerd's
  `.wd-test` module name; Cells' bundle module is `worker.js`). The
  implementation itself (via `Error.prepareStackTrace`) returns the
  documented shape: functionName, scriptName, lineNumber, column,
  columnNumber.
- [~] `makeSureUtilTypesIsExported` — needs dynamic `import()` of builtin
  specifiers, which Cells does not support (same gap as node-path's
  `make_sure_posix_win32_works`). Static
  `import { … } from 'node:util/types'` works.
- [~] `testTypes` — needs dynamic `import()` (same gap), plus
  `node:crypto.createSecretKey` returning a `KeyObject` (`types.isKeyObject`
  is a stub returning false — Cells has no KeyObject). The type predicates
  themselves are exercised heavily by `utilInspect`, which passes.
