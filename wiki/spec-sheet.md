# celld spec sheet (v1 — 2026-07-25)

**How to read this.** Every value carries an explicit status: **MEASURED**,
with its source pass — `p0/RESULTS.md` (2026-07-22/23, `lightrail-crane`),
`p0/REMEASURE-2026-07-24.md` (clean box `knight-spin`, real celld runtime), or
`p0/REMEASURE-2026-07-29.md` (clean box `vaporetto-surfing`, memory only) —
or **PREDICTED** (v0 predictions of 2026-07-22, written before any cluster
existed so measurement could contradict them). Where a prediction was
falsified, the row shows the measured truth and the section carries one
History note preserving the instructive original. A measured value landing
outside a predicted band is a design assumption being wrong; record it in
[[test-cluster]] and `wiki/log.md`, and correct the named pages.

Unless otherwise noted, conditions are: 8 GB / 2 vCPU box (Hetzner-class),
S3-compatible store in the same region, ~1 MB cell SQLite, trivial request
handler, lease TTL 30 s, single tenant. Measured passes ran against **local
MinIO** behind a counting proxy; real-S3 latencies will sit higher by the
store's RTT and tail.

---

## 1. Absolute maximum ratings

Exceeding these is a design violation, not a performance question.

| parameter            | limit          | note                                                                          |
| -------------------- | -------------- | ----------------------------------------------------------------------------- |
| Writers per cell     | **1**          | the invariant; MEASURED holding at 500-way contention, 0 violations (§4)      |
| Buckets per cell     | **1**          | durability domain = bucket = region ([[global-topology]])                     |
| Regions per cell     | **1**          | cell homed to its bucket; cross-bucket acquisition forbidden                  |
| Bucket CAS support   | **required**   | If-Match / If-None-Match; no CAS ⇒ unsupported store ([[object-storage-cas]]) |
| Max nodes per bucket | ~10³           | node-lease listing is O(N); untested above this                               |
| Clock skew tolerated | bounded by TTL | correctness rests on fencing epochs, never wall-clock                         |

## 2. Memory characteristics — **the load-bearing section**

| parameter                       | value                       | status                                                                     |
| ------------------------------- | --------------------------- | -------------------------------------------------------------------------- |
| Resident cell RSS, marginal     | **3.7 MB** (4.2 MB peak)    | MEASURED (REMEASURE-2026-07-29 §1): celld 2.71 + litestream 1.06 settled, 1.49 at a replication peak; linear to 1,000 cells; one OS thread/cell; disk 149 KB/cell |
| Bare V8 isolate, marginal       | 1.19 MB                     | MEASURED (REMEASURE-2026-07-29 §2, v8 150, empty heap; 1.24 MB at v8 130 with 100 KB retained, RESULTS G0.4): 2 threads for 1,000 isolates — 44% of a cell, the cheapest part of it |
| Per-isolate prelude, marginal   | 0.30 MB                     | MEASURED (REMEASURE-2026-07-29 §2): the eight eager Web-API scripts, re-run per cell. A V8 snapshot recovers only 0.07 of it (§2b); **deferring them recovers 0.29 — 96%** (§2c), at 12 KB for sixteen lazy accessors. Upper bound: a worker that touches them at module scope pays anyway |
| Open file descriptors           | **~7 per resident cell**    | MEASURED (REMEASURE-2026-07-29 §3): SQLite db/wal/shm + replication. Provision `LimitNOFILE` ≥ 8 × intended residents (8,000 for 1,000 cells); celld raises the soft limit to the hard ceiling at startup and warns below that |
| Hibernated cell RSS             | **~3.58 MB**                | MEASURED (REMEASURE §2): hibernation frees threads, not RAM, under litestream-per-node (retention + allocator hold-back) |
| Hibernated cell disk            | ~151 KB trivial; = its SQLite | MEASURED (REMEASURE §2); grows with user data                             |
| celld base process RSS          | ~40 MB celld + ~37 MB litestream | MEASURED (REMEASURE §2, base 77 MB total)                             |
| Usable fraction of box RAM      | 60–85 %                     | PREDICTED (remainder: OS, page cache, base processes)                      |
| **Resident cells / 8 GB box**   | **~1,620** (trivial cells)  | derived from MEASURED marginal at 6 GB usable; app state subtracts directly (a 30 MB cell ⇒ ~190/box) |
| **Landing cost-model cap / 8 GB node** | **1,000 resident cells** | CONSERVATIVE MODEL (2026-07-28, was 500): the top of the MEASURED linear range; ~3.7 GB used (4.2 GB at a replication peak), the rest left for churn, activation, application heaps, file cache, base processes, and the CPU cost of 1,000 threads. The extrapolated ~1,620 is not monetized |
| Hibernated cells / node         | **~6,000** on 8 GB, memory-bound | MEASURED (RESULTS G0.2): litestream ~1 MB/registered db                |

