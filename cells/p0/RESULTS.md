# Stage 0 results (measured)

Host: `lightrail-crane.exe.xyz` — 2 vCPU, 8 GB RAM, 25 GB disk, Ubuntu 24.04,
kernel 6.12.93. Store: MinIO `RELEASE.2025-09-07` behind `p0/proxy` (a counting
reverse proxy that attributes every S3 request by method and purpose).
litestream **0.5.15**. Dates 2026-07-22/23.

Predictions being tested are in
[`../wiki/spec-sheet.md`](../wiki/spec-sheet.md); gates in
[`../PLAN.md`](../PLAN.md).

---

## G0.1 — litestream idle bucket ops per DB per hour — **PASS, with configuration**

**Predicted: 0 / 0 / 0. Measured: 0 — but only after finding three separate
timers.** Stock defaults give 540/DB/hour; the fix is configuration, not a
rewrite.

### The three pollers

litestream runs **one goroutine per compaction level** (not per DB); each
iterates every open database on a timer. Three independent timers produce idle
bucket traffic:

| monitor                  | default  | config key                    | scope      |
| ------------------------ | -------- | ----------------------------- | ---------- |
| compaction levels L1..L3 | 30 s     | `levels[].interval`           | **global** |
| L0 retention             | **15 s** | `l0-retention-check-interval` | **global** |
| snapshot                 | 24 h     | `snapshot.interval`           | global     |

Both `levels` and `l0-retention-check-interval` are **global** keys. Placing
either under `dbs:` or under a replica is **silently ignored** — which is why
the first two tuning attempts appeared to do nothing. The residual 242/DB/hour
after tuning `levels` alone was precisely the 15 s L0 retention check.

### Progression

| configuration                          | per DB per hour |
| -------------------------------------- | --------------- |
| stock defaults                         | **540**         |
| `sync-interval: 60s` only              | 240             |
| global `levels: 4h/12h/24h` + sync 60s | 242             |
| **all three quieted (below)**          | **0**           |

### The working configuration

```yaml
l0-retention: 24h
l0-retention-check-interval: 24h
levels:
  - interval: 24h
snapshot:
  interval: 168h
dbs:
  - path: /var/lib/cells/<id>.db
    replica:
      url: s3://bucket/<id>?...
      sync-interval: 60s
```

**Measured: 10 databases, 82 s idle, zero bucket operations of any kind.**

### Replication and restore still work

- A single `INSERT` into one database produced **exactly 2 PUTs** (its LTX
  segments) within the 60 s sync interval, and nothing else — no polling, no
  amplification.
- `litestream restore` of that database returned the correct row count and
  latest value, and `PRAGMA integrity_check` returned `ok`.

So the quiet configuration is not achieved by breaking replication.

### The trade-off, and why it is mild

Long compaction intervals mean L0 LTX segments accumulate between compactions,
which lengthens restore. But **an idle cell accumulates nothing** — it is not
writing. The cost lands only on cells that are actively writing, in proportion
to how much they write, which is the correct shape.

The residual weakness is that litestream's compaction is **timer-based and
global**, not adaptive per database. Ideally compaction triggers on L0 file
count for the cells that need it, leaving everything else untouched. Owning the
LTX write path would give that — but it is now an **optimisation, not a
prerequisite**. The economics work with stock litestream plus this config.

### Consequence

`wiki/idle-economics.md` stands as written: **an idle cell costs bytes only.**
The requirement is that celld generate this configuration rather than accept
litestream's defaults — a one-line item for the installer, and a conformance
check worth asserting in CI (`idle bucket ops == 0`), because a future
litestream default could silently reintroduce a five-figure monthly bill.

## Bonus finding — MinIO supports full CAS (contradicts the wiki)

[`../wiki/object-storage-cas.md`](../wiki/object-storage-cas.md) lists MinIO
community as **out** — "exact-ETag only, wildcard rejected as intended."
Measured on `RELEASE.2025-09-07`, all four conditional-write cases behave
correctly:

| case                                   | expected | measured |
| -------------------------------------- | -------- | -------- |
| `PUT If-None-Match: *` on absent key   | 200      | **200**  |
| `PUT If-None-Match: *` on existing key | 412      | **412**  |
| `PUT If-Match: <current etag>`         | 200      | **200**  |
| `PUT If-Match: <stale etag>`           | 412      | **412**  |

MinIO is therefore usable for local development and for the CAS conformance
suite. (The upstream repo being archived remains a separate supply-chain concern
from capability.)

---

## G0.2 — litestream RSS per database — **FAIL**

**Predicted: 20 / 100 / 500 KB. Measured: ~1 MB.**

| N     | RSS/DB  | FDs/DB | idle ops/DB/hr (stock config) | startup |
| ----- | ------- | ------ | ----------------------------- | ------- |
| 100   | 1259 KB | 6.09   | 720                           | 41 s    |
| 1,000 | 1009 KB | 4.09   | 215                           | 31 s    |

The slope is ~1 MB per database — **2× the predicted maximum**. Consequences:

- **10,000 hibernated cells needs ~10 GB of RSS for litestream alone**, on a box
  the spec sheet assumes has 8 GB total. The 10k/node target is **memory-bound,
  not disk-bound** as [`../wiki/spec-sheet.md`](../wiki/spec-sheet.md) §2
  assumed. Realistic ceiling on 8 GB: **~6,000 hibernated cells**, before any
  isolate or page cache.
- Per-DB **idle ops fell** from 720 to 215 as N grew 10×, while _total_ ops rose
  — litestream's level monitors iterate all DBs serially, so polling becomes a
  queue at scale. With the quiet config this is moot, but it indicates the
  monitors do not scale cleanly.
- FDs/DB of 4-6 against a **4096 non-root hard limit** caps a non-root process
  at ~600-1,000 databases.

This is the strongest remaining argument for owning the LTX write path: the
memory tax is per-database and structural, where the op cost turned out to be
merely configuration.

## Environment findings that affect the installer

| finding                            | value           | consequence                                                                                                                                                                  |
| ---------------------------------- | --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ulimit -n` soft / hard (non-root) | **1024 / 4096** | at the measured ~6.8 FDs/DB, a non-root process caps at **~600 databases**. 10k cells needs ~68k FDs ⇒ **root + `LimitNOFILE` in a systemd unit is mandatory**, not optional |
| `fs.inotify.max_user_watches`      | 64,173          | higher than the 8,192 default predicted; not the first wall                                                                                                                  |
| `fs.inotify.max_user_instances`    | 128             | worth watching if litestream takes one instance per DB                                                                                                                       |

These validate the "install trivially has concrete enemies" section of
[`../wiki/test-cluster.md`](../wiki/test-cluster.md).

---

## Not yet measured

- RSS slope dRSS/dN for litestream (N=10 gives 6.5 MB/DB but is dominated by the
  Go runtime base — needs the N sweep to get the slope, per
  [`../wiki/measurement-plan.md`](../wiki/measurement-plan.md) §0)
- N = 100 / 1,000 / 10,000 scaling
- G0.4–G0.6 isolate density (rusty_v8 harness — not deno_core, per ry)
- G0.7 wrangler leak test

## Reproducing

```sh
# on the host
bash p0/p0a/run.sh <N> <idle_seconds>
```

Requires `p0/proxy` built and running in front of the S3 endpoint, and MinIO (or
any S3) behind it.
