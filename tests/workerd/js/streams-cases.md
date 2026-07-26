# fetch / transform-streams / streams-js / streams-test case ledger

Upstream `fetch-test.js`, `transform-streams-test.js`, `streams-js-test.js`
and `streams-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs).

The first three need no bindings; `streams-test.js` mirrors its `.wd-test`'s
`subrequest` self-binding (its own default fetch handler serves the chunked
fixture and echoes request bodies).

## Harness changes this port forced

- **One dispatch per group.** The runner previously ran every group inside a
  single RPC, so one stalled or actor-aborting group took the whole suite down
  with a single opaque error and no attribution. Each group now gets its own
  dispatch, and a failure reloads the worker so later groups still run. This
  turned two unreadable suite-level failures into 50 precisely attributed ones.
  The reload has to drop the old isolate *before* creating the replacement —
  V8 requires isolates to be dropped in reverse order of creation.
- **The stubbed-import guard now checks bare specifiers.** It only inspected
  `node:`-prefixed imports, so `fetch-test`'s `import ... from 'assert'` would
  have slipped past unchecked.

## Fixed by this port

- [x] **`globalThis.Cloudflare` did not exist.** Bundles read
  `Cloudflare.compatibilityFlags` at module scope, so its absence is a
  load-time TypeError, not a graceful degradation. Only flags Cells actually
  honours are reported. It is built through the V8 object API rather than by
  compiling a snippet — see Performance below.
- [x] **Unknown HTTP methods were accepted.** Workers upper-cases every method
  but rejects anything outside the known set, reporting the original casing
  (`Invalid HTTP method string: patchy`). Cells upper-cased anything.

- [x] **`IdentityTransformStream` and `FixedLengthStream` were missing.**
  Cloudflare's byte pass-through transforms, which predate the standard
  `TransformStream` constructor and are still what a Wrangler bundle reaches
  for when it wants an unbuffered body pipe. Twelve groups only needed the
  constructor to exist — they assert `!(transform instanceof
  IdentityTransformStream)` — but a stub would have been a lie, so both are
  implemented: the writable side takes `ArrayBuffer`/`ArrayBufferView` only,
  the readable side emits `Uint8Array`, and `FixedLengthStream` enforces its
  expected length in both directions. BYOB reads on the readable side are
  still missing, along with the `Content-Length` a `FixedLengthStream` body
  should imply.
- [x] **A transformer `start()` that threw escaped the constructor.** Per
  spec a throw — sync or async — errors both sides and rejects every queued
  write; Cells let it propagate out of `new TransformStream(...)`. The start
  result now feeds the writable's own start gate, which already had the
  machinery to reject the queue.
- [x] **`TransformStream` ignored both queuing strategies.** It accepted only
  a transformer, so `desiredSize` and backpressure were whatever the
  underlying streams defaulted to, and a strategy `size()` callback never
  ran. Passed through now, with the readable side defaulting to a
  `highWaterMark` of 0 per spec rather than a bare `ReadableStream`'s 1.
- [x] **`transformRoundtrip` — `CompressionStream`/`DecompressionStream`
  were empty-class stubs.** Both are real now: TransformStreams over
  stateful native zlib streams, a `LAZY_GLOBALS` entry so a bundle that
  never names them pays nothing. The full upstream
  `compression-streams-test.js` is vendored alongside — see
  [`compression-streams-cases.md`](compression-streams-cases.md).
- [x] **WritableStream abort/close/cancel semantics** (the
  `writableStreamAbort*`, `writableStreamCloseThrowRejectsPromises`,
  `writableStreamPromisesResolvedInOrder`,
  `writableStreamReleaseLockWhileAborting`, `writerDoubleClose` and
  `newWritableStream{Start,Close,Abort}Error` groups — 12 in all, plus
  `compressionCancelAbort` in [[compression-streams-cases]]). The old
  WritableStream errored eagerly: `abort()` ran the sink abort and
  rejected every queued write immediately, even mid-write. Rebuilt as
  the spec state machine (`writable | erroring | errored | closed` with
  in-flight write/close tracking and a pending abort request): an abort
  or controller error while a sink operation is in flight parks the
  stream in `erroring`, the in-flight operation completes first, then
  queued writes reject in order, the sink abort runs, and close/closed
  reject — the spec's promise-resolution order. Two deliberate Workerd
  deviations from current spec text are kept: `abort()` on an errored
  stream rejects with the stored error, and repeated `abort()` returns
  the same promise even after it settles. A third Workerd behavior is
  load-bearing for the timing groups: a sink with no `start()` is
  started synchronously, so a write dispatched before the next
  microtask is already in flight when an abort arrives (spec-strict
  one-microtask start deferral fails `writableStreamPromisesResolvedInOrder`
  and passes `writableStreamWriteAbort` for the wrong reason).
  `writer.releaseLock()` now rejects the writer's pending ready and
  closed promises with a fresh TypeError, and `ws.abort()`/`ws.close()`
  on a locked stream reject. `writerDoubleClose` also needed
  `Cloudflare.compatibilityFlags.capture_async_api_throws` reported as
  true, which is simply honest: Cells' async stream methods return
  rejected promises rather than throwing synchronously.
- [x] **BYOB / byte streams** (17 groups: the 11 byte/BYOB groups —
  `userStreamsGlobalsExist`, `jsStreamsObjectsNotConstructable`,
  `newReadableStreamControllerType`, `byobreaderRegression`,
  `readableStreamAutoAllocateChunkSize`, `readableStreamByteRespond`,
  `readableStreamByteRespondWithNewView`,
  `readableStreamBytesEnqueueSubarray`,
  `readableStreamBytesMismatchedSizes`,
  `readableStreamBytesMismatchedViewTypes`,
  `readableStreamDefaultNoByob` — plus the six that were only blocked
  by their byte sub-cases: `hwmDefault`, `readableGetDesiredSize`,
  `readableStreamCancelReads`, `readableStreamDefaultClosePromise`,
  `readableStreamReferencesHold`, `readableStreamReleaseLock`).
  `type: 'bytes'` sources now get a real `ReadableByteStreamController`
  (byte-length queue accounting, hwm defaulting to 0, `byobRequest`
  with `respond`/`respondWithNewView`, `autoAllocateChunkSize`,
  pull-into descriptors with element-aligned fills and unaligned-tail
  requeue) and `getReader({ mode: 'byob' })` returns a working
  `ReadableStreamBYOBReader` (including `min`, buffer transfer on
  read/enqueue, zero-length views from a closed stream, cancel
  resolving pending BYOB reads `{done: true}`). The machinery lives in
  `byte_streams.js`, a `LAZY_GLOBALS` entry triggered either by naming
  one of the three globals or by constructing a `type: 'bytes'` stream —
  see Performance below. Two Workerd deviations over current spec text
  are implemented deliberately: a default-reader read on a byte stream
  drains the whole queue as one coalesced chunk
  (`readableGetDesiredSize` asserts 2+1 enqueued bytes come back as one
  3-byte read), and a source with no `start()` is started synchronously,
  mirroring the writable's sink handling. A second `respond()` on an
  invalidated request throws the exact Workerd message (`This
  ReadableStreamBYOBRequest has been invalidated.`), which errors the
  stream via the pull-rejection path — that is what
  `readableStreamByteRespond` awaits. `readableStreamReleaseLock` also
  needed `pipeTo(undefined)` to reject instead of throwing `'in'
  operator` synchronously, and `jsStreamsObjectsNotConstructable`
  forced a brand check on `ReadableStreamDefaultController`, matching
  the writable controller's.
- [x] **Default-stream details** (the final six groups; streams-js is
  59/59). `asyncIteratorGc`: `values(options)` exists and is the same
  function object as `@@asyncIterator`, with `preventCancel` honored.
  `highWaterMarkValidated`: an invalid `highWaterMark` throws TypeError
  on both stream constructors — Workerd's deviation from the spec's
  RangeError. `newReadableStreamSyncAlgorithmErrorsHandled`: a sync
  `start()` throw becomes a start rejection and errors the stream
  instead of escaping the constructor (the writable and byte
  controllers already did this). `queuingStrategies`:
  `ByteLengthQueuingStrategy.size` optional-chains, so
  `size(undefined)` returns undefined rather than throwing.
  `sizeAlgorithmCalled`: a source with no `start()` is started
  synchronously — the third controller to adopt the Workerd deviation
  the writable sink and byte controller already carry — so a strategy
  `size()` runs before the constructor returns; a non-number `size()`
  result (e.g. an async size returning a promise) errors the stream
  with Workerd's `The value cannot be converted because it is not an
  integer.`. `readableStreamDefaultTee`: tee's cancel machinery
  returned a promise that resolved only when *both* branches had
  cancelled (spec tee), so `await reader1.cancel()` hung forever —
  Workerd settles each branch's cancel immediately and cancels the
  source with the composite reason once both are cancelled, and tee is
  now built that way. Tee branches of a byte stream are byte streams
  (BYOB reads work); byte enqueue transfers the chunk's buffer, so the
  first branch enqueues a copy when both branches are live.
- [x] **Walking `globalThis` could kill the actor.** `for (const k in
  globalThis) new globalThis[k]()` reached `__actor_abort` and terminated
  execution — and, once that was fixed, tripped over internals holding
  `undefined`. Runtime plumbing is now non-enumerable: host ops are defined
  `DONT_ENUM`, and the last harness script hides the `__`/`$$` globals the
  JS side declared. A bundle enumerating the globals sees the Web platform
  and nothing else.

- [x] **Stream and iterable `Request`/`Response` bodies** (`fetchGen`, and
  in streams-test `rs`, `ts`, `rsRequest`, `tsRequest`,
  `readAllTextRequestSmall`, `readAllTextRequestBig`; also http-test's
  `__defaultSuite`, see [[http-cases]]). `new Request(url, { body: rs })`
  now holds the stream instead of stringifying it: `.body` is that stream,
  `text()`/`json()`/`arrayBuffer()`/`blob()`/`formData()` drain it (cached
  on the instance), `clone()` tees it, and constructing a Request from a
  stream-bodied Request adopts the stream and disturbs the prior per spec.
  Workerd's "gen" bodies too, with its precedence: an async iterable is
  always a body stream (even with a custom `toString`); an array or a sync
  iterable of buffers/views concatenates eagerly; anything else with a
  custom `toString`/`@@toPrimitive` — boxed strings, `URLSearchParams` —
  still stringifies. Forwarding: a same-isolate service-binding subrequest
  passes the stream through and stamps the length headers the HTTP layer
  would (`Content-Length` from a declared length — `FixedLengthStream`, a
  source or transformer `expectedLength`, Workerd's extension —
  `Transfer-Encoding: chunked` otherwise); cross-isolate seams (svc call,
  DO stub, outbound fetch) drain the stream first, since their wire is
  already materialized. See Performance below for the hot-path accounting.

- [x] **Internal streams: the last 11 `streams-test` groups.**
  `IdentityTransformStream`/`FixedLengthStream` were built on the
  standard `TransformStream`; Workerd's are native ("internal") byte
  pipes, and the suite pins that contract. Rebuilt in
  `identity_transform_stream.js` as an `InternalController` — at most
  one unconsumed write and one pending read, a write's promise resolving
  only when its bytes are read, zero buffering and zero copies on the
  default path. What each group forced:
  - `concurrentReadsRejected`: a second read while one is pending
    rejects with TypeError instead of queueing.
  - `closedPromiseUnderLockRelease`: per-reader closed promises
    (`InternalDefaultReader`) that reject with TypeError on
    `releaseLock()` — the shared `_closedPromise` cannot express that.
  - `cancelErrorTypePropagation`: `reader.cancel(reason)` converts the
    reason (`Error` instances pass through, anything else becomes
    `Error(String(reason))`, undefined becomes `Error: Stream was
    cancelled.`) and errors the writable with it, so the pending write
    and `writer.close()` both reject with the converted error.
  - `finalReadOnInternalStreamReturnsBuffer`, `captureSyncThrows`,
    `byobReaderDetachesBuffer`, `readableStreamByobReaderConstructor`:
    the readable exposes `_ictl`, the `_pullInto` protocol the global
    `ReadableStreamBYOBReader` drives — its constructor now accepts
    `_byteCtl` (byte streams) or `_ictl` (internal streams), so a BYOB
    reader over an identity readable transfers (detaches) the caller's
    buffer, returns views over the transferred buffer, and post-close
    reads hand the buffer back as a zero-length done view.
  - `readAtLeastByobReader`: `readAtLeast(min, view)` on
    `ReadableStreamBYOBReader` — sugar for `read(view, { min })` — plus
    Workerd's close semantics: closing with a parked, partially filled
    descriptor commits what arrived with `done: false` (spec would park
    it until `respond(0)`); the empty read after that is `done: true`.
    This group runs against a service-binding response body (a JS byte
    stream passed through), so the close-commit lives in
    `byte_streams.js` (`_closeCommit`, also used by `_handleDrain`).
  - `cancelStreamRejectsBodyConsume`, `cancelReaderResolvesClosedPromise`,
    `byobReaderConstraints`: materialized bodies are internal streams
    too. `CelldBodyStream` keeps its cursor in a shared `{bytes, off}`
    object; `getReader({mode:'byob'})` builds a
    `BufferedInternalController` over it (in `byte_streams.js`, so the
    eager harness carries none of the machinery) and cancelling the body
    stream sets a `_cancelled` flag that `Response._consume` turns into
    the Workerd body-already-used TypeError.
  The writable side is a real `WritableStream` whose sink write returns
  the pipe's consumed-promise; an instance `_abort` wrapper unparks an
  in-flight write with the abort reason so abort cannot deadlock behind
  it. `IdentityTransformStream` stays an `instanceof TransformStream`
  (the public engine test pins this) via a direct prototype wire —
  the `TransformStream` constructor never runs.

## Not implemented

`fetch-test`: all groups pass.

`transform-streams-test` (15 groups): all 15 pass.

`streams-js-test` (59 groups): all 59 pass.

`streams-test` (52 groups): all 52 pass. Earlier fixed by this port:
reader/writer release messages match Workerd's exact text (`This
ReadableStream reader has been released.` / `This WritableStream writer
has been released.`), `writer.releaseLock()` rejects queued (not
in-flight) writes instead of leaving them pending forever, and
`FixedLengthStream` coerces its expected length like jsg (a fraction
truncates, `-0` is 0) rather than rejecting non-integers. Stream request
bodies and the internal-stream rebuild are the `[x]` entries above.

## Performance

`inject_compatibility_flags` initially compiled a small script per isolate,
which cost roughly 100 us per worker load — a separate `Script::compile` is
not cheap even for four lines. Rebuilt with the V8 object API, recovering
about 50 us; isolate load median across five rounds of 60 loads is ~4258 us
against ~4212 us for the previous iteration.

The HTTP method check was also hoisted to a single `Set` created once per
isolate rather than an array literal allocated and scanned on every `Request`
construction, which is the request hot path.

Adding `IdentityTransformStream` cost nothing per isolate: it is the first
entry in `LAZY_GLOBALS`, a table whose sources compile only when something
reads one of the names they define (V8's `SetLazyDataProperty` then replaces
the accessor with the value, so the script never compiles twice). Isolate load
measured 4412-4557 us against a 4568 us control on the same tree — inside the
noise. `install_ops` moved from 75 hand-written triples to a macro over a
name/op list at the same time, which removed 140 lines and made every op
non-enumerable for free.

Byte streams follow the same recipe: `byte_streams.js` is a `LAZY_GLOBALS`
entry (and `ReadableStreamBYOBReader` left the eager stub list, which would
otherwise have forced the compile at boot), so an isolate that never names
the globals or declares `type: 'bytes'` pays nothing — isolate load measured
4207 us median after the change, inside the historical 4200-4600 us band.
Default streams gained no per-read or per-enqueue work: the byte controller
is its own class, the byte default reader is a subclass overriding `read()`,
and `getReader`/`_cancel` are instance overrides installed only on byte
streams, so the shared prototype paths carry no byte branches. The only
shared-code changes are constructor-time (brand argument, hwm defaulting,
the `type: 'bytes'` dispatch in the existing type check) plus pipeTo's
destination validation.

The default-stream fixes add no per-read or per-enqueue work: the
non-number size check sits inside the existing `_sizeFn` branch (a
stream with no strategy size never reaches it), `values()` and the tee
rebuild only run when called, hwm validation changed an error type
only, and the start-less-source path replaced a queued microtask with
a synchronous call.

Stream/iterable bodies were added without slowing the common
constructions. Body classification now starts with one
`typeof body === "object"` test, so a string body skips *every*
instanceof (it previously paid a `ReadableStream` and a `Blob` check per
Request/Response); buffer/view bodies pay the same two checks as before
plus one `__iterableBody` call that returns after an
`instanceof ArrayBuffer` + `isView` pair. The iterable machinery itself
(async-iterator lookup, custom-`toString` test, eager concat) runs only
for plain-object bodies, which were already the slow stringify path.
Per-instance additions are one field: `_expectedLength` on
`CelldBodyStream` (its byte length, so re-forwarding keeps
Content-Length) and a `src.expectedLength` read in the `ReadableStream`
constructor. Forwarding seams gained a single `_bodyBytes === null`
comparison on the non-stream path (svc binding, DO stub, outbound
fetch); the drain-and-forward work happens only when the body really is
a stream.

The internal-stream rebuild keeps the write→read pump zero-copy on the
default path: a default read hands back the writer's own view (as
before), and the only per-chunk copy is the BYOB fill into the caller's
buffer, which is what a BYOB read is. Identity construction is heavier
than the old `TransformStream` subclass (a bare readable + writable pair
plus the controller object) but stays inside the lazily compiled script;
the readable's internal behaviors are instance overrides
(`getReader`/`_cancel`) and reader subclasses, so shared stream
prototypes gained no branches. The eager harness changed in two places:
`CelldBodyStream` moved its cursor into one `{bytes, off}` object (same
allocation count as the old closure pair) and grew prototype
`getReader`/`_cancel` overrides (per-class, not per-instance);
`Response._consume` gained one `this.body._cancelled` check on the
buffered path. The BYOB-on-body and internal-BYOB machinery lives in the
lazy `byte_streams.js`/`identity_transform_stream.js` scripts, compiled
only when a worker asks for byob mode or names the identity globals.
Isolate load A/B on this tree: 4358 us median with the change against
4337 us for the parent — inside the noise of the 4200-4600 us band.

`cargo test -p celld isolate_load_cost -- --ignored --nocapture` is the
measurement, kept in-tree so the next addition to the prelude has a number to
answer to. Run it as a controlled A/B on one tree, never as a before/after
across a session: machine drift is larger than most changes worth measuring.