Density is bounded by **application state**, which the customer controls and
which is proportional to the value they get — not by runtime overhead, which
is pure waste (RESULTS G0.4 discussion). The measured 3.7 MB trivial-cell
marginal is a ceiling experiment, not a fleet-planning promise. The public
cost chart therefore uses 1,000 residents per 8 GB node — the largest fleet the
slope was measured at — and buys whole nodes in steps. It deliberately does not
monetize the ~1,620 the slope extrapolates to.

Of that 3.7 MB, **only 1.19 MB is the isolate** — isolate-per-cell is the
cheapest part of a cell, not the reason it costs what it does
(REMEASURE-2026-07-29 §2). What the rest is, and how little any of it can be
recovered, is [[cell-memory-optimization]].

**History.** v0 predicted resident typ 30 MB (⇒ 200/box) — measured 9× denser;
the 30 MB figure survives only as "a cell holding ~27 MB of app data".
Predicted hibernated RSS 0.5–2 KB "bookkeeping only" and 10k hibernated/node
"disk-bound" — both falsified 2026-07-24: litestream-per-node holds ~1 MB per
registered db, so the ceiling is ~6k and memory-bound until the replication
model changes. The 2026-07-24 resident marginal of 3.32 MB (celld 2.02 +
litestream 1.30) was superseded 2026-07-29: celld's own per-cell cost had grown
34% to 2.71 MB while litestream's fell to 1.06, and the earlier pass sampled
litestream at one moment rather than across a replication cycle.

## 3. Latency characteristics

| parameter                                    | value                          | status                                                                 |
| -------------------------------------------- | ------------------------------ | ---------------------------------------------------------------------- |
| Warm request (resident, owned, local)        | p50 **1.14 ms** / p99 7.0 ms   | MEASURED (REMEASURE §3, DO cell, 50% load; worker-tier hello p50 0.42 ms). Zero bucket ops |
| Wake from hibernation (NVMe present, owned)  | p50 **1.9 ms** / p99 68 ms     | MEASURED (REMEASURE §3). Bare isolate recreate 1.28 ms (RESULTS G0.6) is the floor without SQLite open |
| Cool activation, same region                 | p50 **18.9 ms** / p99 44.5 ms  | MEASURED (REMEASURE §3, local MinIO); real S3 adds RTT × ~3 sequential ops |
| Cold activation (disk wiped, LTX restore)    | p50 **57.3 ms** / p99 86.7 ms  | MEASURED (REMEASURE §3, local MinIO)                                   |
| Cool activation, cross-region (Tokyo→us-west)| 250–800 ms                     | PREDICTED — single-box sessions so far                                 |
| Bucket CAS PUT, same region (real S3)        | 15–100 ms                      | PREDICTED; local-MinIO acquire measured in §4                          |
| `stash()` flush-on-write                     | = one CAS PUT                  | PREDICTED                                                              |
| `stash()` async (default opt-out)            | 0.05–1 ms                      | PREDICTED (local SQLite write only)                                    |
| Cross-region proxy hop                       | ~230 ms (eu→tokyo)             | PREDICTED; add to the request                                          |
| Alarm precision, tier-2 (owner up)           | ms-class + restore             | PREDICTED until the REMEASURE alarm-precision row exists ([[alarms]])  |
| Alarm precision, tier-3 (waker)              | ≤ tick (60 s default) + activation | PREDICTED ([[alarms]]); fire-late is legal, fire-early is not      |
| Node join → serving (`curl \| sh`)           | 20–60 s                        | PREDICTED — installer path not yet exercised                           |

