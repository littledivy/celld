# blob-test case ledger

Upstream `blob-test.js` at commit `191a27f941300dd8956f2afeb66c10a651108c0b`,
vendored verbatim. Run through [`web_platform.rs`](web_platform.rs). Unblocked
by implementing `node:util`, which is injected lazily into the generated stub
module so an isolate that never imports it pays nothing.

## Fixed by this port

- [x] **`Blob` was broken for parts over roughly 100 KB.** The constructor did
  `this._bytes.push(...new Uint8Array(part))`, spreading every byte as a
  separate argument into a plain JS number array. Above V8's argument limit
  that throws `RangeError: Maximum call stack size exceeded` — measured to
  succeed at 64 KB and throw at 200 KB — so `new Blob([largeBuffer])` simply
  failed. Below that limit it still cost roughly 8x the memory, since each
  byte occupied an array slot rather than a byte. The backing store is now a
  single `Uint8Array`, built with one allocation and one copy per part, and is
  non-enumerable so it stays out of the object's observable shape.
- [x] **Resizable ArrayBuffers were mishandled.** Converting a part can run
  user code (`Symbol.toPrimitive`) that resizes a backing buffer. Views must
  therefore be measured *after* every part is converted, so a length-tracking
  view sees the new size. Freezing the length while gathering produced either
  a detached-buffer throw (shrink) or a short read (grow). Parts are now
  carried through as buffers/views and measured at concat time, matching
  Workerd.
- [x] **No size limit.** A blob over 128 MiB must throw `RangeError` with the
  message `Blob size <n> exceeds limit 134217728`.
- [x] **`Blob.stream()` did not exist.**
- [x] **`options.endings` was silently accepted**; it must throw
  `The 'endings' field on 'Options' is not implemented.`
- [x] **`type` was not validated.** A type containing characters outside
  U+0020..U+007E is not a valid MIME type and is dropped to `""`.
- [x] **`inspect()` output.** `Blob` and `File` now carry a
  `nodejs.util.inspect.custom` hook, since neither own-property order nor the
  internal byte store matches the expected rendering.

## Not implemented

(none — all 5 groups pass)

- [x] `test2` — previously blocked on the harness running suites with no
  service bindings. The harness now mirrors the `.wd-test`'s `request-blob`
  self-binding, which exposed three real gaps, all fixed:
  `Request.prototype.blob()` and `Response.prototype.blob()` did not exist,
  a `Blob` body was stringified to `[object Blob]` instead of contributing
  its bytes, and a typed Blob body did not default the `Content-Type`
  header (while a typeless one must not set it).

## Performance

`node:util` is lazy. The per-isolate additions (Blob `stream`, the inspect
hooks, type validation) left isolate load at a ~4212 us median across five
rounds of 60 loads, against a ~4155 us baseline — inside the run-to-run spread
of roughly 170 us seen on this machine.

The Blob change is a large win in the other direction: constructing a blob
from a 1 MB buffer went from throwing to a single allocation and copy.
