# Running real Cloudflare workers on celld

**Summary.** ry, 2026-07-23/24: a compat sprint driving celld with a *real*
uploaded worker (`~/src/dactyl/platform`, a Hono app with three
`DurableObject` subclasses) instead of synthetic fixtures. It surfaced — and
mostly cleared — the load and execution path for real bundles: a full-ICU V8, ES-module
resolution for `cloudflare:workers`/`node:*`/text modules, a real `ctx.storage
.sql` API, and enough of the DO/Web surface that the full 22.7 MB **Dactyl**
upload serves its UI and APIs, runs AgentDO model/tool turns, persists state,
and hibernates active WebSockets. All code in
`celld/crates/celld/{js,storage,main}.rs`. This is the "run your Cloudflare
Workers and DOs on your own machines" claim ([[scope]]) made real.

celld uses **raw `rusty_v8`, not `deno_core`**. That is a settled architecture
decision, made to retain maximum control over the runtime, event loop, and DO
semantics. `deno_core` is reference material only. The raw-rusty_v8 runtime in
`~/src/deno3` is directly reusable: its JS web-platform modules and typed host
ops should replace celld's ad hoc compatibility shims over time.

## What wrangler actually uploads (not the raw source)

`wrangler deploy --dry-run --outdir` IS what Cloudflare receives, and it is
**not a single ESM**. It is a module manifest: `index.js` (esbuild-bundled,
every npm dep inlined) **plus sibling Text modules** — e.g. the repo's `.md`
files become `import DACTYL_SKILL from './x.md'`, uploaded as separate
hashed-name text modules. esbuild leaves `cloudflare:*` and `node:*` (and bare
node builtins like `path`, `os`) as **external** imports for workerd to
provide. So a real deploy is: one ESM + N text modules + a set of external
builtin imports. celld's loader now models all three
(`load_deploy` fetches every module in the manifest; `register_stubs` handles
externals + text).

## Gap 1 — full ICU: DISPROVEN, the prebuilt already carries it

**Correction 2026-08-04.** This section originally claimed the rusty_v8
prebuilt ships a reduced ICU (1.6 MB `flutter_desktop`) missing emoji-sequence
tables, so `v`-flag property-of-strings regex (`/^\p{RGI_Emoji}$/v`) fails to
compile unless `deno_core_icudata` is embedded via `set_common_data_NN`. That
diagnosis is **wrong for the current toolchain**: the rusty_v8 152 prebuilt
statically links the **complete** ICU data (`icudtl_dat.o`, 10.9 MB, inside
`librusty_v8.a` — full locale tables and `/\p{RGI_Emoji}/v` verified against a
binary with no `set_common_data` call at all). celld was linking the same ICU
twice; the fix was to **delete the override entirely** (`Engine::init` in
`celld/crates/celld/js.rs` documents this). A conformance test pins the
builtin coverage, so a future v8 bump that ships reduced data fails loudly
rather than silently narrowing regex support; the remedy then would be to
re-embed rusty_v8's own `third_party/icu/common/icudtl.dat`, 16-byte-aligned
(a raw `include_bytes!` is 1-byte aligned and ICU silently misreads it). See
[../designs/binary-size.md](../designs/binary-size.md). Do not re-add
`deno_core_icudata` because a regex fails — check the pinned conformance test
first.

## rusty_v8 130 → 150: the scope-API rewrite

v8-150 replaced the scope model — a real interop rewrite, ~40 sites in `js.rs`:
- op callbacks: `&mut v8::HandleScope` → `&mut v8::PinScope`, `ReturnValue`
  → `ReturnValue<v8::Value>`.
- scopes: `HandleScope::with_context(iso, ctx)` → `v8::scope!(let hs, iso)` +
  `&mut v8::ContextScope::new(hs, ctx)`. Helpers take `&mut PinScope<'s,'_>`.
- `TryCatch`: `std::pin::pin!(v8::TryCatch::new(s)).init()`; it has a third
  lifetime and `.exception()` (the `GetIsolate` bound is `pub(crate)`, so
  `exc` had to become a macro, not a generic fn).
- `perform_microtask_checkpoint` moved to the scope/isolate.
Reference: `~/src/rusty_v8/tests/test_api.rs` (`synthetic_module`,
`module_resolve_callback`, `TryCatch` usage). The migration is orthogonal to
compat but the newer ICU/JS surface helps.

## Gap 2 — ES module resolution (`js.rs`)

celld's loader used `resolve_noop` (fixtures are self-contained). Real bundles
static-import, so V8 links a graph. The mechanism (deno_core-shaped):
1. **Scan** the bundle for external imports + their named/default bindings
   (`scan_external_imports`, regex). Namespace imports (`* as x`) need no
   names; named imports must be satisfied exactly or instantiation fails.
2. **Pre-compile a stub module per specifier** into a thread-local `MODREG`.
3. **Resolve callback** (`resolve_external`, via `v8::callback_scope!`) serves
   the registered stub by specifier. The shape is informed by `deno_core`, but
   the implementation is directly against `rusty_v8`.

Stub contents:
- `cloudflare:workers` → a real `DurableObject` base class (from the harness:
  `constructor(ctx, env){ this.ctx=ctx; this.env=env; }`) + `RpcTarget`, `env`,
  `exports`.
- `node:*` + bare builtins (`path`, `stream/promises`, …) → a **pass-through
  proxy** (`__nodeStub`) that is callable, constructable, self-returning, and
  coerces cleanly (`Symbol.toPrimitive` → ""), so evaluation never crashes on a
  builtin the fetch path doesn't exercise.
- `fs`/`node:fs` → an ENOENT stub (reads throw `code: "ENOENT"`, `existsSync`
  false) so real deps' `try { readFileSync } catch (ENOENT)` fallbacks take
  their default path — a no-filesystem env, which is what workerd is too.
