# Request signal case ledger

Derived from Cloudflare Workerd
`src/workerd/api/tests/request-signal-enabled.{wd-test,js}` at
`191a27f941300dd8956f2afeb66c10a651108c0b` (Apache-2.0).

The executable raw-V8 translation is in `actor_sqlite_runtime.rs`, with its
Worker fixture in `actor-sqlite-runtime.js`. Workerd exercises
`WorkerEntrypoint` service bindings; Cells does not expose that surface yet, so
the completed slice uses the production Durable Object stub-fetch route across
routed isolates and through the inline owner fast path.

## Completed production-path behavior

- [x] An incoming request always exposes a non-aborted `AbortSignal`.
- [x] A successful request made with an explicit caller signal does not abort
  the target signal during or after completion.
- [x] A target handler exception rejects the caller without aborting the target
  signal.
- [x] Abandoning a pending request rejects the caller with its original
  `TimeoutError` and canonical timeout message.
- [x] The target receives a distinct aborted signal whose reason is
  `The client has disconnected`.
- [x] An abort listener can register asynchronous `waitUntil()` cleanup; the
  runtime abandons the hung response but drains that cleanup before closing the
  canceled event region.
- [x] Aborting a parent request does not abort a subrequest that its
  `waitUntil()` work already started. The child receives a normal, non-aborted
  incoming signal and can complete after the parent caller disconnects.
- [x] Canceling a response body reader aborts the producing request with
  `The client has disconnected` and calls the producer stream's cancel hook.
  Normal streamed EOF neither aborts the request nor cancels the producer.
- [x] When one object forwards another object's streamed response, reader
  cancellation aborts every producing request and reaches the original body
  cancel hook. This holds both across isolate/host stream boundaries and for
  fully inline local dispatch. Normal forwarded EOF leaves every signal live.
- [x] Cross-node proxying returns a marked streaming response after headers,
  preserves incremental body delivery and backpressure, and removes the
  internal transport marker before returning the response.
- [x] Cancellation IDs are unique across source processes and survive the
  JavaScript and HTTP boundaries without numeric precision loss.
- [x] The owned in-isolate fast path (`__cell.owned[scope]` stub fetch)
  carries the caller's signal into `__dispatchTo`: abandonment aborts the
  nested actor's `request.signal` with `The client has disconnected`,
  rejects the caller with its own reason, and drains the abort listener's
  `waitUntil()` cleanup. A completed or throwing inline call never
  spuriously aborts. Asserted by
  `workerd_abort_signal_cancels_an_owned_inline_durable_object_fetch`,
  sharing the routed test's exercise body over an owned target scope.

## Remaining upstream behavior

- [x] Serializing an incoming `Request` over RPC omits its signal when
  `request_signal_passthrough` is disabled, and the receiver sees a fresh
  non-aborted one. Cleared by the RPC host-type envelope markers
  (`js-rpc-cases.md`): a `Request` crosses as url/method/headers/
  redirect/cf plus its buffered body bytes, never the signal, and the
  receiver revives a real `Request` whose signal is a fresh non-aborted
  one — `requestPassedOverRpcDoesNotIncludeSignal` now passes, so the
  suite is fully green.
- [ ] The corresponding passthrough-enabled suite, which serializes the
  signal and reason, remains separate work.

## Performance constraint

An ordinary unsignaled stub fetch continues to call the existing `__do_call`
operation. It allocates no cancellation ID, cancellation channel, registry
entry, monitor task, or remote tombstone. Dispatch supplies the one
`AbortController` that `Request` previously allocated for itself, so the
controller count is unchanged. Its added work is limited to predictable
absent-signal/`Option::None` checks. Explicitly cancellable calls pay for a
128-bit process-prefix-plus-counter ID and cancellation state.

The owned inline fast path pays one absent-signal check and, only when the
caller supplied a signal, a single abort-race listener; unsignaled inline
dispatch allocates nothing new.

Remote cancellation is exceptional-path-only. The owner records a short-lived
tombstone so an abort arriving ahead of its proxy request cannot be lost, and
forwards aborts through a stale owner to the freshly resolved owner.

Buffered response bodies keep the existing direct path and allocate no stream
bridge, pump, or channel. JavaScript `ReadableStream` responses use a
single-entry channel and split writes into at most 64 KiB pieces, bounding
queued bridge data while applying backpressure to the producer. Cross-node
buffered responses remain buffered; only explicitly marked streaming responses
use the incremental proxy path. Forwarded streaming responses add one
streaming-only cancellation wrapper on the inline fast path and share it while
appending controllers. Host-dispatched streams record controllers on the
existing response bridge and do not add that wrapper. Host stream reads carry
a cancellation watch so an in-flight read can be interrupted instead of
pinning its receiver. None of these allocations occur for buffered responses.

## Suite port status

`request-signal-enabled.js` is vendored and wired in `web_platform.rs` as
`workerd_request_signal_suite_runs_through_raw_v8`. All six groups pass.

It binds `AbortTracker` as a Durable Object plus `Server`/`OtherServer` as
service bindings with entrypoints and `defaultExport` as a plain service
binding — all targeting the suite itself, so they exercise the same-script
path.

Getting it running fixed four real defects, then two more for the hang:

- `env.NAME.fetch()` on an entrypoint-bound binding invoked the module's
  default export instead of the entrypoint's own handler (a runtime bug, fixed
  in cells).
- The harness runner passed `{}` as `env`, so every suite's `env.X` was
  undefined.
- The harness had two routers over one table with different lookup rules, so a
  per-class wildcard route resolved for `fetch()` and failed for RPC.
- Durable Object databases were opened on a helper thread, which is invisible
  to the isolate because the storage registry is thread-local.

The hang itself had two layers, both runtime-adjacent:

- The same-script entrypoint `fetch()` fast path ignored the caller's abort
  signal entirely: an abandoned call never rejected, the target never saw a
  client disconnect, and a hung target pinned the caller forever. Fixed in
  cells by mirroring `__dispatchTo` — the target now gets a fresh incoming
  signal aborted with `The client has disconnected` on abandonment or body
  cancellation, and the caller's signal races the dispatch
  (`__raceCallerAbort`, shared with the cancellable DO-call path).
- The suite runner dispatched groups as DO RPC, whose event loop *drains* all
  spawned ops before returning — an abandoned handler's eternal
  `scheduler.wait(86400)` timer pinned every dispatch until the 300 s handler
  budget. The runner now dispatches groups as DO fetch events, which drop
  leftover ops once the group and its waitUntil work settle. The run loop
  also had to service reentrant cell jobs after the response publishes, or
  post-response work calling back into the same cell stalled.
