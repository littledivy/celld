# Worker Loader — dynamic isolates and Code Mode

> **Status: RESEARCH, 2026-07-30. No final design; deliberately not built
> yet. Written to scope the work and force the strategic question below before
> any code.**

The Worker Loader is a single engine primitive: running Worker code spawns a
fresh V8 isolate from code it supplies at runtime, hands that isolate a
*capability-scoped* `env` and a *controlled* outbound, invokes it, and gets the
result back. It is the mechanism under Cloudflare "Code Mode" — the pattern
where an LLM writes a program against typed tool APIs and runs it in one
sandboxed execution instead of emitting a chain of tool calls
([[agent-tooling-signals]]).

celld is already V8 isolates plus Durable Objects on your own machines — the
exact substrate Code Mode needs. The question this doc forces is not *can* we
build the primitive (we can; see gap analysis) but *should the engine become the
sandbox*, against the standing stance that celld orchestrates sandboxes rather
than being one.

## The strategic question (decide first)

Three current positions collide here. Resolve them before building.

- **"Isolates for density, not security"** ([[design-principles]] #8,
  [[isolate-multitenancy]]). Cells are single-tenant; the isolate is a memory
  boundary, not a cross-tenant security boundary. Code Mode runs the operator's
  *own* agent-authored code, so it stays single-tenant — but LLM-authored code
  is *semi-untrusted*: a prompt injection turns the model into an author of
  hostile code. The isolate boundary here is doing **capability-scoping**
  (what the agent's code may reach), not multi-tenant isolation. That is a
  narrow, defensible amendment: same tenant, but the loaded worker gets only
  the capabilities the parent injects. It is **not** a claim of V8-escape
  safety, and this doc must not smuggle one in.
- **"Agent computers are userland JS over SQLite; orchestrate sandboxes, don't
  be one"** ([[DESIGN]]:118, [[agent-tooling-signals]]:40). Worker Loader is
  celld *becoming* the sandbox — a reversal. The reconciliation: that stance
  was about *heavyweight, native* execution (bash, arbitrary binaries, a
  filesystem) — rent that out. Code Mode is *lightweight JS in an isolate*,
  which is precisely what the engine already does natively and cheaply (wake
  p50 1.9 ms, ~3.3 MB marginal per cell). **Line: orchestrate heavyweight
  native sandboxes; host lightweight JS Code Mode in-engine.** camelAI's result
  (`raw/2026-07-28-camelai-agent-in-durable-object.md`) is the market signal —
  they moved their whole agent into a DO plus Code Mode, credentials never
  entering the sandbox, billed per execution not per uptime.
- **"A new in-cell API is a design-doc amendment, not a PR"** ([[DESIGN]] §2).
  This is that amendment. `env.LOADER` is a new binding on the frozen DO
  surface. Decision below is to match workerd's binding shape for conformance
  but gate it behind explicit fleet opt-in.

**Recommendation:** worth a vertical slice, because the value proposition —
*celld is the Code Mode sandbox on hardware you own, and credentials never leave
the box* — lands squarely in the agent-state market ([[agent-state-market]])
and is a near-free extension of the existing isolate factory. But it is gated on
the egress-control gap below being real work, not a footnote.

## The primitive (workerd reference)

From `~/src/workerd/src/workerd/api/worker-loader.{h,c++}` (identifier is
`WorkerLoader`; the binding is `workerLoader`):

```js
const stub = env.LOADER.get(name, async () => ({
  compatibilityDate: "2025-06-01",
  mainModule: "m.js",
  modules: { "m.js": "<code>" },   // name -> js/cjs/text/data/json/py/wasm
  env: { codemode: toolBridgeStub },  // RPC-serializable capabilities only
  globalOutbound: null,               // null = no internet; Fetcher = broker;
                                       // omitted = inherit parent
  limits, tails,
}));
const res = await stub.getEntrypoint(name, { props, limits }).fetch(req);
```

`get(name, getCode)` is memoized by name (the callback may be re-invoked if the
isolate is evicted and reloaded under an idle stub); `load(code)` is the
anonymous shortcut. `WorkerStub.getEntrypoint()` → `Fetcher`,
`getDurableObjectClass()` → DO class. The whole security model is two moves:
**capability injection via `env`** and **ambient authority withheld** (a fresh
isolate whose outbound channel is `none`). Size gates: 64 MB modules, 1 MB
`env`.

## celld gap analysis

References into `celld/src` (from the 2026-07-30 engine survey).

**Reusable as-is:**

- **Isolate/context factory** — `load_config_owned` (`js.rs:1489`), the *only*
  `v8::Isolate::new` (`js.rs:1500`) + `v8::Context::new` (`js.rs:1514`) in the
  tree, with heap limits and termination handling. A "spawn fresh isolate" op
  is essentially this function made callable with runtime-supplied source.
- **Module registry + resolver** — `MODREG` (`js.rs:6235`), a mutable
  `HashMap<String, Global<Module>>`, and `resolve_external` (`js.rs:6563`). The
  hook point for an in-memory modules map.
- **Result marshalling** — `read_response` / `complete_fetch_event`
  (`js.rs:6788`) already return a Worker's `fetch` result to Rust as
  `HttpResponse`.
- **Declarative env generation** — `build_env` (`js.rs:6021`) builds `env` by
  emitting generated JS from a binding list. A capability-scoped env is a
  variation on this.
- **Structured-clone RPC transport** — `op_svc_rpc` (`js.rs:2244`) crosses
  clonable args/results between isolates; brokered DO calls via `op_do_call`
  (`js.rs:2378`).
- **Co-hosted isolate pool** — `spawn_worker_with` (`main.rs:838`),
  `CELLS_MAX_COHOSTED=8` ([[service-bindings]]).

**Missing — the real work:**

1. **Runtime isolate spawn from JS-provided code.** No JS-facing op creates an
   isolate from a code string. Hard constraint: **each isolate is pinned to its
   own OS thread** (`main.rs:844`, `:980`) and is not `Send`. A loader cannot
   run inline in the caller's isolate; it needs a thread (or pooled thread
   slot). This is the central architectural fork below.
