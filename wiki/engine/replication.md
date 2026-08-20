# Replication: density, epochs, and the rules that survive

**Status.** The replicator is in-process: `celld-ltx`
(`celld/crates/ltx`), one shared object_store client for the whole node,
replicating on commit into `cells/<cell>/ltx/e<epoch>/` — see
[../designs/rpo-zero.md](../designs/rpo-zero.md). The Litestream-sidecar
era this page originally documented (per-cell Go daemons, then one
directory-watch process per node) is gone from the engine; Litestream
survives only as a differential-test oracle in `celld/crates/ltx/tests`,
pinned at tag v0.5.11. The sidecar operational lore (Go-daemon RSS
tables, supervisor behaviour, version pins) is dropped; what remains
below is what still binds the current engine.

## Invariant: new writer generation ⇒ new epoch

Every new writer generation — cross-node takeover and eviction wake — must
claim a fresh epoch prefix (`e1`→`e2`→…), so the replicator always registers
a new transaction-ID namespace. Eviction preserves `db.sqlite`, but it
removes the local LTX metadata. A same-epoch wake therefore starts again
at transaction 1 and overwrites the start of the existing remote prefix.
Old objects above the new high-water mark remain, so a later restore can
roll back acknowledged data or build a malformed SQLite database. Issue
[#158](https://github.com/denoland/celld/issues/158) reported this failure
in production.

The next epoch can reuse the preserved previous-epoch SQLite image as its
local baseline. A clean process reload can continue the same epoch because
it retains the live database and the complete LTX metadata. The replicator
refuses any other remote restore whose source epoch is not older than the
new writer epoch.

The epoch prefix also isolates a partitioned old owner. Its writes land in
a superseded prefix and cannot corrupt the surviving lineage, so the same
fence rule applies to a local wake and a cross-node takeover.

## Never externally checkpoint a replicator-managed db

Do not run `wal_checkpoint(TRUNCATE)` from outside on a database the
replicator manages. The first eviction implementation did, truncating
WAL frames not yet copied — silently losing the last writes. The
replicator owns the WAL; eviction waits for the final flush and then
releases the db.

## Measured density (road-crib, 2026-07-23/24)

Per-active-cell cost on the celld side, N=100 cells, 2 Worker isolates,
pure on-demand:

| state                    | celld RSS | threads |
| ------------------------ | --------- | ------- |
| baseline (pool + 1 warm) | 32 MB     | 7       |
| 100 active cells         | 177 MB    | 106     |
| after all evicted        | 97 MB     | 6       |

- **celld ≈ 1.45 MB per active cell** (177−32 over 100): V8 isolate +
  OS thread + SQLite connection. With replication and the db, budget
  **~3 MB total per active cell** — active density ≈ RAM / 3 MB (a 2 GB
  node ~600 active, 8 GB ~2500).
- **Hibernated density: ~6k cells per 8 GB, memory-bound** (2026-07-24
  remeasure). The earlier 10k "disk-bound" figure was falsified by the
  full-system remeasure; eviction frees the isolate and its OS thread
  (177→97 MB, threads 106→6), not all RAM.
- **~0.65 MB/cell does not return to the OS after churn** (97 vs 32 MB
  baseline after 100 activate→evict cycles): Rust allocator
  retention, not a leak — the isolates are gone. High churn warrants
  jemalloc with aggressive decay or periodic worker recycling; flagged,
  not addressed.
- **Wake = restore from bucket: 40–62 ms** for a 500-row db (3 trials,
  data intact). Storage-layer wake is ms-class; isolate spin-up is the
  other half, measured separately.
- Worker pool base (2 isolates + tokio) ≈ 32 MB, ~1.5 MB per extra
  Worker isolate.

The resident/evicted split is the density lever, and per-cell isolates
roughly doubled the active cost (~1.4 MB db-only → ~2.9 MB with
isolate) — the price of real DO isolation and cross-cell concurrency.

## Open item: LTX compaction and epoch GC

Every activation leaves the previous `e<n>` prefix behind in the bucket.
Nothing collects them; a long-lived, frequently-woken cell accumulates
dead prefixes indefinitely. A write-hot epoch also accumulates an unbounded L0
chain, which the fleet has measured above 8,000 objects for one cell. Parallel
restore bounds concurrent GETs, but it does not bound total recovery work.

[`../designs/ltx-compaction.md`](../designs/ltx-compaction.md) defines the
Litestream-aligned plan: port the streaming LTX compactor and level mechanics
first, add a node-wide bounded scheduler, prove additive compacted objects, and
only then enable retention and superseded-epoch GC.

## Sources

Measured road-crib 2026-07-23, evicted-density remeasure 2026-07-24.
Cross-ref [../designs/rpo-zero.md](../designs/rpo-zero.md) (the ltx
replicator and output gate), [[cost]], [[cost]],
[[design-principles]] #6, [[ownership]], [[alarms]];
`celld/crates/celld/ltx_repl.rs`, `celld/crates/celld/replication.rs`,
`celld/crates/ltx`.
