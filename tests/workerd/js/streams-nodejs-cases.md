# streams-nodejs-test case ledger

Upstream `streams-nodejs-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs) with no extra bindings (the upstream
`.wd-test` declares none beyond `nodejs_compat`).

The module under test is `node:stream` in
`cells/crates/celld/prelude/node_stream.js`: the readable-stream@4.2.0
esbuild bundle Deno ships as `ext/node/polyfills/_stream.mjs` (MIT), which
is the same Node Readable/Writable/Duplex/Transform/PassThrough port
Workerd carries as `src/node/internal/streams_*.js`. The bundle is vendored
verbatim between markers; its external imports are mapped in the header
(EventEmitter via `process.getBuiltinModule("node:events")`,
`process.nextTick`, `{ Buffer }`, a StringDecoder shim over TextDecoder, a
node-errors subset as constructable factories, small internal/util
helpers). One code change, marked inline: `Duplex.prototype.destroy =
Writable.prototype.destroy`, the same fix Workerd's `streams_duplex.js`
applies — without it Readable's bare `destroyImpl.destroy` wins on Duplex
and buffered write callbacks are never errored (testStreamDuplexDestroy
stalls).

## Status

5 groups, all passing.

## What the suite forced

- `testStreamDuplexDestroy` — cork/write/destroy: the buffered write's
  callback gets `ERR_STREAM_DESTROYED` (the Duplex destroy fix above).
- `testStreamsHighwatermark` — `highWaterMark: 0` writable piping.
- `testStreamReadableData` / `testStreamReadableEnded` /
  `testStreamReadableHwm0` — flowing-mode 'data' scheduling, `readableEnded`
  transitions, and `read(0)`-triggered `_read` at hwm 0. Timing matches with
  `process.nextTick` as a microtask (Workerd schedules it the same way).
- `mock.fn()` call counting from the existing `node:test` surface.
