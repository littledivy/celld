# celld spec sheet (v0 predicted 2026-07-22, remeasured 2026-07-24)

**How to read this.** The min/typ/max columns are the **original 2026-07-22
predictions**, kept verbatim so measurement can contradict them — a value landing
outside min–max is a design assumption being wrong, not a number to quietly
update. The **"Measured when"** column carries the measured result inline (in the
conditions cell) with its UTC timestamp; a **blank means not yet measured**. Each
section names the wiki pages that must be rewritten where a measurement falsifies
the prediction.

Unless otherwise noted, test conditions are: 8 GB / 2 vCPU box (Hetzner-class),
R2 bucket in the same region, 1 MB cell SQLite, trivial request handler, lease
TTL 30 s, single tenant.

---

> **First measurements landed 2026-07-23** (`p0/RESULTS.md`). Two results so
> far: **litestream idle bucket ops per DB per hour — predicted 0, measured
> 242-540 (FAIL)**, which invalidates the idle-cost model until we own the LTX
> path; and non-root FD limits (1024 soft / 4096 hard) cap a process at ~600
> databases, making root + systemd `LimitNOFILE` mandatory.

> **Full remeasurement landed 2026-07-24** (`p0/REMEASURE-2026-07-24.md`),
> driving the **real celld runtime** (not just p0 harnesses) on a clean box.
> Every table below now carries a **Measured when** column (UTC; blank =
> unmeasured). Two findings became **★ MUST FIX**:
>
> 1. **DO-routed single-cell RPS is ~12k, not the predicted 60k** (§7). Warm
>    hello serves 54k, but routing *through* a DO cell — the path the product
>    uses — is capped by the tokio→mpsc→cell-thread hop. Dispatch floor is 154 ns,
>    so the loss is channel + serialization, not V8.
> 2. ~~Idle LTX PUTs scale with cell count~~ — **RESOLVED on measurement** (§6):
>    the LTX residual did NOT scale with the observation window (11 PUTs at both
>    120 s and 240 s), so it is a one-time activation-settling tail, not a
>    recurring idle cost. Steady-state idle cell → **~0 bucket ops**, and the only
>    recurring idle op is the per-node lease (constant in N). The idle-economics
>    nameplate **holds**.

## 1. Absolute maximum ratings

Exceeding these is a design violation, not a performance question.

| parameter            | limit          | measured when | note                                                                          |
| -------------------- | -------------- | ------------- | ----------------------------------------------------------------------------- |
| Writers per cell     | **1**          |               | the invariant; violating it is a correctness bug ([[regional-pinning]])       |
| Buckets per cell     | **1**          |               | durability domain = bucket = region ([[global-topology]])                     |
| Regions per cell     | **1**          |               | cell homed to its bucket; cross-bucket acquisition forbidden                  |
| Bucket CAS support   | **required**   | 2026-07-23    | If-Match / If-None-Match; MinIO passes all 4 CAS cases (`p0/RESULTS.md`)       |
| Max nodes per bucket | ~10³           |               | node-lease listing is O(N); untested above this                               |
| Clock skew tolerated | bounded by TTL | 2026-07-24 05:03 | self-fence uses monotonic clock; fired with wall-clock stepped −300 s (P0D)  |

## 2. Memory characteristics — **the load-bearing section**

