# Replication density: the litestream-per-cell wall

**Summary.** ry, 2026-07-23, derisking phase: the load-bearing density
claim is **10k+ cells/node** ([[design-principles]] #6, [[do-cost-crossover]]).
The p0 runtime replicates **one litestream sidecar per cell**
(`crates/celld/src/replication.rs`). I measured what that costs at scale on
road-crib, and it surfaces a real blocker: **live replication is ~2.5 MB
RSS per database**, so a node can actively replicate only hundreds-to-low-
thousands of cells before RAM is dominated by replication overhead. 10k
*actively-replicated* cells/node is not feasible. This does **not**
contradict the spec sheet — which claims 10k *hibernated* cells (parked in
the bucket, not replicating) — but it makes **hibernation-evicts-replication
a required mechanism, not an optimisation**, and pushes toward in-process
LTX replication over the litestream sidecar.

## Measured — one litestream process, N databases, MinIO (road-crib)

One `litestream replicate` process, N SQLite dbs in the config (the quiet
config: l0/levels 24h, snapshot 168h — zero idle bucket ops), each replica
to its own `cells/<cell>/ltx/e1/` prefix. RSS at steady state (waited for
the initial-snapshot peak to pass):

| N dbs | RSS (settled) | per db | fds  | all replicated? |
| ----- | ------------- | ------ | ---- | --------------- |
| 100   | ~135 MB       | ~1.4 MB (8 s, not fully settled) | 619 | yes |
| 500   | **1254 MB**   | **~2.5 MB** (90 s settled)       | 3092 | yes (2000 objs) |

The 500-db RSS **peaked at 1717 MB at 30 s** (concurrent snapshot uploads)
then settled to 1254 MB at 90 s — so provisioning must budget for the
transient, not just steady state. fds scale at ~6/db (10k dbs → 60k fds,
needs the ulimit raised but is feasible).

**Extrapolation (linear, steady state):**

| active cells | litestream RSS |
| ------------ | -------------- |
| 500          | ~1.25 GB       |
| 1,000        | ~2.5 GB        |
| 10,000       | **~25 GB — just for replication**, before isolates or SQLite |

A $5/mo box (1–2 GB) actively replicates ~400–800 cells; a 32 GB box could
in principle replicate ~10k, but replication would eat the RAM budget that
must go to resident isolates. **Active-cell density is RAM-bound by
replication.**

## Two blockers this surfaces

1. **Hibernation must release replication.** The 10k/node figure only
   holds if idle cells are *parked in the bucket* (final LTX flushed, db +
   isolate + litestream watch released) and only re-replicated on wake.
   [[idle-economics]] already says "an idle cell costs bytes only" — this
   measurement is the *why*: an idle cell that is still litestream-watched
   costs ~2.5 MB, so "idle" must mean **evicted from replication**, not
   merely "isolate hibernated." The current celld acquires cells at startup
   and never evicts, so it would hit this wall; **eviction is a required
   build-phase mechanism.**

2. **litestream has no clean dynamic db membership.** Activating a cell
   must *add* its db to the node's replication; hibernating must *remove*
   it. litestream 0.5.15 replicates from a static config and has no
   documented hot-reload — so per-node litestream would need a restart per
   activation (disruptive to every other cell), and per-cell litestream
   (a process each) is the very thing that doesn't scale. This pushes the
   **LTX-in-Rust** option — replication.rs already flags it as "the later
   hedge" — from hedge to **likely necessary**: one in-process replicator
   with per-cell tasks it can add/remove dynamically, and (plausibly) a
   shared page-cache/buffer budget far below 2.5 MB/cell.

## Recommendation

- **Not a spec-sheet contradiction** — the sheet claims hibernated density;
  loop continues. But add a spec row: *max actively-replicated cells/node
  ≈ RAM / 2.5 MB (litestream) — the active/hibernated split is the real
  density lever.*
- **Build phase:** design hibernation to evict replication, and evaluate
  in-process LTX before committing to litestream at scale. Re-measure the
  per-cell cost of the in-process path — if it lands well under 2.5 MB and
  supports dynamic membership, both blockers dissolve.
- **Verify next:** does litestream reload on SIGHUP (would soften blocker
  2)? And what is the *wake* cost — restore + re-add-to-replication — for
  the "ms-class wake" claim?

## Sources

Measured road-crib 2026-07-23, `~/densprobe.sh`, litestream 0.5.15, MinIO.
Cross-ref [[idle-economics]], [[do-cost-crossover]], [[design-principles]]
#6, [[object-storage-cas]]; `crates/celld/src/replication.rs`.
