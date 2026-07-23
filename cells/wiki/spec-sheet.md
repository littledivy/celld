# celld spec sheet (predicted — v0, 2026-07-22)

**How to read this.** Every value below is **PREDICTED, not measured.** It is
written before the test cluster ([[test-cluster]]) deliberately, so that
measurement can contradict it — a value landing outside min–max is a design
assumption being wrong, not a number to quietly update. Each section names the
wiki pages that must be rewritten if it does.

Unless otherwise noted, test conditions are: 8 GB / 2 vCPU box (Hetzner-class),
R2 bucket in the same region, 1 MB cell SQLite, trivial request handler, lease
TTL 30 s, single tenant.

---

> **First measurements landed 2026-07-23** (`p0/RESULTS.md`). Two results so
> far: **litestream idle bucket ops per DB per hour — predicted 0, measured
> 242-540 (FAIL)**, which invalidates the idle-cost model until we own the LTX
> path; and non-root FD limits (1024 soft / 4096 hard) cap a process at ~600
> databases, making root + systemd `LimitNOFILE` mandatory.

## 1. Absolute maximum ratings

Exceeding these is a design violation, not a performance question.

| parameter            | limit          | note                                                                          |
| -------------------- | -------------- | ----------------------------------------------------------------------------- |
| Writers per cell     | **1**          | the invariant; violating it is a correctness bug ([[regional-pinning]])       |
| Buckets per cell     | **1**          | durability domain = bucket = region ([[global-topology]])                     |
| Regions per cell     | **1**          | cell homed to its bucket; cross-bucket acquisition forbidden                  |
| Bucket CAS support   | **required**   | If-Match / If-None-Match; no CAS ⇒ unsupported store ([[object-storage-cas]]) |
| Max nodes per bucket | ~10³           | node-lease listing is O(N); untested above this                               |
| Clock skew tolerated | bounded by TTL | correctness rests on fencing epochs, never wall-clock                         |

## 2. Memory characteristics — **the load-bearing section**

| parameter                     | min    | typ     | max      | unit  | conditions                                                                                                                            |
| ----------------------------- | ------ | ------- | -------- | ----- | ------------------------------------------------------------------------------------------------------------------------------------- |
| Resident cell RSS             | 3      | **30**  | 100      | MB    | min = post-optimisation target (ry: "possibly 10× less"); typ = ry's estimate 2026-07-22; max = agent holding large in-memory history |
| Hibernated cell RSS           | 0.5    | 2       | 10       | KB    | bookkeeping only: id, owner, next alarm                                                                                               |
| Hibernated cell disk          | 0.1    | 1       | —        | MB    | = its SQLite; unbounded by user data                                                                                                  |
| celld base process RSS        | 40     | 80      | 150      | MB    | Rust + V8 + startup snapshot                                                                                                          |
| Shared V8 snapshot            | 5      | 10      | 20       | MB    | amortised across all isolates in a process                                                                                            |
| Usable fraction of box RAM    | 60     | 75      | 85       | %     | remainder: OS, page cache, celld base                                                                                                 |
| **Resident cells / 8 GB box** | **60** | **200** | **2000** | cells | derived from resident RSS at 6 GB usable                                                                                              |
| Hibernated cells / node       | 5k     | **10k** | 50k      | cells | DESIGN.md target; disk-bound, not RAM-bound                                                                                           |

**If typ resident RSS measures materially above 30 MB**, rewrite
[[do-cost-crossover]], [[pricing]], [[market-size]] and [[global-topology]] —
every cost ratio and the entire pricing argument scale inversely with it.

## 3. Latency characteristics

