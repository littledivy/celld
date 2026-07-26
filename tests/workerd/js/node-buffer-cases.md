# node:buffer case ledger

Upstream `buffer-nodejs-test.js` and `buffer-effective-size-concat-test.js`
(`src/workerd/api/node/tests/`) at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim as
`node-buffer-test.js` (64 groups) and `node-buffer-concat-test.js`
(1 group). Run through [`web_platform.rs`](web_platform.rs) with no extra
bindings (the upstream `.wd-test`s declare none; the compat flags they set —
`nodejs_compat_v2`, `workers_api_getters_setters_on_prototype` — describe
behavior Cells implements unconditionally).

The module under test is `Buffer`/`__buffer` in
`cells/crates/celld/prelude/node_buffer.js`: the pre-existing
Uint8Array-backed class, upgraded to Node's semantics and moved out of the
eager boot script behind the lazy seam — a `LAZY_GLOBALS` entry (first
read of `Buffer`) and the `LAZY_MODULES` source for `node:buffer` share
the self-guarded script, so an isolate that never touches Buffer pays
nothing at load (the eager version cost ~10% of isolate boot). Encoding,
validation, and error-code
behavior (`ERR_OUT_OF_RANGE`, `ERR_INVALID_ARG_TYPE`,
`ERR_BUFFER_OUT_OF_BOUNDS`, `ERR_UNKNOWN_ENCODING`,
`ERR_INVALID_ARG_VALUE`, `ERR_INVALID_BUFFER_SIZE`) follow Node's
`lib/buffer.js`, with the argument dances for `write`, `fill`, and `copy`
adapted from Deno's `ext/node/polyfills/internal/buffer.mjs` (MIT). The
suite forced, among other things:

- A callable `Buffer(…)` (Proxy over the class; `apply`/`construct` route
  to `alloc`/`from`, statics, prototype, and `instanceof` unchanged).
- View-not-copy `Buffer.from(ArrayBuffer|SharedArrayBuffer, offset, len)`
  with `ERR_BUFFER_OUT_OF_BOUNDS` validation; element-wise copies for
  non-u8 typed arrays; Node's valueOf/`Symbol.toPrimitive`/array-like
  fallback chain.
- The full numeric accessor family (fixed and variable width, `UInt` and
  `Uint` spellings, BigInt forms) as generated DataView-backed prototype
  methods with Node's offset/value validation.
- Forgiving base64/base64url decoding (invalid characters skipped, `=`
  terminates) and hex decoding that stops at the first invalid pair.
- `indexOf`/`lastIndexOf`/`includes` delegating to V8's string search over
  latin1 strings (one char per byte) — the suite's `lastIndexOf` stress
  scans multi-megabyte patterns, which a naive scan cannot survive —
  with 16-bit alignment for ucs2 needles.
- Node's `fill`/`write`/`copy`/`compare(…, 5-arg)` argument dances,
  `swap16/32/64`, `slice` as a view, `offset`/`parent` getters that read as
  `undefined` on the prototype, `toLocaleString === toString`.
- Module surface: `constants`, `kMaxLength`/`kStringMaxLength`, `SlowBuffer`,
  `isEncoding`, `isAscii`/`isUtf8`, and a `transcode` for
  ascii/latin1/utf8/utf16le (unrepresentable characters become `?`; input
  ≥ 128 MiB throws, mirroring Workerd's isolate external-memory cap).
- `File` per Workerd's WebIDL shape: `name` required, `name`/`lastModified`
  as enumerable brand-checked prototype getters, `lastModified` coerced via
  ToNumber (BigInt throws, NaN becomes 0).

## Status

65 groups (64 + 1), all passing. No known failures.

## Not vendored

- `buffer-base64-large-test.js` — a Workerd C++ regression test for
  `js.str()`'s `v8::String::kMaxLength` guard. Its two large groups
  allocate 403 MB buffers and assert Workerd's exact
  "String is too long for a V8 string" RangeError message from the C++
  base64 path; Cells' base64 is JS (`btoa`), so the failure mode, message,
  and multi-hundred-MB workload are all Workerd-implementation-specific.
  Revisit if Buffer's base64 moves to a host op.
