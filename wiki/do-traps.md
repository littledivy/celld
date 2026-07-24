# DO's traps, answered: which are ours to fix, which we inherit

**Summary.** [[durable-objects-reliability]] quotes orangecloud.report's four
operational "traps": I/O gate deadlocks, storage growth that is hard to inspect,
per-object throughput ceilings that appear in production, and observability that
tells you too little about an unhealthy object — plus the length of the "Rules of
Durable Objects" page as a proxy for complexity. They do **not** split evenly in
our favour, and being honest about which is which is the whole value. Two piles:
**legibility traps** (storage, observability) are structural wins for Cells
because the state and the process are the customer's — *conditional on our
actually shipping the console and compaction*. **Abstraction-inherent traps**
(throughput ceiling, gate deadlocks, rule count) we largely inherit by being
deliberately DO-compatible; the answer is to measure and publish them, not to
pretend we beat them. The exception is the **gate deadlock**, which is the one
inherited trap we can genuinely design out — because the concurrency layer is
ours on raw `rusty_v8`; embedding workerd would have inherited it whole
([[runtime-choice]]).

## The four traps (verbatim)

orangecloud.report, DO 2/10: "There are plenty of traps: input/output gate
deadlocks, storage growth that is hard to inspect, per-object throughput ceilings
that appear in production, and observability that tells you too little about an
unhealthy object. The length of Cloudflare's own 'Rules of Durable Objects' page
says a lot about the product's complexity." [[durable-objects-reliability]] [2].

## Pile A — legibility traps (wins we must earn)

**Storage growth that is hard to inspect.** On DO the SQLite backend is the
vendor's; you get whatever growth signal they surface, which the review says is
too little. On Cells the state is SQLite + LTX **in the customer's own bucket**:
`aws s3 ls`, `du`, `sqlite3 .dbinfo`, DuckDB — all live while the fleet runs. Growth
has a named cause (LTX segments + our compaction schedule), not a mystery, and
the console can attribute per-cell size from bucket metadata with zero telemetry
([[product-shape]]).

**Observability of an unhealthy object.** Same root cause, inverted: a cell is a
process on the customer's box, and everything the console needs — lease freshness,
LTX replication lag, alarms due, fibers stuck in `interrupted`, RSS per cell — is
readable from the bucket and the host ([[product-shape]], [[test-cluster]] CP-4).
"You can tell a healthy cell from a sick one" is a testable property, not a
promise.

**OpenTelemetry is the delivery mechanism, but it is not inherited.** The
legibility promise is only real if per-cell traces, metrics and
logs are *exported* — to the customer's own OTLP collector, since we hold no
telemetry ([[product-shape]]). Raw `rusty_v8` does not bring Deno's native OTel
stack with it. celld must create host/runtime spans and metrics itself, connect
`console` to logs, propagate context through fetch/RPC/storage, and export to
OTLP. Owning the runtime gives us the necessary hooks; it does not make the
wiring free ([[runtime-choice]]). **The caveat is that it moves our numbers** —
span creation, context propagation and buffered exports cost per-request
latency and per-cell RSS, so the density and warm-path figures in
[[spec-sheet]] were measured *without* it. OTel-on needs its own measured arm,
and the spec sheet must state which numbers include it ([[measurement-plan]]).

**The control plane is the viewing surface — and where these wins become the
product.** Two observability planes, split by custody: (1) *fleet state* — lease
freshness, LTX lag, alarms due, per-cell size, stuck fibers — which the console
derives by *reading the customer's bucket*, near-zero COGS, scaling with page
views not fleet size ([[product-shape]]); (2) *app-level OTel* — per-cell traces,
metrics and logs — which stays pointed at the customer's own collector by
default, preserving no-custody and keeping the console cheap. Both are exactly
the observability DO withholds, so the legibility win is not only a reliability
talking point: it is the substance of what the paid control plane sells
([[pricing]]). **Decision (ry, 2026-07-23): no hosted OTel collector.** App-level
telemetry stays on the customer's own collector, full stop — a hosted collector
would put app data in our custody, and that separation is load-bearing (it is
the same line that keeps the console cheap and the no-custody promise verifiable,
[[product-shape]]). The console shows fleet state read from the bucket; it never
becomes a telemetry sink.

**The catch — these are wins we have to build.** The state is legible *by
construction*; the obligation is to surface it. If we ship no LTX compaction and
define no per-cell health signals, we reproduce DO's opacity exactly. Pile A is
therefore two commitments, not two claims:

1. ship LTX compaction and expose per-cell size in the console;
2. define and expose the per-cell health signals above.

## Pile B — abstraction-inherent traps (measure, don't pretend)

**Per-object throughput ceiling.** Single-writer *is* the abstraction; a single
writer has a ceiling by definition ([[isolate-multitenancy]] — one active writer
per ID is the invariant). We do not beat it and should not imply we do. Two honest
answers: (1) it is the customer's box, so a hot cell can be pinned to faster
hardware or fewer neighbours — DO exposes no such lever ([[regional-pinning]]);
(2) **measure and publish the per-cell RPS ceiling in [[spec-sheet]]**, so it
"appears in the spec sheet, not in production."

