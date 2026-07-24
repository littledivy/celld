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
a required mechanism, not an optimisation**. The mechanism now exists:
**litestream HEAD (post-0.5.15) adds runtime dynamic db membership**
(directory-watch + an IPC socket), proven on road-crib below — so
hibernation-evicts-replication is a few lines against litestream, and the
in-process **LTX-in-Rust** rewrite drops from "likely necessary" back to an
optional optimisation.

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

2. **Dynamic db membership — ~~blocker~~ SOLVED upstream (litestream
   HEAD).** Activating a cell must *add* its db to the node's replication;
   hibernating must *remove* it. **litestream 0.5.15 cannot do this** —
   static config, and SIGHUP *kills* it (source: `main_notwindows.go`
   catches only SIGINT/SIGTERM; verified empirically — the process dies on
   HUP). But **litestream HEAD (post-0.5.15, git 4e3f0c0) adds exactly the
   missing mechanism** and I proved it on road-crib (see below). This drops
   **LTX-in-Rust** from "likely necessary" back to **optional hedge** — its
   dynamic-membership motivation is gone; only the 2.5 MB/active-db shave
   remains, and that is an optimisation, not a blocker.

## Dynamic membership works on litestream HEAD — measured, road-crib

Two runtime add/remove mechanisms exist post-0.5.15, both driving the same
new `Store.RegisterDB`/`UnregisterDB` API:

- **Directory-watch** (`cmd/litestream/directory_watcher.go`): a `dbs:`
  entry with `dir:`/`pattern:`/`recursive: true`/`watch: true` runs an
  fsnotify watcher (250 ms debounce). A db file appearing under the tree is
  registered live; its replica URL is the base URL with the file's
  **relative path appended** (`cloneReplicaConfigWithRelativePath`), so each
  cell lands in its own prefix automatically. Removing the file unregisters
  it.
- **IPC control socket** (`server.go`, enabled via `socket:`): HTTP-over-
  unix-socket `start`/`stop`/`sync`/`txid` for *already-known* dbs
  (`FindDB`→`EnableDB`). Good for pause/resume + querying the replicated
  TXID; not for adding new URLs (that's directory-watch's job).

**Proven (litestream HEAD "development build", MinIO):**

- Started with an empty watched tree. Created `cells/cellA/db.db` at
  runtime → log `added database to replication`, objects appear at
  `waketest/cellA/db.db/...`; then `cellB` → same. Dynamic *add* works.
- Clean hibernate = `wal_checkpoint(TRUNCATE)` then `rm` the file → log
  `removed database from replication`, no error. (An *abrupt* `rm` of the
  open WAL instead throws `disk I/O error` on teardown — so eviction must
  checkpoint-then-remove, not just delete.)
- **Wake = restore from bucket: 40–62 ms** for a 500-row db (3 trials,
  data intact). Re-add to replication is automatic on file reappearance
  (~250 ms debounce). Storage-layer wake is comfortably ms-class; the
  isolate spin-up is the other half and is measured separately.

⇒ Hibernation-evicts-replication is now a **few lines**, not a rewrite:
activate = restore db → write into watched tree (auto-replicates);
hibernate = checkpoint → remove file (auto-unregisters, RSS freed). The
epoch fence composes: encode the epoch in the watched path
(`<cell>/e<N>/db.db` → prefix `<cell>/e<N>/db.db`), so a new epoch is a new
db instance and the old one is dropped.

**Caveat:** this is *unreleased* litestream (dev build off git HEAD). Using
it means tracking HEAD or waiting for the release that ships directory-watch
+ socket. The feature is upstream-tested (`TestDirectoryMonitor_*`) and
works on our box, but it is a real "depend on an unreleased feature"
decision — the alternative being LTX-in-Rust after all.

## Built + validated, 2026-07-23 (`crates/celld/src/replication.rs`)

