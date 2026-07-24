# Measurement plan: how to verify the cost model and latency predictions

**Summary.** [[spec-sheet]] states predictions; [[test-cluster]] states what to
prove; this page states **how to measure it**. Five methodological decisions
carry most of the value: (1) **count bucket operations at the source, do not
read billing dashboards** — then reconcile against one real invoice; (2) verify
the _shape_ of the cost curve, not a point, because the entire "our cost is
bounded, DO's is not" argument rests on litestream batching absorbing high write
rates; (3) the warm-path claim is verified by **a counter being zero**, not by a
stopwatch; (4) density is a **slope** (dRSS/dN), not an absolute, and must be
re-measured after thousands of hibernate/wake cycles to catch leaks; (5)
**validate the Cloudflare side too** — every DO number in this wiki is
unverified arithmetic off a pricing page.

## 0. Phase 0 tests, specified in advance

Both tests below **need no celld at all** — pure litestream against a bucket,
and a bare deno_core harness. They can start before any of the runtime exists,
and either can invalidate the architecture.

### P0-A — litestream at N databases

The design assumes one node replicates **10,000 SQLite databases**. Litestream
was built for one database, or a handful. Nothing in [[litestream-05]] speaks to
this scale, and every density and cost number depends on it.

**Failure modes to look for** (the point of the test is which one bites first):

| failure mode                   | why it would bite                                                                                                                                                                                                                    |
| ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Per-DB idle bucket traffic** | litestream 0.5 has its own native lease per replica destination. If it renews per-DB on a timer, 10k DBs = 10k renewals — reviving exactly the per-cell lease cost the design banned ($4.3k/mo at 10k cells, [[object-storage-cas]]) |
| File descriptors               | ≥2-3 FDs per DB (db, wal, shm) ⇒ 10k DBs needs ~30k FDs against a default `ulimit -n` of 1024                                                                                                                                        |
| inotify watches                | default `fs.inotify.max_user_watches` is often 8192; 1-3 watches/DB hits it around 3-8k cells                                                                                                                                        |
| Per-DB memory                  | overhead × 10,000 is a fixed tax on every node before a single isolate exists — and [[spec-sheet]] §2 does **not** currently count it                                                                                                |
| Sync herd                      | 10k independent timers firing together ⇒ bucket op spikes and latency tails                                                                                                                                                          |
| Startup time                   | O(N) verification at boot; minutes of downtime after every restart                                                                                                                                                                   |

**Setup**: N SQLite DBs on NVMe, litestream wildcard replication to R2, a writer
touching a controlled fraction. No celld.

**Sweep**: N = 10, 100, 1,000, **10,000**, 50,000.

**Record**: litestream RSS, FD count, thread/goroutine count, idle CPU,
startup-to-steady time, **bucket ops/hour with zero writes**, sync latency
distribution under load, and ops/hour vs write rate.

**Pre-registered predictions**:

| parameter                       | min   | typ   | max   | falsification consequence                                                                                                                                                         |
| ------------------------------- | ----- | ----- | ----- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Idle bucket ops / DB / hour** | **0** | **0** | **0** | _Any_ non-zero value breaks [[idle-economics]] — "idle cells cost bytes only" — and reintroduces per-cell lease economics. **This is the single highest-value check in Phase 0.** |
| litestream RSS per DB           | 20    | 100   | 500   | KB — at typ, 10k DBs = 1 GB gone before any isolate. If ≥500 KB, the 10k/node target is dead and [[spec-sheet]] §2 needs a new row                                                |
| FDs per DB                      | 2     | 3     | 5     | requires documented `ulimit`/sysctl in the installer                                                                                                                              |
| Startup, 10k DBs                | 10    | 30    | 300   | s — above ~5 min, restarts become an availability event                                                                                                                           |
| Sync p99 under load             | —     | <1    | 5     | s                                                                                                                                                                                 |

