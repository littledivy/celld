# HTTP performance — the durable reference

The standing page for celld's request-path performance: the mental model, the
measured levers, the methodology, and the learnings. **Perf is a recurring
theme — this page accumulates.** Point-in-time studies live in
[p0/DO-DISPATCH-RESEARCH](../history/p0/DO-DISPATCH-RESEARCH.md),
[p0/RUNTIME-PERF](../history/p0/RUNTIME-PERF.md), and
[p0/REMEASURE-2026-07-24](../history/p0/REMEASURE-2026-07-24.md); this page is the curated
summary and the entry point. Cross-referenced from [[spec-sheet]] §7.

## Always report five numbers, never just RPS

A throughput number alone hides the tail and the memory cost. Every HTTP
benchmark here reports:

- **RPS** — quote as a **ratio to Deno/Bun measured in the same session**, never
  as an absolute (loopback + a co-located load generator inflate it ~1.7× and
  steal ~0.5 core). The absolute figure is a footnote.
- **p50, p99, max latency** — the tail is where a per-cell-isolate design can
  lose (a major GC blocks one cell's thread). Report per-cell, not
  fleet-aggregate ([[spec-sheet]] §7).
- **idle + peak RSS** — the third published axis (deno.com publishes it) and the
  one a per-cell-isolate design wins. A change that buys RPS by inflating RSS is
  usually a bad trade.

Harness: `bombardier -c <N> -d <T> -l` for RPS + percentiles; sample
`/proc/<pid>/status` VmRSS through the run for peak. Reference anchors
(Deno/Bun/Node) measured on the same box, same session. Box: a clean 2 vCPU /
8 GB exe.dev instance (see [[dev-environment]]); load generator co-located, so
**ratios are the truth, absolutes are not**.

## The mental model: where request-path cost goes

V8 dispatch is **154 ns** (7 M/s) — never the bottleneck. The cost is in the
**Rust↔JS boundary crossings and the thread topology**:

1. **Per-request cross-thread handoff.** celld's default ingress is
   `tokio → std::mpsc → dedicated JS thread → oneshot → back`. That's two context
   switches + futex wakeups per request (~28 µs), which is why even hello caps at
   ~55k while Deno (in-thread serve) hits ~85–147k on the same box. Not
   contention — a faster queue wouldn't help; the fix is *no* channel (see
   Lever C).
2. **The worker→cell double-hop** (the big DO one). A local
   `env.NS.get(id).fetch()` used to go worker isolate → async `__do_call` →
   `tokio::spawn` → cell isolate → back, with the worker isolate **parking on a
   pending promise and being re-entered**: ~109 µs/request and a serial ceiling.
   Two isolates, a task spawn, three channels, and double Request/Response
   marshaling. **Fixed — see Lever A.**
3. **Byte crossings encoded as JSON number arrays.** Response bodies (and stream
   chunks) crossed the Rust↔JS boundary as `[104,101,...]` — ~4× the bytes to
   serialize and serde-parse, on *every* response. **Fixed — see Lever B.**

## Levers, measured (2 vCPU, c=20, loopback)

### A — in-isolate DO dispatch (LANDED, default 2026-07-24)

Run the worker `fetch` inside a resident cell isolate so a local
`env.NS.get(id).fetch()` resolves **in-isolate** (`__dispatchTo`), skipping the
second isolate and the async park. Round-robin landing spreads routing; pure
workers (no resident cells) and WS upgrades fall back to the stateless pool;
`CELLS_NO_INLINE` reverts.

| path        | pool → inline      | p50            | p99            | max            |
| ----------- | ------------------ | -------------- | -------------- | -------------- |
| DO trivial  | 11.6k → **43.2k** (3.7×) | 1.54 ms → 405 µs | 5.2 ms → 1.4 ms | 11 ms → 5.6 ms |
| DO smallJSON| 6.3k → **28.0k** (4.4×)  | 3.0 ms → 613 µs  | 11.2 ms → 2.1 ms | 35 ms → 15 ms |
| DO bigJSON  | 1.7k → **6.7k** (3.9×)   | 11 ms → 2.9 ms   | 27 ms → 7.2 ms   | 54 ms → 20 ms |

Peak RSS equal-or-lower; hello (pure worker) unchanged. **Even the worst case —
every request lands on a non-target cell and hops — is 2.5× the pool** (26k vs
10.5k), because the reentrant service loop keeps the landing cell productive and
inline avoids the pool's double-isolate park. Single-writer preserved (the DO
still runs in its owning isolate). Correctness verified: multi-cell counts
independent, counter DO durable across restart, async `setTimeout`/chained
awaits.

### B — body bytes cross natively, not as a JSON number array (LANDED 2026-07-24)