Decision (ry): **adopt litestream HEAD** — we ship the litestream binary in
our own container, so "unreleased" just means pinning a known-good commit,
which we do for every dep. The per-cell sidecar is replaced by **one
litestream process per node in directory-watch mode** (`NodeRepl`):
- `NodeRepl::start` writes a `dir:`-based quiet config and spawns the single
  watcher over `<watch>`.
- `activate(cell, epoch)` restores the highest non-empty epoch to a temp
  file and atomically renames it into `<watch>/<cell>/ltx/e<epoch>/
  db.sqlite`; litestream registers it live. Returns the db path.
- `hibernate(cell, epoch)` `wal_checkpoint(TRUNCATE)`s, waits > sync-interval
  for the final flush, then removes the file; litestream unregisters it and
  frees the ~2.5 MB. (Built; not yet wired to a trigger — that lands with
  the on-demand / multi-cell host.)

Proven through celld on road-crib: fresh activate replicates; **cold wake**
(wipe local tree, same-node restart) restores state (sum 8→9); **cross-node
takeover** after TTL lapse bumps e1→e2, restores across the fence, serves
correct state (sum 8→12) and replicates the new epoch. Cross-node body
regression (bodytest) still green under the new layer.

## Recommendation

- **Not a spec-sheet contradiction** — the sheet claims hibernated density;
  loop continues. Add a spec row: *max actively-replicated cells/node
  ≈ RAM / 2.5 MB (litestream) — the active/hibernated split is the real
  density lever.*
- **Both original verify-next questions answered:** SIGHUP does *not*
  reload (it kills 0.5.15); wake-restore is ~50 ms. LTX-in-Rust is now an
  optional future optimisation to shave the 2.5 MB/active-db, not a
  prerequisite.
## Multi-cell host + hibernation built + validated, 2026-07-23

celld now hosts **N cells per process** (`CELLS_CELLS`), each its own db file
+ replication prefix + storage connection (`storage.rs` is a
`scope -> Connection` map). An idle sweep hibernates cells past
`CELLS_IDLE_EVICT_S`: drop the isolate instance (`Worker::evict`), close the
db (`storage::close`), release replication (`NodeRepl::hibernate`). A request
for a hibernated cell wakes it at the `dispatch_to` boundary
(`ensure_resident` → restore → reopen). Proven on road-crib: one process
hosting Echo:a/Echo:b, both hibernate when idle, both wake with **exact state
preserved across two full cycles** (a: 5→6→16, b: 9→10→20, zero loss);
cross-node body regression still green.

### Two litestream footguns this surfaced (both load-bearing)

1. **Never externally `wal_checkpoint(TRUNCATE)` a litestream-managed db.**
   The first hibernate impl checkpointed before removing the file — it
   truncated WAL frames litestream had not yet copied, silently losing the
   last writes (and throwing "ensure wal exists"). litestream owns the WAL;
   just wait one sync-interval and remove. See `NodeRepl::hibernate`.
2. **Every activation must claim a FRESH epoch prefix.** Restoring a db into
   a watched path whose bucket prefix already holds data makes litestream
   resume stale replica state and drop subsequent writes (observed: cycle-2
   restored the pre-wake value). Wake now calls `ownership::bump_epoch`
   (e1→e2→…) so litestream always registers a brand-new prefix — the same
   epoch-as-fence mechanic already used for cross-node takeover, now applied
   to local wake too. **Invariant: activation ⇒ new epoch, always.**

