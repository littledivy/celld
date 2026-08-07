# js-rpc case ledger

Upstream:

- `src/workerd/api/tests/js-rpc-test.js` (vendored verbatim as
  `js-rpc-test.js`)
- `src/workerd/api/tests/js-rpc-test.wd-test`
- commit `191a27f941300dd8956f2afeb66c10a651108c0b`

Harness mirrors the `.wd-test`: `self` is the `nonClass` object entrypoint,
`MyService`/`MyServiceProxy`/`GreeterFactory` are class entrypoints,
`defaultExport` targets the module default (a `WorkerEntrypoint` class, so
the runner constructs it), `MyActor`/`ActorNoExtends` are DO namespaces
routed reentrantly, `twelve` is a json binding. Named `idFromName` actors
get pre-opened databases; `newUniqueId()` actors cannot be pre-opened.

## Passing (27/29)

`actorWithoutExtendsRejectsRpc`, `basicServiceBinding`, `canUseGetPutDelete`,
`crossContextSharingDoesntWork`, `defaultExportClass`, `disposal`,
`eOrderTest`, `extendingEntrypointClasses`, `logging`,
`loopbackJsRpcTarget`, `namedActorBinding`, `portAbortCall`,
`promisePipelining`, `promisePipeliningProxy`, `proxiedRpcTarget`,
`receiveStubOverRpc`, `sendServiceStubOverRpc`, `sendStubOverRpc`,
`serializeBlob`, `serializeHttpTypes`, `serializeRpcPromiseOrProprety`,
`streams`, `stubDepthLimitTest`, `testAsyncStackTrace`,
`testConstructEntrypoint`, `testExceptionProperties`, `waitUntilWorks`.

## Known failures (2/29), by missing capability

Sockets over RPC:

- [ ] `connectBinding` — `connect()` sockets on service bindings.

Entrypoint property surface:

- [ ] `namedServiceBinding` — the whole awaitable-property /
  pipelined-path surface passes (property-GET wire op,
  `getRpcMethodForTestOnly`, reserved-method and env/ctx-hiding
  errors); fails at Workerd's serialization rejections for
  non-RpcTarget class instances and null-prototype objects — V8 clones
  both silently as plain objects, and catching them needs a value walk
  the plain-data fast path deliberately avoids. Also still missing:
  hung-call detection for `neverReturn` (Workerd's PendingEvent
  cancellation), unreached behind the serialization asserts.

## Implementation notes