Response body now crosses Rust↔JS as a `Uint8Array` copied with
`ArrayBufferView::copy_contents` (one memcpy); the `__do_call` hop sends text
bodies as a JS string. **2.1–4.2×** depending on size, on the default path for
*every* response. Lossless (binary md5-identical). The same pattern on **stream
chunks was measured and left alone** — at 8 KB chunk sizes the two-op native
transfer was *slower* than the byte-array (per-chunk op + mutex overhead), a
regression avoided only by measuring first.

### C — remove the last per-request cross-thread hop (PROTOTYPED, not default)

Per-core in-thread serve (`SO_REUSEPORT`, hyper on the isolate's own thread) +
a cooperative event loop (no `block_on`) took hello to **~86k**. This lifts the
base ceiling *all* paths sit under (hello and direct-cell both cap ~55k today
because of the mpsc handoff). Bigger change; prototyped and correctness-checked
for the sync + async worker path; the empirical finding that a **single shared
multi-thread tokio starves the reactor** when V8 runs inline — so the answer is
one event loop per core (workerd/Deno shape), not one shared runtime. Details in
[p0/DO-DISPATCH-RESEARCH](../history/p0/DO-DISPATCH-RESEARCH.md).

## Current numbers (2026-07-24, after A+B, `CELLS_NO_INLINE` = the old pool)

| path                | RPS    | p50    | p99    | max    | idle/peak RSS |
| ------------------- | ------ | ------ | ------ | ------ | ------------- |
| hello (worker tier) | 55.3k  | 322 µs | 0.94 ms| 5.2 ms | 40 / 59 MB    |
| DO trivial          | 43.2k  | 405 µs | 1.36 ms| 5.6 ms | 43 / 67 MB    |
| DO small JSON (~2 KB)| 28.0k | 613 µs | 2.12 ms| 15 ms  | 52 / 72 MB    |
| DO large JSON (~20 KB)| 6.7k | 2.9 ms | 7.2 ms | 20 ms  | 55 / 72 MB    |

Reference (same box/session): Deno hello ~147k, so hello ≈ 0.38× Deno; DO
trivial now ≈ 0.29× Deno vs 0.08× before. RSS sits between Bun (~46) and Deno
(~60), as targeted.

### CMCP lifecycle regression gate (`c5cda0e`, 2026-07-24)

The lazy-lease safety work initially added one SQLite `getAlarm()` after every
cell event. The fixed-host gate caught the result: direct DO throughput fell
from 33.9k to 24.5k RPS in an interleaved run, a 27.8% regression, even though
the ordinary request did not touch alarms.

Commit `c5cda0e` replaces those reads with transaction-aware alarm mutation
publication. The owning cell reads once at startup; `setAlarm()`,
`deleteAlarm()`, handler cleanup/retry, and alarm-deleting `deleteAll()` publish
new state. A transaction publishes only after its outer commit or rollback,
and a transaction that never changes an alarm adds no query.

The exact committed build measured:

| path | RPS | p50 | p99 | max | idle/peak RSS | bucket ops during load |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| hello | 55.5k | 321 µs | 1.06 ms | 5.63 ms | 38 / 60 MB | 0 |
| DO trivial | 32.7k | 520 µs | 1.65 ms | 11.46 ms | 42 / 62 MB | 0 |
| DO small JSON | 20.1k | 829 µs | 2.80 ms | 17.40 ms | 47 / 64 MB | 0 |
| DO large JSON | 3.79k | 4.86 ms | 8.09 ms | 17.55 ms | 55 / 66 MB | 0 |

Same-session hello anchors were Deno 151.0k, Bun 130.1k, and Node 79.5k RPS.
The four rows are respectively 0.37×/0.43×, 0.22×/0.25×, 0.13×/0.15×, and
0.025×/0.029× the Deno/Bun anchors. Repeated pre-fence/patched pairs crossed in
both directions (30.2k/32.4k in one pair), so the residual difference is within
host variation rather than attributable to the activity fence. The private
gate passed 189 conformance tests, the managed/standalone process matrix, and
300,000 simulator schedules.

Harness: `tests/p0/perf/bench-runtime.sh` in the private repository. It accepts
an exact binary, uses a process-scoped temporary directory and cleanup, reports
the full latency/RSS set, and diffs bucket operation counters across the load.

### Ingress-cancellation regression gate (`8db972e`, 2026-07-24)

The first ingress-cancellation layout passed semantics but cost about 7.6%
hello throughput and raised peak RSS by roughly 32 MB because every request
formatted an ID, created an extra abort controller, and touched a JavaScript
map. The accepted layout registers the request's existing signal only after
the handler returns a pending promise. Synchronous handlers retain the prior
unsignaled path.

On the fixed host, the three-sample hello median was 59.1k → 60.0k RPS with
0.295 ms p50, 0.98 ms p99, and 38.6/60.2 MB idle/peak RSS. Reverse-order pairs
were also flat-or-better: direct DO 33.4k → 34.0k, small JSON 23.4k → 24.5k,
and large JSON 5.70k → 5.87k. Every row performed zero bucket operations under
load. Same-session Deno/Bun anchors were 156.8k/151.5k RPS.

Paired processes must use one stable benchmark node identity. Giving the
parent and candidate distinct identities while reusing a bucket and loopback
address leaves the first cell lease live and can make the second process proxy
to itself recursively. The private harness now enforces identity by script,
independent of the result label.

### Lazy-lease shadow intake regression gate (2026-07-25)

Shadow decision intake adds no ordinary request-path call, but the first
physical layout still failed the gate: inserting its cold replay mutex amid
the existing `NodeLeaseManager` authority fields produced a 6.8% lower
three-sample direct-DO median. Moving that advisory field after all authority
fields preserved their established offsets. The final layout then measured:

| path | parent → candidate | candidate p50 / p99 / max | candidate idle/peak RSS | Deno/Bun ratio | bucket ops |
| --- | ---: | ---: | ---: | ---: | ---: |
| hello | 58.9k → 61.8k (+4.9%) | 288 µs / 0.93 ms / 32.97 ms | 38.5 / 59.0 MB | 0.410× / 0.423× | 0 |
| DO trivial | 37.5k → 36.9k (-1.6%) | 424 µs / 1.62 ms / 19.63 ms | 43.4 / 63.1 MB | 0.245× / 0.253× | 0 |
| DO small JSON | 21.9k → 21.9k (+0.1%) | 782 µs / 2.25 ms / 16.52 ms | 52.4 / 65.1 MB | 0.145× / 0.150× | 0 |
| DO large JSON | 5.67k → 5.65k (-0.5%) | 3.49 ms / 5.26 ms / 16.21 ms | 50.3 / 66.8 MB | 0.037× / 0.039× | 0 |

Hello and direct DO use three interleaved samples per binary; JSON rows are
crossed parent/candidate pairs. Same-session anchors were Deno 2.9.4 at
150.8k RPS and Bun 1.3.14 at 146.0k RPS. The single 32.97 ms hello maximum is
reported rather than discarded; medians, p50/p99, RSS, and the payload rows
show no candidate regression. The gate therefore accepts the final layout,
not the rejected predecessor.

## Learnings (the ones that keep recurring)

1. **Measure before shipping — the reasoning "same pattern → same win" is
   wrong often enough to burn you.** The stream-chunk "optimization" was a 2.6×
   regression; the request-body lazy fix looked promising but the handler reads
   the body anyway. Both were caught by measuring, not by thinking.
2. **The bottleneck is topology, not V8.** Dispatch is 154 ns. Wins come from
   removing isolates, thread hops, channels, and boundary re-encodings — not
   from tuning the handler.
3. **A JSON number array for bytes is always pathological** (~4× the data +
   serde). Cross bytes as a typed array or a string; never `Array.from(bytes)`.
4. **A faster channel is not the fix for a cross-thread hop** — at c=1 there is
   no contention, yet the hop still costs ~28 µs. Remove the hop, don't optimize
   the queue.
5. **Correctness is a perf constraint.** The single-writer gate means a DO runs
   in one isolate; the win is making the *routing* cheap, never running the DO in
   two places. In-isolate dispatch keeps the gate.
6. **Guard it in CI.** The DO-identity work quietly cost ~10–15% dispatch
   throughput because nothing watched it. A throughput smoke (the four rows
   above, fixed box, flagged on >X% drop) turns regressions from archaeology into
   an alert. **Open item.**

## Open items

- **CI throughput+latency+RSS smoke** (learning #6) — highest-leverage process
  fix; nothing currently guards regressions.
- **Lever C productionization** — per-core reactor as the default serve path,
  lifting the ~55k base ceiling toward Deno's ~85–147k. Needs the cooperative
  loop to cover WS/DO and the routing to stay single-writer-safe.
- **Marshaling B, part 2** — the `__do_call` request path and headers still cross
  as JSON; low-value (network-dominated / small), revisit only if profiled hot.
- **The ~10–15% DO-identity per-call overhead** — fold the identity into a
  per-isolate set rather than serializing `name` per call when Lever C rewrites
  the path.

## Sources

Measured on exe.dev 2 vCPU boxes, 2026-07-24 (see [[dev-environment]]). Studies:
[p0/DO-DISPATCH-RESEARCH](../history/p0/DO-DISPATCH-RESEARCH.md) (bottleneck attribution +
the reactor experiments), [p0/RUNTIME-PERF](../history/p0/RUNTIME-PERF.md),
[p0/REMEASURE-2026-07-24](../history/p0/REMEASURE-2026-07-24.md). Predictions and the
per-cell tail-latency methodology in [[spec-sheet]] §7.