| parameter                                         | min  | typ     | max | unit | conditions                                             |
| ------------------------------------------------- | ---- | ------- | --- | ---- | ------------------------------------------------------ |
| Warm request (resident, owned, local)             | 0.2  | 1       | 5   | ms   | in-process dispatch + SQLite read; **zero bucket ops** |
| Wake from hibernation (warm: NVMe present, owned) | 2    | **5**   | 20  | ms   | V8 context from snapshot + open DB                     |
| Cool activation, same region                      | 50   | **150** | 400 | ms   | CAS + LTX restore (~12 parallel GETs)                  |
| Cool activation, cross-region (Tokyo→us-west)     | 250  | **360** | 800 | ms   | 3 sequential ops at RTT+15 ms                          |
| Bucket CAS PUT, same region                       | 15   | 25      | 100 | ms   | p99 tail on object stores is real                      |
| `stash()` flush-on-write, same region             | 15   | 25      | 100 | ms   | = one CAS PUT                                          |
| `stash()` async (default opt-out)                 | 0.05 | 0.2     | 1   | ms   | local SQLite write only                                |
| Cross-region proxy hop                            | —    | 230     | —   | ms   | eu→tokyo; add to the request                           |
| Node join → serving (`curl \| sh`)                | 20   | 40      | 60  | s    | includes download + service start                      |

## 4. Durability and availability characteristics

| parameter                                        | min   | typ    | max   | unit   | conditions                                                                                                                    |
| ------------------------------------------------ | ----- | ------ | ----- | ------ | ----------------------------------------------------------------------------------------------------------------------------- |
| **Failover: node death → cell served elsewhere** | 30    | **32** | 60    | s      | bounded by lease TTL + restore; **the published answer to DO's "until placement recovers"** ([[durable-objects-reliability]]) |
| Self-fence on bucket partition                   | —     | ≤30    | 30    | s      | must stop accepting writes within TTL                                                                                         |
| RPO, async stash (default)                       | 0     | —      | 10    | s      | = LTX replication lag; DO's own cadence is 16 MB/10 s                                                                         |
| RPO, flush-on-stash                              | 0     | 0      | 0     | s      | the DO-compatible contract ([[durable-execution-fibers]])                                                                     |
| Data loss, graceful shutdown                     | 0     | 0      | 0     | —      | final sync + lease release                                                                                                    |
| Data loss, SIGKILL + async stash                 | 0     | —      | ≤RPO  | —      | the honest cost of the fast path                                                                                              |
| Committed-write loss, any scenario               | **0** | **0**  | **0** | —      | if measurement ever shows otherwise, stop and fix before anything else                                                        |
| Control plane unavailable                        | —     | **0**  | 0     | impact | serving unaffected; deploys degrade to CLI ([[deployments]])                                                                  |

## 5. Cost characteristics (derived from §2 — hence the sensitivity)

| parameter                    | min     | typ      | max   | unit   | conditions                                      |
| ---------------------------- | ------- | -------- | ----- | ------ | ----------------------------------------------- |
| $ / resident cell / month    | 0.004   | **0.04** | 0.13  | USD    | 8 GB box at $8, at min/typ/max density          |
| $ / hibernated cell / month  | 0.00002 | 0.0001   | 0.001 | USD    | bucket storage dominated                        |
| $ / million activations      | 5       | 10       | 20    | USD    | 1 CAS PUT + ~12 GETs                            |
| Waker cost                   | 0.2     | 0.22     | 0.3   | USD/mo | one LIST/min, flat, fleet-size independent      |
| DO equivalent, resident cell | —       | **4.15** | —     | USD/mo | 331,776 GB-s × $12.50/M ([[do-cost-crossover]]) |

### Density sensitivity — why this section is the whole argument

| resident RSS          | cells / 8 GB box | $/cell/mo | ratio vs DO (24/7) | consequence                                         |
| --------------------- | ---------------- | --------- | ------------------ | --------------------------------------------------- |
| 3 MB (optimised)      | ~2000            | $0.004    | **~1000×**         | cost argument is overwhelming; pricing anchor rises |
| **30 MB (predicted)** | **~200**         | **$0.04** | **~100×**          | current published claims hold with margin           |
| 100 MB (worst case)   | ~60              | $0.13     | ~30×               | still decisive, ~9× conservative claim survives     |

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