- A stub op waits on the input gate of the cell that minted the stub.
  It is the only delivery point inside the isolate — every other one is
  a drive, which asks in Rust before it begins a turn — so it asks
  through `__gate_wait` in `harness.js` instead. A stub minted while a
  critical section runs carries that section and re-enters it rather
  than queueing behind it (Workerd's `IoContext::makeReentryCallback`),
  which is what lets `doCallbackBlockingConcurrency` receive its
  callback. Without the wait, `blockConcurrencyWhile` held back
  everything except calls on the actor's own exported stubs.
- Wire envelope: the first byte tags the payload. `0xff` (the clone
  version header) = plain clone decoded as-is — the common case pays one
  byte-compare; `0x01` = clone of a lifted tree with capability (stub)
  markers; `0x02` = a lifted tree carrying only by-value host types, so
  the reply does not root its callee context; `0x00` = clone of
  `[error, ownProps]`. The stub lift runs only after a plain clone
  already threw, so plain-data RPC never walks the value.
- Host HTTP types cross by value, as Workerd serializes them: `Headers`
  as its flattened entry list (`set-cookie` kept split), `Blob`/`File`
  as bytes + type (+ name/lastModified), `Request` as url/method/
  headers/redirect/cf plus its body — never the signal; the receiver
  revives a fresh non-aborted one — and `Response` as status/statusText
  (reason phrase filled from the status like the service-binding
  wrapper)/headers/cf/body. A buffered body crosses as its bytes:
  markers alias the sender's live buffers, the clone is the one wire
  copy, and revival adopts the decoded bytes without another
  (`__adoptBody`, `__reviveBlob`). A body that is still a live stream
  crosses as a stream handle (below) and revives as a stream-bodied
  Request/Response. These classes are plain-JS here, so V8's clone
  would silently flatten them; like RpcTarget they carry an enumerable
  function-valued brand (`__celldHost`, hidden from the stamped
  inspect output) that forces the clone to throw and reach the lift.
  Bytes-only host markers carry no isolate token — they are pure data
  and revive on any transport that lifts (cross-script `__svc_rpc`
  still refuses, as before).
- Live streams cross as handles in the caps table. The sender locks
  the origin at lift (reader/writer acquired; lifting an
  already-locked stream rejects with Workerd's TypeError and leaves
  the stream usable) behind a bridge stub entry; the receiver's
  endpoint is an ordinary `ReadableStream`/`WritableStream` built with
  the existing constructors, whose pulls/writes are stub ops against
  the bridge — one bounded reverse call per chunk, the clone being the
  one wire copy, on the same transports stubs support (same-isolate
  and routed same-process; cross-node bytes revive as streams that
  error loudly on first use). Backpressure is the op in flight (hwm 0
  readable pulls on demand; the writable carries one chunk per op, so
  a sink error stops the sender after exactly one write). Write errors
  propagate as real errors; a failed pull errors the receiver with
  Workerd's generic "ReadableStream received over RPC disconnected
  prematurely.", and teardown of an unfinished received writable
  (remote abort, param disposal, context end/abort — stream handles
  ride `__ctxStubs` like stubs) aborts the origin with Workerd's
  generic disconnect error, "endeded" typo and all; reasons do not
  propagate, matching Workerd's TODOs. Re-serializing a received,
  untouched stream forwards the original handle (the reference moves,
  like a stub), so a round trip stays one hop. A stream in a reply is
  a capability: it roots the callee context, and `__entrypointOp` no
  longer awaits the drained waitUntil work before a tag-1 reply — a
  returned stream's chunks may be produced by that very work, which
  cannot finish until the caller pulls.
- A live `AbortSignal` lifts to a signal handle (`AbortSignal` carries
  the `__celldHost` brand now, so it can never silently flatten): the
  receiver mints a fresh signal wired to the sender's via a listener
  (same isolate); foreign bytes revive a snapshot of the aborted flag.
- Errors cross every path (owned fast path, `__rpc_call`, `__svc_rpc`,
  cross-node bytes) as real Error objects: V8 serializes the Error, own
  properties and a non-standard `name` ride beside it, the receiver gets
  `.remote = true` and a caller-side stack (Workerd transmits only the
  local stack too).
- Stubs are same-isolate: markers carry an isolate token; revived
  elsewhere they fail loudly on use. RpcTarget instances get an
  enumerable function-valued brand at construction so V8's clone can
  never silently flatten them into plain objects (Workerd rejects them
  from plain serialization). Every byte transport lifts now — the
  owned fast path *and* the routed DO host channel
  (`__rpc_call`/`__dispatchRpc`): same-process routed dispatch
  re-enters the origin isolate, where the markers revive; bytes that
  land in another isolate revive as loud foreign stubs. Stub-op
  callees run one microtask deferred (Workerd delivers RPC
  asynchronously; bodies queue in call order so e-order holds).
- Transfer semantics: passing or returning a stub moves its reference
  (`dup()` first to keep one); params received by the callee are disposed
  when the call ends; a result tree containing stubs gets a
  `Symbol.dispose` that disposes every stub inside plus the sender's own
  disposer. Divergence: returning a received param without `dup()` works
  here (return serialization precedes param disposal); Workerd requires
  the dup.
- Pipelining: calls return `RpcPromise` proxies and property access
  returns `RpcProperty` nodes (callable and awaitable), capped at
  Workerd's depth 5120 with its "too deep" TypeError. A node carries a
  *path* resolved at the far end in one op (`__rpcWalk`), so
  intermediates obey Workerd's receiver rules: only plain data,
  functions, RpcTargets, and stubs may be walked through; a hop landing
  on an `RpcPromise`/`RpcProperty` or a class instance rejects with
  "does not implement", and a non-function final callee names the whole
  path (`"a.b" is not a function.`). Getters on lifted objects can run
  twice (clone attempt, then lift walk).
- Entrypoint stubs: bare property access is a property-GET wire op
  (same-isolate transport; cross-script gets stay unsupported), with
  Workerd's entrypoint visibility (prototype accessors only, own state
  and `Object.prototype` hidden, reserved names refused) and
  `getRpcMethodForTestOnly`. A property path rooted directly at a
  service binding is context-free and starts a fresh session per await.