## 4. Durability and availability characteristics

| parameter                                        | value                                      | status                                                                 |
| ------------------------------------------------ | ------------------------------------------ | ---------------------------------------------------------------------- |
| **Failover: node death → cell served elsewhere** | lease TTL + restore, **TTL-dominated**     | restore MEASURED ≤ 0.72 s at 62 MB ⇒ the failover number is a policy choice, not a physical limit ([[durable-objects-reliability]]) |
| Restore time vs size                             | 0.06 s @ 8 KB → **0.72 s @ 62 MB**         | MEASURED (REMEASURE §4 restore-curve), integrity ok throughout         |
| Ownership acquire (1 GET + 1 conditional PUT)    | p50 **4.08 ms** / p99 7.17 / max 30.3      | MEASURED (REMEASURE §4, local MinIO); ~50 ms expected on real S3 (PREDICTED) |
| Contended CAS throughput                         | **703/s** at 500-way                       | MEASURED (REMEASURE §4, 2 vCPU vs MinIO)                               |
| Exactly-one-writer under contention              | **holds** — 5,000 attempts, 0 violations   | MEASURED: one winner per epoch, epochs strictly monotonic              |
| Zombie leakage past an epoch fence               | **0**                                      | MEASURED (REMEASURE §4): dead-epoch writes orphaned, integrity ok      |
| Split-brain **without** fencing                  | silent loss, `integrity_check` ok          | MEASURED — the failure mode fencing exists to prevent                  |
| Self-fence on bucket partition                   | halted at **4.80 s** with TTL 5 s          | MEASURED (real celld, bucket severed); overshoot bounded by renew interval |
| **RPO, hard kill, sustained writes**             | **0 rows lost** to 747 rows/s              | MEASURED across sync 1/2/10 s; litestream drains the WAL continuously  |
| RPO, burst shorter than one sync cycle           | burst lost (all-or-nothing)                | MEASURED: replication never started rather than falling behind; integrity ok |
| Drain-rate ceiling (where RPO goes non-zero)     | **NOT BRACKETED**                          | sqlite3-CLI writer caps at ~1.3 MB/s, below litestream's drain         |
| RPO, flush-on-stash                              | 0                                          | contract ([[durable-execution-fibers]])                                |
| Data loss, graceful shutdown                     | 0                                          | final sync + lease release                                             |
| Data loss, SIGKILL + async stash                 | ≤ RPO                                      | the honest cost of the fast path                                       |
| Committed-write loss, any scenario               | **0**                                      | if measurement ever shows otherwise, stop and fix before anything else |
| **Alarm durability**                             | = fleet RPO (~1–1.5 s replication lag)     | **declared divergence from DO**: DO gates `setAlarm` behind the output gate; we make it durable within replication lag ([[alarms]] decision 7) |
| Control plane unavailable                        | 0 impact on serving; deploys degrade to CLI| hard requirement ([[deployments]]); see §9                             |

**History.** An earlier unstable-box run read restore as tracking LTX chain
shape, not size (62 MB in 1.35 s while an 8 KB db took 2.43 s); the clean-box
remeasure is monotonic in size and strictly faster. Earlier CAS acquire was
p50 6.0 / p99 14.8 ms — same shape, slower box.

## 5. Cost characteristics (derived from §2 — hence the sensitivity)

| parameter                          | value                                       | status                                                                 |
| ---------------------------------- | ------------------------------------------- | ---------------------------------------------------------------------- |
| $ / resident cell / month          | **~$0.027** trivial; ~$0.25 at 30 MB/cell   | derived from MEASURED density ($48 box, ~1,800 / ~190 cells)           |
| $ / hibernated cell / month        | **~$0.008** RAM share + bucket bytes        | derived from MEASURED ~6k/8 GB ceiling                                 |
| $ / million activations            | $5–20                                       | PREDICTED; op shape 1 CAS PUT + ~12 GETs                               |
| Waker cost                         | **$0.22/fleet-mo** (60 s-tick LIST) + ~$0.017/node-mo (waker-lease GETs) | $ PREDICTED from S3 list prices; op shape MEASURED O(due), zero wake-prefix ops on alarmless fleets ([[alarms]]) |
| DO equivalent, resident cell       | **$4.15/mo**                                | external list pricing: 331,776 GB-s × $12.50/M ([[do-cost-crossover]]) |

