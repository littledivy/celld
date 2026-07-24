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

## Remaining upstream behavior

- [ ] Serializing an incoming `Request` over RPC omits its signal when
  `request_signal_passthrough` is disabled. Cells' native RPC still transports
  JSON rather than structured-cloned `Request` objects.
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
