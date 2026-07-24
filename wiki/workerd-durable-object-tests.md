# Workerd Durable Object test port

This is the suite-level index and port checklist for Durable Object tests from
Cloudflare's Workerd. The destination is the `tests/workerd/` directory, visibly separate from Cells-native tests. All
ported tests must run as part of `cargo test`.

## Status

- `[ ]` not yet ported
- `[x]` ported with equivalent behavior and passing under `cargo test`
- `[~]` intentionally skipped; the entry must retain its reason

An item is not complete merely because its source was copied. It becomes
complete when the relevant assertions run against Cells. Large C++ suites may
be split into multiple Rust modules while retaining one suite-level status
here.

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
- [ ] `src/workerd/io/worker-getexportedhandler-test.c++` — rejecting Durable
  Object classes and missing entrypoints when resolving ordinary exported
  handlers through static and dynamic dispatch.
- [ ] Actor-class and actor-channel cases in
  `src/workerd/server/channel-token-test.c++` — encoding, decoding, type
  separation, persistence flags, nested capabilities, and asynchronous token
  production for DO RPC/storage channels.
- [ ] Durable Object assertion in `src/workerd/api/api-rtti-test.c++` — the
  generated API type graph exposes `DurableObjectId`. This may become a small
  JS/API-surface assertion rather than a Rust translation.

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
- [ ] `src/workerd/api/tests/stub-storage-test.{wd-test,js}` — storing and
  retrieving service stubs and Durable Object classes in DO KV, including
  use through facets and `ctx.props`.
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
  critical rollback preserves the original failure. Injected
  `IOERR`/`NOMEM`/`INTERRUPT` and commit-time failure cases remain. Every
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
- [ ] `src/workerd/api/tests/js-rpc-test.{wd-test,js}` — broad JS RPC behavior,
  including calls to Durable Object classes that do and do not extend the DO
  base class, structured cloning, stubs/targets, streaming, errors, disposal,
  properties, and `ctx.props`.
- [ ] `src/workerd/api/tests/js-rpc-socket-test.wd-test` with
  `js-rpc-test.js` — run the same JS RPC surface across real socket
  connections, including Durable Object namespace calls.
- [ ] `src/workerd/api/tests/js-rpc-flag.{wd-test,js}` — compatibility mode
  allowing RPC on a class that does not extend `DurableObject`, while retaining
  deprecated stub HTTP helper methods.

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
- [ ] `src/workerd/api/tests/request-signal-enabled.{wd-test,js}` — partially
  translated through the production DO stub-fetch route. Successful and
  throwing requests do not spuriously abort; caller abandonment preserves the
  caller's timeout reason, aborts the target with `The client has disconnected`,
  and drains asynchronous abort-listener `waitUntil()` cleanup. Parent
  cancellation leaves already-started `waitUntil()` subrequests alive.
  Response-reader cancellation aborts and cancels the producer, while normal
  streamed EOF does neither; cross-node streaming preserves incremental
  delivery and backpressure. Forwarded streams propagate cancellation through
  every producing request across separate isolates and the inline owner fast
  path, while forwarded EOF leaves all signals live. Request-over-RPC signal
  serialization and the exact `WorkerEntrypoint` service-binding surface
  remain open. See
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
  `withExports()` async-scoped override is a `[~]` deferral — it needs
  continuation-preserved async context and is not a core exports assertion. See
  [`../tests/workerd/js/importable-exports-cases.md`](../tests/workerd/js/importable-exports-cases.md).
- [ ] Durable Object portions of
  `src/workerd/api/tests/worker-loader-test.{wd-test,js}` — dynamic DO class
  loading, class-channel numbering, facets and props, passing DO stubs into
  dynamic workers, tail rendezvous, abort/teardown UAF regression, and storage
  retained by helper DOs. Skip unrelated dynamic-worker cases when splitting
  the upstream mixed suite.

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

## Inventory boundary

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
