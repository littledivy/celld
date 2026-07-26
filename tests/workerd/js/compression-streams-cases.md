# compression-streams case ledger

Upstream `compression-streams-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs). Its `.wd-test` binds `SERVICE` to the
suite itself; the harness mirrors that with a same-script service binding
and the appended runner now delegates the default fetch export to the
suite's own handler (hoisted to `__defaultSuite`), so the compressed
fixtures the service groups fetch are served by the vendored code.

24 groups: 23 pass.

## What the port exercised

`CompressionStream`/`DecompressionStream` are real now: each is a
`TransformStream` over one stateful native zlib stream
(`__zlib_stream_new/push/end/drop` in `js.rs`), a `LAZY_GLOBALS` entry so a
bundle that never names them pays nothing. Formats `gzip`, `deflate`,
`deflate-raw`; chunked input in both directions; empty streams; 100 KB
round trips; strict checks (Workerd's `strict_compression_checks`): close
before the gzip trailer errors, trailing bytes after the terminal block
error, corrupt input errors with Workerd's canonical
`Decompression failed.`. Encoders hold output until a 32 KiB buffer
accumulates (the suite reads a small message back as a single chunk);
decoders emit as input arrives. A cancelled or aborted stream drops its
native state through the transformer `cancel` hook.

## Not implemented

- [~] `compressionCancelAbort` — expects a pending `read()` to reject when
  the writer aborts or the reader cancels. That is the cancel/abort
  semantics cluster already tracked as `readableStreamCancelReads` and the
  `writableStreamAbort*` groups in
  [`streams-cases.md`](streams-cases.md), not a compression gap; fixing
  those promotes this entry too.

## Known lenience

Truncated `deflate`/`deflate-raw` input that is closed early succeeds with
partial output instead of erroring: flate2's write-side zlib/raw decoders
report no completion state at `finish()`. Gzip is fully strict (trailer
validated). Upstream only asserts the gzip case (`decompressionTruncated`,
`strictCompressionCloseWithoutFinish`).
