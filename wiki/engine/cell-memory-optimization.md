# Cell memory: what it is made of, and what could shrink it

**Summary.** A trivial resident cell costs **3.7 MB settled, 4.2 MB at a
replication peak** ([p0/REMEASURE-2026-07-29](../history/p0/REMEASURE-2026-07-29.md)), and
the published 4 MB is honest. This page is the follow-on: where those bytes
are, what was tried and failed, what was proven to work, and — the part worth
reading before starting any of it — **how little the whole direction can
possibly buy**. Written 2026-07-29 as a parking place, not a plan. Nothing here
is scheduled.

## The breakdown

| | KB/cell | | status |
| ------------------------------------ | ------- | ---- | ------ |
| bare V8 isolate + context             | 1,188   | 31 % | MEASURED, immovable |
| eager Web-API prelude                 | 311     | 8 %  | MEASURED |
| harness JS (the DO object model)      | ~605    | 16 % | **GUESS** — byte-rate extrapolation from the prelude, one datapoint |
| module + SQLite + thread + Rust state | ~606    | 16 % | **UNKNOWN** — never separated |
| litestream, settled                   | 1,086   | 29 % | MEASURED (1,486 at peak) |
| **total**                             | **3,796** | | 3.71 MB |

Two of the five rows are guesses, and together they are a third of the cell.
Anyone acting on this page should measure them first — `p0i` can now
`include_str!` the harness, which is why it was moved out of `js.rs`.

## Tried and rejected

**V8 startup snapshot — recovers 23 %.** Serializing a context with the
prelude already run into it and deserializing every cell from that blob saves
70 KB of the 311. `FunctionCodeHandling::Keep` and `Clear` measure identically,
which is the tell: the residue is not compiled code but the **deserialized
object graph** — classes, prototypes, property maps — which exists once per
isolate no matter how it got there. A snapshot changes how the objects are
produced, not whether they exist. It is still worth having for **activation
latency** (it skips compiling ~200 KB of JS on every cold cell); that budget is
unmeasured.

**V8 flags — nothing.** `--max-semi-space-size=1`, `=2`, `--single-threaded`,
`--jitless`, `--lite-mode` all leave a bare isolate at 1,196 KB. The 1.19 MB is
V8's fixed per-isolate structure, not a tunable arena. **There is no flag that
makes an isolate cheaper.**

## Proven to work: deferral

Installing the prelude's sixteen globals as `SetLazyDataProperty` accessors and
never reading them costs **1,200 KB/isolate against 1,499 eager** — sixteen
accessors for 12 KB, **299 of the 311 recovered, 96 %**. The mechanism is
already in the engine (`install_lazy_globals`, six groups); the eager eight
simply are not on it.

Per-script prices say what each is worth deferring:

| script | KB | | script | KB |
| ---------------------- | ---- | - | ------------------------ | --- |
| streams.js             | 79.0 | | url_search_params.js     | 28.6 |
| writable_stream.js     | 76.4 | | headers.js               | 24.8 |
| text_encoding.js       | 61.2 | | text_encoding_streams.js | 7.5 |
| url.js                 | 36.4 | | atob_btoa.js             | 3.1 |

**The streams family is 163 KB — 51 % of the prelude — and a handler returning
`new Response("ok")` never touches it.** `Headers` is 25 KB and comes back on
the first request of most workers.

Two things a conversion must get right, both measured rather than assumed:

1. **`js.rs`'s stub loop would defeat it.** `if (!globalThis[n])` over a list
   containing `ReadableStream`, `WritableStream`, `TransformStream`,
   `TextEncoderStream`, `TextDecoderStream` fires the getter at install time.
   `in` and key enumeration fire nothing (measured: 0 getters); only a read
   materializes. The line must become an `in` test.
2. **A deferred script must not assign its own global.** Assigning to the
   accessor whose getter is on the stack is a **fatal V8 CHECK**
   (`LookupIterator::ACCESSOR == it.state()`), not a soft failure — the
   prototype crashed the process. Wrapping each source in
   `(function (globalThis) { …; return globalThis; })({})` shadows the global
   with a sandbox the getter reads back, so the eight sources need no editing.