2. **Arbitrary in-memory multi-module loading.** Today bundles are single-file;
   `resolve_external` (`js.rs:6563`) rejects non-builtins ("celld bundles are
   single-file"). Needs the resolver to serve caller-provided modules.
3. **Capability-scoped, per-invocation env.** `build_env` runs *once at load*
   and is immutable for the isolate's life. Needs env parameterized by a
   runtime capability set distinct from the parent's manifest bindings.
4. **Outbound egress control — the biggest gap, and a latent concern for the
   whole engine.** Global `fetch()` → `op_fetch` (`js.rs:2489`) is a direct,
   unpoliced `reqwest` with only a timeout. There is **no** channel, allowlist,
   or per-isolate egress context anywhere. `globalOutbound: null` has nothing to
   attach to. This must be built, and it retro-benefits ordinary workers, which
   today have no egress control at all.
5. **Cross-isolate live-stub transport.** celld has an RpcStub *vocabulary*
   (`harness.js:3084`) but it is loopback-only; everything crossing a boundary
   is structured-clone bytes or an HTTP proxy ([[service-bindings]]:131 — "you
   cannot pass a live capability object across the boundary"). workerd's
   "pass a DO stub into a dynamic worker" tests exercise exactly this. **Out of
   scope for v1** (see decisions).

## Architecture fork: where does the loaded isolate run

The thread-pinning constraint (gap 1) is the crux. workerd runs each dynamic
worker as a co-process `WorkerService` brokered through `IoChannelFactory`;
celld pins one isolate per OS thread.

- **Option A — thread-per-load, bounded pool.** A loader spawns a fresh isolate
  on a dedicated thread from a bounded pool (mirror `CELLS_MAX_COHOSTED`), runs
  it, tears it down. Simplest, most faithful to workerd's "fresh isolate boots
  in ms." Cost: a thread + isolate spin-up per load; acceptable given measured
  wake latency, and warm blank isolates can be pre-forked.
- **Option B — generalize the stateless WorkerPool.** The pool already runs N
  identical isolates on their own threads servicing `WorkerJob::Fetch`. Make a
  "loader pool" of *blank* isolates that accept a modules map + env + egress
  policy *per job*. Bigger change: `load_config_owned` today compiles once at
  load; per-job injection breaks that assumption.
- **Option C — off-box (the null option).** Don't build it; keep orchestrating
  to an external sandbox, per the current stance. Rejected as the *default* but
  kept as the fallback if egress control proves too invasive.

**Recommendation: Option A for the vertical slice** — a bounded loader pool of
fresh isolates, each on its own thread, with per-load modules/env/egress. It
reuses `load_config_owned` most directly and keeps the "one isolate, one
thread, compile once" invariant intact. Revisit B if per-load thread churn
shows up in profiles.

## Egress control (the load-bearing subsystem)

- Add an `EgressPolicy` to the isolate's runtime-state slot (alongside
  `runtime_state`, `js.rs:1510`). `op_fetch` (`js.rs:2489`) consults it before
  the `reqwest` call.
- Map `globalOutbound`: `null` → `Denied` (every `fetch`/`connect` throws);
  a broker `Fetcher` → `Broker(channel)` routed like `op_do_call`; omitted →
  inherit the parent's policy.
- Default for loaded workers is **deny**. The agent's code reaches the outside
  world only through capabilities the parent injected as `env` broker stubs —
  "credentials never enter the sandbox."
- Flag for the record: ordinary celld workers today have **no** egress policy.
  This subsystem is the right place to give the whole engine an opt-in egress
  allowlist, independent of Worker Loader.

## Capability-scoped env

Extend `build_env` (`js.rs:6021`) to accept a runtime capability descriptor:
the loaded worker receives a *subset of, or entirely distinct set from*, the
parent's bindings. Bucket credentials and service tokens stay in the parent
isolate; the loaded worker gets only **broker stubs** (`env.NS` proxies routing
via `op_do_call`, service stubs via `op_svc_call`). This is the same
generated-JS mechanism, parameterized per load instead of per manifest.

## Decisions

- **Match workerd's binding shape** (`workerLoader = ()`, `.get`/`.load`,
  `WorkerStub.getEntrypoint`/`getDurableObjectClass`) so the conformance suite
  applies unmodified — but **gate behind explicit fleet opt-in**; it is a power
  binding, not part of the default frozen surface.