The waker is **per-fleet, in-engine, and advisory** — every fleet runs it,
because orphaned alarms after node death or a deploy need it, not just
scale-to-zero fleets ([[alarms]]).

**History.** v0 priced a hibernated cell at ~$0.0001 "bucket storage
dominated" — falsified with the 3.58 MB hibernated RSS (§2): hibernated cells
cost RAM until the replication model changes. The waker was once priced as
"serverless only"; wrong — it covers unowned alarms on every fleet.

### Density sensitivity — why this section is the whole argument

Box basis: **$48/mo** for 8 GB in us-east (DigitalOcean basic 4 vCPU / 8 GB
list; Vultr $40, Lightsail $44, GCP $49). Hetzner CX32 in the EU is ~$8 for the
same RAM and divides every $/cell figure below by 6 — quote the host with the
number.

| per-cell footprint               | cells / 8 GB box | $/cell/mo   | ratio vs DO (24/7) |
| -------------------------------- | ---------------- | ----------- | ------------------ |
| **3.32 MB (measured, trivial)**  | **~1,800**       | **$0.027**  | **~155×**          |
| ~30 MB (~27 MB app state)        | ~190             | $0.25       | ~16×               |
| 100 MB (worst case)              | ~60              | $0.80       | ~5×                |

**Even the worst case wins by ~5×** on us-east list pricing, and DO's $4.15 is
duration only (requests, rows and storage add to their side). The cost thesis
in [[do-cost-crossover]] is not fragile to density — density changes whether
the headline is 5× or 155×, not whether there is one. What density _does_ control
is how many boxes a customer buys, and therefore what any
infrastructure-proportional price could ever collect ([[pricing]]).

Note the published "~9×" figure is a _different, deliberately conservative
scenario_ (100 cells at 8 h/day residency on a box priced for them, 30 MB
each) and is not this table's 24/7 full-utilisation ratio. Both are honest;
keep the conditions attached whenever either is quoted.

## 6. Bucket operation characteristics

ry: "we haven't yet priced in the S3 costs." Activations, node leases and the
waker were priced ([[idle-economics]]); steady-state LTX replication is the
largest bucket line item for an **active** fleet, priced below.

| parameter                        | value                                        | status                                                                  |
| -------------------------------- | -------------------------------------------- | ----------------------------------------------------------------------- |
| **Idle bucket ops / cell**       | **0**                                        | MEASURED (RESULTS G0.1 quiet config; REMEASURE §6 two-window control: LTX PUTs are a one-time settling tail, not recurring) |
| Node-lease PUTs                  | constant in N (renew every ttl/3, per node)  | MEASURED (REMEASURE §6): idle coordination cost does not scale with cell count |
| Fleet idle floor with pending alarms | O(1)/fleet/tick (waker LIST) + 1 lease GET/node/tick | design invariant ([[alarms]]): no cost term scales with cells × time |
| LTX PUT cost / active cell       | $0.0002–**$2.00**/mo (cadence-dependent)     | PREDICTED, list-price arithmetic below                                  |
| GET cost / activation            | ~$0.00001 (~12 objects)                      | PREDICTED                                                               |

**History.** Stock litestream defaults produce **540 idle ops/DB/hour** from
three global timers (compaction levels, L0 retention, snapshot) — the original
"0 idle ops" prediction failed until all three were quieted by configuration
(RESULTS G0.1). celld ships the quiet config; CI asserts `idle bucket ops ==
0`, because a future litestream default could silently reintroduce a
five-figure monthly bill.

The governing mechanic: LTX is **per-database**, so every writing cell
produces its own object stream — no cross-cell batching. litestream only
writes when the DB changed, batched within a sync interval, so per-cell PUT
volume is `min(write rate, 1/sync interval)`.

S3 Standard PUT $5/M, GET $0.40/M; R2 Class A $4.50/M, Class B $0.36/M.