- text modules (`.md`) → `export default <content>`.

Plus **Web-API globals** a real bundle references at module scope but the deno3
prelude doesn't provide: `WebSocket`, `TransformStream`/streams, `performance`,
`process`, `navigator`, `queueMicrotask`, `crypto` (stub). Guarded so a real
prelude impl is never clobbered.

## Gap 3 — the DO `SqlStorage` API (`ctx.storage.sql`)

Real DOs (and everything on them) use SQLite, not KV: `this.sql = ctx.storage
.sql; this.sql.exec(query, ...binds).toArray()`. celld already has a real
rusqlite connection per cell, so `storage::sql_exec(scope, query, binds)`
prepares + steps the statement (DDL/DML side effects included) and returns
`(columns, rows)`; the harness wraps it in a `SqlStorageCursor` with
`.toArray()`/`.one()`/`.raw()`/`.columnNames`/iteration. Also added `ctx.id`
(`{name, toString, equals}`), `Request.headers`, and real `console.*` (routed
to tracing — invaluable for compat debugging).

## Validated against real Cloudflare Agents

The best test bundle isn't dactyl's full 22 MB (it embeds **pi-agent-core**, a
coding agent whose module-init wants real `node:child_process`/`fs`/`tty` — not
runnable on celld OR cleanly on CF; it relies on ENOENT fallbacks). The right
target is **Cloudflare Agents** (`agents`/partyserver), which sits *entirely*
on DO primitives (`class Server extends DurableObject`, `ctx.storage.sql`, WS
hibernation, alarms). A minimal real `agents` worker (1.7 MB, no pi-agent):

- **loads** on celld (module resolution + ICU + SQL all clear the load path),
- partyserver's `Server.fetch` runs, and **Agents' full schema migration
  executes on celld's SQL API — all 13 `cf_agents_*` tables created**
  (`state`, `schedules`, `queues`, `workflows`, `runs`, `fibers`,
  `mcp_servers`, …), and
- **serves its real `onRequest` handler**: consecutive requests returned
  `{"hits":1,"agent":"MyAgent"}` then `{"hits":2,"agent":"MyAgent"}`.

**The init stall, resolved 2026-07-24:** `node:async_hooks` had been served by
the generic node-builtin proxy. Agents' `AsyncLocalStorage.run()` therefore
returned the proxy, and the proxy's callable `.then` made it a never-settling
thenable. `run_loop` correctly reported that no host operation could resolve
it. The runtime now supplies a minimal functional `AsyncLocalStorage` and the
fallback proxy reports no `.then`. Once init advanced, adding the empty
fresh-cell `DurableObjectState.getWebSockets()` view and `Response.json()`
completed this HTTP example. This does not claim full Node AsyncLocalStorage
conformance or the full CF WebSocket attachment/tag bridge.

## Validated against the full Dactyl upload

The Agents example was a milestone, not the final compatibility target. The
unmodified Dactyl Wrangler upload now evaluates and exercises its stateless
Hono routes, 48-table PlatformDO, AgentDO model and tool loops, RelayDO,
hibernatable WebSockets, replica restore, exact static assets, binary
outbound fetch, R2 asset storage, Workers AI, and the crypto paths used by
webhooks and install-key persistence.

Streaming now works end to end. Outbound `fetch()` resolves after headers and
uses the lifted deno3 readable-stream implementation; a host-native `tee()`
supports Dactyl's client/usage-scan split; and final Worker bodies flow through
a bounded channel into Axum. The real `/api/llm/chat/completions` route,
against an upstream that delayed its second SSE chunk by four seconds,
delivered headers/first bytes at about 245 ms and the second chunk at 4.25 s.

The same event-lifecycle pass added scoped `ExecutionContext.waitUntil()` and
`DurableObjectState.waitUntil()`. Top-level responses publish before
background work settles. Durable Object events additionally drain I/O started
by synchronous callbacks, matching the behavior PartyServer relies on for
Dactyl's asynchronous attach handshake.

For the remaining web-platform layer, use `~/src/deno3/src/js/{crypto,streams,
writable_stream,request_response,fetch,blob,event_target,text_encoding,url,
url_search_params}.js` and their host ops/tests as the starting point. Both
projects use raw `rusty_v8`; this is reuse, not adoption of `deno_core`.

## Compat findings, distilled

- **Model what wrangler uploads, not the source**: multi-module (ESM + text),
  externals for `cloudflare:*`/`node:*`. 
- **Full ICU is mandatory** for real bundles (emoji/width libs are
  ubiquitous) — and the v8 prebuilt already provides it; a conformance test
  pins that. Never embed a second copy (Gap 1 above).
- **A permissive `node:*` proxy + ENOENT fs** gets most bundles past module
  init without implementing node — the fetch path rarely touches it.
- **`ctx.storage.sql` is the load-bearing DO API** for frameworks; KV alone is
  not enough. celld's per-cell rusqlite makes it a thin shim.
- **Agents = DO**: making the DO primitives faithful makes the whole Agents/
  partyserver ecosystem a target, not a special case.

## Sources

Sprint on road-crib 2026-07-23/24; `celld/crates/celld/{js,storage,main}.rs`,
commits `1ec5a60`→`35dcc3a`; `~/src/dactyl/platform` (real worker),
`~/src/deno3` + `~/src/rusty_v8/tests/test_api.rs` (V8 idioms). ICU
correction 2026-08-04: [../designs/binary-size.md](../designs/binary-size.md).
Cross-ref [[dispatch]], [[replication]], [[websocket-hibernation]],
[[scope]], [[compat-differential-testing]].


