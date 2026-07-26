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

## Passing (18/29)

`actorWithoutExtendsRejectsRpc`, `basicServiceBinding`, `canUseGetPutDelete`,
`defaultExportClass`, `extendingEntrypointClasses`, `logging`,
`loopbackJsRpcTarget`, `namedActorBinding`, `promisePipelining`,
`promisePipeliningProxy`, `proxiedRpcTarget`, `receiveStubOverRpc`,
`sendStubOverRpc`, `stubDepthLimitTest`, `testAsyncStackTrace`,
`testConstructEntrypoint`, `testExceptionProperties`, `waitUntilWorks`.

## Known failures (11/29), by missing capability

Streams / host types over RPC:

- [ ] `streams` — streams do not cross RPC; the client-side clone failure
  leaves the paired reader pending, so the group stalls instead of
  rejecting.
- [ ] `serializeHttpTypes` — `Headers`/`Request`/`Response` values need
  native serialization (V8 clones them as bare plain objects).
- [ ] `serializeBlob` — `Blob` values over RPC, same gap.
- [ ] `connectBinding` — `connect()` sockets on service bindings.
- [ ] `eOrderTest` — `AbortSignal`/`ReadableStream` as extra stub-call
  arguments fail the clone.

Cross-isolate stubs:

- [ ] `portAbortCall` — stubs cross same-isolate transports only; an
  `RpcTarget` returned over the routed DO host channel still throws
  DataCloneError. Also needs post-abort call rejection semantics
  (`ctx.abort` reasons reaching every outstanding stub call).

Execution-context semantics:

- [ ] `disposal` — five of six sections pass (return/param/dup disposal,
  `Symbol.dispose` trees, prompt plain-object teardown); fails at
  `ctx.abort()` on a `WorkerEntrypoint` and abort-driven disposal of
  leaked stubs — Cells has no per-call I/O context to tear down.
- [ ] `crossContextSharingDoesntWork` — same root: no I/O-context
  confinement, so sharing stubs across requests succeeds where Workerd
  deliberately fails; also needs awaitable properties on service stubs.

Entrypoint property surface:

- [ ] `namedServiceBinding` — awaitable properties on entrypoint stubs (a
  property-get wire op), `getRpcMethodForTestOnly`, hung-call detection
  (Workerd's PendingEvent cancellation), and Workerd's serialization
  rejections for non-RpcTarget class instances and null-prototype objects
  (V8 clones both as plain objects).
- [ ] `sendServiceStubOverRpc` — `ctx.exports` / `ctx.props` (service
  stubs carrying per-instance props).
- [ ] `serializeRpcPromiseOrProprety` — direct returns and nested
  rejection of `RpcPromise`/`RpcProperty` match Workerd; remote-nested
  property semantics differ (ours resolve where Workerd rejects with
  "does not implement").

## Implementation notes

- Wire envelope: the first byte tags the payload. `0xff` (the clone
  version header) = plain clone decoded as-is — the common case pays one
  byte-compare; `0x01` = clone of a lifted tree with stub markers; `0x00`
  = clone of `[error, ownProps]`. The stub lift runs only after a plain
  clone already threw, so plain-data RPC never walks the value.
- Errors cross every path (owned fast path, `__rpc_call`, `__svc_rpc`,
  cross-node bytes) as real Error objects: V8 serializes the Error, own
  properties and a non-standard `name` ride beside it, the receiver gets
  `.remote = true` and a caller-side stack (Workerd transmits only the
  local stack too).
- Stubs are same-isolate: markers carry an isolate token; revived
  elsewhere they fail loudly on use. RpcTarget instances get an
  enumerable function-valued brand at construction so V8's clone can
  never silently flatten them into plain objects (Workerd rejects them
  from plain serialization).
- Transfer semantics: passing or returning a stub moves its reference
  (`dup()` first to keep one); params received by the callee are disposed
  when the call ends; a result tree containing stubs gets a
  `Symbol.dispose` that disposes every stub inside plus the sender's own
  disposer. Divergence: returning a received param without `dup()` works
  here (return serialization precedes param disposal); Workerd requires
  the dup.
- Pipelining: calls return `RpcPromise` proxies and property access
  returns `RpcProperty` nodes (callable and awaitable), capped at
  Workerd's depth 5120 with its "too deep" TypeError. Awaiting a stub
  member clones its value through the envelope; getters on lifted objects
  can run twice (clone attempt, then lift walk).
- Entrypoint dispatch runs its synchronous part inside its own event so
  `ctx.waitUntil` and the imported `waitUntil` have a target; the event
  pops before the first await (the event stack is strictly LIFO — holding
  it across an await made the enclosing fetch event pop the wrong entry
  and drop the group's pending ops), and its registered work drains
  before the reply.
- Non-class (object) entrypoints dispatch as `fn(arg, env, ctx)` with
  Workerd's verbatim arity errors; plain-object exports register in
  `__cell.objectEntrypoints`.
- Reserved marker keys inside RPC payloads: `__celld$stub`, `__celld$do`,
  `__celld$disp` (and `__celldRpcTarget` on RpcTarget instances).