| write cadence                             | PUTs / cell / month | S3 cost / cell / month |
| ----------------------------------------- | ------------------- | ---------------------- |
| continuous (10 s sync cap)                | 259,200             | **$1.30**              |
| every 30 s                                | 86,400              | $0.43                  |
| every 60 s                                | 43,200              | $0.22                  |
| every 5 min                               | 8,640               | $0.043                 |
| hourly                                    | 720                 | $0.0036                |
| ~100 writes/day (typical agent turn rate) | ~3,000              | **$0.015**             |

Add **1.5× typ / 2× max** for compaction (level rewrites are additional PUTs).

| parameter                                     | min      | typ      | max      | unit   | conditions                                                                                               |
| --------------------------------------------- | -------- | -------- | -------- | ------ | -------------------------------------------------------------------------------------------------------- |
| LTX PUT cost / active cell                    | 0.0002   | **0.02** | **2.00** | USD/mo | min = a few writes/day; typ = ~100 syncs/day agent; max = continuous writes at 10 s cadence + compaction |
| GET cost / activation                         | 0.000005 | 0.00001  | 0.00002  | USD    | ~12 objects                                                                                              |
| Bucket ops / compute cost ratio, 200-cell box | 0.02     | 0.5      | **50**   | ×      | at min/typ/max write cadence against an $8 box                                                           |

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

## 7. Throughput characteristics

| parameter                       | min | typ  | max   | unit | conditions                                              |
| ------------------------------- | --- | ---- | ----- | ---- | ------------------------------------------------------- |
| Requests/s per cell             | —   | —    | —     | —    | single-threaded: bounded by handler duration, not by us |
| SQLite writes/s per cell        | 100 | 1000 | 10000 | /s   | local NVMe, WAL mode                                    |
| LTX replication cadence         | —   | 10   | —     | s    | or 16 MB, whichever first                               |
| Concurrent activations per node | 10  | 50   | 200   | /s   | bounded by bucket GET concurrency                       |

## 9. Control-plane characteristics

| parameter                          | min        | typ                   | max    | unit   | conditions                                                                           |
| ---------------------------------- | ---------- | --------------------- | ------ | ------ | ------------------------------------------------------------------------------------ |
| Node→CP bytes/hour, idle           | 2          | **6**                 | 50     | KB     | 30 s keepalive, no deploys, no console open                                          |
| Node→CP requests/day, idle         | 1          | 1                     | 1,440  | count  | 1 = persistent connection; 1,440 = 60 s polling fallback                             |
| Node telemetry required by console | **0**      | **0**                 | 0      | fields | console renders from the bucket ([[product-shape]]); any non-zero value is a finding |
| CP→bucket reads                    | —          | per page view         | —      | —      | must not scale with fleet size                                                       |
| Impact of CP unreachable: serving  | **0**      | **0**                 | 0      | —      | hard requirement                                                                     |
| Impact of CP unreachable: deploys  | —          | degraded to CLI       | —      | —      | local shim → bucket path                                                             |
| Impact of CP unreachable: alarms   | —          | 0 (self-hosted waker) | late   | —      | never lost                                                                           |
| Deploy nudge → all nodes serving   | 1          | 10                    | 60     | s      | with nudge channel                                                                   |
| Same, poll-only backstop           | —          | 60                    | 300    | s      | the cost of losing the CP                                                            |
| CP credential read of LTX data     | **denied** | **denied**            | denied | —      | scoped vending; CP-4                                                                 |

## 8. Notes

1. All values predicted 2026-07-22 with **zero** measured inputs from a running
   celld; the only measured facts in this wiki are external (DO pricing, npm,
   the incident record).
2. The single most valuable measurement is **§2 resident cell RSS** — it needs
   one box, not a cluster ([[test-cluster]] Phase 0).
3. Where a measured value lands outside min–max, treat it as falsification:
   record it in [[test-cluster]], correct the named pages, and note the
   correction in `wiki/log.md`.

## Sources

Predictions derived from [[do-cost-crossover]], [[idle-economics]],
[[global-topology]], [[object-storage-cas]], [[durable-execution-fibers]],
DESIGN.md § Cold start, and ry's 30 MB density estimate (2026-07-22). Nothing
here is measured.
