# streams-v24-nodejs-test case ledger

Upstream `streams-v24-nodejs-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs) with no extra bindings. Upstream runs
it under the `enable_streams_nodejs_v24_compat` flag; Cells has no compat
flags and ships one stream implementation, which must satisfy the v24
behavior directly.

See [`streams-nodejs-cases.md`](streams-nodejs-cases.md) for the module
under test.

## Status

1 group (`testLargeStreamPipeBackpressureV24`), passing.

## What the suite forced

- The 6.4 MB pipe with a 128 KB writable high-water mark and async write
  completion exercises the drain/resume loop ~50 times; the group rejects
  after 10 s if the needDrain accounting deadlocks the pipe.
- Global `setImmediate`/`clearImmediate` — the write callback completes
  through `setImmediate`, which Cells did not expose. Added as a
  `LAZY_GLOBALS` entry (`prelude/set_immediate.js`, zero-delay timeout),
  so a bundle that never names it pays nothing.
