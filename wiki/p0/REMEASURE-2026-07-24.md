# Spec-sheet remeasurement — 2026-07-24

Full re-run of [`../spec-sheet.md`](../spec-sheet.md) on a **clean
box**, driving the **real celld runtime** (not just the p0 harnesses) wherever a
value depends on it. The prior numbers came from p0 harnesses and an unstable
box mid-session; this pass adds the runtime path and dates every cell.

Host: `knight-spin.exe.xyz` — 2 vCPU, 8 GB RAM, Ubuntu, kernel 6.12.93 (same
class + kernel as the original `lightrail-crane`). Store: MinIO
`RELEASE.2025-09-07` behind `runtime-tests/p0/proxy` (counting reverse proxy, `:9500` data /
`:9501` stats). litestream **HEAD** (`litestream-head`, the dynamic
directory-watch build celld depends on). celld built from this worktree at
`0580701`.

Reference runtimes: Deno 2.9.4, Bun 1.3.14, Node 22.23.1, bombardier.

All times UTC. Raw JSON is inline below; scripts live in the scratch harness
(`~/*.sh` on the box) and `runtime-tests/p0/perf/` (celld benchmark fixtures).

---

## §2 Memory

**Bare V8 isolate density** (`p0b density`, 100 KB retained heap/isolate):

| N     | KB/isolate | threads |
| ----- | ---------- | ------- |
| 2,000 | **1,246**  | 2       |

Marginal 1.22 MB/isolate, perfectly linear to 2,000, 2 threads total. Leak
check (`p0b cycle`, 10k dispose/recreate): flat at **103.6%** of baseline,
1.17 ms/wake.

**Real celld resident-cell density** (on-demand activation of N router cells,
sampling celld RSS + its litestream RSS):

| N     | celld RSS | litestream RSS | total    | kB/cell (marginal) |
| ----- | --------- | -------------- | -------- | ------------------ |
| base  | 40.6 MB   | 36.6 MB        | 77 MB    | —                  |
| 100   | 254 MB    | 190 MB         | 444 MB   | ~3,670             |
| 500   | 1,057 MB  | 599 MB         | 1,656 MB | ~3,300             |
| 1,000 | 2,065 MB  | 1,224 MB       | 3,289 MB | **3,320**          |

**Marginal per resident cell = 3.32 MB** (celld 2.02 + litestream 1.30). One OS
thread per cell (celld reaches 1,007 threads at 1,000 cells — the one-thread-
per-cell architecture). Disk 116 KB/cell. base celld 39.6 MB, base litestream
35.7 MB.

**This is ~2.7× the bare-V8 marginal (1.24 MB).** The extra ~2 MB is litestream
(1.3) + celld's per-cell thread/isolate/SQLite overhead (0.7). The bare-V8
number is a floor the runtime does not hit.

**Hibernated cell** (lifecycle run, 100 cells, evict after idle): dropping the
isolate reclaims the cell thread but RSS barely falls — resident 3,542 kB/cell
vs hibernated 3,582 kB/cell — because litestream retention + allocator hold-back
dominate. Disk 151 kB/cell. **Hibernation frees threads, not much RAM**, under
the current litestream-per-node model.

## §3 Latency (real celld)

- **Warm request** (resident, owned, local), full-histogram at 50% load:
  worker-tier hello p50 **0.42 ms** / p99 1.5 ms; through a DO cell (cellbench)
  p50 **1.14 ms** / p99 7.0 ms. curl-sequential warm: p50 1.77 ms.
- **Cool activation** (first request to a brand-new cell, no restore): p50
  **18.9 ms**, p99 44.5, max 86.
- **Cold activation** (local disk wiped, LTX restore from bucket): p50
  **57.3 ms**, p99 86.7.
- **Wake from hibernation** (NVMe present, owned): p50 **1.9 ms**, p90 58, p99
  68, max 78.

## §4 Durability

**Restore vs size** (`restore-curve.sh`):

| rows | db     | LTX objs | restore |
| ---- | ------ | -------- | ------- |
| 1k   | 8 KB   | 7        | 0.06 s  |
| 10k  | 8 KB   | 6        | 0.10 s  |
| 100k | 14 MB  | 8        | 0.27 s  |
| 500k | 62 MB  | 12       | 0.72 s  |

integrity ok throughout. Restore ≤ 0.72 s at 62 MB ⇒ failover = TTL + restore is
**TTL-dominated**.

**Ownership** (`p0d`): CAS acquire (1 GET + 1 conditional PUT), local MinIO —
p50 **4.08 ms** / p90 4.85 / p99 7.17 / max 30.3. Contended throughput **703/s**
at 500-way. Exactly-one-writer: 5,000 attempts at up to 500-way, distinct epochs
= acquisitions, **one winner per epoch, strictly monotonic, 0 violations**.

**Self-fence** (real celld, bucket severed at TTL 5 s): halted at **4.80 s** —
monotonic clock, overshoot bounded by renew interval. Matches P0D's 4.7 s.

**RPO**:
- sustained writes, hard kill: **0 rows lost** at 187 / 747 / 560 rows/s across
  sync 1 s / 2 s / 10 s. integrity ok.
- burst shorter than one sync cycle: 154,826 rows/s, killed after 20k committed,
  1k restored — **95% lost, integrity ok** (replication never started; all-or-
  nothing, not fall-behind).
- drain ceiling: sqlite3-CLI writer caps at **~1.3 MB/s**, below litestream's
  drain, so RPO stayed 0 at every rate — **the durability cliff is still NOT
  bracketed** (same limitation as the prior run; needs a faster writer).

**Fencing correctness**:
- epoch-fence: zombie (dead-epoch) writes orphaned in a dead prefix, **zombie
  leakage into the live chain = 0**, integrity ok.