**If litestream fails at 10k**: the fallbacks are (a) our own LTX writer in Rust
(the litepages hedge already in [[design-a-runtime]]'s risk register), or (b)
fewer cells per node, which rescales every cost claim. Knowing which, now, is
worth far more than the cluster.

### P0-B — isolate architecture, not just isolate size

Density has an _architecture_ risk beyond the RSS number, and three specific
walls are plausible:

1. **V8 pointer cage.** Stock V8 with pointer compression caps the heap region
   per _process_. At ~4 GB and 30 MB/cell that is roughly **130 cells per
   process** — below the 200/box the cost model assumes. Multiple processes may
   therefore be mandatory, which single-tenancy had otherwise made optional
   ([[product-shape]]).
2. **Concurrency model.** deno_core's `JsRuntime` is effectively thread-affine.
   200 resident cells may mean 200 threads. **The design does not currently
   specify how many isolates share a thread**, and it needs to.
3. **Wake latency under load.** The <5 ms snapshot wake is quoted for an idle
   process. Whether it holds at N=1,000 with GC running across many isolates is
   untested.

**Setup**: bare deno_core harness, no celld: create N isolates, each with a
controlled retained heap, driving a trivial handler.

**Sweep**: N = 1, 10, 100, 200, 500, 1,000, 2,000; retained heap = 0 / 100 KB /
1 MB; and a hibernate/wake cycle count of 10,000+.

**Record**: RSS slope dRSS/dN, thread count, FDs, p50/p99 handler latency vs N,
wake latency vs N, RSS after cycling, and **the N at which allocation fails**.

**Pre-registered predictions**:

| parameter                               | min | typ     | max   | falsification consequence                                                            |
| --------------------------------------- | --- | ------- | ----- | ------------------------------------------------------------------------------------ |
| dRSS/dN (resident, 100 KB heap)         | 3   | 30      | 100   | MB — [[spec-sheet]] §2; rescales every cost page                                     |
| **Isolates per process before failure** | 100 | **130** | 1,000 | if ≈130, multi-process is mandatory and the box→cells mapping in [[pricing]] changes |
| Threads per resident isolate            | 0.1 | **1**   | 1     | >1 thread/cell caps a box far below the memory limit                                 |
| Wake latency at N=1,000                 | 2   | 5       | 20    | ms — if it degrades with N, the hibernation economics claim weakens                  |
| p99 handler latency, N=200 vs N=1       | 1×  | 1.5×    | 2×    | worse than 2× means GC contention is a real ceiling                                  |
| RSS after 10k hibernate/wake cycles     | —   | ≤105%   | 110%  | of baseline; above this there is a leak and density does not hold in production      |

**Both tests report into the same predicted-vs-measured table (§7).** A miss is
recorded and propagated, not quietly absorbed.

## 1. What to build

| component                               | purpose                                                                                                                                                                             |
| --------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `celld` + **bucket-op instrumentation** | one wide event per bucket call: `{op, purpose, cell_id, bytes, duration_ms, status}` where `purpose ∈ {node_lease, ownership, ltx_write, ltx_read, compaction, wake_index, deploy}` |
| `cellbench` — synthetic agent cell      | turn-based: sleep (simulated model latency) → write R rows → optionally `stash()`. Parameters: turn rate, think time, rows/turn, bytes/row, retained heap size                      |
| driver, one per region                  | drives requests, records client-side latency, forces evictions on demand                                                                                                            |
| collector                               | scrapes per-node counters; a SQLite file per run is sufficient — no observability stack needed                                                                                      |
| `report`                                | joins measured values against [[spec-sheet]] min/typ/max, emits pass/fail per row                                                                                                   |

**Attributing every bucket op by `purpose` is the single most important
instrumentation decision.** Without it you learn the fleet costs $X and cannot
say whether LTX writes, compaction, or wake-index scans caused it — which is
exactly the question [[pricing]] needs answered.

## 2. Cost: count operations, don't read the bill

A month-long billing cycle cannot be iterated on, and cloud billing dashboards
aggregate away `purpose`. So:

1. **Primary method**: celld's own counters × published rates ⇒ a synthetic cost
   per hour, available minutes into a run and attributable per cell and per
   purpose.
2. **Reconciliation**: run _one_ configuration for a full billing month and
   compare computed vs invoiced. Agreement within a few percent validates the
   counting; disagreement means we are missing an op class (very likely
   candidates: compaction, multipart, retries, LIST pagination).

Report cost as **normalised rates**, never as a total:

- $ / resident cell-hour
- $ / hibernated cell-hour
- $ / activation
- $ / 1,000 cell writes
- $ / node-hour (lease + waker share)

### The experiment matrix

The cost model is a _function_; verifying it means varying its inputs.

| variable         | levels                                |
| ---------------- | ------------------------------------- |
| write cadence    | none, 1/hour, 1/min, 1/10 s, **10/s** |
| residency        | all resident, 50/50, all hibernated   |
| cell count       | 100, 1,000, 10,000                    |
| cell SQLite size | 100 KB, 1 MB, 10 MB                   |

**The critical run is the write-cadence sweep**, and the prediction is not a
number but a shape: **PUTs/cell/hour rises with write rate and then goes flat at
the sync-interval cap (~360/hour at 10 s).** If it flattens, batching works and
"our write cost is bounded while DO's is linear" is proven — the structural
claim in [[spec-sheet]] §6. **If it keeps rising, that argument is dead** and
[[pricing]] persona D gets far worse. This one curve is the highest-value plot
in the whole exercise.

Second prediction to check: compaction amplification (predicted 1.5× typ, 2×
max) — measurable directly as `compaction` PUTs ÷ `ltx_write` PUTs at steady
state. Compaction only reaches steady state after levels fill, so **cost runs
need ≥72 hours**; anything shorter understates it.

## 3. Latency

- p50/p95/p99, **n ≥ 1000** per matrix cell, driver colocated in each region.
- Emit a per-request wide event with phase decomposition: `client_rtt`, `queue`,
  `own_lookup`, `cas`, `restore`, `isolate_spawn`, `handler`. Without the
  breakdown a slow number is uninterpretable.
- Continuously sample **raw bucket GET/PUT latency** from each region alongside,
  as the baseline everything else is measured against — this also gives the
  measured version of [[global-topology]]'s estimated RTT table.
- Warm vs cool must be _controlled_, not observed: the driver forces eviction to
  produce cool activations on demand.

### The warm-path check is a counter, not a stopwatch

The design's central latency claim is that **a warm request performs zero bucket
round trips**. Verify it as `bucket_ops_total` delta = **0** across a warm
request. Binary, immune to timing noise, and it is what makes a Tokyo node on a
us-west bucket viable ([[global-topology]]). Measure the latency too, but the
counter is the proof.

## 4. Density (the load-bearing measurement)

- Measure **dRSS/dN**: resident N cells, step N, take the slope. The slope
  removes celld's base process cost, which an absolute measurement conflates.
- Sweep retained heap per cell (0 / 100 KB / 1 MB) — "30 MB per cell" is
  meaningless without saying what the cell is holding.
- **Leak check, and treat it as first-class**: after ≥10,000 hibernate/wake
  cycles, does RSS return to baseline? A slow leak does not change the headline
  density number but destroys it in production, and every cost ratio in this
  wiki assumes density holds indefinitely.
- Separately measure hibernated-cell RSS and disk, to test the 10k/node target.

## 5. Durability and failover

- **Failover**: SIGKILL a node holding N owned cells with a continuous prober
  running; measure time to first success elsewhere. Report the distribution, not
  a single number — this becomes the published answer to DO's "until placement
  recovers" ([[durable-objects-reliability]]).
- **Integrity**: every write carries `(seq, checksum)`; after random kills,
  verify no gaps and no corruption. Binary pass/fail. Targets the litestream
  restore risk ([[litestream-05]]) — the one risk architecture review cannot
  retire.
- **Fencing**: partition a node from the bucket; assert it stops accepting
  writes within TTL and that the epoch increments on takeover.

## 6. Validate the Cloudflare side too

Every DO figure in this wiki — `$4.15/resident cell/month`, persona D's `$1,298`
— is **arithmetic off a pricing page, never checked against an invoice.** If
that arithmetic is wrong, every ratio published is wrong in the same direction.

Run **one persona (B, the small SaaS) on real Durable Objects for one billing
month** with the identical `cellbench` workload, then compare the invoice to the
computed prediction. It is a cheap experiment (~$400) that validates the
denominator of every comparison we intend to make publicly.

## 7. The deliverable

A single table, generated by `report`, of this shape:

| parameter                    | predicted (min/typ/max) | measured | verdict |
| ---------------------------- | ----------------------- | -------- | ------- |
| resident cell RSS            | 3 / 30 / 100 MB         | —        | —       |
| PUTs/cell/hour at 10 rows/s  | ≤ 360 (capped)          | —        | —       |
| compaction amplification     | 1.5 / 2.0×              | —        | —       |
| warm request bucket ops      | 0                       | —        | —       |
| cool activation, same region | 50 / 150 / 400 ms       | —        | —       |
| failover time                | 30 / 32 / 60 s          | —        | —       |
| committed-write loss         | 0                       | —        | —       |
| $ / resident cell-hour       | —                       | —        | —       |

Anything outside min–max is **falsification**: record it here, correct the pages
[[spec-sheet]] names, and log it in `wiki/log.md`. Publishing the failures is
also the credibility play — a public spec sheet with measured tolerances is
something Cloudflare structurally will not produce ([[design-principles]] #9).

## 8. On "straightforward to reimplement DO given the clear spec"

Probably true for the _storage and lifecycle_ surface, and the wiki's design
work supports it. The part that is not yet evidence is **semantic**
compatibility — I/O gate ordering, alarm retry behaviour,
`blockConcurrencyWhile` and WebSocket hibernation edge cases, where a subtly
different implementation produces heisenbugs in ported code rather than clean
failures.

The measurement for that belief already exists and is cheap: **run
`cloudflare/agents`' own test suite against celld and count pass/fail**
([[test-cluster]] G3). Do it before the cluster; it is one box, and it converts
"I believe it's straightforward" into a number.

## Sources

Methodology is inference. Predictions being tested come from [[spec-sheet]];
goals from [[test-cluster]]; cost model from [[pricing]]; latency estimates from
[[global-topology]]. No measured celld data exists as of 2026-07-22.


