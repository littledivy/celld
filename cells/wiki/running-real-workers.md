# Running real Cloudflare workers on celld

**Summary.** ry, 2026-07-23/24: a compat sprint driving celld with a *real*
uploaded worker (`~/src/dactyl/platform`, a Hono app with three
`DurableObject` subclasses) instead of synthetic fixtures. It surfaced — and
mostly cleared — the load path for real bundles: a full-ICU V8, ES-module
resolution for `cloudflare:workers`/`node:*`/text modules, a real `ctx.storage
.sql` API, and enough of the DO/Web surface that the **Cloudflare Agents**
framework migrates its entire schema on celld. All code in
`crates/celld/src/{js,storage,main}.rs`. This is the "run your Cloudflare
Workers and DOs on your own machines" claim ([[scope-beyond-do]]) made real.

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

## Gap 1 — V8 needs FULL, ALIGNED ICU (property-of-strings regex)

Real bundles use `v`-flag Unicode regex with *properties of strings*, e.g. a
terminal-width lib's `/^\p{RGI_Emoji}$/v`. The rusty_v8 prebuilt ships a
**reduced** ICU (1.6 MB `flutter_desktop`) missing the emoji-sequence tables,
so that regex fails to *compile* — blocking the whole module. Fix (deno's
approach): `v8::icu::set_common_data_NN(DATA)` before `V8::initialize`, with
data that **(a)** matches the crate's ICU version and **(b)** is 16-byte
aligned. A raw `include_bytes!` is 1-byte aligned and ICU silently misreads it
(the regex still fails even though the load "succeeds"). Use the
**`deno_core_icudata`** crate — its `ICU_DATA` static is aligned and versioned
(0.74 = ICU 74, 0.77 = ICU 77). Match to the v8 crate: v8-150.3.0 → ICU 77 →
`deno_core_icudata = "0.77"` + `set_common_data_77`.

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
   the registered stub by specifier.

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
  `mcp_servers`, …). That is the framework's real SQLite usage working
  end-to-end.

**Where it stops (next):** after schema creation, partyserver's async init
(`#ensureInitialized` → `blockConcurrencyWhile(onStart)`) awaits a promise that
celld's `run_loop` flags as `handler stalled: awaited work with no pending op`
— a promise with no backing async op. Likely a state-sync/scheduler deferred,
or `run_loop` being too eager on a legitimately-async-but-opless await. This is
the one remaining blocker to a fully-serving Agents worker; the DO surface
underneath it (extends-DurableObject, KV + SQL storage, `ctx.id`, alarms,
WebSockets, cross-node routing) is proven by the schema migration.

## Compat findings, distilled

- **Model what wrangler uploads, not the source**: multi-module (ESM + text),
  externals for `cloudflare:*`/`node:*`. 
- **Full aligned ICU is mandatory** for real bundles (emoji/width libs are
  ubiquitous). Vendor `deno_core_icudata` matched to the V8 ICU version.
- **A permissive `node:*` proxy + ENOENT fs** gets most bundles past module
  init without implementing node — the fetch path rarely touches it.
- **`ctx.storage.sql` is the load-bearing DO API** for frameworks; KV alone is
  not enough. celld's per-cell rusqlite makes it a thin shim.
- **Agents = DO**: making the DO primitives faithful makes the whole Agents/
  partyserver ecosystem a target, not a special case.

## Sources

Sprint on road-crib 2026-07-23/24; `crates/celld/src/{js,storage,main}.rs`
commits `1ec5a60`→`35dcc3a`; `~/src/dactyl/platform` (real worker),
`~/src/deno3` + `~/src/rusty_v8/tests/test_api.rs` (V8 idioms),
`deno_core_icudata` (aligned ICU). Cross-ref [[worker-do-dispatch]],
[[replication-density]], [[websocket-hibernation]], [[scope-beyond-do]],
[[compat-differential-testing]].