| write cadence                             | PUTs / cell / month | S3 cost / cell / month |
| ----------------------------------------- | ------------------- | ---------------------- |
| continuous (10 s sync cap)                | 259,200             | **$1.30**              |
| every 60 s                                | 43,200              | $0.22                  |
| every 5 min                               | 8,640               | $0.043                 |
| hourly                                    | 720                 | $0.0036                |
| ~100 writes/day (typical agent turn rate) | ~3,000              | **$0.015**             |

Add **1.5× typ / 2× max** for compaction (level rewrites are additional PUTs).

### The number worth remembering

**At roughly a 5-minute write cadence, bucket operations equal the cost of the
box.** Below that, compute dominates; above it, the bucket does — up to ~50×
the box cost for a fleet of continuously-writing cells.

### Two consequences

1. **Sync cadence is a cost/durability knob, not just a latency one.** 10 s →
   60 s cuts PUT spend 6× and raises RPO to 60 s. It belongs next to `linger`
   as a documented policy.
2. **flush-on-stash is a cost decision too.** Every `stash()` becomes a PUT,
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
narrowest case is moderate-write (~5×), not the extremes. Every ratio in
[[do-cost-crossover]] carries the "residency-dominated, low write rate"
condition.

## 7. Throughput and request latency

> **Live results + the durable reference: [[http-performance]]** — the mental
> model, the measured levers (in-isolate DO dispatch landed 2026-07-24 at
> 3.7–4.4× on the DO path), the five-number methodology (RPS **and**
> p50/p99/max **and** idle/peak RSS), and the recurring learnings. This
> section carries the spec values; that page is the current state.

ry, 2026-07-23: this matters less operationally than for **credibility** —
people benchmark a runtime to judge whether it is written competently, and a
bad number here poisons everything else. **Absolute RPS is meaningless without
hardware**, so the primary spec is _relative to reference runtimes measured on
the same box in the same session_.

Reference anchors (REMEASURE §7, bombardier, loopback, same box/session):
Deno 2.9.4 **147k** RPS / p99 1.28 ms, Bun 1.3.14 131k, Node 22.23 82k.

| parameter                                | value                              | status                                                                  |
| ---------------------------------------- | ---------------------------------- | ----------------------------------------------------------------------- |
| Worker-tier RPS (hello, no DO)           | **54.5k**; 0.37× Deno same box     | MEASURED (REMEASURE §7)                                                 |
| **DO-path RPS (the product path)**       | **12.2k** (cellbench) at REMEASURE; 12.2–32.7k with in-isolate dispatch | MEASURED; see [[http-performance]] for the current number |
| DO + 1 SQLite read                       | 10.3k                              | MEASURED (REMEASURE §7)                                                 |
| Dispatch floor (Rust→V8→Rust)            | **154 ns** (328 ns JSON round-trip)| MEASURED — dispatch is not the constraint; the channel hop + serialization is |
| p50 / p99, DO path, 50% load             | 1.14 ms / 7.04 ms                  | MEASURED (REMEASURE §7 tail table)                                      |
| p99.9, DO path                           | **16.6 ms**                        | MEASURED — exceeds ry's 10 ms bound (see History)                       |
| Idle RSS, celld serving 1 cell           | ~40 MB                             | MEASURED — between Bun (37) and Deno (48) same-session anchors          |
| Peak RSS, 1 cell under load              | ~60–65 MB                          | MEASURED — between Bun (46) and Deno (60), as targeted                  |
| Marginal RSS / additional resident cell  | **3.32 MB** (bare-V8 floor 1.24)   | MEASURED (§2) — the axis no single-process runtime has                  |
| Per-node RPS, N independent cells        | ~cores × single-cell               | PREDICTED — near-linear scaling to core count                           |
| SQLite writes/s per cell                 | 100–10,000                         | PREDICTED (local NVMe, WAL)                                             |
| Concurrent activations per node          | 10–200 /s                          | PREDICTED — bounded by bucket GET concurrency                           |

The single-threaded contract is **measured, not assumed**: 300 concurrent
requests (60-way) against one counter cell doing read-modify-write left
`n == request count` with zero lost updates — the mpsc-serialized JS thread
provides DO's input gate by construction (road-crib, 2026-07-23).