- **v1 accepts structured-clone args + broker stubs only.** No cross-isolate
  live-capability passing (gap 5). Passing a live DO stub *into* a dynamic
  worker is explicitly deferred; document it as a known conformance gap.
- **Default egress = deny** for loaded workers. Internet access is a capability,
  never ambient.
- **Modules: JS/text/data/json/wasm at v1.** Python deferred (celld has no
  Python worker path). Enforce workerd's 64 MB / 1 MB limits verbatim so
  `worker-loader-limits-test` passes.

## Conformance tests — TDD port order

**Build this test-first.** workerd ships an 8-file worker-loader suite in
`~/src/workerd/src/workerd/api/tests/`; port each case (splitting the mixed
`basics` case, never porting it whole) into the private `tests/` corpus, never
into `celld/`. The ordered, phased checklist — walking skeleton → module
surface → loader semantics → limits → lifecycle/UAF safety → v2-deferred — lives
in [[workerd-tests]] under "Worker Loader / Code Mode — TDD port order," in the
house `[ ]`/`[~]` checkbox style. Port top to bottom; land Phase 1 (minimal
load+run, `env` passthrough, `globalOutbound: null` deny) before anything else,
since it proves the primitive and gates the egress subsystem.

**Highest-value cases** are the three `AUTOVULN-CLOUDFLARE-WORKERD-*`
regressions (rab, gc, unnamed-gc) plus the IoContext-outlives-`getCode` UAF
(`worker-loader-test.js:1095`): they map the exact lifecycle hazards celld's
thread-pinned loader will hit in its own shape. The `.wd-test` files also
document the binding wiring to mirror — shared-vs-unique loader `id`, and
`globalOutbound = (entrypoint = ...)`.

