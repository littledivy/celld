# Worker Loader — dynamic isolates and Code Mode

> **Status: SHIPPED.** Written 2026-07-30 as research; the primitive was then
> built. `op_loader_load` / `op_loader_drop` live in
> `celld/crates/celld/js.rs`; the binding name comes from
> `CELLD_WORKER_LOADER`, and `CELLD_MAX_LOADED_WORKERS` caps live loads.
> Kept for the strategic line, the measured numbers, and the accumulation
> bounds.

The Worker Loader is a single engine primitive: running Worker code spawns a
fresh V8 isolate from code it supplies at runtime, hands that isolate a
*capability-scoped* `env` and a *controlled* outbound, invokes it, and gets the
result back. It is the mechanism under Cloudflare "Code Mode" — an LLM
writes a program against typed tool APIs and runs it in one sandboxed
execution instead of emitting a chain of tool calls.

## The strategic line (decided)

**Orchestrate heavyweight native sandboxes; host lightweight JS in-engine.**
The standing stance — celld orchestrates sandboxes rather than being one —
was about heavyweight, native execution (bash, arbitrary binaries, a
filesystem): rent that out. Code Mode is lightweight JS in an isolate, which is
what the engine already does natively and cheaply. The value proposition:
*celld is the Code Mode sandbox on hardware you own, and credentials never
leave the box*. camelAI's result
(`raw/2026-07-28-camelai-agent-in-durable-object.md`) is the market signal —
they moved their whole agent into a DO plus Code Mode, credentials never
entering the sandbox.

The capability amendment this made to [[design-principles]] #8: cells stay
single-tenant, but LLM-authored code is *semi-untrusted*: prompt injection
makes the model an author of hostile code. The isolate boundary does
**capability-scoping** — the loaded worker gets only what the parent injects —
not multi-tenant isolation, and it is not a claim of V8-escape safety.

## Shape (matches workerd)

`env.LOADER.get(name, getCode)` memoized by name; `load(code)` anonymous;
`WorkerStub.getEntrypoint()` → `Fetcher`, `getDurableObjectClass()` → DO
class. Security model is two moves: capability injection via `env`, ambient
authority withheld (`globalOutbound: null` = no internet). workerd's size
gates enforced verbatim: 64 MB modules, 1 MB `env`. Gated behind explicit
fleet opt-in — a power binding, not part of the default frozen surface.
Modules: JS/text/data/json/wasm; Python deferred. v1 accepts structured-clone
args + broker stubs only — no cross-isolate live-capability passing
(documented conformance gap).

**Default egress = deny** for loaded workers. Internet access is a capability,
never ambient; the agent's code reaches the outside world only through broker
stubs the parent injected as `env`. The `EgressPolicy` subsystem is also the
right place for an opt-in engine-wide egress allowlist — ordinary celld
workers historically had no egress control at all.

Reused from the engine: the isolate/context factory (`load_config_owned`, the
only `v8::Isolate::new` in the tree), the module registry/resolver, response
marshalling, declarative `build_env` generation, the structured-clone RPC
transport, and the co-hosted isolate pool. The architecture chosen was
thread-per-load from a bounded pool (each isolate pinned to its own OS
thread), which keeps the "one isolate, one thread, compile once" invariant.

## Performance (MEASURED, release build, Darwin/arm64)

`worker_loader_perf_probe` in `tests/workerd/js/web_platform.rs`:

- **Cold load** (fresh isolate + harness install + module compile): **~3.7 ms**.
- **Thread-per-load cold path** (thread spawn + load + first fetch):
  **~4.4 ms**; thread spawn adds ~0.7 ms.
- **Warm fetch** on a loaded worker: **~50 µs**.
- **Memory**: a full V8 isolate, on the order of a resident cell (~3.3 MB
  marginal, [[spec-sheet]]) plus one OS thread — PREDICTED from the cell
  figure, not isolated for the loader.

For the target workload — one load per agent turn — cold and warm costs are
negligible against LLM-turn latency. Per-load latency is not the concern.

## The concern is accumulation — three bounds

A loaded worker holds a thread + isolate for its whole life, so without
eviction every `load()` leaks one. Three mechanisms bound it:

1. **Explicit disposal (deterministic).** The stub exposes `dispose()` /
   `[Symbol.dispose]` → `op_loader_drop(id)` removes the registry entry,
   dropping the job-channel `Sender` so the worker thread's receive loop ends
   and the isolate drops. The primary, tested path (`disposeEvictsWorker`) and
   the right one for Code Mode.
2. **GC backstop.** Anonymous `load()` stubs register a `FinalizationRegistry`
   that calls the same drop when the stub is collected. Like workerd's
   `worker-loader-gc-test`, GC eviction is not deterministically testable — a
   safety net, not the contract. Named `get()` workers are retained by the
   memoization map, not finalized.
3. **Concurrency cap.** `op_loader_load` rejects once the live count reaches
   `CELLD_MAX_LOADED_WORKERS` (default 256), so a runaway agent loop cannot
   exhaust threads/isolates before the GC backstop catches up.

Remaining nit: `dispose()` frees the isolate, but the OS thread parks on its
channel until the `Sender` drops — cheap. A warm pool that reuses
threads/isolates across loads would cut the ~4 ms cold path if load churn ever
becomes hot; not needed at current cardinality.

## What this is NOT

- Not a multi-tenant security boundary ([[design-principles]] #8 unchanged).
- Not a general compute sandbox — heavyweight/native execution stays
  orchestrated out.
- Not cross-isolate live-capability passing (deferred; conformance gap).
- Not Python, not KV/queue bindings.