The benign residue: litestream logs an ERROR on the file removal ("close db:
sync: … -wal: no such file") — its final-flush attempt after the file is
gone. Harmless: the periodic sync already replicated the state to the epoch
prefix, and we always restore from the last cleanly-synced epoch.

### Realistic per-active-cell RAM WITH per-cell isolates (measured 2026-07-23)

Once each active DO got its OWN isolate + thread ([[worker-do-dispatch]]
per-cell isolates), the per-active-cell cost is no longer just the litestream
db — it's isolate + thread + storage conn + db. Measured on road-crib, pure
on-demand, 2 Worker isolates, N=100 cells (`~/specmeasure.sh`):

| state                    | celld RSS | litestream RSS | threads |
| ------------------------ | --------- | -------------- | ------- |
| baseline (pool + 1 warm) | 32 MB     | 35 MB          | 7       |
| **100 active cells**     | **177 MB**| ~142 MB        | 106     |
| after all hibernate      | 97 MB     | (releases)     | 6       |

- **celld ≈ 1.45 MB per active cell** (177−32 over 100) — a V8 isolate +
  OS thread + SQLite conn. Plus **litestream ~1–2 MB/db**. ⇒ **~2.5–3.5 MB
  total per ACTIVE cell.**
- Active density is RAM-bound at **≈ RAM / 3 MB**: a 2 GB node ~600 active,
  8 GB ~2500 active. Hibernated cells cost ~0 (bucket bytes) — the 10k/node
  figure is and remains a *hibernated* number.
- **Hibernation frees the isolate**: celld 177→97 MB as threads 106→6. But
  **~0.65 MB/cell does NOT return to the OS after churn** (97 vs 32 baseline
  after 100 activate→hibernate) — Rust allocator retention, not a leak (the
  isolates are gone). At high churn this warrants jemalloc with aggressive
  decay or periodic worker recycling; flagged, not yet addressed.
- Worker pool base (2 isolates + tokio) ≈ 32 MB; scales ~1.5 MB per extra
  Worker isolate.

⇒ **Spec:** active cells/node ≈ RAM/3 MB (isolate+db); hibernated ≈ bucket
bytes only. The active/hibernated split is THE density lever, and per-cell
isolates roughly doubled the active cost (~1.4 MB db-only → ~2.9 MB with
isolate) — the price of real DO isolation + concurrency.

## Density loop CLOSED: hibernation reclaims the RSS (measured)

The whole point of hibernation is that an idle cell must cost ~0 RAM, not
just ~0 bucket ops. Measured on road-crib, one litestream process,
directory-watch, 100 dbs (20 writes each):

| state                    | litestream RSS |
| ------------------------ | -------------- |
| baseline (0 dbs)         | 30 MB          |
| **100 active dbs**       | **234 MB** (~2 MB/db) |
| after paced file removal | **54 MB** (~baseline) |

Removing the db files individually (paced, as `NodeRepl::hibernate` does)
**reclaims ~180 MB of the 204 MB** the 100 active dbs cost — litestream
releases the per-db RSS on unregister. So the active/hibernated split is
real at the RAM level: a node can cycle through many cells, holding RSS only
for the currently-active set. This is the measurement the 10k-hibernated-
cells/node claim needed.

Caveat — **bulk removal is missed**: `rm -rf` of whole cell *directories*
(vs individual files) fires fsnotify events litestream drops, so it never
unregisters and RSS stays pinned (measured: 163→138 MB, no release). Evict
one db file at a time, paced — never bulk-delete a subtree. And litestream's
"removed database" log is unreliable (21/100 logged despite RSS proving ~all
released, because the `-wal`-missing error path releases without the clean
line) — trust RSS, not the log line.

### Known gaps (build-phase follow-ups)

- ~~**Local-ingress wake:**~~ **CLOSED 2026-07-23** by the on-demand router
  (throw-and-retry): a local-ingress request to a hibernated cell now wakes
  it (verified 7→107). See [[worker-do-dispatch]] "On-demand ingress router".
- **Alarm staleness across epoch bumps:** `AlarmDb` handles are opened once at
  startup against the initial epoch path; a woken cell's new-epoch db is not
  yet re-attached to the scheduler.
- **Bucket prefix accumulation:** each wake leaves an old `e<n>` prefix behind
  — needs periodic GC of superseded epochs.

## Sources

Measured road-crib 2026-07-23, `~/densprobe.sh`, litestream 0.5.15, MinIO.
Cross-ref [[idle-economics]], [[do-cost-crossover]], [[design-principles]]
#6, [[object-storage-cas]]; `crates/celld/src/replication.rs`.


