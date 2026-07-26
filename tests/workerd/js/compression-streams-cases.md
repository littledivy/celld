# compression-streams case ledger

Upstream `compression-streams-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs). Its `.wd-test` binds `SERVICE` to the
suite itself; the harness mirrors that with a same-script service binding
and the appended runner now delegates the default fetch export to the
suite's own handler (hoisted to `__defaultSuite`), so the compressed
fixtures the service groups fetch are served by the vendored code.

24 groups: all 24 pass.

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

`compressionCancelAbort` landed with the WritableStream abort/close
semantics cluster ([[streams-cases]]): a writer abort now errors the
readable side, rejecting its pending `read()`. The reader-cancel half
needed one deviation from the WHATWG default: Workerd's compression
streams are *internal* streams whose pending `read()` rejects with the
cancel reason, where a spec JS stream resolves it `{done: true}`. The
readable side opts in via a `_cancelRejectsReads` flag checked only on
the cancel path, so plain `ReadableStream` cancel semantics (asserted by
`readableStreamCancelReads`) are untouched.

## Known lenience

Truncated `deflate`/`deflate-raw` input that is closed early succeeds with
partial output instead of erroring: flate2's write-side zlib/raw decoders
report no completion state at `finish()`. Gzip is fully strict (trailer
validated). Upstream only asserts the gzip case (`decompressionTruncated`,
`strictCompressionCloseWithoutFinish`).