| parameter                     | min    | typ     | max      | unit  | measured when    | conditions                                                                                                                            |
| ----------------------------- | ------ | ------- | -------- | ----- | ---------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| Resident cell RSS             | 3      | **30**  | 100      | MB    | 2026-07-24 04:13 | **runtime floor MEASURED 3.32 MB/cell** (celld 2.02 + litestream 1.30, 100 KB app state); typ = cell holding ~27 MB agent state       |
| Marginal RSS / bare V8 isolate | —     | **1.24** | —       | MB    | 2026-07-24 04:11 | **MEASURED**: 1.246 MB, linear to 2,000 isolates, 2 threads total. The runtime floor above is ~2.7× this (litestream + per-cell thread) |
| Hibernated cell RSS           | 0.5    | 2       | 10       | KB    | 2026-07-24 04:15 | **DEVIATION**: predicted bookkeeping-only, but hibernation frees the cell thread and **barely reclaims RSS** (3.58 MB/cell stays — litestream retention + allocator hold-back). Frees threads, not RAM |
| Hibernated cell disk          | 0.1    | 1       | —        | MB    | 2026-07-24 04:15 | **MEASURED 0.05–0.15 MB/cell** = its SQLite; unbounded by user data                                                                   |
| celld base process RSS        | 40     | 80      | 150      | MB    | 2026-07-24 04:13 | **MEASURED 39.6 MB** celld base (+35.7 MB for the node's shared litestream)                                                           |
| Shared V8 snapshot            | 5      | 10      | 20       | MB    |                  | amortised across all isolates in a process                                                                                            |
| Usable fraction of box RAM    | 60     | 75      | 85       | %     |                  | remainder: OS, page cache, celld base                                                                                                 |
| **Resident cells / 8 GB box** | **60** | **200** | **2000** | cells | 2026-07-24 04:13 | **at the 3.32 MB/cell floor, ~1,800 cells fit in 6 GB usable**; typ 200 assumes cells holding real agent state                        |
| Hibernated cells / node       | 5k     | **10k** | 50k      | cells |                  | DESIGN.md target; **RAM-bound not disk-bound** given hibernation barely reclaims (see row 3) — ~6k realistic on 8 GB w/ current model |

**If typ resident RSS measures materially above 30 MB**, rewrite
[[do-cost-crossover]], [[pricing]], [[market-size]] and [[global-topology]] —
every cost ratio and the entire pricing argument scale inversely with it. The
**runtime floor is 3.32 MB/cell** (empty cell); typ 30 MB models a cell holding
~27 MB of agent state, which this pass neither confirms nor refutes. What the
measurement *does* pin down: the marginal cost of an empty cell is ~3.3 MB, not
30, so density is bounded by **application state, not runtime overhead**.

## 3. Latency characteristics

| parameter                                         | min  | typ     | max | unit | measured when    | conditions                                             |
| ------------------------------------------------- | ---- | ------- | --- | ---- | ---------------- | ------------------------------------------------------ |
| Warm request (resident, owned, local)             | 0.2  | 1       | 5   | ms   | 2026-07-24 04:06 | **MEASURED p50 0.42 ms** (worker tier) / **1.14 ms through a DO cell**; zero bucket ops verified |
| Wake from hibernation (warm: NVMe present, owned) | 2    | **5**   | 20  | ms   | 2026-07-24 04:15 | **MEASURED p50 1.9 ms** (p90 58, p99 68, max 78: the tail is LTX re-registration) |
| Cool activation, same region                      | 50   | **150** | 400 | ms   | 2026-07-24 04:15 | **MEASURED: new cell (no restore) p50 18.9 ms; cold w/ LTX restore p50 57 ms**, both < predicted min |
| Cool activation, cross-region (Tokyo→us-west)     | 250  | **360** | 800 | ms   |                  | 3 sequential ops at RTT+15 ms — single-box session, not measured |
| Bucket CAS PUT, same region                       | 15   | 25      | 100 | ms   | 2026-07-24 04:55 | **MEASURED (GET+PUT acquire) p50 4.08 / p99 7.17 / max 30.3** on local MinIO; ~50 ms expected vs real S3 |
| `stash()` flush-on-write, same region             | 15   | 25      | 100 | ms   |                  | = one CAS PUT (not exercised as a stash this pass)     |
| `stash()` async (default opt-out)                 | 0.05 | 0.2     | 1   | ms   |                  | local SQLite write only                                |
| Cross-region proxy hop                            | —    | 230     | —   | ms   |                  | eu→tokyo; add to the request — not measured            |
| Node join → serving (`curl \| sh`)                | 20   | 40      | 60  | s    |                  | includes download + service start — installer not exercised |

## 4. Durability and availability characteristics

> **Measured inputs 2026-07-23** (`p0/P0C-FENCING.md`, `p0/RESULTS.md`):
>
> | parameter                                    | predicted | measured                                   |                             |
> | -------------------------------------------- | --------- | ------------------------------------------ | --------------------------- |
> | ownership CAS: one winner per epoch          | required  | **holds at 500-way concurrency**, 0 errors | PASS                        |
> | ownership CAS: epochs strictly monotonic     | required  | **holds**, 2,500 attempts                  | PASS                        |
> | zombie leakage past an epoch fence           | 0         | **0**                                      | PASS                        |
> | committed writes lost across a clean handoff | 0         | **0**                                      | PASS                        |
> | split-brain **without** fencing              | —         | **silent loss, `integrity_check` ok**      | the failure mode to prevent |
> | CAS acquire latency (GET+PUT, local MinIO)   | —         | **p50 6.0 ms / p99 14.8 ms / max 140 ms**  |                             |
> | CAS throughput, contended                    | —         | **~700/s** on 2 vCPU vs MinIO              |                             |
> | restore, 62 MB db / 11 LTX objects           | —         | **1.35 s**                                 | feeds the failover number   |

| parameter                                        | min       | typ       | max            | unit   | measured when    | conditions                                                                                                                                                                        |
| ------------------------------------------------ | --------- | --------- | -------------- | ------ | ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Failover: node death → cell served elsewhere** | 30        | **32**    | 60             | s      | 2026-07-24 04:54 | lease TTL + restore. **Restore MEASURED 0.06–0.72 s** across 8 KB–62 MB, so TTL dominates ⇒ **the failover number is a policy choice, not a physical limit** ([[durable-objects-reliability]]) |
| Restore time                                     | 0.1       | **1.0**   | 2.5            | s      | 2026-07-24 04:54 | **MEASURED 0.06 s (8 KB) → 0.72 s (62 MB)**; tracks LTX chain shape + db size. Faster than the prior run's 1.35 s (quieter box)                                                  |
| Ownership acquire (1 GET + 1 conditional PUT)    | 6         | —         | 140            | ms     | 2026-07-24 04:55 | **MEASURED** local MinIO: **p50 4.08 / p99 7.17 / max 30.3**. ~50 ms expected against real S3                                                                                    |
| Contended CAS throughput                         | —         | **700**   | —              | /s     | 2026-07-24 04:55 | **MEASURED 703/s**, 2 vCPU vs local MinIO, 500-way contention                                                                                                                    |
| Exactly-one-writer under contention              | **holds** | **holds** | **holds**      | —      | 2026-07-24 04:55 | **MEASURED**: 5,000 contended attempts at up to 500-way, distinct epochs = acquisitions, **zero** violations of one-winner-per-epoch or monotonicity                             |
| Self-fence on bucket partition                   | —         | ≤30       | 30             | s      | 2026-07-24 05:03 | **MEASURED 4.80 s** (real celld, bucket severed, TTL 5 s) — monotonic clock, overshoot bounded by renew interval                                                                |
| **RPO, hard kill, sustained writes**             | **0**     | **0**     | **0**          | s      | 2026-07-24 04:56 | **MEASURED 0 rows lost** at 187/747/560 rows/s, sync 1/2/10 s. litestream drains the WAL continuously; `sync-interval` is a polling ceiling, not a batch window                   |
| RPO, burst shorter than one sync cycle           | 0         | —         | burst duration | s      | 2026-07-24 05:01 | **MEASURED**: 154,826 rows/s, killed after 20k committed → 95% lost (replication never started), all-or-nothing not fall-behind                                                  |
| Drain-rate ceiling (where RPO becomes non-zero)  | >1,387    | ?         | ?              | rows/s |                  | **STILL NOT BRACKETED** — the sqlite3-CLI writer caps at ~1.3 MB/s, below litestream's drain, so RPO stayed 0 at every rate. Needs a faster in-process writer                    |
| RPO, flush-on-stash                              | 0         | 0         | 0              | s      |                  | the DO-compatible contract ([[durable-execution-fibers]]) — not exercised as a stash this pass                                                                                   |
| Data loss, graceful shutdown                     | 0         | 0         | 0              | —      |                  | final sync + lease release                                                                                                                                                       |
| Data loss, SIGKILL + async stash                 | 0         | —         | ≤RPO           | —      |                  | the honest cost of the fast path                                                                                                                                                |
| Committed-write loss, any scenario               | **0**     | **0**     | **0**          | —      | 2026-07-24 05:02 | epoch-fence: **zombie leakage 0**; split-brain w/o fencing: **silent loss, integrity ok** — the mode fencing prevents. If measurement ever shows loss *with* fencing, stop and fix |
| Control plane unavailable                        | —         | **0**     | 0              | impact |                  | serving unaffected; deploys degrade to CLI ([[deployments]]) — CP not exercised this pass (§9)                                                                                   |

## 5. Cost characteristics (derived from §2 — hence the sensitivity)

Cost rows are **derived from §2 density** (blank "measured when" = a computed
figure, not a direct measurement). The one measured input they now rest on is the
3.32 MB/cell runtime floor (§2).

| parameter                    | min     | typ      | max   | unit   | measured when | conditions                                                                                                                                       |
| ---------------------------- | ------- | -------- | ----- | ------ | ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| $ / resident cell / month    | 0.004   | **0.04** | 0.13  | USD    |               | 8 GB box at $8, at min/typ/max density (derived from §2)                                                                                         |
| $ / hibernated cell / month  | 0.00002 | 0.0001   | 0.001 | USD    |               | bucket storage dominated (derived)                                                                                                              |
| $ / million activations      | 5       | 10       | 20    | USD    |               | 1 CAS PUT + ~12 GETs (derived; GET count not itemised this pass)                                                                                |
| Waker cost (serverless only) | 0.2     | 0.22     | 0.3   | USD/mo |               | one LIST/min, flat. **Standing fleets need no waker — celld fires its own alarms ([[idle-economics]]); this line applies only to scale-to-zero** |
| DO equivalent, resident cell | —       | **4.15** | —     | USD/mo |               | 331,776 GB-s × $12.50/M ([[do-cost-crossover]])                                                                                                  |

### Density sensitivity — why this section is the whole argument

| resident RSS               | cells / 8 GB box | $/cell/mo | ratio vs DO (24/7) | consequence                                         |
| -------------------------- | ---------------- | --------- | ------------------ | --------------------------------------------------- |
| 3 MB (optimised)           | ~2000            | $0.004    | **~1000×**         | cost argument is overwhelming; pricing anchor rises |
| **3.32 MB (MEASURED floor, empty cell)** | **~1,800** | **$0.004** | **~900×** | 2026-07-24: the runtime floor — a cell holding no app state |
| **30 MB (predicted, cell + agent state)** | **~200** | **$0.04** | **~100×**    | current published claims hold with margin           |
| 100 MB (worst case)        | ~60              | $0.13     | ~30×               | still decisive, ~9× conservative claim survives     |

**The reassuring finding: even the worst case wins by ~30×.** The cost thesis in
[[do-cost-crossover]] is not fragile to density — density changes whether the
headline is 30× or 1000×, not whether there is one. What density _does_ control
is how many boxes a customer buys, and therefore what any
infrastructure-proportional price could ever collect ([[pricing]]).

Note the published "~9×" figure is a _different, deliberately conservative
scenario_ (100 cells at 8 h/day residency on a box sized for 200) and is not the
same quantity as this table's 24/7 full-utilisation ratio. Both are honest; keep
the conditions attached whenever either is quoted.

## 6. Bucket operation characteristics — **added 2026-07-22 (was missing)**

ry: "we haven't yet priced in the S3 costs. presumably there are quite a few S3
requests?" Correct — activations, node leases and the waker were priced
([[idle-economics]]), but **steady-state LTX replication was not**, and it is
the largest bucket line item for an active fleet.

The governing mechanic: LTX is **per-database**, so every writing cell produces
its own object stream — there is no cross-cell batching. But litestream only
writes when the DB changed, and it batches within a sync interval. So per-cell
PUT volume is `min(write rate, 1/sync interval)`.

S3 Standard PUT $5/M, GET $0.40/M; R2 Class A $4.50/M, Class B $0.36/M.

Write-cadence costs are **derived** (PUT rate × S3 price), not measured; the
measured inputs behind them are §6's idle-ops (0/cell recurring) and the observed
`sync-interval: 1s` default.

| write cadence                             | PUTs / cell / month | S3 cost / cell / month |
| ----------------------------------------- | ------------------- | ---------------------- |
| continuous (10 s sync cap)                | 259,200             | **$1.30**              |
| every 30 s                                | 86,400              | $0.43                  |
| every 60 s                                | 43,200              | $0.22                  |
| every 5 min                               | 8,640               | $0.043                 |
| hourly                                    | 720                 | $0.0036                |
| ~100 writes/day (typical agent turn rate) | ~3,000              | **$0.015**             |

Add **1.5× typ / 2× max** for compaction (level rewrites are additional PUTs).

| parameter                                     | min      | typ      | max      | unit   | measured when    | conditions                                                                                               |
| --------------------------------------------- | -------- | -------- | -------- | ------ | ---------------- | -------------------------------------------------------------------------------------------------------- |
| **Idle bucket ops / cell / hour** (recurring) | **0**    | **0**    | **0**    | ops    | 2026-07-24 05:24 | **MEASURED ~0**: LTX PUTs did NOT scale with window (11 at both 120 s and 240 s), so the per-cell idle residual is a one-time activation-settling tail, not recurring. Steady-state idle cell → 0 bucket ops ✓ |
| **Idle node-lease PUTs / hour** (per NODE)    | —        | **900**  | —        | ops    | 2026-07-24 05:24 | **MEASURED**: 60 PUTs / 240 s at TTL 10 s = renew every ttl/3; **constant in cell count** (30/120 s at both N=10 and N=50). Per-node, not per-cell — TTL 30 s → 300/hr |
| LTX PUT cost / active cell                    | 0.0002   | **0.02** | **2.00** | USD/mo |                  | min = a few writes/day; typ = ~100 syncs/day agent; max = continuous writes at 10 s cadence + compaction. celld currently ships `sync-interval: 1s` (a knob, not yet tuned per §6 policy) |
| GET cost / activation                         | 0.000005 | 0.00001  | 0.00002  | USD    |                  | ~12 objects (not itemised this pass; activation GET count not isolated)                                  |
| Bucket ops / compute cost ratio, 200-cell box | 0.02     | 0.5      | **50**   | ×      |                  | at min/typ/max write cadence against an $8 box                                                           |

### The number worth remembering

**At roughly a 5-minute write cadence, bucket operations equal the cost of the
box.** Below that, compute dominates; above it, the bucket does — up to ~50× the
box cost for a fleet of continuously-writing cells.

### Two consequences

1. **Sync cadence is a cost/durability knob, not just a latency one.** 10 s → 60
   s cuts PUT spend 6× and raises RPO to 60 s. It belongs next to `linger` as a
   documented policy.
2. **flush-on-stash is now a cost decision too.** Every `stash()` becomes a PUT,
   so a tight-loop stasher is a cost bomb — reinforcing the async opt-out
   recommended in [[durable-execution-fibers]] on latency grounds alone.

### It does not break the cost thesis — and the reason is structural

**Our write cost is bounded; DO's is not.** Litestream batches into one object
per sync interval, so per-cell PUT spend caps at ~$2/month no matter how hard
the cell writes. DO meters **rows written** at $1/M (after 50M/month), which
grows linearly and without limit.

| workload, 200 resident cells         | ours (box + bucket) | DO (duration + rows) | ratio     |
| ------------------------------------ | ------------------- | -------------------- | --------- |
| resident, quiet (blocked on LLM I/O) | $8 + ~$0            | $830                 | **~100×** |
| ~100 writes/day each                 | $8 + $3             | $830 + ~$0           | ~75×      |
| 1 row/s each                         | $8 + $260           | $830 + $468          | **~4.8×** |
| 10 rows/s each                       | $8 + $260           | $830 + $5,130        | ~22×      |

⇒ The advantage is **workload-dependent across a ~25× spread**, and the
narrowest case is moderate-write (~5×), not the extremes. Every ratio previously
published in [[do-cost-crossover]] came from the residency-dominated case and
should carry that condition.

## 7. Throughput and request latency

ry, 2026-07-23: a single node serving a single isolate should be in Deno/Bun
territory — order 100k RPS — and tail latency bounded around 10 ms. This matters
less operationally than it does for **credibility**: people benchmark a runtime
to judge whether it is written competently, and a bad number here poisons
everything else regardless of how good the durability story is.

**Absolute RPS is meaningless without hardware**, and gets quoted out of context
forever. So the primary spec is _relative to the reference runtimes measured on
the same box in the same session_, with the absolute figure reported alongside
as a footnote.

### Request path being measured

Warm request, cell owned and resident: HTTP parse → owner lookup (in-memory
hint) → dispatch into the isolate → handler → response. **Zero bucket
operations** (verified, G2.1). A cell is single-threaded by contract, so
per-cell throughput is bounded by one core; per-node throughput scales across
cores with independent cells. The single-threaded contract is **measured, not
assumed**: 300 concurrent requests (60-way) against one counter cell doing a
read-modify-write left `n == request count` with zero lost updates — the mpsc-
serialized JS thread provides DO's input gate by construction (road-crib,
2026-07-23).

