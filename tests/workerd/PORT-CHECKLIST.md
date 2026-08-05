# Workerd test port

The suite-level index and port checklist for Cloudflare Workerd's tests that
matter to Cells. The destination is the `tests/workerd/` directory, visibly
separate from Cells-native tests. All ported tests must run as part of `cargo
test`.

Cells is a Workers/Durable-Objects runtime, so Workerd's tests are our closest
external conformance corpus. This page tracks five families:

1. [Durable Objects](#durable-objects) — the DO contract (storage, IDs,
   dispatch, alarms, RPC, lifecycle). The original scope of this page; most
   progress lives here.
2. [Web-platform APIs](#web-platform-apis) — `src/workerd/api/tests/*.js`
   for the standard globals Cells ships (streams, URL, encoding, fetch,
   crypto, events/abort, WebSocket, Blob/FormData).
3. [Web Platform Tests (WPT)](#web-platform-tests-wpt) — the upstream
   conformance suite. We want our own runner rather than hand-porting; see the
   plan for borrowing from Workerd's `src/wpt` and Deno's WPT tooling.
4. [`node:` compatibility](#node-compatibility) — the Node built-ins Workerd
   implements under `nodejs_compat`. Wrangler bundles depend on these, so they
   are in scope, not out of it. Cells stubs most today.
5. [Server / configuration behavior](#server--configuration-behavior) —
   `wrangler.toml`/`.wd-test`-level semantics: compatibility dates, bindings,
   entrypoints, routing and 404s, header injection, outbound.

## Status

- `[ ]` not yet ported
- `[x]` ported with equivalent behavior and passing under `cargo test`
- `[~]` intentionally skipped; the entry must retain its reason

An item is not complete merely because its source was copied. It becomes
complete when the relevant assertions run against Cells. Large suites may be
split into multiple Rust modules while retaining one suite-level status here.

The trusted release gate adds a second, bounded layer beyond the direct
raw-V8 corpus. A process driver runs representative storage, SQL, ID, stub,
alarm, streaming, cancellation, regular/hibernatable WebSocket, and
actor-reset cases through real `celld` in standalone, managed-online, and
managed-offline modes. The actor-reset layer covers failed construction and
`blockConcurrencyWhile()`, uncatchable `ctx.abort()`/`process.exit()`, durable
versus unflushed writes, and broken-stub replacement; it also runs with
`CELLS_NO_INLINE=1` locally. This mode-parity layer does not relabel unported
upstream suites as complete. In particular, critical SQLite exhaustion stays
in the direct harness because its test-only page-limit hook is not exposed by
the production process, and the complete Web-platform suites still run once
per public SHA rather than once per configuration mode.

## Provenance and license

- Upstream: `cloudflare/workerd`
- Checkout inventoried: `191a27f941300dd8956f2afeb66c10a651108c0b`
- Local source checkout: `~/src/workerd`
- Upstream root license: Apache License 2.0
- Preserve upstream copyright and SPDX/license headers in copied files.
- Label translations as derived from Workerd and record the upstream path and
  commit in the translated file.
- Record substantive Cells-specific changes. Do not imply that translated
  Rust tests are authored or maintained by Cloudflare.

The planned layout is:

```text
tests/workerd/
  README.md                 # provenance, license, runner instructions
  cpp-ports/                # Rust translations of C++ behavior tests
  js/                       # copied/derived JS cases and Cells manifests
  python/                   # Python cases, if/when Cells supports them
```

The C++ translations compile into the Rust test target of the production crate
they exercise. The JS runner remains to be designed; the preferred shape is a
Rust integration-test harness that discovers explicit JS case manifests,
creates isolated temporary Durable Object storage, loads each Worker into the
real Cells runtime, invokes Workerd-style exported `test()` handlers, and
reports ordinary Rust test failures. Workerd `.wd-test` files are Cap'n Proto
runtime configurations, so they will normally become Cells test manifests
rather than being executed directly.

## Durable Objects

The DO contract is the deepest family and the reason this page exists. It spans
the three groups below — C++ behavior suites translated to Rust, JS integration
suites run through the raw-V8 harness, and Python suites (pending runtime
support). Provenance and layout rules above apply to all of them.

## C++ suites to translate to Rust

### Core storage and state

- [x] `src/workerd/io/actor-cache-test.c++` (5,986 lines; 118 cases) — completed
  translation: 54 portable storage-contract cases pass against Cells' real
  SQLite implementation; 64 Workerd-only cache/RPC cases have explicit
  case-level skip reasons in
  [`../tests/workerd/cpp-ports/actor-cache-cases.md`](../tests/workerd/cpp-ports/actor-cache-cases.md).
  Run by `cargo test -p celld`.
- [x] `src/workerd/io/actor-sqlite-test.c++` (3,262 lines; 97 cases) — 19
  direct Rust tests and raw-`rusty_v8` integration tests cover every portable
  behavior, including JS KV/list operations, nested transactions,
  compatibility-controlled `deleteAll()`, alarm-handler transaction cleanup,
  and counted versus infrastructure retry limits. All 97 upstream cases are
  classified; Workerd-only scheduler/output-gate cases have explicit reasons in
  [`../tests/workerd/cpp-ports/actor-sqlite-cases.md`](../tests/workerd/cpp-ports/actor-sqlite-cases.md).
- [x] `src/workerd/api/actor-state-test.c++` — raw-V8 storage now uses V8
  structured-clone BLOBs, asserts the current `FF 0F` wire header, and reads
  headerless plus V13–V15 historical values. The upstream private real-data
  corpus is an explicit conditional skip in
  [`../tests/workerd/cpp-ports/actor-state-cases.md`](../tests/workerd/cpp-ports/actor-state-cases.md).
- [x] `src/workerd/api/actor-state-iocontext-test.c++` — corrupt structured
  clone reads now report the canonical actor scope and storage key. Workerd's
  string and ActorId-object inputs collapse to the same authenticated Cells
  scope; its no-actor storage context cannot occur. See
  [`../tests/workerd/cpp-ports/actor-state-iocontext-cases.md`](../tests/workerd/cpp-ports/actor-state-iocontext-cases.md).
- [x] `src/workerd/api/sql-toarray-oom-test.c++` — all three cases pass through
  raw V8: healthy cursors return every row, a condemned isolate stops
  materializing a non-empty result with Workerd's canonical error, and an empty
  result remains valid. Cells caps each V8 heap at 128 MiB by default
  (`CELLS_V8_HEAP_LIMIT_MB` overrides it), reserves 16 MiB for exception
  unwinding after V8's near-heap-limit callback, and keeps the per-row
  condemnation check confined to the allocating `toArray()` path. Streaming
  cursor iteration remains O(1) with no new check. See
  [`../tests/workerd/cpp-ports/sql-toarray-oom-cases.md`](../tests/workerd/cpp-ports/sql-toarray-oom-cases.md).
- [x] `src/workerd/util/sqlite-kv-test.c++` — four portable cases pass against
  Cells' SQLite substrate: byte-valued get/put/delete, exact forward/reverse
  ranges, the documented 2 MB key boundary and 2.2 MB native limit, overwrite
  and batch atomicity, and rollback when a late key is oversized. Empty puts
  and deletes now return in JS before crossing into Rust, with a native
  fast-path that also avoids preparing a statement or opening a write
  transaction. Workerd's output-gate-only `allowUnconfirmed` option and its
  wrapper-specific query counters are explicit skips. See
  [`../tests/workerd/cpp-ports/sqlite-kv-cases.md`](../tests/workerd/cpp-ports/sqlite-kv-cases.md).

### IDs, dispatch, routing, and capabilities

- [x] `src/workerd/server/actor-id-impl-test.c++` — both upstream cases pass
  through the raw-V8 namespace surface: equality ignores optional names,
  `idFromString()` drops names, malformed IDs and invalid HMACs are rejected,
  and valid IDs round-trip. Cells' namespace key is stable across a script's
  redeploys and isolates equal class names in different scripts. Its lifecycle
  extension persists authenticated names across restart and alarms; see
  [`../tests/workerd/cpp-ports/actor-id-impl-cases.md`](../tests/workerd/cpp-ports/actor-id-impl-cases.md).
- [ ] Durable Object cases in `src/workerd/server/server-test.c++` — server
  configuration and dispatch, absent/invalid class exports, in-memory/on-disk
  persistence, names, simultaneous cold-start split-brain prevention, broken
  object lifetime, alarms, eviction, WebSockets/hibernation, facets, and debug
  routing. Port the DO cases, not the unrelated HTTP/cache/disk server tests.
  The first lifecycle translation now passes uncatchable `ctx.abort()`, actor
  reset, committed-state preservation, pending-write rollback, and Workerd's
  rule that an aborted stub stays poisoned until `namespace.get()` returns a
  fresh replacement. The implementation uses a native V8
  termination/output-gate path; see
  [`../tests/workerd/cpp-ports/server-lifecycle-cases.md`](../tests/workerd/cpp-ports/server-lifecycle-cases.md).
  The three `ctx.id.name` cases now pass too: a unique id has no name, an
  `idFromName()` name is recovered on the actor, and a name over 1024 UTF-8
  bytes is dropped to `undefined` — matching production, which preserves the
  name on the id only when `<= 1024` bytes (`server.c++`). This uncovered a
  real divergence: Cells previously retained arbitrarily long names. The fix
  drops the name at the dispatch seam (`get()` in `js.rs`) while the full name
  still seeds the routing hash, so the caller-side id keeps it and dispatch
  stays deterministic.
- [x] `src/workerd/io/worker-getexportedhandler-test.c++` — both
  dynamic-dispatch cases pass at Cells' single entrypoint-resolution seam,
  through the fetch and RPC paths of an `entrypoint = "Name"` service binding:
  a Durable Object class named as a stateless entrypoint throws Workerd's
  exact TypeError (asserted for configured and exported-but-unconfigured
  `extends DurableObject` classes), and a missing name throws the
  not-found TypeError. This uncovered a real gap — Cells reported both
  mistakes as one generic missing-entrypoint error; the fix records
  DurableObject-derived exports at load time and adds only O(1) lookups on
  the error path. Workerd's two static-dispatch cases (log +
  `KJ_FAIL_ASSERT` internal error) are explicit skips: Cells has no
  static/dynamic dispatch flag, so the JSG-versus-internal error taxonomy has
  no analog. See
  [`../tests/workerd/cpp-ports/worker-getexportedhandler-cases.md`](../tests/workerd/cpp-ports/worker-getexportedhandler-cases.md).
- [~] Actor-class and actor-channel cases in
  `src/workerd/server/channel-token-test.c++` — all 6 cases test
  `ChannelTokenHandler`'s encrypted, MAC-authenticated capnp tokens for
  persisting live capability channels, a mechanism Cells does not have: DO
  references revive from the HMAC'd actor ID plus namespace key, and stubs
  stored in DO storage persist as durable identity markers rather than
  channel tokens (see `stub-storage-test` below; `persistent-stubs-test`
  remains open). The durable behaviors underneath are
  asserted through Cells' surfaces — ID authentication/corruption rejection
  and identity round-trip (actor-id-impl), `ctx.id.name` recovery with the
  1024-byte cap (server lifecycle), and DO-class-versus-entrypoint type
  separation (worker-getexportedhandler). Per-case reasons in
  [`../tests/workerd/cpp-ports/channel-token-cases.md`](../tests/workerd/cpp-ports/channel-token-cases.md).
- [x] Durable Object assertion in `src/workerd/api/api-rtti-test.c++` — the
  `DurableObjectId` type-graph assertion is translated as the anticipated
  JS/API-surface assertion: every id the runtime hands out (`newUniqueId()`,
  `idFromName()`, `idFromString()`, `ctx.id`) exposes the DurableObjectId
  contract (`toString`/`equals`/`name`/`jurisdiction`), shares one prototype,
  and `equals()` links ids across construction paths. The non-DO
  `WorkerGlobalScope` RTTI-builder case is an explicit skip. See
  [`../tests/workerd/cpp-ports/api-rtti-cases.md`](../tests/workerd/cpp-ports/api-rtti-cases.md).

### Deliberate non-targets

- [~] Generic suites `src/workerd/util/sqlite-test.c++`,
  `sqlite-metadata-test.c++`, and `sqlite-metering-test.c++` — these primarily
  test Workerd's own SQLite wrapper, VFS, allocator, observer, and regulator,
  not the Durable Object contract. Cells' SQLite implementation needs
  Cells-native tests for the equivalent failure and durability properties.

## JS integration suites

Each entry covers its `.wd-test` configuration and named `.js` source, plus
small companion/tail modules used exclusively by that suite.

### Alarms

- [x] `src/workerd/api/tests/actor-alarms-test.{wd-test,js}` — a request can
  arm and await its own alarm through raw V8; the actor sleeps on its existing
  job channel until the cached deadline, then receives the exact
  `scheduledTime`, `retryCount`, and `isRetry` values without firing early.
  `getAlarm()` is hidden during the handler and successful completion consumes
  the alarm. Deadlines are refreshed after asynchronous boundaries without
  busy-polling or a global actor scan. See
  [`../tests/workerd/js/actor-alarms-cases.md`](../tests/workerd/js/actor-alarms-cases.md).
- [x] `src/workerd/api/tests/actor-alarms-delete-test.{wd-test,js}` —
  `deleteAlarm()` cancels a pending alarm, is harmless for the active alarm,
  and deletes a replacement alarm created inside the handler so no second
  invocation occurs. See
  [`../tests/workerd/js/actor-alarms-cases.md`](../tests/workerd/js/actor-alarms-cases.md).
- [x] `src/workerd/api/tests/actor-alarms-name-test.{wd-test,js}` — a
  name-derived `ctx.id.name` survives user `deleteAll()`, SQLite close/reopen,
  and a fresh V8 isolate, then is asserted inside the later alarm invocation.
- [x] `src/workerd/api/tests/delete-all-deletes-alarm-test.{wd-test,js}` —
  compatibility-controlled `deleteAll()` behavior. The full fixture flow now
  runs through raw V8: set an alarm, confirm `getAlarm()` reads it back,
  `deleteAll()`, then observe that KV is always cleared while the alarm is
  deleted (modern default / flag on) or preserved (flag off). Both compat
  values are exercised via the Rust test parameter. The upstream's two-service
  `.wd-test` split and its throwing `alarm()` sentinel are Workerd
  harness mechanics — Cells' RPC-driven harness cannot spuriously fire the
  alarm — so they do not translate. See
  [`../tests/workerd/js/delete-all-deletes-alarm-cases.md`](../tests/workerd/js/delete-all-deletes-alarm-cases.md).

### KV and SQL storage

- [x] `src/workerd/api/tests/actor-kv-test.{wd-test,js}` — the full async KV
  surface runs in one actor through raw V8 and every result is asserted
  (`exerciseActorKv`): single and multi-key `put`, missing `get`, multi-key
  `get` returning present keys only, `delete`, `list`, `deleteAll` clearing the
  store, `setAlarm`/`getAlarm`/`deleteAlarm`, a value-returning synchronous
  `transaction()`, and `sync()`. The upstream fixture only smoke-checks that the
  calls succeed; the Cells port asserts the values. The `actor-kv-test-tail.js`
  streaming-tail **instrumentation spans** are a `[~]` observability gap, the
  same one tracked for `sync-kv-instrumentation-test` — not a storage-contract
  assertion. See
  [`../tests/workerd/js/actor-kv-cases.md`](../tests/workerd/js/actor-kv-cases.md).
- [x] `src/workerd/api/tests/sync-kv-test.{wd-test,js}` — synchronous
  structured-clone get/put/delete, ordered forward/reverse iteration and
  ranges, one-live-iterator invalidation, and transaction rollback pass through
  raw V8. Lists retain one owned SQLite statement per cell and deserialize one
  row per iterator step; replacement, exhaustion, and cell close finalize the
  cursor, keeping unbounded scans bounded in memory.
  See
  [`../tests/workerd/js/sync-kv-cases.md`](../tests/workerd/js/sync-kv-cases.md).
- [ ] `src/workerd/api/tests/sync-kv-instrumentation-test.js` — Workerd's
  streaming-tail KV spans and tags remain an observability gap.
- [~] `src/workerd/api/tests/stub-storage-test.{wd-test,js}` — storing and
  retrieving service stubs and Durable Object classes in DO KV, including
  use through facets and `ctx.props`. Vendored verbatim; both upstream
  groups (0/2) are known failures because each reaches
  `ctx.exports.MyFacet`/`ctx.facets` — Workerd's first-class
  `DurableObjectClass` value and facet manager, which Cells does not have
  (pending a facets decision, not built as a side effect of this port).
  The storage contract underneath landed and is asserted by Cells-side
  mirrors in the upstream shape (3/3): a `ctx.exports` service stub with
  props stores into DO KV and revives on every read surface (async get,
  multi-get, list, sync kv get, sync iterator); stubs nested in
  `ctx.props` survive an RPC hop (nested markers) before being stored;
  and a restart case the in-memory upstream config cannot express — a
  fresh isolate revives a stored service stub (props intact) and a stored
  DO stub (id/name round-trip) from bytes alone. A stored stub persists
  as durable identity (entrypoint name + props / HMAC'd DO id), never as
  a transient handle id; transient handles (RpcTarget entry ids) are
  refused with a DataCloneError, so Workerd's
  `allow_irrevocable_stub_storage` consent flag has nothing to gate. See
  [`../tests/workerd/js/stub-storage-cases.md`](../tests/workerd/js/stub-storage-cases.md).
- [ ] `src/workerd/api/tests/sql-test.{wd-test,js}` with `sql-test-tail.js` —
  the main JS SQL conformance/regression suite: result types, cursors, raw
  rows, parameters/blobs, schema and transactions, ingest/prepare, foreign
  keys, limits, bookmarks/sessions, storage integration, critical errors,
  use-after-free regressions, and instrumentation. Basic object/raw/blob cursor
  behavior, consumptive O(1) iteration, `one()`, and per-cursor row counters
  now pass through raw V8. Single-statement results stream through owned native
  SQLite cursors with bounded memory, interleaving, and lifecycle coverage;
  multi-statement execution uses SQLite parser tails and streams its final
  statement without materializing prefix results. `ingest()` likewise delegates
  completeness and statement boundaries to SQLite, preserves exact partial
  UTF-8 input, discards query rows natively, and reports statement/write
  counts. Duplicate-column raw/object semantics and cursor lifetime after
  forced full GC also match the upstream regressions. Each connection installs
  Workerd's five-term compound-select limit once at open time. FTS5 porter
  search, BM25/highlight/snippet helpers, all three FTS5Vocab shapes, and
  trigger-maintained indexes pass through raw V8. Check constraints and
  immediate/deferred foreign keys also preserve rollback atomicity, including
  failed deferred commits. Hot single-statement queries reuse a connection-local
  native prepared statement cache bounded by a 1 MiB SQL-text LRU; overlapping
  cursors compile independently and schema changes reprepare safely. User
  transaction control, dangerous pragmas, attached/temp databases, and unsafe
  virtual-table modules are blocked at SQLite's authorizer boundary. Request
  bodies now expose a real `ReadableStream` and can flow through the
  `TextDecoderStream` implementation lifted from `deno3` into `ingest()` in
  bounded 64 KiB JS chunks, including UTF-8 code points split across chunks.
  The Rust HTTP ingress and cross-node proxy still materialize request bodies
  before constructing that V8 stream, so end-to-end ingress streaming remains
  open. A `SQLITE_FULL` that makes SQLite auto-roll back an active transaction
  now poisons the live actor: later SQL and the enclosing event fail with the
  original critical error, synchronous transaction cleanup does not mask it,
  and reopening the database clears the poison after the rollback is verified.
  Explicit async/sync `txn.rollback()` also unwinds nested writes while
  preserving callback return values, and a manual rollback after an automatic
  critical rollback preserves the original failure. Injected `SQLITE_IOERR`
  (a test-only wrapper VFS failing writes, mid-statement via cache spill and
  at COMMIT time), `SQLITE_NOMEM` (SQLite's own OOM-report path), and
  `SQLITE_INTERRUPT` (a progress handler driving the real interrupt
  machinery) now follow the same contract: poison once SQLite destroys the
  transaction, fail the enclosing event with the original error, reset on
  reopen; commit-time failures poison through the transaction-control path.
  All fault seams compile only into the private-tests build. Remaining:
  bookmarks/sessions and I/O instrumentation, residual complex-query
  coverage, and end-to-end ingress streaming (above). Every
  Workerd SQLite security budget is now installed through `sqlite3_limit()`
  once per connection, including caps on SQL/value length, columns,
  expressions, VDBE ops, function arguments, LIKE patterns, variables, trigger
  depth, attached databases, and worker threads. The parser/runtime boundaries
  are covered without adding request-path counting. See
  [`../tests/workerd/js/sql-test-cases.md`](../tests/workerd/js/sql-test-cases.md).
- [x] `src/workerd/api/tests/sql-restrict-names-test.{wd-test,js}` — SQLite's
  authorizer rejects reserved `_cf_` tables, views, indexes, triggers, and
  virtual tables case-insensitively, including quoted names and access to
  pre-existing objects, while permitting ordinary FTS5 tables. See
  [`../tests/workerd/js/sql-restrict-names-cases.md`](../tests/workerd/js/sql-restrict-names-cases.md).
- [x] `src/workerd/api/tests/sql-resizable-arraybuffer-test.{wd-test,js}` —
  resizable ArrayBuffers and byte-range views are snapshotted when bound as SQL
  blobs, so shrinking their backing storage before cursor consumption preserves
  the original bytes; ordinary ArrayBuffers remain supported. The upstream
  suite does not exercise detached buffers. See
  [`../tests/workerd/js/sql-resizable-arraybuffer-cases.md`](../tests/workerd/js/sql-resizable-arraybuffer-cases.md).

### Stubs and RPC

- [x] `src/workerd/api/tests/actor-stub-test.{wd-test,js}` — namespace ID
  construction and validation, stable stub identity/properties, nullish
  jurisdiction handling, fetch and dynamic RPC dispatch, receiver binding,
  remote rejection, and user-defined stub methods pass through a reentrant
  raw-V8 routing harness under `cargo test`.
- [ ] `src/workerd/api/tests/persistent-stubs-test.{wd-test,js}` — persistence,
  restoration, redirection, disposal, and failure behavior for RPC stubs and
  DO facets stored in Durable Object storage.
- [~] `src/workerd/api/tests/js-rpc-test.{wd-test,js}` — broad JS RPC
  behavior. Vendored verbatim; 27/29 groups pass through the raw-V8 harness:
  entrypoint and DO RPC (class and non-class), error-object fidelity
  (`.remote`, custom props, local stacks), RpcTarget/function stubs over
  same-isolate transports (including the routed DO host channel, whose
  markers revive when dispatch re-enters the origin isolate) with
  transfer/dup/dispose semantics, promise pipelining with receiver-side
  path resolution and Workerd's depth cap, awaitable entrypoint
  properties (a property-GET wire op), `ctx.exports`/`ctx.props`
  loopback service stubs, cross-request I/O-context confinement
  (Workerd's exact errors), abortable request contexts (`ctx.abort` on
  entrypoints, abort-driven stub teardown, hung-call rejection via
  pending-op racing, prompt context teardown on stub-free replies), DO
  `ctx.abort`/failed-`blockConcurrencyWhile` breakage visible to
  same-isolate stub callers, host HTTP types by value (Blob/File,
  Headers, Request/Response — buffered bodies as bytes, live-stream
  bodies as stream handles; signals dropped from Requests), live
  `ReadableStream`/`WritableStream` over RPC (handles with on-demand
  pull/write ops, generic disconnect teardown, locked-stream
  rejection, one-hop round trips), live `AbortSignal` handles, e-order
  with stream/signal arguments, and `waitUntil`. The 2 known failures
  group into `connect()` sockets over RPC and Workerd's serialization
  rejections for class instances/null-prototype objects (needs a value
  walk the plain-data fast path avoids). See
  [`../tests/workerd/js/js-rpc-cases.md`](../tests/workerd/js/js-rpc-cases.md).
- [ ] `src/workerd/api/tests/js-rpc-socket-test.wd-test` with
  `js-rpc-test.js` — run the same JS RPC surface across real socket
  connections, including Durable Object namespace calls.
- [x] `src/workerd/api/tests/js-rpc-flag.{wd-test,js}` — compatibility mode
  allowing RPC on a class that does not extend `DurableObject`, while retaining
  deprecated stub HTTP helper methods. Cells now models compat switches as a
  `js::Compat` struct (`js_rpc`, `fetcher_get_put_delete`, and the existing
  `delete_all_deletes_alarm`), derived from manifest flags and date in
  production. RPC on a non-extending class throws Workerd's canonical
  TypeError unless `js_rpc` is set — decided once at instance construction —
  and with the helpers enabled `stub.get()/put()/delete()` wrap `fetch()`
  and shadow RPC. Both flag values are exercised from Rust. See
  [`../tests/workerd/js/js-rpc-flag-cases.md`](../tests/workerd/js/js-rpc-flag-cases.md).

### Concurrency, WebSockets, lifecycle, and observability

- [x] `src/workerd/api/tests/actor-block-concurrency-depth-test.{wd-test,js}` —
  legal nested `blockConcurrencyWhile()` calls execute reentrantly through raw
  V8, depth 64 succeeds, depth 65 throws Workerd's canonical error, and the
  surrounding input gate remains usable. Adjacent lifecycle cases verify that
  rejected callbacks reset the in-memory actor (even when the returned
  rejection is caught), preserve SQLite state, and retry failed constructor
  initialization. A stalled callback now hits the documented 30-second
  watchdog, returns Workerd's canonical error, and resets the actor; the private
  harness shortens only that timer to keep conformance fast. The port exposed
  and fixed both a promise cycle in which
  every legal nested call previously queued behind—and was awaited by—its
  parent and a permanently rejected actor gate. See
  [`../tests/workerd/js/actor-block-concurrency-depth-cases.md`](../tests/workerd/js/actor-block-concurrency-depth-cases.md).
- [x] `src/workerd/api/tests/websocket-hibernation.wd-test` with
  `websocket-hibernation.js` — regular versus hibernatable DO sockets,
  message delivery, close handling, closing from a close handler, attachment
  restoration, and regular-socket eviction pins now pass through raw V8.
  Socket kind is resolved by ID, regular-socket eviction uses an O(1)
  per-scope count, and the host defers its close response so the handler can
  choose the final code/reason. See
  [`../tests/workerd/js/websocket-hibernation-cases.md`](../tests/workerd/js/websocket-hibernation-cases.md).
- [~] `src/workerd/api/tests/queue-do-uaf-test.{wd-test,js}` — regression for a
  queued Durable Object request outliving the request/I/O context that created
  it. Cells does not expose Queue consumer dispatch or `QueueController`, so
  translating this today would test a private mock rather than runtime
  behavior. Reopen it with the Queue API instead of adding a test-only surface.
- [x] `src/workerd/api/tests/request-signal-enabled.{wd-test,js}` — the
  vendored suite runs fully green on top of the earlier translation through
  the production DO stub-fetch route. Successful and
  throwing requests do not spuriously abort; caller abandonment preserves the
  caller's timeout reason, aborts the target with `The client has disconnected`,
  and drains asynchronous abort-listener `waitUntil()` cleanup. Parent
  cancellation leaves already-started `waitUntil()` subrequests alive.
  Response-reader cancellation aborts and cancels the producer, while normal
  streamed EOF does neither; cross-node streaming preserves incremental
  delivery and backpressure. Forwarded streams propagate cancellation through
  every producing request across separate isolates and the inline owner fast
  path, while forwarded EOF leaves all signals live. The `WorkerEntrypoint`
  service-binding surface now carries the same cancellation semantics, and
  a Request over RPC crosses via the host-type envelope markers with its
  signal omitted — the receiver revives a fresh non-aborted one. See
  [`../tests/workerd/js/request-signal-cases.md`](../tests/workerd/js/request-signal-cases.md).
- [ ] `src/workerd/api/tests/tail-worker-test.wd-test` and its DO-related
  sources — trace trees and event metadata for DO fetches, alarms,
  hibernatable WebSocket events, storage spans, and JS-RPC subrequests. Port
  only the DO portions of this mixed suite.
- [x] `src/workerd/api/node/tests/process-exit-test.{wd-test,js}` —
  `process.exit()` is now native V8 termination rather than a no-op. It rejects
  the active event, cancels unflushed writes, resets only the actor, and poisons
  the observing stub until a replacement activates a fresh instance. Module
  evaluation also stops on exit. A default Worker exit discards the whole
  isolate before the next request, so neither module state nor a terminating
  `finally` mutation leaks forward. See
  [`../tests/workerd/js/process-exit-cases.md`](../tests/workerd/js/process-exit-cases.md).
- [ ] `src/workerd/server/tests/unsafe-module/unsafe-module-test.{wd-test,js}` —
  explicit abort, delete, and eviction of all DOs; durable versus ephemeral and
  `preventEviction` behavior; storage and alarm cleanup; facet-tree eviction;
  and hibernatable WebSocket handling during eviction. Translate the lifecycle
  contracts to public/internal Cells test controls rather than exposing
  Workerd's private `workerd:unsafe` API.

### Class exports, dynamic workers, and facets

- [x] `src/workerd/api/tests/importable-exports-test.{wd-test,js}` — `import {
  exports } from "cloudflare:workers"` now exposes the worker module's own
  exports (Cells `feat(runtime): cloudflare:workers exports`): a Durable Object
  class arrives as its namespace (idFromName produces a stable opaque 64-hex id;
  get/RPC via the same machinery as actor-stub-test), a plain export by value,
  and `default` (the fetch entrypoint) is omitted. `scheduler.wait()` was added
  and the surface persists across it. Asserted by
  `workerd_importable_exports_surface_runs_through_raw_v8`. The niche
  `withExports()` async-scoped override is a `[~]` deferral — the
  continuation-preserved async context it needs now exists (real
  `node:async_hooks`), but the exports-masking wiring does not, and it is not
  a core exports assertion. See
  [`../tests/workerd/js/importable-exports-cases.md`](../tests/workerd/js/importable-exports-cases.md).
#### Worker Loader / Code Mode — TDD port order

The Worker Loader (dynamic isolate spawn from runtime-supplied code, with a
capability-scoped `env` and controlled outbound) is the mechanism under Code
Mode. Design and gap analysis: [designs/worker-loader.md](designs/worker-loader.md).
Port TDD-style, most basic first; each box is one portable increment mirroring
a case (or sub-case) of the upstream mixed suite. The upstream `basics` case
bundles many features — split it; do not port it whole. Name the asserting
Cells test per box as it lands, as elsewhere in this file. Sources under
`src/workerd/api/tests/`.

Phase 1 — walking skeleton (proves the primitive exists):
- [x] Minimal load+run: `env.loader.load(code)` → `getEntrypoint().fetch()`
  runs the loaded worker's default `fetch` in a fresh per-load isolate on its
  own thread and marshals the response back through the `__svc_call` path.
  Asserted by `workerd_worker_loader_basics_runs_through_raw_v8`
  (`tests/workerd/js/worker-loader-test.js`): load+run, isolation via a request
  body echo, and clean rejection on a compile failure. Fleet opt-in is
  `CELLD_WORKER_LOADER=<binding>`. Still to do for full parity with upstream
  `basics` (:13): the `get(name, getCode)` memoized form and RPC-method
  entrypoints (only default-entrypoint `fetch` is wired).
- [x] `env` passthrough to the loaded worker (upstream `passEnv`, :191).
  Plain JSON values merge onto the loaded worker's `env` via `with_loader_env`
  + `build_env`. Capability stubs in `env` (upstream `passEnvCaps`) are
  deferred to Phase 6. Asserted by the `passEnv` group.
- [x] `globalOutbound: null` blocks `fetch`/`connect` (upstream
  `nullGlobalOutbound`, :317). The egress-policy subsystem now exists: an
  `EgressPolicy` on every isolate's `ActorRuntimeState`, threaded via
  `WorkerConfig::with_egress`, enforced in `op_fetch` with workerd's exact
  message. Absent `globalOutbound` inherits the caller's authority; a Fetcher
  broker is still unimplemented. Asserted by the `nullGlobalOutbound` group.

Phase 2 — module + config surface:
- [~] In-memory multi-module resolve and non-string module types (text/data/
  json) (`worker-loader-test.js`, :618). Multi-module JS is done:
  `register_loader_modules` compiles each sibling into `MODREG` under its name
  and `./name` (bare + relative imports both resolve) and stubs any builtins
  they import; the graph links at instantiate. Asserted by the `multiModule`
  group. `[~]`: non-string module types (text/data/json/wasm objects) not yet
  accepted — the loader only reads string module bodies.
- [ ] WASM module support (`worker-loader-test.js`, :686).
- [x] compat date / flags honored (upstream :733). The WorkerCode's
  `compatibilityDate`/`compatibilityFlags` now drive the loaded worker's compat
  via the shared `worker_compat` (previously silently ignored); `js_rpc` stays
  on for Code Mode. Asserted by the `honorsCompat` group.
- [ ] `globalOutbound` inherit (:291) and Fetcher-broker override (:257).
- [~] Named entrypoints + `props` (remainder of `basics`, :45). Named
  `WorkerEntrypoint` RPC is done — `getEntrypoint('Class').method(args)`
  dispatches via `__loader_rpc` to `dispatch_entrypoint_rpc` in the loaded
  worker, args/result by structured clone (loaded workers get `js_rpc` on).
  Asserted by the `namedEntrypointRpc` group. Still `[~]`: caller `props` and
  default-export method RPC (celld exposes RPC only on named entrypoints, as
  with service bindings); deriving compat from the WorkerCode's
  compatibilityDate/flags is a later slice.

Phase 3 — loader semantics:
- [x] Isolate uniqueness / memoization by name (upstream :528). `get(name, …)`
  memoizes a `Promise<id>` per name in `__makeLoader`; a module-level counter
  proves same-name reuse and different-name freshness. Asserted by the
  `getMemoizesByName` group.
- [x] Async `getCode` callback (upstream :784). `getCode` is deferred into a
  microtask and may return a promise; the load is lazy until first use.
  Asserted by the `asyncGetCode` group.
- [x] `getCode` throwing surfaces as a stub rejection at first use (upstream
  :812). Asserted by the `getCodeThrows` group.
- [x] Startup exception shows a proper error, not an internal one (upstream
  :942). A top-level throw in the loaded module surfaces its real message
  through the drained load error. Asserted by the `startupException` group.

Phase 4 — limits (mirror the hard-coded ceilings verbatim):
- [x] Module total-size 64 MiB, under and over (upstream :28/:45). Summed over
  all modules in `op_loader_load` before compile; over-limit throws workerd's
  exact `Dynamic Worker code size (N bytes) exceeds ... 67108864 bytes.`
  Asserted by `codeSizeWithinLimit` / `codeSizeExceedsLimit`.
- [x] `env` 1 MiB, under and over (upstream :70/:82). Serialized-env byte
  length checked; over-limit throws `Dynamic Worker env size (N bytes) exceeds
  ... 1048576 bytes.` Asserted by `envSizeWithinLimit` / `envSizeExceedsLimit`.

Phase 5 — lifecycle & teardown safety (the `AUTOVULN-*` regressions; celld's
thread-pinned loader hits these in its own shape):
- [ ] `abortIsolate()` named (:1034) and anonymous (:1227) — terminate the
  isolate only, reload by name from scratch.
- [ ] IoContext-outlives-`getCode` clean-error path, not a UAF/crash
  (`worker-loader-test.js`, :1095; celld analog: "the request that initiated
  this load already completed").
- [ ] Resizable-ArrayBuffer data/wasm body copied before going async
  (`worker-loader-rab-test.js`).
- [~] Eviction: a loaded worker frees its thread + isolate when released, so
  loads do not leak (`worker-loader-gc-test.js`,
  `worker-loader-unnamed-gc-test.js`). Done via explicit `stub.dispose()` /
  `[Symbol.dispose]` → `__loader_drop(id)` (deterministic, asserted by
  `disposeEvictsWorker`) plus a `FinalizationRegistry` GC backstop for
  undisposed anonymous stubs and a `CELLD_MAX_LOADED_WORKERS` cap (default
  256). `[~]`: GC-timing-based eviction is not deterministically testable (as
  in workerd); the no-abort-on-GC regression proper is not separately asserted.
  See designs/worker-loader.md Performance.

Phase 6 — deferred to v2 (needs cross-isolate live-capability transport, which
celld lacks today — [service-bindings.md](service-bindings.md):131):
- [~] `ctx.exports` usable inside dynamic workers (`worker-loader-test.js`,
  :829).
- [~] Passing DO stubs into dynamic workers via RPC param / props / env
  (`worker-loader-test.js`, :1271–:1378) and the `FancyProps` loopback-stub
  props (remainder of `basics`, :62), including the non-transferability
  `DataCloneError` (:74).
- [~] Dynamic tail worker + tail rendezvous through a helper DO
  (`worker-loader-test.js`, :373).
- [~] Facet / DO-class loading and class-channel numbering from dynamic workers
  (the original DO-portions scope of this entry).

## Python integration suites

Python support is not presently part of the Cells runtime. Keep these visible
rather than silently dropping them; mark them `[~]` only if Python Workers are
explicitly ruled out of scope.

- [ ] `src/workerd/server/tests/python/durable-object/` — Python DO
  construction, environment/context, in-memory instance state, persistent KV,
  alarms, `blockConcurrencyWhile()`, fetch wrapping, RPC arguments and
  mutation, mixins, and JSPI calls.
- [ ] `src/workerd/server/tests/python/durable-object-websocket/` — a JS
  client upgrades through a Python Worker to a Python DO, then exercises
  hibernatable WebSocket message and close handlers.

## Durable Object inventory boundary

The 22 JS entries/configurations above are every
`src/workerd/api/tests/*.wd-test` file in the inventoried checkout that declares
`durableObjectNamespaces`. A repository-wide search found the additional Node
`process-exit` and server `unsafe-module` DO suites listed above, the two Python
suites, and the non-target configurations below. The C++ search also found
mixed suites whose DO subsets are listed explicitly above.

- [~] `src/cloudflare/internal/test/d1/d1-api-test.wd-test`,
  `d1-api-test-with-sessions.wd-test`, and `python-d1-api-test.wd-test` — these
  use `D1MockDO` as a test transport, but their assertions cover the D1 binding
  API rather than the Durable Object contract. Track these in a future D1
  compatibility plan.
- [~] `src/workerd/server/tests/container-client/` — containers are attached to
  DO instances, but the suite tests Workerd's Docker/container API and requires
  its local container engine. Container support is outside the present Cells
  runtime scope.

Broader tests such as generic JS-RPC parameter ownership/timing, module-registry
exports, compatibility-flag enumeration, and generic SQLite/VFS behavior may
exercise infrastructure that DOs use, but are not themselves DO contract
tests. They should enter Cells' ordinary runtime test plan rather than this
provenance-siloed port unless later investigation identifies a specific DO
assertion.

## Web-platform APIs

Cells ships the standard Workers globals, so Workerd's non-DO
`src/workerd/api/tests/*.js` are direct conformance tests for code we already
have. These run a plain Worker with an exported `test()` handler — no Durable
Object — so they need a non-DO variant of the raw-V8 JS harness (the DO harness
activates `RuntimeStorageDO`; here we just want a module Worker and its
`test()`).

Surface Cells implements today (globals in `src/js.rs` plus the
`src/js/*.js` modules):

| Area | Cells surface | Workerd tests to port |
| --- | --- | --- |
| Streams | `ReadableStream`, `WritableStream`, `TransformStream`, BYOB/byte, queuing strategies | `streams-test.js`, `streams-js-test.js`, `transform-streams-test.js`, `streams-byob-*`, `streams-backpressure-test.js`, `pipe-streams-test.js` |
| Encoding | `TextEncoder`/`Decoder`(`Stream`) | `encoding-test.js`, `encoding-streams-test.js`, `textdecoder-utf16-odd-offset-test.js` |
| URL | `URL`, `URLSearchParams` | `url-test.js` (and WPT `url`) |
| Fetch/HTTP | `fetch`, `Request`, `Response`, `Headers` | `fetch-test.js`, `fetch-redirect-test.js`, `http-test.js`, `http-standard-test.js`, `request-clone-test.js`, `response-*-test.js`, `data-url-fetch-test.js` |
| Blob/forms | `Blob`, `File`, `FormData` | `blob-test.js`, `blob2-test.js`, `form-data-test.js`, `form-data-legacy-test.js` |
| Events/abort | `Event`, `EventTarget`, `MessageEvent`, `CloseEvent`, `AbortController`, `AbortSignal`, `DOMException` | `events-test.js`, `abortsignal-test.js`, `abortable-fetch-test.js`, `reporterror-test.js` |
| WebCrypto | `crypto`, `SubtleCrypto`, `CryptoKey` | `crypto-extras-test.js`, `crypto-impl-asymmetric-test.js`, `crypto-streams-test.js` (and WPT `WebCryptoAPI`) |
| WebSocket | `WebSocket`, `WebSocketPair` | `websocket-constructor-test.js` **[x]**, `websocket-client-error-test.js`, `websocket-allow-half-open-test.js` |
| Misc globals | `structuredClone`, `atob`/`btoa`, `performance`, `navigator`, `queueMicrotask`, `scheduler`, `setTimeout`/`setInterval` | `structuredclone-error-serialize-test.js`, `navigator-test.js`, `scheduler-test.js`, `settimeout-test.js` |

#### Outbound WebSocket clients (2026-08-02)

`new WebSocket(url)` landed, so `websocket-constructor-test.js` became
relevant. The cases needing no live peer are ported into the `outbound-ws`
runtime suite rather than the raw-V8 corpus, because celld requires a Durable
Object event and the workerd file constructs at Worker top level:

- [x] spec ready-state constants — celld only had `READY_STATE_*` aliases,
  which no other runtime defines; `WebSocket.CONNECTING` and friends now exist
- [x] `emptyProtocolsArray`, `singleProtocolString`
- [x] `invalidProtocolToken`, `duplicateProtocols` — both now `SyntaxError`
- [x] `closeReasonTooLong`, `closeReasonMultibyteExceeds`,
  `closeReasonExact123Bytes` — RFC 6455's 123-byte cap, measured in UTF-8
- [x] ws/wss scheme validation, thrown from the constructor as workerd does
- [ ] `closeReasonUSVString` — lone-surrogate handling, unexamined
- [ ] `websocket-client-error-test.js` — needs the sidecar peer that returns a
  non-101; worth porting, it pins how a rejected upgrade surfaces
- [ ] `websocket-allow-half-open-test.js` — `allowHalfOpen` is unimplemented

**Ported in full (2026-08-02).** `websocket-constructor-test.js` runs in the
raw-V8 corpus with no known failures — the upstream file, not an adaptation.
It found nine gaps in four groups: `WebSocketPair` was not iterable, a pair
used without a 101 response never carried frames, `close()` accepted codes
outside 1000/3000-4999, `CloseEvent.reason` was not a USVString, and
`binaryType` was a plain always-`arraybuffer` field with no setter validation
(now an accessor, with the WHATWG `"blob"` default behind
`websocket_standard_binary_type`).

**Divergence closed (2026-08-02).** Worker-context outbound sockets now work.
The blocker was delivery, not identity: a DO socket is pushed `CellJob`s so it
can revive a hibernated cell, while a Worker has no addressable isolate. The
isolate polls instead, via `__ws_next`, the same way it already polls a
streamed response body, and the socket's lifetime is the request's region —
which is exactly what `IoContext` gives it on Cloudflare.

Remaining: `websocket-client-error-test.js` (needs a sidecar peer that sends
an oversized frame; the error-on-abnormal-close half is covered in
`outbound-ws`) and `websocket-allow-half-open-test.js` (`allowHalfOpen` is
unimplemented). `accept()` should also throw on a constructed socket, which
workerd enforces by keeping the accept path C++-only.

### Status

18 suites vendored, 18 running green (250 tests in the crate overall);
`request-signal-enabled` is fully green. The harness is
`tests/workerd/js/web_platform.rs`.

Harness capabilities, built as suites demanded them:

- vendored suites are used **verbatim** — an appended runner enumerates their
  exports through `cloudflare:workers` `exports`, so files stay diffable
  against upstream
- **one dispatch pair per group** (a `/start` and `/result` fetch event), so
  a stalled or actor-aborting group is attributed rather than taking the
  suite down with one opaque error; a failed group reloads the worker
  (dropping the old isolate first, as V8 requires). Fetch events, not RPC:
  once a group and its waitUntil work settle, ops abandoned by deliberately
  canceled handlers are dropped instead of drained, and the group promise is
  only ever touched through plain callbacks so no `at async` frames leak
  into stacks the inspect groups assert on
- known failures are **listed, not skipped**, and the harness fails if one
  starts passing, so a ledger cannot silently drift
- suites that import a `node:` module Cells only stubs are **refused**, since
  assertions from a stubbed module silently succeed
- `SuiteBindings` gives a suite the Durable Object classes and `[[services]]`
  its upstream `.wd-test` declares; `doScope` resolves a hashed actor scope so
  its database can be opened on the isolate's own thread
- `SuiteBindings.workers` **co-hosts additional worker scripts**, each in its
  own isolate on its own thread, with a process-wide router feeding the
  runtime's real `__svc_call`/`__svc_rpc` channels — so `[[services]]` can
  target scripts other than the suite's own. Proven by a cross-script
  harness self-test (Workerd's suites at the pinned commit all self-bind).
  `SuiteBindings.env_json` mirrors `.wd-test` `json = "..."` bindings by
  injecting the value verbatim onto the suite's env.

### TODO

Runtime gaps these ports found, in rough value order:

- [x] **WHATWG legacy decoders** — landed via `encoding_rs` host ops
  (`$$textDecoder*`): all 15 ledgered `encoding-test` groups now pass, so
  the whole suite (19 groups) is green and `ENCODING_KNOWN_FAILURES` is
  empty. The utf-8/utf-16 decode paths stay pure JS with no op calls;
  legacy labels are the slow path with native streaming state per decoder.
- [x] **`URLPattern`** — landed: the `urlpattern` crate (Deno's) parses
  patterns and canonicalizes match inputs behind two host ops
  (`$$urlPatternParse` / `$$urlPatternMatchInput`); a lazy-global JS
  prelude executes the compiled component regexes as plain `RegExp`. All
  3 ledgered `url-test` groups pass; zero eager isolate-load cost beyond
  the op registrations (A/B within band).
- [ ] **`urlConstructorTests`** — gates on the Rust `url` crate dropping the
  host from a file URL with a Windows drive letter. Cases behind it unknown.
- [ ] **RPC extensions beyond plain data** — error-object fidelity,
  same-isolate `RpcTarget`/function stubs, awaitable entrypoint
  properties (a property-GET wire op with receiver-side path
  resolution), `ctx.exports`/`ctx.props` loopback service stubs,
  cross-request I/O-context confinement, abortable request contexts
  (`ctx.abort`), host HTTP types by value, and live
  streams/`AbortSignal` handles all landed (below); js-rpc-test is
  vendored at 27/29. What remains, per the js-rpc ledger: stubs and
  stream handles across isolate/node boundaries (a stub table only
  resolves in its origin isolate; the wire needs stub ids plus a
  reverse-call channel — the routed DO host channel now carries
  markers, valid only when dispatch re-enters the origin isolate),
  `connect()` sockets over RPC, and Workerd's rejection of
  non-RpcTarget class instances and null-prototype objects (V8 clones
  both to plain objects; catching them needs a value walk the
  plain-data fast path avoids). js-rpc-socket-test stays unported
  until stubs cross the wire.


Landed since this list was written:

- [x] **Streams over RPC + live AbortSignal handles** (js-rpc-test
  27/29) — a live `ReadableStream`/`WritableStream` crosses RPC as a
  handle in the caps table: the sender locks the origin behind a
  bridge stub entry (lifting a locked stream rejects with Workerd's
  TypeError), and the receiver gets an ordinary stream built with the
  existing constructors whose pulls/writes are stub ops — one bounded
  reverse call per chunk, hwm-0 on-demand backpressure, on the same
  transports stubs support (cross-node stays a loud error). Write
  errors propagate; failed pulls and teardown of unfinished handles
  (param disposal, context end/abort — handles ride `__ctxStubs`)
  produce Workerd's generic disconnect errors. Re-serializing a
  received stream forwards the original handle, so round trips stay
  one hop; stream-bearing replies root their callee context and skip
  the pre-reply waitUntil drain (a returned stream's chunks may be
  produced by that work). Stream-bodied Request/Response now cross
  (`__liftBody`'s DataCloneError seam removed). `AbortSignal` carries
  the `__celldHost` brand and lifts to a live signal handle. Promoted
  `streams` and `eOrderTest`.
- [x] **Routed-channel stub markers + stub-visible DO abort**
  (js-rpc-test 23/29) — the routed DO host channel
  (`__rpc_call`/`__dispatchRpc` bytes) lifts stub-able values like the
  owned fast path; markers carry the isolate token and revive when the
  same-process dispatch re-enters the origin isolate (elsewhere they
  fail loudly on use). DO `ctx.abort` under a same-isolate stub caller
  breaks the actor in JS instead of `terminate_execution` (which would
  unwind the caller): in-flight stub ops — including hung ones, via
  pending-op racing on the hosting context — reject with the reason,
  later stub ops get Workerd's post-abort "no longer running" message,
  and RPC dispatch to the scope rejects with the reason. A failed
  `blockConcurrencyWhile` under a stub caller breaks the same way.
  Stub-op callees now run one microtask deferred (Workerd's async
  delivery; e-order holds). Promoted `portAbortCall`.
- [x] **`ctx.abort` + abortable request contexts** (js-rpc-test 22/29) —
  each request context lazily tracks the stub handles it holds;
  `ctx.abort(reason)` on an entrypoint or simple-handler ctx aborts the
  current frame's context, rejecting the in-flight call with the raw
  reason and disposing every held handle, so a `dup()` the callee
  leaked reaches the sender's disposal callback. Stubs rooted in an
  aborted context reject with the reason on later use, and an
  entrypoint reply that exports no stubs tears its context down at call
  end (Workerd's prompt teardown; a stub-bearing reply roots it). All
  abort lookups on call paths gate on one `Map.size` field read, and
  no allocation was added to plain-data dispatch. Promoted `disposal`.
  DO `ctx.abort` (uncatchable termination) is untouched.
- [x] **Entrypoint property GETs, `ctx.exports`/`ctx.props`, request
  contexts** (js-rpc-test 21/29) — pipeline nodes now carry a *path*
  resolved at the far end in one op, so bare property access on
  entrypoint stubs is awaitable (a property-GET wire op with Workerd's
  entrypoint visibility, reserved-name errors, dotted-path "is not a
  function" messages, and `getRpcMethodForTestOnly`), and intermediate
  hops obey Workerd's receiver rules (an `RpcPromise`/`RpcProperty` or
  class-instance hop rejects with "does not implement"). Every event
  ctx lazily exposes `ctx.exports` loopback service stubs
  (`ctx.exports.Name({ props })` constructs per-stub instances seeing
  `ctx.props`; stubs cross the envelope as `__celld$svc` markers), and
  each dispatched event enters an async-context frame (the CPED the ALS
  rides) whose context id confines stubs and pipeline nodes with
  Workerd's exact cross-context errors (`Client`/`Pipeline`/
  `JsRpcPromise` I/O types). Promoted `namedServiceBinding`'s whole
  property surface plus `sendServiceStubOverRpc`,
  `serializeRpcPromiseOrProprety`, and `crossContextSharingDoesntWork`.
- [x] **RPC error fidelity + same-isolate stubs** (js-rpc-test 18/29) —
  the RPC envelope grew a one-byte tag: plain clones stay untouched (the
  common case pays a single byte-compare), a `0x00` frame carries
  `[error, ownProps]` so callee exceptions arrive as real Error objects
  (subclass, custom props, `.remote = true`, caller-side stack) on every
  path including the host channel and cross-node bytes, and a `0x01`
  frame carries a lifted tree in which `RpcTarget` instances, functions,
  and DO stubs crossed as stub markers. The lift runs only after a plain
  clone already threw, so plain-data RPC never walks its value. Stubs are
  same-isolate (owned DO fast path, same-script entrypoint RPC) with
  Workerd's transfer/dup/param-disposal semantics, `RpcStub`/`RpcPromise`
  /`RpcProperty` surface, promise pipelining with the 5120 depth cap, and
  loopback stubs over plain objects, functions, and proxies. Non-class
  object entrypoints dispatch with Workerd's verbatim arity errors, and
  the imported `waitUntil` binds the dispatch's own event (popped before
  the first await — the event stack is strictly LIFO). See
  [`../tests/workerd/js/js-rpc-cases.md`](../tests/workerd/js/js-rpc-cases.md).
- [x] **Structured-clone RPC marshalling** — DO RPC and `WorkerEntrypoint`
  RPC arguments/returns now cross as V8 structured clone instead of JSON, so
  `undefined`, `Date`, `Map`, `Set`, `BigInt`, typed arrays, and cycles
  survive, and an uncloneable value throws `DataCloneError` (Workerd js-rpc
  semantics). One seam, all paths: the caller stub serializes once via the
  storage serializer's `__sc_encode`/`__sc_decode` ops (same delegate, same
  pinned wire version); same-isolate fast paths clone in-isolate (Workerd
  extracts a copy even same-isolate — and this path JSON round-tripped
  before, so it is not slower); cross-isolate channels (`__rpc_call`,
  `__svc_rpc`, `CellJob::Rpc`, `WorkerJob::Rpc`) carry the clone bytes with
  zero-copy `Uint8Array` hand-off at each isolate boundary; the cross-node
  `/__rpc` envelope carries them base64'd in the request and raw in the
  response. `__dispatchRpc` keeps a JSON flavor (string in, string out) for
  the test harness and the legacy cross-node envelope — a mixed-version
  cluster where the caller runs this engine and the callee predates the `sc`
  envelope field would misread the args, a rolling-upgrade caveat accepted
  pre-release. Proven by Cells-side round-trip tests over all three
  exercised paths: entrypoint RPC same-script and co-hosted cross-isolate
  (`web_platform.rs`), DO RPC through the routed host channel and the
  owned in-isolate fast path (`actor_sqlite_runtime.rs`). Remaining gaps
  ledgered in the TODO above.
- [x] **Stream and iterable request/response bodies** — `new Request(url,
  { body: rs })` holds the stream (was stringified to
  `[object ReadableStream]`): `.body` exposes it, consumers drain it,
  `clone()` tees it, and a same-isolate service-binding subrequest passes
  it through with the length headers the HTTP layer would stamp
  (`Content-Length` from `FixedLengthStream` or Workerd's
  `expectedLength` source/transformer extension, otherwise
  `Transfer-Encoding: chunked`). Workerd's "gen" bodies too: async
  iterables stream, arrays/sync iterables of views concatenate, custom
  `toString`/`@@toPrimitive` still stringifies. Plus
  `env.SERVICE.scheduled()` for same-script bindings. Fixes `fetchGen`
  (fetch-test is green), 6 `streams-test` groups (`rs`, `ts`,
  `rsRequest`, `tsRequest`, `readAllTextRequest{Small,Big}`; 41/52 now)
  and http-test's `__defaultSuite` (2/3). String/bytes construction got
  cheaper, not slower — classification starts with one `typeof` test —
  and isolate load measured 4298 us median, inside the historical
  4200-4600 us band ([[streams-cases]], [[http-cases]]).
- [x] **Default-stream details** — the final 6 `streams-js-test` groups;
  streams-js is 59/59. `values(options)` (same function object as
  `@@asyncIterator`, `preventCancel` honored), TypeError on an invalid
  `highWaterMark` (Workerd's deviation from the spec's RangeError), a
  sync `start()` throw errors the stream instead of escaping the
  constructor, `ByteLengthQueuingStrategy.size(undefined)` returns
  undefined, a start-less source starts synchronously (the third
  controller to adopt that Workerd deviation), a non-number strategy
  `size()` result errors with Workerd's not-an-integer message, and
  `tee` was rebuilt on Workerd's cancel semantics — each branch's
  cancel settles immediately, the source is cancelled once both
  branches cancel — with byte-stream branches so BYOB reads on a teed
  byte stream work. All constructor-/call-time; no per-read or
  per-enqueue work added ([[streams-cases]]).
- [x] **BYOB / byte streams** — `type: 'bytes'` sources get a real
  `ReadableByteStreamController` (byte-length accounting, hwm default 0,
  `byobRequest` respond/respondWithNewView, `autoAllocateChunkSize`,
  element-aligned pull-into fills) and `getReader({mode:'byob'})` returns a
  working `ReadableStreamBYOBReader`. Third `LAZY_GLOBALS` entry, triggered
  by naming a byte-stream global or declaring `type: 'bytes'`, so default
  streams gained no per-read/per-enqueue work and an isolate that never
  touches byte streams pays nothing. 17 `streams-js-test` groups — the 11
  byte/BYOB groups plus the six blocked only by their byte sub-cases,
  including `readableStreamCancelReads` and `readableStreamReleaseLock`.
  streams-js was 53/59 passing after this (was 36/59); the
  default-stream entry above finished it ([[streams-cases]]).
- [x] **WritableStream abort/close semantics** — the old writable errored
  eagerly on abort; rebuilt as the spec state machine (`erroring` state,
  in-flight write/close tracking, pending abort request), so abort waits
  for the in-flight sink operation, queued writes reject in order before
  close/closed, double close rejects, and `releaseLock` while aborting
  rejects the writer's promises. 12 `streams-js-test` groups plus
  `compressionCancelAbort` — the whole cancel/abort cluster, including
  the deliberate Workerd deviations ([[streams-cases]]).
- [x] **`CompressionStream` / `DecompressionStream`** — were empty-class
  stubs; now TransformStreams over stateful native zlib streams
  (`__zlib_stream_*` ops), second entry in `LAZY_GLOBALS` so an unused
  global costs nothing. gzip/deflate/deflate-raw, chunked both ways,
  strict gzip trailer/trailing-data errors. `transform-streams-test` and
  the full vendored upstream `compression-streams-test.js` are all green
  ([[compression-streams-cases]]).
- [x] **`IdentityTransformStream` / `FixedLengthStream`** — 12 groups wanted
  only the constructor to exist; both are implemented for real rather than
  stubbed. First entry in `LAZY_GLOBALS`, so a bundle that never names them
  pays nothing. Later rebuilt as Workerd-style internal streams — a
  one-pending-read byte pipe where a write resolves when its bytes are
  read: BYOB readers with `readAtLeast()`, buffer detach on BYOB reads,
  concurrent reads rejecting instead of queueing, per-reader closed
  promises rejecting on `releaseLock()`, and reader-cancel reasons
  converted to Errors and propagated to the writer's pending write and
  close. Body streams are internal too: BYOB mode on materialized
  Request/Response bodies, and cancelling a body stream makes `text()`
  and friends reject. Finishes `streams-test` at 52/52
  ([[streams-cases]]).
- [x] **Transformer `start()` errors and queuing strategies** — a throwing
  `start()` escaped the constructor instead of erroring both sides, and
  `TransformStream` ignored the writable and readable strategies entirely.
- [x] **Runtime internals leaked into `globalThis` enumeration** — walking the
  globals and constructing what it found reached `__actor_abort` and killed
  the actor. Host ops are `DONT_ENUM` now and the JS-side `__`/`$$` globals
  are hidden.

Harness/porting work left:

- [x] **`request-signal-enabled` hangs** — diagnosed and fixed. Two layers:
  the same-script entrypoint `fetch()` fast path ignored the caller's abort
  signal (runtime bug — the target now gets a fresh incoming signal aborted
  with `The client has disconnected`, and the caller's signal races the
  dispatch), and the runner's RPC dispatch drained all spawned ops, so an
  abandoned handler's eternal timer pinned each group until the 300 s
  budget (the runner now uses fetch events, which drop leftover ops). The
  run loop also services reentrant cell jobs after the response publishes.
  See the case ledger.
- [x] Multi-worker service bindings. The premise of the old entry was wrong:
  `streams-test` and `http-test` do **not** bind other scripts — at the
  pinned commit every `.wd-test` in `api/tests` self-binds (`subrequest`,
  `SERVICE`, `request-blob` all target the suite's own script). Both suites
  are vendored on the self-binding path. The cross-script seam was built
  anyway (`SuiteBindings.workers` co-hosts scripts behind the runtime's
  real svc-call router) and is proven by a harness self-test; the next
  genuinely cross-script suite plugs in. `http-test`'s second service
  re-runs the same script under `cache_option_enabled`, which Cells does
  not implement — explicit skip in
  [`../tests/workerd/js/http-cases.md`](../tests/workerd/js/http-cases.md).
- [x] `blob-test`'s `test2` — unblocked by the `request-blob` self-binding;
  blob-test is 5/5. Fixed `Request`/`Response.blob()`, Blob bodies, and
  Blob-typed `Content-Type` defaulting on the way.
- [x] `node:` modules still stubbed, each blocking suites — none left on the
  vendored-suite path. `node:stream` was the last; it is real now (see the
  priority list below). Remaining stubs (`net`, `tls`, `dns`, …) block no
  vendored suite.

### Ported so far

Harness: `tests/workerd/js/web_platform.rs`. Vendored suites are used verbatim;
an appended runner enumerates their exports through `cloudflare:workers`
`exports` and runs each `{ test() }` group. Known failures are listed rather
than skipped, and the harness fails if one starts passing.

- [x] `encoding-test.js` — 19 groups, all passing. Found an incomplete
  UTF-8 / UTF-16 label alias set (fixed), then the WHATWG legacy decoders
  landed via `encoding_rs` host ops, clearing the remaining 15 groups —
  plus a stale-`#bomSeen` reuse bug and an encoding_rs empty-chunk quirk
  found on the way. `textdecoder-utf16-odd-offset-test.js` is vendored and
  green alongside.
  See [`../tests/workerd/js/encoding-cases.md`](../tests/workerd/js/encoding-cases.md).
- [x] `form-data-test`, `navigator-test`, `no-to-string-tag-test`,
  `response-json`, `request-clone-test` — found a missing
  `Request/Response.formData()`, four `FormData` spec divergences and three
  missing `navigator` properties. See
  [`../tests/workerd/js/form-data-cases.md`](../tests/workerd/js/form-data-cases.md).
- [x] `events-test`, `settimeout-test` — 10 Event/EventTarget gaps, all fixed;
  unblocked by implementing `node:test` (mock) and `node:timers/promises`. See
  [`../tests/workerd/js/events-cases.md`](../tests/workerd/js/events-cases.md).
- [x] `blob-test` — 5 groups, all passing. `Blob` was **broken** for parts
  over ~100 KB (a spread of every byte into a plain array, which throws above
  V8's argument limit), plus resizable-ArrayBuffer, size-limit, `stream()`
  and type-validation gaps. `test2` came later via the `request-blob`
  self-binding: `Request`/`Response` had no `blob()`, and a `Blob` body was
  stringified instead of contributing its bytes and its `Content-Type`. See
  [`../tests/workerd/js/blob-cases.md`](../tests/workerd/js/blob-cases.md).
- [x] `streams-test.js` — 52 groups, all passing, via the `subrequest`
  self-binding. Fixed Workerd's exact reader/writer release messages,
  queued-write rejection on `writer.releaseLock()`, `FixedLengthStream`
  length coercion, real `ReadableStream` request bodies with their
  Content-Length groups, and finally the two internal-stream clusters:
  `IdentityTransformStream`/`FixedLengthStream` rebuilt as native
  one-pending-read byte pipes (BYOB readers, `readAtLeast`, cancel-reason
  conversion to the writer, per-reader closed promises) and body streams
  gaining BYOB mode plus cancel poisoning of `text()` and friends. See
  [`../tests/workerd/js/streams-cases.md`](../tests/workerd/js/streams-cases.md).
- [x] `http-test.js` — 3 groups, all passing, via the `SERVICE` self-binding
  plus a `CACHE_ENABLED` json binding. Found and fixed `Request` silently
  accepting the `cache` init field (Workerd's cache-disabled path throws);
  `__defaultSuite` came later with stream request bodies and
  `env.SERVICE.scheduled()`; the `test` group (Workerd's exact
  `util.inspect` rendering of platform objects) was cleared by the real
  `node:util` port plus fetch-shaped service-binding responses and an
  in-isolate WebSocketPair message path. The upstream's second,
  `cache_option_enabled` service configuration is an explicit skip. See
  [`../tests/workerd/js/http-cases.md`](../tests/workerd/js/http-cases.md).
- [x] `fetch-test` — all groups pass. Found missing
  `globalThis.Cloudflare.compatibilityFlags`, unvalidated HTTP methods,
  and stringified iterable bodies (`fetchGen`). `transform-streams-test`
  and `streams-js-test` are ported and green. See
  [`../tests/workerd/js/streams-cases.md`](../tests/workerd/js/streams-cases.md).
- [x] `compression-streams-test.js` — 24 groups, 23 passing, including the
  four that fetch compressed fixtures through a same-script `SERVICE`
  binding. Drove the real `CompressionStream`/`DecompressionStream`
  implementation; the one failure is the tracked cancel/abort semantics
  cluster. See
  [`../tests/workerd/js/compression-streams-cases.md`](../tests/workerd/js/compression-streams-cases.md).
- [x] `request-signal-enabled` — 6 groups, 5 passing. Un-ignored after
  fixing the hang: same-script entrypoint `fetch()` now carries
  caller-abandonment cancellation (runtime bug), and the runner dispatches
  groups as fetch events so abandoned handlers' eternal timers are dropped
  rather than drained. Also fixed an entrypoint-fetch routing bug on the
  way. The failure is Request-over-RPC signal serialization, which needs
  `Request` values over native RPC. See
  [`../tests/workerd/js/request-signal-cases.md`](../tests/workerd/js/request-signal-cases.md).
- [x] `url-test.js` — 20 groups, 19 passing (the three `urlPattern*`
  groups joined when `URLPattern` landed). Found five real spec bugs, all in
  the JS accessor layer: scheme-default ports never dropped by the `protocol` /
  `port` / `host` setters, a `search` setter that did not percent-encode,
  `URLSearchParams` rejecting callable record inits, `DOMException` missing all
  25 WebIDL legacy constants, and an under-escaping form-urlencoded serializer.
  The WPT constructor corpus remains. See
  [`../tests/workerd/js/url-cases.md`](../tests/workerd/js/url-cases.md).

Prerequisite for this whole family: `node:assert`. It previously resolved to
the `__nodeStub` pass-through, under which every assertion silently succeeded —
these suites would have reported green while testing nothing.

Known gaps this family will expose:

- [x] `CompressionStream`/`DecompressionStream` — implemented;
  `compression-streams-test.js` is vendored and green apart from the
  cancel/abort group. WPT `compression` remains a future runner target.
- [x] `URLPattern` — implemented as a lazy global over the `urlpattern`
  crate; the three `url-test` groups pass. WPT `urlpattern` remains a
  future runner target.
- [ ] `EventSource`, `HTMLRewriter` — Workerd has `eventsource-test.js` /
  `htmlrewriter-test.js`; `HTMLRewriter` is a Cloudflare extension, `EventSource`
  is standard. Mark scope explicitly when reached.

## Web Platform Tests (WPT)

The standard-Web-API tests above are Workerd's own hand-written cases. The
authoritative corpus is upstream [web-platform-tests](https://github.com/web-platform-tests/wpt).
Rather than hand-port assertions, Cells should run WPT directly against its
runtime and track a checked-in expectations file — the same discipline Deno and
Workerd use.

Two reference implementations to borrow from:

- **Workerd `~/src/workerd/src/wpt/`** — a TypeScript harness
  (`harness/{harness,test,assertions,utils,globals,common}.ts`) that reimplements
  the WPT `testharness.js` API (`test`/`async_test`/`promise_test`/`assert_*`)
  inside a Workers global scope (no `window`/DOM), plus per-suite wrappers
  (`WebCryptoAPI-test.ts`, `encoding-test.ts`, `url-test.ts`, `streams-test.ts`,
  `fetch/api-test.ts`, `dom/abort-test.ts`, `dom/events-test.ts`,
  `urlpattern-test.ts`, `websockets-test.ts`, `compression-test.ts`,
  `webidl-test.ts`). Upstream `.js` is vendored via `patches/wpt/`. This is the
  best model for **how to adapt WPT to a Workers-shaped runtime**.
- **Deno `~/src/deno3/tests/wpt/`** — vendors the official WPT repo under
  `suite/` and runs it through a runner (`run.sh`) against an expectations
  manifest that records which subtests pass, reporting per-subtest and failing on
  regressions. This is the best model for **runner mechanics and expectations
  management**.

Cells plan (to build):

- [ ] A thin JS `testharness` shim — port Workerd's `harness/*.ts` to plain JS,
  or reimplement the ~6 `assert_*` families and `test`/`promise_test`/`async_test`
  collecting results into a reporting global. No DOM.
- [ ] A Rust harness that loads the shim + one upstream WPT file into a plain
  module isolate (the non-DO seam above), drains async tests, and collects
  subtest results.
- [ ] A checked-in expectations file (pass/fail/skip per subtest) diffed each
  run; `cargo test` fails on regressions. Pin the WPT commit like we pin the
  Workerd commit.
- [ ] Seed suites, in Cells-implemented order: `url`, `encoding`,
  `WebCryptoAPI`, `streams`, `dom/abort`, `dom/events`, `fetch/api`,
  `compression` (surfaces the `CompressionStream` gap), `urlpattern`.

Why our own rather than reusing either: Workerd's harness is TS + Bazel + capnp;
Deno's is Python `wptrunner`. Neither drops into `cargo test` cleanly. A small
Rust+JS harness matches the existing raw-V8 test seam and the DO harness we
already run.

## `node:` compatibility

Workerd implements a subset of Node built-ins under `nodejs_compat`, and
Wrangler-produced bundles import them — so these are **in scope**, not a
non-target. Cells stubs most of the surface today.

Cells state (`src/js.rs`):

- Real: `Buffer` (the `nodejs_compat` contract), `process` shim
  (`versions.node = 20`, `argv`, `cwd`).
- Real, lazily injected (`LAZY_MODULES`, so a bundle that never imports them
  pays nothing): `node:assert` (+`/strict`), `node:events` (EventEmitter
  ported from Workerd's `src/node/internal/events.ts`; suite in
  `tests/workerd/js/node-events-test.js`), `node:path` (+`/posix`; posix and
  win32, ported from Workerd's `src/node/internal/internal_path.ts`),
  `node:util` (+`/types`; port of Workerd's `util.ts` +
  `internal_inspect.ts` + `internal_comparisons.ts`, with the C++
  `node-internal:util` builtin mapped onto `__util_*` host ops and a
  per-class inspect registry standing in for JSG's generated inspect data),
  `node:timers/promises`, `node:test` (mock surface), `node:crypto`
  (`src/js/node_crypto.js` — hash/hmac/KDFs/random/primes/secret keys; the
  asymmetric surface validates then throws, see the priority list),
  `node:stream` (+`/promises`, `/web`, `/consumers`;
  `src/js/node_stream.js`, the readable-stream@4.2.0 bundle Deno ships,
  which is the same Node port Workerd's `streams_*.js` carries),
  `node:async_hooks` (`src/js/node_async_hooks.js` —
  `AsyncLocalStorage`/`AsyncResource` over V8 continuation-preserved
  embedder data, the primitive Workerd's `AsyncContextFrame` uses; no
  promise hooks).
- Shim: `node:fs` (`__fs`), `node:zlib` (`__zlibModule`).
- Everything else → `__nodeStub`, a callable/constructable pass-through `Proxy`
  that no-ops so evaluation never crashes on an unsupported `node:*` API.

Hazard: `__nodeStub` makes an unsupported import **silently no-op** rather than
error. A bundle calling e.g. `node:net`.`connect` gets a returning-itself
proxy, not a failure — so breakage surfaces as wrong behavior downstream, not at
import. Porting Workerd's node tests turns these silent gaps into explicit
red/green.

Workerd's node surface (from `src/workerd/api/node/tests/`): `buffer`,
`crypto` (`cipher`, `dh`, `hash`, `hkdf`, `hmac`, `keys`, `pbkdf2`, `scrypt`,
`sign`, `spkac`, `x509`, `random`), `stream`, `util`, `assert`,
`async_hooks`, `path`, `dns`, `net`, `tls`, `dgram`, `zlib`, `string_decoder`,
`url`, `querystring`, `os`, `timers`, `diagnostics_channel`, `console`.
(`events` is implemented there but has no test of its own — Workerd leans on
Node upstream for EventEmitter coverage.)

Priority for Wrangler compat (what real bundles actually import):

- [x] `node:buffer` — `buffer-nodejs-test.js` (64 groups) and
  `buffer-effective-size-concat-test.js` vendored; all groups pass after
  upgrading `Buffer` to Node's encoding/validation/error-code semantics
  (argument dances adapted from Deno's `internal/buffer.mjs`, MIT). The
  grown script moved out of the eager boot path behind the lazy seam
  (`src/js/node_buffer.js`, shared by a `LAZY_GLOBALS` entry and the
  `node:buffer` `LAZY_MODULES` entry) after an A/B showed the eager form
  cost ~10% of isolate load. `buffer-base64-large-test.js` is
  deliberately not vendored — it asserts Workerd's C++ `js.str()` guard
  and its exact error message over 403 MB allocations. See
  [`../tests/workerd/js/node-buffer-cases.md`](../tests/workerd/js/node-buffer-cases.md).
- [~] `node:crypto` — the partial impl was replaced by a real lazy module
  (`src/js/node_crypto.js`, port of Workerd's `crypto_{hash,keys,pbkdf2,
  hkdf,random,util}.ts` + `crypto.ts`, LAZY_MODULES seam; the old eager
  `__cryptoModule` block left the boot script). Six of the twelve upstream
  suites are vendored: `crypto_hash` (6/6 — `hash_pipe_test` cleared when
  node:stream landed and Hash/Hmac became real `Transform` streams),
  `crypto_hmac` (3/3), `crypto_random` (7/7, primes
  as pure-JS BigInt Miller–Rabin mirroring `prime.c++`), `crypto_pbkdf2`
  (8/8, `$$pbkdf2` host op), `crypto_hkdf` (3/3, `$$hkdf` host op), and
  `crypto_keys` (33 groups, 6 pass — the whole secret-key surface:
  `createSecretKey`/`KeyObject`/`generateKeySync` + full generateKeyPair
  validation; the 27 ledgered failures all need asymmetric PEM/DER/JWK
  parse/generate, see
  [`../tests/workerd/js/crypto-keys-cases.md`](../tests/workerd/js/crypto-keys-cases.md)).
  This also cleared node-util's `testTypes` (22 groups, 21 passing).
  Deferred, each needing machinery Cells lacks:
  - [ ] `crypto_scrypt` (+`-limits`) — needs the `scrypt` KDF (new Rust
    dependency; RustCrypto `scrypt` crate) and `node:test`'s `mock`.
  - [ ] `crypto_dh` — Diffie–Hellman over arbitrary/bignum groups (no
    engine support; would ride a bignum backend like the prime port).
  - [ ] `crypto_sign` — createSign/createVerify over PEM/DER keys; blocked
    on the same asymmetric key parsing as the crypto_keys failures.
  - [ ] `crypto_cipher` — CBC/CTR/GCM Cipheriv/Decipheriv (engine has
    AES-GCM only, via WebCrypto shapes) and private/publicEncrypt.
  - [ ] `crypto_spkac`, `crypto_x509` — SPKAC and X.509 parsing; nothing
    in the engine reads certificates today.
- [x] `node:events` — implemented (port of Workerd's
  `src/node/internal/events.ts`). Caveat: Workerd has **no** node:events test
  at the pinned commit — the suite
  ([`../tests/workerd/js/node-events-test.js`](../tests/workerd/js/node-events-test.js),
  25 groups, all passing) is ported from Node's own
  `test/parallel/test-event-emitter-*` corpus instead. See
  [`../tests/workerd/js/node-events-cases.md`](../tests/workerd/js/node-events-cases.md).
- [x] `node:stream` — real lazy module (`src/js/node_stream.js`): the
  readable-stream@4.2.0 esbuild bundle Deno ships as `_stream.mjs` (MIT;
  the same Node Readable/Writable/Duplex/Transform/PassThrough port
  Workerd carries as `streams_*.js`), vendored verbatim with its external
  imports mapped onto Cells seams (EventEmitter via `getBuiltinModule`,
  `process.nextTick`, a StringDecoder shim, a node-errors subset) plus one
  Workerd-matching fix (`Duplex.prototype.destroy`). Registers `stream`,
  `stream/promises`, `stream/web` (lazy getters over the web-stream
  globals), and `stream/consumers` in `LAZY_MODULES`; `setImmediate` /
  `clearImmediate` joined `LAZY_GLOBALS` (isolate load A/B unchanged,
  4307us vs 4338us medians). Both upstream suites are vendored and green:
  `streams-nodejs-test.js` (5/5) and `streams-v24-nodejs-test.js` (1/1,
  the v24 backpressure regression). Hash/Hmac now extend the real
  `Transform` (crypto pays the stream compile lazily, as in Workerd's
  module graph), which cleared crypto-hash's `hash_pipe_test`. See
  [`../tests/workerd/js/streams-nodejs-cases.md`](../tests/workerd/js/streams-nodejs-cases.md).
- [x] `node:util` — implemented (port of Workerd's `util.ts` +
  `internal_inspect.ts` + `internal_comparisons.ts`; `promisify`,
  `callbackify`, `format`, a faithful `inspect` with per-platform-class
  registry data, `types.*` over V8-native checks, `MIMEType`/`MIMEParams`,
  `styleText`, `parseEnv`, `getCallSites`, `isDeepStrictEqual`).
  `util-nodejs-test.js` vendored verbatim as
  [`../tests/workerd/js/node-util-test.js`](../tests/workerd/js/node-util-test.js):
  22 groups, 21 passing — dynamic `import()` of builtin specifiers landed
  (a `HostImportModuleDynamicallyCallback` resolving through the same
  table static imports use, plus `process.getBuiltinModule`), clearing
  `makeSureUtilTypesIsExported`; `testTypes` cleared with node:crypto's
  `KeyObject`/`createSecretKey`; the one left needs Workerd's `.wd-test`
  module naming (`getCallSitesTest`). Clearing
  http-test's `test` group (exact platform-object inspect) came with real
  runtime fixes: service-binding responses are now fetch-shaped
  (immutable-marked headers, default reason phrase, request URL, body
  stream), FormData wraps Blobs into Files per spec, runtime WebSocket
  events are trusted, and an in-isolate upgraded WebSocketPair has a
  message path. See
  [`../tests/workerd/js/node-util-cases.md`](../tests/workerd/js/node-util-cases.md).
- [x] `node:async_hooks` — real `AsyncLocalStorage`/`AsyncResource`
  (`src/js/node_async_hooks.js`, replacing the `__asyncHooks` shim
  Cloudflare Agents leaned on) over V8 continuation-preserved embedder
  data via two ops (`__als_get`/`__als_set`) — Workerd's own mechanism,
  so context flows through `await`, `.then`, and custom thenables with
  no promise hooks and zero cost for bundles that never import it.
  Vendored and passing: `als-test.js` (customthenable),
  `als-gc-test.js`, `async_hooks-nodejs-test.js`. `bound-als-test.js`
  is vendored but not run (needs the
  `bind_asynclocalstorage_snapshot_to_request` flag and per-request
  IoContext identity Cells does not model); `als-only-test.js` not
  vendored (compat-split mode). As in Workerd, `enterWith`/`disable`
  throw. See
  [`../tests/workerd/js/async-hooks-cases.md`](../tests/workerd/js/async-hooks-cases.md).
- [x] `node:path` — implemented (port of Workerd's
  `src/node/internal/internal_path.ts`, posix + win32); `path-test.js`
  vendored verbatim as
  [`../tests/workerd/js/node-path-test.js`](../tests/workerd/js/node-path-test.js),
  12 groups, all passing — the last cleared when dynamic `import()` +
  `process.getBuiltinModule` landed (with `path/win32` registered as an
  importable specifier). See
  [`../tests/workerd/js/node-path-cases.md`](../tests/workerd/js/node-path-cases.md).
- [x] `node:assert` — implemented earlier as the prerequisite for this whole
  family (see above).

Out of scope unless a concrete bundle needs them: `dns`, `net`, `tls`, `dgram`
(no raw sockets in the Cells model), `child_process`, `cluster`, `os` beyond
constants.

## Server / configuration behavior

The `wrangler.toml`-level semantics: how the runtime interprets configuration,
routes requests, injects headers, and handles the not-found case. Workerd
expresses these as `.wd-test`/`.capnp` service configs; Cells consumes
`wrangler.toml`/`.jsonc` directly, so most of these become **Cells-native**
config tests whose expected shape is defined by Workerd's `server-test.c++`
`Server:` cases (the non-DO ones). Unlike the families above, these need a
full-server harness (ingress + config + activation), closer to the `p0`
simulator seam than the single-isolate raw-V8 harness.

- [ ] Compatibility dates/flags — `Server: compatibility dates`, `... are
  required`, plus `compat-flag-{enabled,disabled}-test.js`, `compat-flags-test.js`.
- [ ] Bindings — `Server: value bindings`, `WebCrypto bindings`, `capability
  bindings`, `cyclic bindings`.
- [ ] Entrypoints — `Server: named entrypoints`, `invalid entrypoint`,
  `referencing non-extant default entrypoint is not an error`, `referencing DO
  class as entrypoint is not an error`, `configuring a DO namespace with no
  class export is not an error`.
- [ ] **Routing & 404** — the case the runtime hits when no route/handler
  matches. Workerd shapes: a Worker returning `new Response(..., {status: 404})`;
  static/disk-service file-not-found → `HTTP/1.1 404 Not Found`; a request to an
  unconfigured address; `Worker "<name>" not found`. The Cells `wrangler.toml`
  no-match / no-`fetch`-handler behavior is a Cells-native target modeled on
  these.
- [ ] Header injection — `Server: inject headers on incoming request/response`,
  `forwardedProtoHeader`, `cfBlobHeader`.
- [ ] Outbound/proxy — `subrequest to default outbound`, `override
  globalOutbound`, `connect() ...`, `serve proxy requests`, `drain incoming HTTP
  connections`, `network outbound with allow/deny`.