- split-brain **without** fencing: both writers hit the same prefix, one's writes
  vanish on restore, **integrity_check still ok** — the silent-loss failure mode
  fencing exists to prevent.

## §6 Bucket operations (real celld, idle)

Idle celld hosting N router cells, ops attributed by the counting proxy over the
idle window:

| N  | TTL   | window | "PUT other" (node lease) | "PUT ltx" |
| -- | ----- | ------ | ------------------------ | --------- |
| 10 | 10 s  | 120 s  | 30                       | 11        |
| 50 | 10 s  | 120 s  | **30**                   | 51        |
| 10 | 30 s  | 120 s  | 10                       | 11        |

- **Node-lease PUTs are constant in N** (30/120 s at TTL 10 s regardless of 10 vs
  50 cells; 10/120 s at TTL 30 s = renew every ttl/3). The per-node lease model
  holds: **idle coordination cost does not scale with cell count.** ✓
- **LTX PUTs are a one-time settling tail, NOT recurring.** The count did not
  scale with the observation window — **11 PUTs at both 120 s and 240 s** (it
  would double if recurring). It scales with N (~1/cell) because each cell's
  activation write settles once, then stops. celld ships the quiet **levels**
  (l0/levels/snapshot all ≥24 h, G0.1) with `sync-interval: 1s`. **Steady-state
  idle cell → ~0 bucket ops**, so "idle cell costs bytes only"
  ([[idle-economics]]) **holds**. The earlier "idle LTX scales with N" read was
  an artifact of a single window length; the two-window control resolves it.

| N  | TTL   | window | node-lease PUTs | LTX PUTs |
| -- | ----- | ------ | --------------- | -------- |
| 10 | 10 s  | 120 s  | 30              | 11       |
| 10 | 10 s  | 240 s  | **60**          | **11**   |
| 50 | 10 s  | 120 s  | 30              | 51       |

Node-lease doubles with window (recurring, per-node); LTX flat with window
(one-time, per-cell).

## §7 Throughput

**Reference anchors, same box/session** (bombardier -c50 -d15s, loopback):

| runtime    | RPS     | p50    | p99     | idle RSS | peak RSS |
| ---------- | ------- | ------ | ------- | -------- | -------- |
| Deno 2.9.4 | 147,232 | 300 µs | 1.28 ms | 47.7 MB  | 60.2 MB  |
| Bun 1.3.14 | 131,161 | 338 µs | 1.36 ms | 36.7 MB  | 45.9 MB  |
| Node 22.23 | 82,039  | 519 µs | 1.51 ms | 47.5 MB  | 83.2 MB  |

Reproduces the prior session (Deno 154k/58, Bun 127k/46) closely.

**celld** (bombardier -c20, through counting proxy):

| path                          | RPS        | idle RSS | peak RSS |
| ----------------------------- | ---------- | -------- | -------- |
| hello (worker tier, no DO)    | **54,547** | 39.2 MB  | 59.5 MB  |
| cellbench (DO dispatch)       | **12,162** | 41.8 MB  | 64.6 MB  |
| cellread (DO + 1 SQLite read) | **10,328** | 41.7 MB  | 64.8 MB  |

- hello vs Deno same box: **0.37×** (spec typ 0.8×).
- **DO-routed single-cell RPS is ~12k, not 60k** — the tokio→mpsc→cell-thread→V8
  →oneshot hop is the ceiling, and it dominates the warm-hello number by ~4.5×.
  This is the headline §7 correction, and it is a **★ MUST FIX** (ry,
  2026-07-24): the DO path is the one the product actually uses, so this number
  is the published one. The dispatch floor is 154 ns, so the loss is entirely in
  the channel hop + request/response serialization across the thread boundary —
  fixable without changing the one-thread-per-cell contract.
- dispatch floor (`p0b dispatch`): **154 ns** trivial, 328 ns JSON round-trip —
  so dispatch itself is not the constraint; the channel hop + serialization is.
- **Tail**, full histogram at ~50% max:

| path      | p50     | p99     | p99.9    | p99.99   | max      |
| --------- | ------- | ------- | -------- | -------- | -------- |
| hello     | 0.42 ms | 1.50 ms | 3.54 ms  | 7.24 ms  | 9.67 ms  |
| cellbench | 1.14 ms | 7.04 ms | 16.6 ms  | 29.3 ms  | 33.0 ms  |
| cellread  | 1.32 ms | 3.72 ms | 12.1 ms  | 46.0 ms  | 59.2 ms  |

Peak RSS at one cell (60 MB) lands between Bun (46) and Deno (60), as targeted.

## Observations that touch v1-failure-modes.md ("ours to repeat")

1. **DO dispatch throughput (~12k) is the credibility risk** the spec's §7
   warns about — a bad runtime number "poisons everything else." The warm-hello
   number is fine; the DO path is not, and it is the one the product uses.
2. **Hibernation drains ~1.5 s/cell serially** (the eviction sweep awaits each
   `hibernate()` inline), and a single litestream unregister error stalled the
   whole sweep — a **class-5** echo (the component that decides ownership also
   owns the process/replication lifecycle). Worth the sans-IO discipline.
3. **Idle LTX PUTs scale with cell count** — the runtime hasn't fully caught up
   to the idle-economics claim; it's a one-line config fix (sync-interval), but
   until measured at 0 the idle-cost nameplate is unmet, exactly as
   RUNTIME-PERF.md flagged.

## Not yet remeasured

- §6 LTX persistence vs settling (240 s window) + per-cadence PUT volume.
- §9 control-plane (node→CP idle bytes/requests, CP-unreachable impact, deploy
  nudge propagation) — the CP was not exercised this pass.
- Node join → serving (`curl | sh` installer) — needs the installer path.
- Cross-region latencies — single-box session, no second region.