Expect less from the same trick on the **harness**: it is the DO object model —
`Response`, `Request`, the DO base class — and a resident cell has by
definition served a request, so it has touched most of it. The deferrable parts
are WebSocket, RPC plumbing, alarm shims, and service bindings.

## The ceiling — read this before starting

| | MB/cell |
| ------------------------------------------- | ------- |
| today                                        | **3.71** |
| lazy prelude only (measured upper bound)     | 3.42 |
| plus half the guessed harness deferred       | 3.12 |
| every byte celld adds gone (unreachable)     | 2.22 |

**A realistic ceiling on the whole programme is ~15 %, and the 4 MB nameplate
does not move**, because a replication peak still lands at 3.55 MB after the
prelude work. Density stays 1,000 cells/node in the cost model and the pricing
does not change. This is headroom work, not a re-pricing.

## What D1 changes, and the measurement it needs (2026-08-05)

The ceiling above assumes each cell owns an isolate and a thread, which is
true today (`js.rs:3`: "One isolate per cell"). D1
([isolate-threading](../designs/isolate-threading.md)) ends both: cells
share isolates and are separated by a `v8::Context` each, and the
per-cell OS thread goes away with the pump
([deleting-the-pump](../designs/deleting-the-pump.md)).

That reaches two rows this page calls settled:

- **"bare V8 isolate + context — 1,188 KB, MEASURED, immovable"** stops
  being immovable. The *isolate* half becomes shared across every cell on
  it; only the *context* half stays per-cell. What the page never did is
  **separate those two numbers**, and that split is now the single most
  valuable measurement here: it is the difference between a large win and
  a small one, and nothing else about the ceiling can be recomputed
  without it.
- **"1,000 OS threads per node"**, listed below as untouched, is deleted
  outright rather than optimised.

Two cautions before anyone recomputes the table. The eager prelude and
the harness JS are objects **in a context**, so they stay per-cell and
are unaffected — the sharing is of the isolate and its compiled script,
not of what a cell instantiates. And litestream, the largest row, is
untouched by any of this.

**The conclusion above — that this is headroom work and the nameplate
does not move — should be re-derived once the isolate/context split is
measured, not assumed to survive.** It was written when the isolate was
per-cell and immovable, and that premise is going away.

There is a second-order effect worth naming, because it changes what the
number is *for*. Evicting a cell today tears down an isolate and a
thread; under D1 it drops a context, and waking creates a context against
an already-compiled script. The resident cost of a cell falls far enough
that the interesting question stops being "how few bytes per resident
cell" and becomes "how many cells can stay resident at all" — which is
also why the node-level heap budget deferred out of the pump work will
need this figure when it comes back.

## Bigger targets nobody has attacked

- **litestream: 1.06 MB settled, 1.49 at peak — 29 % of the cell**, and the
  sole reason the nameplate is 4 rather than 3.7. One process per node holding
  a registration per database. Larger than the prelude and harness combined,
  and untouched. (Historical: the sidecar was since replaced by the
  in-process `celld-ltx` replicator — see [replication](replication.md) —
  so this row's cost model no longer applies as measured.)
- **1,000 OS threads per node.** Measured for memory (it is in the 3.7), never
  measured for CPU or scheduling. On 2 vCPU that plausibly binds before RAM
  does; the spec sheet carries it as a prediction. (Superseded: D1 removes
  the per-cell thread entirely — see the section above.)
- **Density is bounded by application state, not runtime overhead** — the
  original framing from [p0/RESULTS](../history/p0/RESULTS.md), and still true. A cell
  holding 30 MB of customer data makes all of the above rounding error.

## If someone picks this up

1. Measure the harness (`p0i prelude` against
   `celld/crates/celld/js/harness.js`, ops stubbed). It is an hour and it
   removes a third of the guesswork.
2. Only then decide between deferring harness JS and attacking litestream.
3. Re-run `tests/p0/perf/density.sh` against a **real** bundle, not the trivial
   fixture — every number above assumes a cell that touches almost nothing, and
   a real worker's module scope will pay for what it touches.
