# OTel: how Deno does it, and what celld would take

**Status: RESEARCH (2026-08-07).** Deno's built-in OpenTelemetry is the
reference implementation to study before celld grows one — the same
role workerd played for `isolate-threading.md`. Read against the local
checkout `~/src/deno` at `bb751c74a3`; file references below are into
that tree. Decided context: otel is a product feature (user-facing
observability for a runtime on someone else's infrastructure), not the
lab-chart pipeline — `launch/lab-charts.md` runs on the JSONL the
probes already emit, and nothing there blocks on this page.

## The substrate: V8 CPED, not JS bookkeeping

Everything rests on V8's **continuation-preserved embedder data**
(CPED): one embedder slot on the isolate that V8 snapshots when a
promise reaction is *registered* and restores when the reaction
*runs*. Context flows across `await`, `.then`, and every
promise-shaped hop natively, in C++, with zero per-await JS work.

The JS access points are two native functions off V8's extras binding
object (`libs/core/01_core.js:118`, via
`op_get_extras_binding_object()`), aliased directly:

```js
const getAsyncContext = getContinuationPreservedEmbedderData;
const setAsyncContext = setContinuationPreservedEmbedderData;
```

On top sits `AsyncVariable` (`01_core.js:977`), the one clever data
structure in the design. The CPED slot holds an immutable "context
mapping" object; each variable has a numeric id and stores a marker
`{ [id]: entry }` in the mapping, while the *values* live in a
per-variable `SafeWeakMap` keyed by the marker. `enter(value)` copies
the mapping with the new marker and returns the previous mapping as a
restore token. Values never sit in the CPED slot itself — GC-safe,
and one shared slot serves any number of independent variables.

**CPED covers only promises.** Everything else is captured and
restored manually by `deno_core`, and the list is the complete
propagation matrix:

| path | mechanism |
|---|---|
| `await` / `.then` / combinators | V8 CPED, automatic |
| timers, immediates, nextTick, macrotasks | snapshot stored with the callback, restored around it (`01_core.js:336-502`) |
| unhandled rejections | CPED captured at reject in Rust (`exception_state.rs:145`), restored around the handler |
| dynamic `import()` | captured in `bindings.rs:1017` |

**The unification move:** Node compat is the *same* mechanism.
`AsyncLocalStorage` is a thin wrapper over one `AsyncVariable`
(`ext/node/polyfills/async_hooks.ts:132`); `AsyncResource` snapshots
`getAsyncContext()` at construction and restores it in
`runInAsyncScope`. npm otel SDKs, Node ALS users, and the built-in
telemetry share one context — there is no "two context systems
disagree" failure mode.

## The otel context layer

`ext/telemetry/telemetry.ts` holds `CURRENT = new AsyncVariable()`
containing an immutable otel `Context` (key-value map; the active
span under `SPAN_KEY`). `enterSpan(span)` enters
`context.setValue(SPAN_KEY, span)` and returns the previous snapshot;
`restoreSnapshot` is literally `setAsyncContext`. A `ContextManager`
exposes `active()`/`with()`/`bind()` in the `@opentelemetry/api`
shape.

npm interop is a registration hijack: at bootstrap Deno populates
`globalThis[Symbol.for("opentelemetry.js.api.1")]` — the global slot
the `@opentelemetry/api` package uses for its singleton — with the
native providers, claiming compat version `1.999.999` so any real API
version defers to it. A library calling `trace.getTracer()` through
the npm API transparently writes spans into Deno's Rust pipeline.
(What this would mean for celld is an open question — see below.)

## Spans: JS handles, Rust data

`Tracer`/`Span` wrap **cppgc-managed Rust objects** (`OtelTracer`,
`OtelSpan` in `ext/telemetry/lib.rs`): the `SpanData` lives in Rust
from birth, JS holds a GC-integrated handle. Attributes cross the
boundary through `#[fast]` ops batched three at a time
(`op_otel_span_attribute3/2/1`). Sampling (`OTEL_TRACES_SAMPLER`) is
decided at creation, so an unsampled span never allocates. `end()`
stamps the time and hands the data to the SDK's `BatchSpanProcessor`
(`lib.rs:2252`).

## Built-in instrumentation

- **`Deno.serve`** (`ext/http/00_serve.ts:892`): runs the configured
  propagators' `extract` over incoming headers (W3C
  `traceparent`/`baggage`), starts a `deno.serve` SERVER span
  parented on the remote context, `enterSpan` *before* the user
  handler — so every log, fetch, and library span inside the handler
  parents correctly with zero user code — ends the span when the
  response settles, restores the snapshot after. Requests are context
  islands.