**The "Rules of Durable Objects" length.** We cannot shorten the *programming*
model much: compatibility is the distribution wedge ([[market-size]]), and
shortening the contract means breaking ported code. But single-tenancy already
**deletes a whole class of operational rules** — isolation, quotas, spend caps,
egress scoping ([[product-shape]]) — and every remaining rule that exists because
"you cannot see X" is defused once you *can* see X (Pile A). We shorten the
operational rulebook and make the programming rulebook legible; we do not shorten
the programming rulebook itself.

**I/O gate deadlocks** — the one inherited trap worth engineering against, below.

## Designing around I/O gate deadlocks

**DO's model and its only backstop.** `blockConcurrencyWhile(cb)` blocks *every*
other event from delivery until `cb` resolves; input gates additionally close
around *asynchronous* storage so requests cannot interleave mid-call. The sole
protection against a hang is a **30-second timeout that resets the object** — a
data-losing mini-outage — and a thrown callback also terminates and resets it
(`api__state.md`). So the failure mode is: hold the gate across something that
never completes (a reentrant gate need, or an external `fetch()` that stalls) and
the cell freezes for up to 30 s, then is reset out from under its clients.

Cells can shrink this to near-nothing, in four moves — but three of them require
that the runtime be ours:

1. **SQLite-synchronous-first removes the async-KV input gate.** DO's own docs:
   "SQLite storage operations are synchronous and do not yield the event loop, so
   they execute atomically… For regular request handling, you rarely need
   `blockConcurrencyWhile`." The input-gate-around-storage hazard is largely a
   *KV-era* artifact of async storage yielding the loop. Cells is SQLite-per-cell,
   so the storage path does not yield and needs no gate closed around it. This
   reduction survives even under an embedded workerd, because it is a consequence
   of the storage backend, not the concurrency host.

2. **Route long external waits through the durable fiber API, not a held gate.**
   The agent-relevant case — blocking concurrency while awaiting a model API — is
   exactly what the fiber/durable-execution model is for
   ([[durable-execution-fibers]]): a long external wait becomes a durable step
   that also *survives eviction*, rather than a gate held across the network. The
   rule we document: the state-lock protects in-memory state across a **local**
   await; never wrap external I/O in it. This removes the residual deadlock source
   and improves durability at the same time.

3. **Legible, not silent.** Own the concurrency layer and a held/reentrant gate
   cycle can be *detected* and surfaced as a typed error naming the holding fiber
   and stack, instead of a blind 30-second stall→reset. Keep a bounded backstop,
   but make it inspectable — the legible-failure thesis
   ([[durable-objects-reliability]]) applied to concurrency.

4. **Make it a tested invariant.** A deterministic-sim schedule
   ([[deterministic-sim-testing]]) constructs a reentrant gate-hold and asserts
   bounded resolution or a typed error — never an unbounded stall. That turns "we
   do not have this trap" into a nightly gate in [[ci]], not a claim.

**The runtime dependency.** Moves 2–4 require owning concurrency, which the
settled raw-`rusty_v8` host does. Cells still preserves the documented
30-second reset backstop for compatibility, but its gate implementation,
failure diagnostics, and deterministic tests are ours. The remaining work is
to detect reentrant cycles early and surface them legibly without weakening the
compatibility contract.

## Consequences

- Pile A obligations: LTX compaction + per-cell size in console; defined per-cell
  health signals. Without them the wins are asserted, not delivered.
- Pile B publications: per-cell RPS ceiling and a gate-stall bound belong in
  [[spec-sheet]] as measured numbers.
- [[runtime-choice]]: raw `rusty_v8` is settled; keep the 30-second reset and
  gate-cycle behavior in the Workerd-derived conformance suite.
- [[ci]]: add the reentrant-gate DST invariant (bounded resolution or typed error,
  never unbounded stall).
- The site's "On someone else's cloud" section leans only on the legibility and
  blast-radius arguments (Pile A + single-tenancy), which are the defensible ones;
  it does not claim we beat the throughput ceiling.

## Open questions

- How much gate-cycle context can be surfaced without adding bookkeeping to
  ordinary dispatch.
- The right bounded backstop for a genuine external-I/O stall when a user ignores
  the fiber guidance and wraps `fetch()` in the state-lock anyway.

## Sources

- orangecloud.report trap list via [[durable-objects-reliability]] [2].
- `raw/do-docs-2026-07-23/api__state.md`: `blockConcurrencyWhile` semantics, the
  30-second reset timeout, input gates around async storage, and "SQLite storage
  operations are synchronous and do not yield… you rarely need
  `blockConcurrencyWhile`" (fetched 2026-07-23).
- Design response inferred over [[runtime-choice]] (workerd vs deno_core),
  [[durable-execution-fibers]] (the sanctioned alternative to a held gate),
  [[product-shape]] (single-tenancy deletes operational rules; bucket-read
  console), [[spec-sheet]] (publish the ceilings), [[ci]] and
  [[deterministic-sim-testing]] (the DST invariant).