- `ctx.exports` / `ctx.props`: every event ctx lazily exposes loopback
  service stubs for the worker's own entrypoints (plus DO namespaces);
  calling a stub (`ctx.exports.Name({ props })`) returns a stub whose
  per-stub instance is constructed with `ctx.props`. Loopback stubs
  cross the envelope as `__celld$svc` markers (name + props).
- Request-context confinement: each dispatched event enters an
  async-context frame (the CPED the ALS rides) carrying a context id.
  Serializing another request's stub fails with Workerd's
  cross-context error (`I/O type: Client`); awaiting a foreign
  property node fails with `Pipeline`; calling through a foreign node
  fails with `JsRpcPromise`.
- Abortable contexts: a context lazily tracks the stub handles it
  holds; `ctx.abort(reason)` on an entrypoint/simple-handler ctx
  aborts the *current* frame's context (instances are cached across
  calls, so the construction-time ctx cannot pin a request id —
  Workerd constructs per request; observably equivalent), rejecting
  the in-flight call with the raw reason and disposing every handle
  the context holds (a leaked `dup()` reaches the sender's disposal
  callback). Stubs rooted in an aborted context reject with the
  reason on later use. An entrypoint reply that exports no stubs
  (plain or error envelope) tears its context down at call end —
  Workerd's prompt teardown — while a stub-bearing reply roots it.
  Aborted ids persist; happy paths gate every abort lookup on one
  `Map.size` field read. Pending stub ops race the hosting context's
  abort (`__ctxPendingOps`): a hung callee never settles, so the
  abort rejects its in-flight callers directly. Not modelled:
  cancelling `waitUntil` work, and hung *entrypoint* calls
  (`neverReturn` needs PendingEvent cancellation).
- DO `ctx.abort` has two flavors. A direct host-dispatched event on
  the actor keeps the uncatchable `terminate_execution` +
  broken-actor-marker machinery. Under a same-isolate stub caller
  (the actor is not the current event), termination would unwind the
  caller too — the routed dispatch re-enters the isolate — so the
  actor breaks in JS instead (`__brokenActors`): contexts hosting its
  exported stubs abort (each stub entry records the actor event that
  minted it), in-flight stub ops reject with the reason, later stub
  ops get Workerd's "execution context which hosts this callback is
  no longer running" (upstream TODO: should propagate the reason),
  and RPC dispatch to the scope rejects with the reason via the error
  envelope. A failed `blockConcurrencyWhile` under a stub caller
  breaks the same way (Workerd joins it into the on-abort promise);
  under a direct event it keeps reset-only semantics.
- Entrypoint dispatch runs its synchronous part inside its own event so
  `ctx.waitUntil` and the imported `waitUntil` have a target; the event
  pops before the first await (the event stack is strictly LIFO — holding
  it across an await made the enclosing fetch event pop the wrong entry
  and drop the group's pending ops), and its registered work drains
  before the reply.
- Non-class (object) entrypoints dispatch as `fn(arg, env, ctx)` with
  Workerd's verbatim arity errors; plain-object exports register in
  `__cell.objectEntrypoints`.
- Reserved marker keys inside RPC payloads: `__celld$stub`,
  `__celld$svc`, `__celld$do`, `__celld$disp`, `__celld$hdr`,
  `__celld$blob`, `__celld$req`, `__celld$res`, `__celld$rs`,
  `__celld$ws`, `__celld$sig` (and `__celldRpcTarget` on RpcTarget
  instances, `__celldHost` on Headers/Blob/AbortSignal instances).