| parameter                                      | min  | typ                  | max    | unit  | measured when    | conditions                                                 |
| ---------------------------------------------- | ---- | -------------------- | ------ | ----- | ---------------- | ---------------------------------------------------------- |
| **Single cell RPS, trivial handler**           | 20k  | **60k**              | 150k   | req/s | 2026-07-24 04:06 | **★ MUST FIX — MEASURED 12.2k through a DO cell**, far below typ. Warm hello (worker tier, no DO) hits 54.5k; the DO path is ~4.5× slower and it is the path the product uses |
| **…as a fraction of Deno on the same box**     | 0.5× | **0.8×**             | 1.0×   | —     | 2026-07-24 04:06 | **MEASURED 0.37× (hello) / 0.08× (through DO)** vs Deno 147k. This is the published number and it currently misses |
| …as a fraction of Bun on the same box          | 0.4× | 0.7×                 | 1.0×   | —     | 2026-07-24 04:06 | **MEASURED 0.42× (hello)** vs Bun 131k                     |
| Single cell RPS, handler doing one SQLite read | 10k  | 30k                  | 80k    | req/s | 2026-07-24 04:06 | **MEASURED 10.3k** through a DO cell (cellread), WAL, page cache warm |
| Per-node RPS, N independent cells              | —    | ~cores × single-cell | —      | req/s |                  | should scale near-linearly to core count — not measured    |
| Dispatch overhead (Rust→V8→Rust, no handler)   | 1    | **5**                | 20     | µs    | 2026-07-24 04:11 | **MEASURED 0.154 µs** trivial / 0.328 µs JSON — well under the floor; dispatch is NOT the constraint (the mpsc hop is) |
| p50 request latency                            | 20   | **50**               | 200    | µs    | 2026-07-24 04:06 | **MEASURED 420 µs** (hello) / **1.14 ms** (through DO) at ~50% of max throughput |
| p99                                            | 0.2  | **1**                | 3      | ms    | 2026-07-24 04:06 | **MEASURED 1.5 ms** (hello) / **7.0 ms** (through DO)      |
| **p99.9**                                      | 1    | **5**                | **10** | ms    | 2026-07-24 04:06 | **MEASURED 3.5 ms** (hello) / **16.6 ms** (through DO — over ry's bound); GC + channel hop |
| max observed                                   | —    | —                    | 50     | ms    | 2026-07-24 04:06 | **MEASURED 9.7 ms** (hello) / 33 ms (through DO)           |
| SQLite writes/s per cell                       | 100  | 1000                 | 10000  | /s    |                  | local NVMe, WAL mode — not isolated this pass               |
| LTX replication cadence                        | —    | 10                   | —      | s     |                  | celld ships `sync-interval: 1s` (see §6 MUST FIX)          |
| Concurrent activations per node                | 10   | 50                   | 200    | /s    | 2026-07-24 04:50 | **MEASURED ~70/s** (50 new cells in 0.70 s), above typ     |

### Why the tail is the hard number

Throughput is mostly a function of not doing anything stupid on the request
path. **The tail is where a per-cell-isolate design could genuinely lose**: V8
young-generation scavenges are sub-millisecond, but a major GC in a cell holding
real agent state can run to tens of milliseconds, and it blocks that cell's
single thread. With many resident cells, GC pauses are uncorrelated across cells
— which is good for aggregate p99 and bad for any individual cell's worst case.

⇒ **Report per-cell tail latency, not fleet-aggregate.** Aggregate percentiles
across thousands of independent isolates would hide exactly the pause that hurts
a user. This is a measurement-methodology commitment, not just a target.

### Memory is the third published axis — and it is ours to win

deno.com publishes hello-world **RPS, p99 latency, and peak memory**. The third
is the one where a per-cell-isolate design has something nobody else does.

**Remeasured on the clean box, 2026-07-24 04:01** (bombardier, 50 conns, 15 s,
loopback), alongside deno.com's published figures. Reproduces the 2026-07-23
session closely:

| runtime    | RPS (here) | RPS (deno.com) | p50    | p99     | idle RSS | **peak RSS** | deno.com peak |
| ---------- | ---------- | -------------- | ------ | ------- | -------- | ------------ | ------------- |
| Deno 2.9.4 | 147,232    | 85,600         | 300 µs | 1.28 ms | 47.7 MB  | **60.2 MB**  | 62 MB         |
| Bun 1.3.14 | 131,161    | 81,900         | 338 µs | 1.36 ms | 36.7 MB  | **45.9 MB**  | 41 MB         |
| Node 22.23 | 82,039     | 56,300         | 519 µs | 1.51 ms | 47.5 MB  | **83.2 MB**  | 108 MB        |

**Peak RSS reproduces deno.com closely** (Deno 60 vs 62, Bun 46 vs 41), which
validates the memory methodology. **RPS does not** — ours run ~1.7× high because
the load generator shares the box and traffic never leaves loopback. So RPS must
be quoted as a _ratio measured in the same session_, never as an absolute; the
memory column is directly comparable.

### celld targets

| parameter                                     | min  | typ      | max    | unit | measured when    | conditions                                                                                                                                                 |
| --------------------------------------------- | ---- | -------- | ------ | ---- | ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Dispatch floor, Rust→V8→Rust                  | —    | **0.14** | —      | µs   | 2026-07-24 04:11 | **MEASURED**: 154 ns trivial, 328 ns with a JSON round-trip. **1.4% of the budget for 100k RPS**, so dispatch is not the constraint — the mpsc hop is       |
| Single-cell RPS vs Deno, same box             | 0.5× | **0.8×** | 1.0×   | —    | 2026-07-24 04:06 | **★ MUST FIX**: hello 0.37×, **through a DO cell 0.08×** — the publishable number and it currently misses                                                  |
| Idle RSS, celld serving 1 cell                | 30   | **50**   | 80     | MB   | 2026-07-24 04:06 | **MEASURED 39 MB** — between Bun and Deno, as targeted                                                                                                     |
| Peak RSS, 1 cell under hello-world load       | 40   | **60**   | 90     | MB   | 2026-07-24 04:06 | **MEASURED 60 MB** — vs Deno 60 / Bun 46 measured here                                                                                                     |
| **Marginal RSS per additional resident cell** | —    | **1.24** | —      | MB   | 2026-07-24 04:13 | bare V8 is 1.24 MB, but the **real runtime marginal is 3.32 MB/cell** (§2: +litestream +per-cell thread). Still the axis no single-process runtime has     |
| p99 latency, single cell                      | 0.5  | **1.5**  | 3      | ms   | 2026-07-24 04:06 | **MEASURED 1.5 ms** (hello) / 7.0 ms (through DO) vs Deno 1.28 / Bun 1.36 here                                                                             |
| p99.9                                         | 1    | **5**    | **10** | ms   | 2026-07-24 04:06 | **MEASURED 3.5 ms** (hello) / 16.6 ms (through DO — over bound); GC + channel hop                                                                          |

### The claim worth building toward

At one cell, look like Deno on all three axes — that is the entry ticket to
being taken seriously. At a hundred cells, **base + 124 MB in one process**,
which is a comparison the other runtimes cannot enter at all: they would need a
hundred processes and a hundred × ~45 MB.

**Hello-world parity buys credibility; the marginal-cell number is the actual
product.** Publish both, in that order.

## 9. Control-plane characteristics

**Measured 2026-07-24 05:26**: over 60 s idle, celld's **only** established
outbound connections are to the bucket (`:9500`, 24/24 samples); it listens only
on its own ingress (`:8080`). **celld's source contains no control-plane calls
at all** — its only outbound HTTP is to the S3 endpoint and to peer nodes for
cross-node DO dispatch. So the node→CP rows are **0 by architecture, not by
tuning**: there is no CP client to generate idle traffic.

| parameter                          | min        | typ                     | max                    | unit   | measured when    | conditions                                                                           |
| ---------------------------------- | ---------- | ----------------------- | ---------------------- | ------ | ---------------- | ------------------------------------------------------------------------------------ |
| Node→CP bytes/hour, idle           | 2          | **6**                   | 50                     | KB     | 2026-07-24 05:26 | **MEASURED 0** — celld has no CP connection; only bucket + peer traffic exist        |
| Node→CP requests/day, idle         | 1          | 1                       | 1,440                  | count  | 2026-07-24 05:26 | **MEASURED 0** — no CP client in celld; the bucket is the deploy channel             |
| Node telemetry required by console | **0**      | **0**                   | 0                      | fields | 2026-07-24 05:26 | **MEASURED 0**: console renders from the bucket ([[product-shape]]); confirmed no node→CP path |
| CP→bucket reads                    | —          | per page view           | —                      | —      |                  | must not scale with fleet size — CP not exercised this pass                          |
| Impact of CP unreachable: serving  | **0**      | **0**                   | 0                      | —      | 2026-07-24 05:26 | **MEASURED 0**: celld never contacts a CP, so an unreachable CP cannot affect serving |
| Impact of CP unreachable: deploys  | —          | degraded to CLI         | —                      | —      |                  | local shim → bucket path (p0h proved the wrangler→bucket deploy path, not retested here) |
| Impact of CP unreachable: alarms   | —          | 0 (celld fires its own) | late (serverless only) | —      | 2026-07-24 04:15 | celld self-polls alarms (`recv_timeout` 500 ms) — no CP dependency, verified in code + run |
| Deploy nudge → all nodes serving   | 1          | 10                      | 60                     | s      |                  | with nudge channel — nudge not implemented; deploys converge via bucket poll         |
| Same, poll-only backstop           | —          | 60                      | 300                    | s      |                  | the cost of losing the CP — not measured                                             |
| CP credential read of LTX data     | **denied** | **denied**              | denied                 | —      |                  | scoped vending; CP-4 — not exercised this pass                                       |

## 8. Notes

1. Predictions were made 2026-07-22 with zero running-celld inputs. **§§2–4, 6,
   7, 9 were remeasured 2026-07-24** against the real runtime on a clean box
   (`p0/REMEASURE-2026-07-24.md`); §5 stays derived from §2. Still unmeasured:
   cross-region latencies, the `curl|sh` install time, the drain-rate cliff (the
   writer can't outrun litestream), and the CP-side rows.
2. **Two ★ MUST FIX findings**: (a) DO-routed single-cell RPS is ~12k vs the 60k
   prediction — the tokio→mpsc→cell-thread hop, not V8 (dispatch floor 154 ns);
   (b) hibernation frees the cell thread but **barely reclaims RSS** (litestream
   retention), so the 10k-hibernated-cells/node target is RAM-bound, ~6k
   realistic on 8 GB, until the per-node litestream model tightens.
3. Where a measured value lands outside min–max, treat it as falsification:
   record it in [[test-cluster]], correct the named pages, and note the
   correction in `wiki/log.md`.

## Sources

Predictions derived from [[do-cost-crossover]], [[idle-economics]],
[[global-topology]], [[object-storage-cas]], [[durable-execution-fibers]],
DESIGN.md § Cold start, and ry's 30 MB density estimate (2026-07-22). Measured
inputs (2026-07-24) in [`../p0/REMEASURE-2026-07-24.md`](../p0/REMEASURE-2026-07-24.md);
earlier harness measurements in `p0/RESULTS.md`, `p0/P0C-FENCING.md`,
`p0/P0D-PROTOCOL.md`, `p0/RUNTIME-PERF.md`.