## Performance

MEASURED, release build, dev laptop (Darwin/arm64), minimal fetch worker —
`worker_loader_perf_probe` in `tests/workerd/js/web_platform.rs`
(`--ignored --nocapture`):

- **Cold load** (fresh isolate + harness install + module compile): **~3.7 ms**
  per isolate.
- **Thread-per-load cold path** (thread spawn + load + first fetch) — what
  `env.LOADER.load()` + first `getEntrypoint().fetch()` pays end to end:
  **~4.4 ms**. Thread spawn adds ~0.7 ms over the bare load.
- **Warm fetch** on an already-loaded worker: **~50 µs**.
- **Memory**: each loaded worker is a full V8 isolate — on the order of a
  resident cell (~3.3 MB marginal, [[spec-sheet]]) plus one OS thread. PREDICTED
  from the cell figure; not yet isolated for the loader.

**Interpretation.** For the target workload — agent Code Mode, roughly one load
per agent turn running a multi-step program — ~4 ms cold and ~50 µs warm are
negligible against LLM-turn latency (seconds). Per-load *latency* is not the
concern.

**The concern is accumulation.** A loaded worker holds a thread + isolate for
its whole life, so without eviction every `load()` leaks one. Three mechanisms
now bound it:

1. **Explicit disposal (deterministic).** The stub exposes `dispose()` and
   `[Symbol.dispose]`, which call a `__loader_drop(id)` op that removes the
   registry entry, dropping the job-channel `Sender` so the worker thread's
   receive loop ends and the isolate drops on that thread. This is the primary,
   tested path (`disposeEvictsWorker`), and the right one for Code Mode: an
   agent disposes a worker when its program finishes.
2. **GC backstop.** Anonymous `load()` stubs are registered with a
   `FinalizationRegistry` that calls the same `__loader_drop` when the stub is
   collected — so a caller that forgets to dispose still frees eventually. This
   mirrors the harness's SQL-cursor finalizer. Like workerd's
   `worker-loader-gc-test`, GC-based eviction is **not deterministically
   testable** (V8 cleanup timing), so it is a safety net, not the contract.
   Named `get()` workers are retained by the memoization map, not finalized.
3. **Concurrency cap.** `op_loader_load` rejects once the live count reaches
   `CELLD_MAX_LOADED_WORKERS` (default 256), so a runaway agent loop that never
   disposes cannot exhaust threads/isolates before the GC backstop catches up.

Remaining: `dispose()` frees the isolate, but the worker's OS thread parks on
its channel until the `Sender` drops — cheap, but a bounded warm pool that
*reuses* threads/isolates across loads (Option B) would cut the ~4 ms cold
path if load churn ever becomes hot. Not needed at current cardinality.

## Effort (agent-built, rough)

- Loader op + bounded thread pool + `WorkerStub`/`getEntrypoint` plumbing
  (Option A): the bulk. Reuses `load_config_owned`.
- In-memory multi-module resolver (`resolve_external` relaxation): small.
- Capability-scoped `build_env` parameterization: small–medium.
- `EgressPolicy` + `op_fetch` enforcement: medium, and separately shippable.
- Porting the 8-file conformance suite into `tests/`: medium.

## What this is NOT

- Not a multi-tenant security boundary. Single-tenant assumption
  ([[design-principles]] #8) is unchanged; the isolate scopes *capabilities*,
  not adversarial tenants.
- Not a general compute sandbox. Heavyweight/native execution stays orchestrated
  out ([[agent-tooling-signals]]).
- Not cross-isolate live-capability passing at v1 (gap 5).
- Not Python, not KV/queue bindings (celld has neither today).
