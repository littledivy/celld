# Stage 0 results (measured)

Host: `lightrail-crane.exe.xyz` — 2 vCPU, 8 GB RAM, 25 GB disk, Ubuntu 24.04,
kernel 6.12.93. Store: MinIO `RELEASE.2025-09-07` behind `p0/proxy` (a counting
reverse proxy that attributes every S3 request by method and purpose).
litestream **0.5.15**. Dates 2026-07-22/23.

Predictions being tested are in
[`../wiki/spec-sheet.md`](../wiki/spec-sheet.md); gates in
[`../PLAN.md`](../PLAN.md).

---

## G0.1 — litestream idle bucket ops per DB per hour — **FAIL**

**Predicted: 0 / 0 / 0. Measured: 242–540.**

Method: N SQLite databases, litestream wildcard replication to MinIO through the
counting proxy, allowed to reach steady state, counter reset, then **observed
with zero writes**.

| configuration                                      | window       | LIST ops | per DB per hour |
| -------------------------------------------------- | ------------ | -------- | --------------- |
| default levels                                     | 60 s, 10 DBs | 90       | **540**         |
| `sync-interval: 60s` only                          | 60 s, 10 DBs | 40       | 240             |
| global `levels: 4h/12h/24h` + `sync-interval: 60s` | 89 s, 10 DBs | 60       | **242**         |

The traffic is entirely `GET /cells?list-type=2&prefix=<db>/<level>/` —
litestream **polls every LTX level of every database on a timer**, independent
of whether the database has changed. Two levels are polled per DB in steady
state (`0000` and `0001`).

`levels` is a **global** config key (`[]CompactionLevelConfig{Interval}`), not
per-replica — a per-replica `levels:` block is silently ignored. Setting it to
4h/12h/24h roughly halves idle traffic but does not eliminate it.

### Cost consequence

242 LIST/DB/hour ⇒ ~176,700 LIST/DB/month.

| store       | rate      | per idle cell/month | **10,000 idle cells** |
| ----------- | --------- | ------------------- | --------------------- |
| S3 Standard | $0.005/1k | $0.88               | **~$8,800/mo**        |
| R2 Class A  | $4.50/M   | $0.79               | **~$7,950/mo**        |

[`../wiki/idle-economics.md`](../wiki/idle-economics.md) claims 10,000 idle
cells cost **$0.23/month** (bytes only). Measured, with stock litestream, it is
**~$8,000/month — roughly 35,000× off.** This is the single largest
falsification found so far and it invalidates the idle-cost argument as written.

### Options

1. **Own the LTX write/compaction path in Rust** (the litepages hedge already in
   the risk register). Polling is then our decision, and an idle cell can
   genuinely cost zero. Est. +4–6 weeks — the branch `PLAN.md` already names.
2. Patch litestream to make level polling event-driven or interval-configurable
   per replica, upstream.
3. Accept it and rewrite the economics. **Not viable**: at $0.79/cell/month
   idle, Durable Objects is cheaper than us for any hibernating fleet, which
   deletes the entire cost argument.

⇒ **Recommendation: option 1**, and it should be decided before Stage 1.

---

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
