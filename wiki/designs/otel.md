# OTel: how Deno does it, and what celld would take

**Status: research complete, roadmap below (2026-08-07).** Deno's
built-in OpenTelemetry is the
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

## Above and beyond: what celld could do that Cloudflare cannot

Cloudflare wins on dashboard polish and zero-config on their infra.
Where celld can beat them is structural — things their
platform/customer boundary and non-deterministic runtime make
impossible for them, not merely unbuilt. Ranked by how unfair the
advantage is:

1. **Show the decision, not just the spans.** Cloudflare's automatic
   tracing shows *your* code; their routing and placement machinery
   is their secret. celld is single-tenant and every lifecycle
   decision already flows through the sans-IO core as an
   Event->Effect pair — that stream is a perfect-fidelity trace of
   *why*: why this route, why that eviction, why admission refused.
   "Slow because placement grew an isolate and paid script compile"
   is a span attribute celld can emit and Cloudflare structurally
   cannot.
2. **Traces that survive death.** Cloudflare traces are
   request-scoped; celld's interesting stories are lifecycle-scoped:
   arm an alarm -> hibernate -> node dies -> waker -> restore ->
   fire. Every handoff is bucket-mediated, so a correlation id rides
   the wake entry and the ownership record and the trace stitches
   across processes and machines. The observability twin of "the
   alarm outlives the process."
3. **Durability as a span, not a promise.** The output gate holds
   responses until writes are proved durable — emit it per request:
   `output_gate: 11ms, position 4823 replicated`. RPO=0 stops being a
   landing-page claim and becomes an attribute on every traced write.
   The input gate likewise: "waited 40ms on blockConcurrencyWhile
   held by request X" — cross-request causality, free because gates
   and turns are already explicit objects.