**History.** v0 predicted single-cell 60k RPS typ / 0.8× Deno. The hello path
measured 0.37× and the DO path — the one the product actually uses — measured
**12.2k**, flagged ★ MUST FIX in REMEASURE; in-isolate DO dispatch (3.7–4.4×
on that path) is the response, tracked in [[http-performance]]. The measured
DO-path p99.9 (16.6 ms) also exceeds the predicted 10 ms bound. Publish the
DO-path number, never the hello number (the landing page's 90k figure is the
non-DO path — a known correction item).

### Why the tail is the hard number

Throughput is mostly a function of not doing anything stupid on the request
path. **The tail is where a per-cell-isolate design could genuinely lose**:
V8 scavenges are sub-millisecond, but a major GC in a cell holding real agent
state can run to tens of milliseconds, and it blocks that cell's single
thread. GC pauses are uncorrelated across cells — good for aggregate p99, bad
for any individual cell's worst case.

⇒ **Report per-cell tail latency, not fleet-aggregate.** Aggregate percentiles
across thousands of isolates would hide exactly the pause that hurts a user.
A measurement-methodology commitment, not just a target.

### The claim worth building toward

At one cell, look like Deno on all three published axes (RPS, p99, peak
memory) — the entry ticket to being taken seriously. At a hundred cells,
**base + ~330 MB in one process** — a comparison the other runtimes cannot
enter: they would need a hundred processes at ~45 MB each. **Hello-world
parity buys credibility; the marginal-cell number is the actual product.**
Publish both, in that order — and the DO-path RPS gap must close first.

## 9. Control-plane characteristics

The CP was not exercised in either measurement pass; rows are PREDICTED
except where marked.

| parameter                          | value                   | status                                                                   |
| ---------------------------------- | ----------------------- | ------------------------------------------------------------------------ |
| Node→CP bytes/hour, idle           | 2–50 KB                 | PREDICTED (30 s keepalive, no deploys, no console open)                  |
| Node→CP requests/day, idle         | 1 (persistent) – 1,440 (60 s poll fallback) | PREDICTED                                            |
| Node telemetry required by console | **0 fields**            | design requirement — console renders from the bucket ([[product-shape]]); any non-zero value is a finding |
| CP→bucket reads                    | per page view           | must not scale with fleet size                                           |
| Impact of CP unreachable: serving  | **0**                   | hard requirement; CMCP-outage process tests exercise it (log.md 2026-07-25) |
| Impact of CP unreachable: deploys  | degraded to CLI         | local shim → bucket path                                                 |
| Impact of CP unreachable: alarms   | **0 — unconditional**   | the waker is in-engine and bucket-only; CMCP has no role in alarm delivery ([[alarms]]) |
| Deploy nudge → all nodes serving   | 1–60 s                  | PREDICTED (with nudge channel; 60–300 s poll-only backstop)              |
| CP credential read of LTX data     | **denied**              | scoped vending; CP-4                                                     |

## 8. Notes

1. Falsification protocol stands: a measured value outside its predicted band
   is recorded in [[test-cluster]] and `wiki/log.md`, and the named pages are
   corrected — this page keeps one History note per section, not layered
   annotations.
2. Installer consequence of measurement (RESULTS): non-root FD limits
   (1024 soft / 4096 hard) cap a process at ~600 databases at ~6.8 FDs/DB —
   **root + systemd `LimitNOFILE` is mandatory**, not optional.
3. Not yet measured: cross-region latencies, CP idle traffic, node join →
   serving, the RPO drain-rate ceiling, alarm-precision distributions, and
   real-S3 (non-MinIO) CAS/activation latencies.

## Sources

Measured: `p0/RESULTS.md` (2026-07-22/23), `p0/REMEASURE-2026-07-24.md`,
[[http-performance]], [[alarms]] (waker op shape + durability divergence).
Predictions (v0, 2026-07-22) derived from [[do-cost-crossover]],
[[idle-economics]], [[global-topology]], [[object-storage-cas]],
[[durable-execution-fibers]], DESIGN.md § Cold start, and ry's 30 MB density
estimate. DO tariff: `raw/2026-06-19-cloudflare-do-pricing.md`.