- **`fetch`** (`ext/fetch/26_fetch.js`): a `fetch` CLIENT span,
  `inject` of the current context into outgoing headers, abort and
  error recorded on the span. Deno-to-Deno hops produce connected
  distributed traces with no user code.
- **Console**: `OTEL_DENO_CONSOLE=capture|replace` wraps or replaces
  the console with one whose sink is `op_otel_log(message, level,
  currentSpan)` — correlation comes from CPED at call time, which is
  the payoff of the whole substrate: `console.log` inside a handler
  attaches to that request's trace.

## Export plumbing

`OTEL_DENO=1` (with `OTEL_DENO_TRACING/METRICS/CONSOLE` overrides) is
parsed in `cli/args/flags.rs:1400` into `OtelConfig`; the config
crosses to JS as a byte array (`OtelConfig::as_v8`) consumed by
`bootstrap()`. Standard OTLP env vars drive the exporter: endpoint,
protocol, headers, timeout, mTLS client certs, `OTEL_SERVICE_NAME`,
`OTEL_RESOURCE_ATTRIBUTES`.

The part worth stealing wholesale: **all telemetry I/O runs on one
dedicated OS thread** with its own current-thread tokio runtime
(`OtelSharedRuntime`, `lib.rs:196`). Batch span/log processors and
the periodic metric reader schedule onto it; the OTLP client is a
hand-rolled hyper client supporting http/protobuf (default),
http/json, gRPC, a console exporter for dev — and **vsock** and
tunnel connectors, so a sandboxed guest exports to its host without a
network stack. Flush hooks process exit (`before_exit`). The JS event
loop never blocks on telemetry.

One more gem: `deterministic_prefix` swaps the id generator for a
deterministic one (`DenoIdGenerator::deterministic`) — reproducible
trace ids for testing. DST thinking inside an otel implementation.

## What celld would take

- **CPED is the right substrate, and it is in reach.** It is a V8
  isolate API, and the turn model composes with it cleanly: the
  context mapping travels in the isolate's CPED slot, which the
  Locker hands to whichever tokio worker holds the turn. The
  thread-local audit discipline from `deleting-the-pump.md` applies
  verbatim — CPED is *isolate* state, which is where cell-scoped
  context belongs.
- **The op boundary is the manual part**, exactly as deno_core's
  timers are: `asyncrt::enqueue` captures the snapshot at op start,
  `turn_deliver` restores it at delivery. celld already has the
  perfect carrier — ops are per-entry and the entry *is* the request.
  An entry with turns and ops is a ready-made trace tree, ids already
  in hand.
- **Separate-thread export, batching, and creation-time sampling**
  align with celld's no-blocking rule and the standing hot-path
  caution: the `enabled!`-gating discipline on per-request events
  must survive an OTLP exporter, which means sampling from day one.
  The vsock connector is interesting for isolated tenant workloads.
- **Open question — the npm registration slot.** In Deno the hijack
  is unambiguous: the process belongs to one user, so code binding
  `@opentelemetry/api` *should* land in the process's pipeline. celld
  is single-tenant too — the operator and the app developer are the
  same party — so the ownership half of Deno's assumption carries.
  What stays open is narrower and still real: **platform parity** — a
  Worker that bundles `@opentelemetry/api` does not get a live global
  provider on Cloudflare, so populating the slot makes the same code
  observably behave differently on celld, and the compat surface is
  supposed to be workerd's; and **attribution** — cells of many
  classes share isolates and one script serves many cells, so what
  the instrumentation scope and resource say per span needs a design,
  where Deno has exactly one script per process. Mechanism trivial,
  meaning undecided (ry).

Not in scope here: when to build any of this. The decision that
*is* recorded: the lab charts do not wait for it.