4. **Time-travel debugging: link the trace to the state it saw.** LTX
   is point-in-time capable internally (denoland/celld#125). A trace
   carries the cell's epoch and position; `celld debug <trace-id>`
   restores that exact snapshot locally, same binary. Trace ->
   restorable state is a product nobody ships.
5. **Prod incident -> deterministic repro.** The DST drives the real
   core, so a production event-log slice can be replayed into the
   simulator: re-run the trace under seeded determinism, bisect the
   decision, write the regression test from the incident. Deno's
   deterministic id generator gestures here; celld can go the whole
   way because determinism is already load-bearing.
6. **The bucket is the trace store — observability with no vendor.**
   Telemetry lands in the operator's own bucket, beside everything
   else celld already keeps there. Concretely: nodes batch spans as
   Arrow record batches and flush zstd **Parquet** objects,
   time-partitioned
   (`telemetry/traces/<node>/<yyyy/mm/dd/hh>/<ulid>.parquet`), with
   the otel data model flattened — trace/span/parent ids, times, and
   the gate/durability attributes promoted to columns, the rest a map
   column, so OTLP export stays lossless. Query with **DuckDB**,
   which reads Parquet over S3 range requests with predicate pushdown
   — `celld traces query` embeds it and a laptop scans a month of
   fleet telemetry touching only the row groups it needs; time-range
   queries prune on the path partitioning, trace-id point lookups use
   Parquet bloom filters plus a time hint (a per-hour manifest is the
   upgrade path). Retention is an S3 lifecycle rule. Two honest
   costs: the arrow/parquet crates are a real binary-size hit
   (`binary-size.md`), so v0 is JSONL.zst in the same layout — the
   lab summarizer already speaks it — with Parquet as the flip once
   the schema settles; and telemetry PUTs are new S3 write volume,
   though batched large-and-few is the shape S3 pricing likes. LTX
   already ships bytes to this bucket with these credentials;
   telemetry rides a road that exists, under its own prefix. OTLP
   push remains the optional add-on, not the prerequisite. The
   either/or with ClickHouse-class backends is false: ClickHouse
   reads Parquet from S3 natively (the `s3()` table function,
   `clickhouse-local`), so the bucket is the substrate a bigger
   engine sits on, not its competitor.
7. **A tail worker that is just a cell.** Deliver the event stream to
   an ordinary Durable Object the user writes: alerting, sampling,
   and aggregation in the same programming model as the app. Cloudflare's
   tail workers are this, but celld's version can carry the host
   events of item 1, which tail workers never see.

The shippable subset for v0.0.x is items 1 and 3 — mostly attribute
plumbing on machinery that exists, and the most differentiated claim
per line of code. Items 4 and 5 are the moonshots. The composition
with `launch/lab-charts.md` is deliberate: the durability-gate span is
the ack-ledger chart's per-request form, and the kill-timeline chart
is item 2 rendered for one experiment.

## Decided shape (ry, 2026-08-07)

**Off by default.** It goes without saying and is said anyway:
telemetry is opt-in, and off means structurally absent — no sink
constructed, no context entered, nothing allocated — not skipped.

**Both sinks.** The bucket-Parquet store is the zero-configuration
default *once telemetry is on*: telemetry exists the moment the
switch flips, queryable from a laptop, no vendor. The traditional path — OTLP to a collector,
most likely feeding ClickHouse — is the configured upgrade for teams
that want live dashboards, streaming alerting, and sub-second query
serving. The write path commits to the neutral at-rest format; every
engine is a consumer, none is a dependency.

**Observability is not free, and the controls are part of the
design.** Full JS-side tracing plausibly costs 10-20% on the hot
path — on the stateless hello-world path all of V8 is 5-7% of the
request, so a per-request span with attribute traffic can cost as
much as the workload. Three consequences:

- **Off is structurally free, not checked-per-event.** Deno shows
  the trick: telemetry off means the CPED slot stays null (V8
  fast-paths empty continuation data), `enterIfActive`
  short-circuits, unsampled spans never allocate. The mechanism is
  absent, not skipped — the same discipline as the `enabled!` gate
  on `worker_fetch_timing`, applied at the substrate.
- **Host-only is a mode Deno cannot have and celld should.** The
  shell's telemetry — routing decisions, gate waits, durability
  positions, the Event->Effect stream — costs no isolate time. The
  10-20% lives entirely in JS-side spans. Host-only tracing keeps
  most of the above-and-beyond value at roughly 1-2%, and is
  probably the right default once it exists.
- **The tax gets measured, not assumed.** worker-probe with tracing
  off / host-only / full is a lab A/B, and "the observability tax,
  measured" belongs in `launch/lab-charts.md`'s catalog — a
  falsifiable-title chart like the rest.

The knob set: a master switch (structurally free when off),
per-signal switches (tracing / metrics / console capture — Deno's
`OTEL_DENO_*` granularity is the right shape), head sampling decided
at span creation, host-only vs full mode, sink selection (bucket /
OTLP / both), and batch/flush cadence. Boot-time env configuration
is enough for v0; runtime toggling is a later luxury.

**Retention is celld's job, in v1, 30 days by default (ry).** The
default protects the inattentive: deleting telemetry on schedule is
a convention every engineer recognizes (Prometheus defaults to 15
days), while a bucket growing forever is a surprise discovered
months later through a bill, with no mental frame to catch it —
and "bounded by default" is what cheap means. The deliberate
operator sets `retention=none` once and the sweep never touches
their prefix, composing exactly with their own lifecycle rules. An
S3 lifecycle rule cannot be the mechanism — it needs bucket-level
permissions (`PutLifecycleConfiguration`) that celld's deliberately
object-scoped credentials must not require — so celld sweeps its
own prefix: the maintenance loop, which already runs dead-node GC
and local cache pruning, lists day-partitions older than the cutoff
and issues batched `DeleteObjects`; cheap, idempotent, safe to race
between nodes. The governing policy is stamped into the telemetry
objects' metadata, so a future reader of a sparse bucket can tell
"policy deleted this" from "something went wrong."

**The telemetry bucket is its own knob, defaulting to the main one.**
Zero configuration means telemetry lands in the fleet bucket under
its own prefix — but the destination is overridable, because the two
kinds of data want different treatment: telemetry tolerates a
lifecycle rule, a cheaper storage class, and looser credentials than
the replication objects the fleet's durability rests on, and an
operator may reasonably want the write-heavy telemetry stream and
its access patterns kept away from the bucket that holds the
databases. Same config shape as the main bucket, one extra optional
value, no behavior change when unset.

## Roadmap: foundations first

Principles, before phases. Every phase ends buildable and green.
`celld-logic` stays sans-IO — telemetry observes effects, it never
becomes one the core must know about. Off is today's behavior
exactly: no sink constructed, no context entered, nothing allocated.
And every hot-path claim gets a lab measurement before it gets a
default; the tax is a chart, not an estimate.

### V1, decided (ry, 2026-08-07)

- **Off by default.** On is a flag; off is structural absence.
- **Parquet into the main bucket, one flag.** One extra flag chooses
  an OTLP collector *instead*; one extra flag points the Parquet at
  a different bucket. Both sinks are v1; sink selection is
  configuration, not a phase.
- **Runtime-level instrumentation**: a SERVER span per incoming
  fetch (Worker entry and cell dispatch), CLIENT spans on outbound
  fetch, alarm events — the boundaries the shell already brackets,
  no guest cooperation needed. The celld extras ride as attributes
  on these spans where they are free: gate waits, proved durability
  position, admission and placement outcome, isolate id, turn count.
- **Head sampling** (ry: "maybe sampling" — yes, load-bearing): at
  fleet throughput, every-request-is-a-span is a Parquet firehose
  and most of the tax. Decided at entry creation so an unsampled
  request never builds the event; standard `OTEL_TRACES_SAMPLER` /
  `OTEL_TRACES_SAMPLER_ARG` names. A traces knob only.
- **`console.log` correlated with requests** (ry; replaced custom
  spans, which are cut from v1 — the expensive half of custom spans
  was the public API decision, not the substrate). Capture mode:
  output still reaches stderr, and each call becomes a log record
  carrying the request's trace id, so
  `SELECT * FROM logs WHERE trace_id = ...` joins against traces.
  The turn model attributes most logs structurally — one entry's
  turn runs at a time and the turn knows its entry — but the
  cross-entry microtask edge (`Wake::Poll`'s reason for existing:
  entry A's turn can run a continuation belonging to entry B) needs
  exact attribution, so the thin CPED slice stays in v1 as an
  *internal* `AsyncVariable` carrying request context, with no
  public API surface.

- **30-day retention, in v1** (ry): the sweep ships with the sinks,
  `retention=none` is the sentinel for operators who own their own
  lifecycle. A telemetry feature that can fill a bucket unboundedly
  is not done.

**Not v1**, explicitly: custom spans (v1.1 — the substrate ships in
v1, the API decision does not), the `celld traces` CLI,
`AsyncLocalStorage` parity, `traceparent` propagation across peers,
and full guest auto-tracing.

**Phase 0 — substrate and schema. No behavior change.**

1. **The wide-event schema.** Formalize what the timing events
   already say — `worker_fetch_timing`, `cell_isolate_startup_timing`
   — into named Rust types: the request event (queue wait, turns,
   isolate, gate waits, durability position), the cell lifecycle
   event (activation phases, epoch, placement), the decision event
   (which effect, for which cell, why). Field names are the contract
   every consumer inherits — JSONL, Parquet, OTLP, and the
   `launch/lab-charts.md` renderers all read this one schema. Getting
   the names right here is most of phase 0.
2. **The config surface.** Master switch, per-signal switches, mode
   (host-only / full), sink selection, telemetry-bucket override,
   sampling, flush cadence — parsed in the shell the way
   `pool_limits` is, absent from the core.
3. **The telemetry pipeline — on the shared runtime, not a
   dedicated thread.** An earlier revision imported Deno's
   dedicated-thread pattern; re-derived from celld's constraints
   (ry's question), it comes out differently. Deno needs the thread
   because its main loop is a current-thread runtime interleaved
   with JS — telemetry I/O there steals time from user code. celld's
   host runtime is multi-threaded and already owns all I/O; a
   telemetry PUT is one more async upload, and D1's principle is one
   runtime, no special threads — step 8 existed to delete them. So:
   record inline (build the wide event, push to a **bounded**
   channel; a full channel increments a drop counter and never
   blocks — under saturation celld sheds telemetry, counted, not
   requests); one ordinary tokio task drains and batches; encode
   bursts (zstd, later Parquet) go to `spawn_blocking`, the
   `prune_local_cache` treatment; sinks behind a batch-writer trait.
   Exit-time flush is bounded and timeout-guarded in the shutdown
   path. If the lab ever shows telemetry I/O contaminating serving
   p99, a dedicated thread is a one-commit fallback — everything
   behind the channel is sink-agnostic. Also adopted from the tokio
   ecosystem's own shape (inline atomics, channel to an aggregator
   task, export wherever pointed): sample
   `tokio::runtime::RuntimeMetrics` — queue depths, busy ratios,
   steal counts — into the metrics stream, so "was the node
   saturated" has an answer in every incident for the cost of
   reading atomics.

**Phase 1 — building v1.** First slice landed 2026-08-07: config
surface (`CELLD_OTEL`, sink/bucket/retention/sampler/flush knobs, off
by default and structurally absent), the pipeline (bounded channel,
drop counter, encode on `spawn_blocking`, PUT on the shared runtime),
head sampling at trace creation, the Parquet sink with bloom filters
and the retention policy stamped in object metadata, spans for the
stateless request path and cell startup, and two black-box tests: a
request produces a well-formed Parquet object under the partitioned
key, and telemetry without a bucket refuses startup.

**Second slice landed the same day — the CPED consumers.** The
substrate: a 24-byte ArrayBuffer (trace id, span id) installed into
the isolate's CPED slot for every traced turn and restored after, so
V8 carries the context across promise continuations natively; an
untraced turn touches CPED *not at all* (see the benchmark below for
why that sentence is load-bearing). On it: outbound `op_fetch`
CLIENT spans carrying url and status, parented under the creating
context; `console.log` capture into the logs signal
(`telemetry/logs/`, own Parquet schema, 8 KiB body cap, trace and
span ids read from CPED at call time — exact even for a continuation
running in another entry's turn); cell event spans
(`celld.cell_fetch`, `celld.alarm`, `celld.rpc`, `celld.ws_*`) from
`drive_cell`. Black-box: the e2e pins a console line logged *after
an await* landing correlated in the logs object, and the outbound
fetch's url landing in the traces object, both read from Parquet
footer statistics.

**The tax, measured locally** (M-series laptop, wrk co-located,
`-t4 -c64`, 3x10s per config, hello-world noop; fleet A/B remains
the authoritative gate): off, sampled-1.0, and traceidratio-0.01
are **indistinguishable within the ±3% run-order noise** (~86-90k
rps all three). At full sampling the pipeline flushed ~70k spans/s
in 8192-row batches without denting serving; overflow sheds and is
counted. The benchmark caught one real regression before it landed:
the first CPED wiring read-and-restored the slot on *untraced* turns
too, costing ~13% at 1% sampling — the fix is that untraced turns
never touch CPED, and the number after it is the noise-band result
above.

**v1 is complete (2026-08-08).** The final two items landed together:
the OTLP sink (`CELLD_OTEL_SINK=otlp`) — hand-encoded OTLP/HTTP
protobuf, no prost, no tonic, no generated crates, the same
keep-it-out-of-the-binary trade the Parquet sink made by skipping
arrow; standard `OTEL_EXPORTER_OTLP_{ENDPOINT,HEADERS,TIMEOUT}` and
`OTEL_SERVICE_NAME`; boots with no bucket at all, black-box-tested
against a fake collector receiving both signals with the resource
attached, and manually verified against the real otelcol (v0.158.0,
debug exporter): zero decode errors, the resource and log body
decode, and an injected traceparent came back out of the collector's
own parser as the adopted trace id, the caller's span as the SERVER
span's parent, and the outbound CLIENT span parented under it with
url.full — the whole tree through a third-party decoder. Both checks
are now repeatable: `tests/runtime/telemetry_export.ts` (the
`telemetry` stage of `tests/run.ts`, so the nightly full gate runs it)
drives celld and asserts against the real consumers — DuckDB reads
the exported Parquet and runs the documented join, and a pinned
otelcol decodes the OTLP export including the adopted foreign trace.
The consumer binaries come from PATH or a pinned download cached
under `tests/.cache/tools` — and the retention sweep: a task beside the pump listing
day partitions across *all* nodes' prefixes (a dead node's telemetry
expires too), deleting only keys the layout proves are dated
telemetry, enforcing the current configuration with the per-object
stamp kept as forensics. The sweep e2e seeds expired partitions from
dead nodes, watches them vanish on a 200ms test cadence, and pins
that undated keys and fresh objects survive. What v1 still owes is
exactly one thing, and it is a measurement, not a feature: the fleet
observability-tax run for the lab chart.

**The query story, verified live (2026-08-07).** celld writing to a
real minio, DuckDB querying the bucket over S3 with the design's own
bootstrap (httpfs, secret, views, `trace()`/`slow()` macros): span
aggregation by name and kind, `url.full`/status on outbound fetches,
cell spans with the Worker->DO parent visible as
`parent_remote = false` — and the join the schema exists for,
`logs JOIN traces ON (trace_id, span_id)`, landing every console line
inside its owning span, the DO's line inside `celld.cell_fetch`. One
footnote the docs page must carry: S3-compatible endpoints (minio,
and likely others) need `URL_STYLE 'path'` and `USE_SSL false` in the
DuckDB secret — the defaults assume AWS virtual-hosted style.

**Trace context across boundaries (landed 2026-08-07, except the
peer hop).** celld is one component in a larger system (ry), so
foreign parents matter in both directions, plus internally:

- **Inbound extract**: honor W3C `traceparent` on ingress — adopt
  the trace id, parent the SERVER span under the caller's span id,
  mark the parent remote. This is what puts celld's spans *inside*
  the trace the upstream started.
- **Sampling is the policy question, and the spec's sampler split is
  the answer.** Plain `traceidratio` adopts foreign ids for
  correlation but applies the node's own sampling decision;
  `parentbased_*` defers to the caller's sampled flag — which on a
  public ingress lets any client force recording, so parentbased is
  an explicit operator statement of upstream trust, documented as
  exactly that. Both names already parse; only the semantics differ
  once parents exist.
- **Outbound inject**: `op_fetch` already mints child ids; add the
  `traceparent` header to traced outbound requests so downstream
  systems join celld-originated traces.
- **Worker->DO joins, the internal gap worth the most**: `drive_cell`
  currently starts a fresh trace per cell event, so a Worker calling
  a Durable Object yields two disconnected traces on one node. The
  dispatch op reads CPED exactly as `op_fetch` does and threads the
  ids through `RuntimeFetch` into `drive_cell`; cross-node the same
  ids ride the peer protocol headers (the existing phase-2 item).
- **Schema**: a foreign parent means `parent_span_id` can reference
  a span celld never wrote — `parent_remote` (otel's `isRemote`)
  landed with the rest.

What landing it found: **the CPED slot was already taken.** The
request-context-confinement work carries an ALS frame Map through
the same continuation-preserved slot (`__als_get`/`__als_set`), and
telemetry's first wiring stomped it — caught immediately by the
trace-join e2e as `new Map(<ArrayBuffer>)` throwing inside
`__ctxRun`. The fix is the composite record Deno's design implies:
CPED holds an immutable two-element array `[als_frame, trace]`,
each writer rebuilding the record while preserving the other rider,
so V8's per-reaction snapshots restore both atomically and the
empty state stays undefined (the fast path). Any future CPED rider
joins the record; nothing may ever take the whole slot again. The
e2e that pins the semantics end to end: `parentbased_traceidratio`
at ratio 0 with a sampled inbound traceparent — only spans joined
to the caller's trace can record, so `celld.cell_fetch` appearing
in the bucket proves extract, adoption, and the Worker->DO join in
one assertion. Re-benched after the composite: off, sampled, and
ratio configs remain inside the +-3% local noise band. Still
deferred to the peer-protocol item: cross-node propagation, and the
direct-DO ingress path's remote parents (which need the
remote-vs-local distinction in `drive_cell` that work will bring).

4. **Request and alarm spans**: `RequestId` maps to a trace id, the
   entry carries the context; SERVER span per incoming fetch (Worker
   entry and cell dispatch), alarm events, and the gate story as
   attributes — output-gate wait and proved position, input-gate
   wait and holder, admission and placement outcome, isolate, turn
   count. Mostly formalizing what `FetchTiming` and the gates
   already compute.
5. **Outbound fetch spans**: CLIENT span around `op_fetch`, recorded
   at the op boundary the shell already owns.
6. **Head sampling**: decided at entry creation; an unsampled
   request never builds the event. Standard sampler env names.
7. **The Parquet bucket sink.** Straight to Parquet, no JSONL
   stepping stone — the bucket's files are the entire v1 query
   product and must be DuckDB-readable from day one. zstd, bloom
   filters on trace ids, time-partitioned
   (`telemetry/<signal>/<node>/<yyyy/mm/dd/hh>/<ulid>.parquet`), own
   prefix, optional separate bucket. **Measured, landed**: the
   `parquet` crate's *native* column-writer API, no `arrow` feature
   (ry's catch — the arrow stack was only ever needed for the
   ergonomic API, and a flat schema doesn't need ergonomics), costs
   **+614 KiB, +1.2%** release binary (51,793,744 vs 51,164,768).
   JSONL fallback not needed.
8. **The OTLP sink**: http/protobuf, flag-selected instead of the
   bucket, same batch pipeline behind the same trait. This is the
   collector-to-ClickHouse path.
9. **The CPED slice and correlated console.** Substrate verified
   available today: the rusty_v8 checkout binds
   `get/set_continuation_preserved_embedder_data` on scopes
   (`src/scope.rs:640`), V8 flag on by default (`v8/BUILD.gn:417`) —
   unlike Locker, nothing upstream gates it. Port the
   `AsyncVariable` pattern into the harness, capture at
   `asyncrt::enqueue`, restore at `turn_deliver`, audited the way
   the thread-local audit was: by where readers run. Internal only
   in v1: console capture reads the request context from it at op
   time, giving exact attribution including the cross-entry
   microtask edge; log records carry the trace id into the logs
   signal.
10. **The DuckDB bootstrap is documentation, not a command.** The
    layout-and-schema page carries the copy-paste snippet — S3
    secret, views with hive partitioning,
    `trace(id)`/`slow(ms)`/`gated()` macros — and the user opens
    DuckDB themselves. The snippet is the schema's living
    documentation and the compatibility contract: changing a column
    means changing that page.
11. **The retention sweep**: in the maintenance loop, 30-day
    default, `retention=none` sentinel, day-partition prefix
    deletes via batched `DeleteObjects`, policy stamped in object
    metadata.
12. **The lab gate**: worker-probe A/B — off, on-unsampled,
    on-sampled — and the observability-tax chart joins the catalog
    with the honest number in the footer.

**Phase 2 — after v1.** Custom spans: the API-shape decision (small
platform API vs `@opentelemetry/api` compat — the parity question),
made calmly on top of the substrate v1 already ships. `traceparent`
over the peer protocol — fleet-wide distributed traces where every
hop is celld. `AsyncLocalStorage` parity on the same substrate.
Full guest auto-tracing, priced by the lab before it earns any
default.

**Phase 3 — recorded, not scheduled.** The `celld traces` CLI ideas
(`sql` printing the fleet's DuckDB bootstrap, `tail` for
is-it-flowing checks) — liked, not v1 (ry). Trace-linked
point-in-time restore (`celld debug <trace-id>`), production
event-log replay into the DST, tail cells fed host events, and the
npm-slot decision — which the custom-span API shape may force
earlier.

The sequencing argument, compressed: schema before sink because the
layout is the API; runtime-level spans before guest tracing because
the shell already brackets every boundary v1 names; Parquet from day
one because the bucket's files are the entire v1 query product; and
the CPED check ran first because it was the one item that could have
needed upstream lead time — it does not.

The decision that *is* recorded: the lab charts do not wait for any
of this.
