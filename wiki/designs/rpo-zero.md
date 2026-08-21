# Durability: RPO=0 for every cell write

**celld provides a Recovery Point Objective of zero for all cell writes — the
same contract Cloudflare Durable Objects provide.** A write celld has
acknowledged to a client is never lost, even if the owning node dies the instant
after the acknowledgment. This shipped: the output gate is on by default and
in-process `celld-ltx` is the default replicator. This page records the goal,
how it was reached (the two tracks below), and where it stands (see Status). The
plan sections are kept as the design record; read them in the past tense.

## Why this is the goal

Durable Objects give applications a simple, load-bearing promise: once your
write returns, it is durable. Applications are written against that promise.
celld positions itself as a self-hosted engine you program like Durable
Objects, so it must honor the same promise or it is not a substitute — it is a
weaker thing that looks similar until a node dies.

Durable Objects achieve this with an **output gate**: when a handler writes to
storage, the runtime holds all outgoing messages — the HTTP response, WebSocket
frames — until that write is confirmed durable. The client never receives an
acknowledgment for a write that could still be lost. The durability latency is
paid *before* the response is released, not *risked* after it.

## The gap we closed

*(The former state, before the output gate shipped.)* celld acknowledged a write
the moment the local SQLite `INSERT` committed,
*before* it is replicated to the fleet bucket. Replication to the bucket is
continuous but asynchronous, so there is a window — bounded by replication lag
— in which an acknowledged write exists only on one node's disk. Lose that node
and the write is gone.

Measured on the ten-node lab fleet (2026-08-03), a node killed mid-write-stream
lost roughly 91% of an eight-second burst of acknowledged writes across its
cells. The loss scaled exactly with write rate, i.e. it is a fixed *time*
window of unreplicated history, not a fixed number of writes. Under
concurrent write fan-out across many cells, that window stretched to several
seconds because one Litestream process time-shares replication across ~1,000
databases with a one-second polling producer and per-database fsync/upload
fan-out (see [[replication]] and log 2026-08-03). This is not a
regression from the earlier engine; that engine's "RPO≈0" durability result was
measured on a *single* database, where Litestream drains one WAL continuously.
The density case was never exercised. The wording there was already careful:
never claim RPO=0 unqualified.

RPO=0 is not achieved by replicating faster. It is achieved by not
acknowledging until durable. Faster replication only lowers the *latency* of
that acknowledgment.

## Two tracks

### Track 1 — the output gate, in celld, now

Extend celld's existing durability primitive (`ensure_durable`, today used only
before hibernation) to the request path: when a request wrote to its owned
local cell, hold the response until that cell's write is replicated to the
bucket. This makes RPO=0 *correct* immediately — a write that outruns
replication blocks rather than being lost. The cost is latency: a durable write
takes about one object-store round-trip. That is the same trade Durable Objects
make.

The gate must be modeled deterministically in `celld-logic` (a new
await-durable Phase/Effect/Event), not bolted onto the shell, so that its
interaction with fencing, epoch advance, and at-most-once dispatch is covered
by the deterministic simulator. See [[dst]]; the gate lands with new DST
scenarios that assert a response is never released before durability is proven,
that a fence or epoch advance during the wait fails the request rather than
falsely acknowledging it, and that read-only requests pay no durability
latency.

Track 1 depends on an efficient "wait until replicated position ≥ N" primitive.
Litestream's `POST /sync {wait:true}` forces an upload per call, which is
uneconomical per-write; the efficient form is the blocking positional wait
proposed upstream (benbjohnson/litestream#1420), paired with a replication
event stream (#1421) for observability. Until those exist upstream, Track 1
ships with a patched Litestream in a container image rather than the
`curl | sh` binary path.

### Track 2 — own the replication write path in-process

The throughput limit that makes the gate slow under fan-out is structural to
Litestream being a *separate, general-purpose process that does not own the
writer*: it must poll, guess at checkpoint races, and fan out fsyncs and TLS
connections per database. celld is the sole writer of every one of these
databases. That single fact lets an in-process replicator do what Litestream
structurally cannot:

- replicate **on commit** (event-driven, zero polling) because celld knows the
  exact instant each cell commits;
- share one object-store client and one bounded worker pool across all cells
  instead of ~1,000 goroutines and ~1,000 TLS pools;
- make the durability gate an in-process `await` with no per-write IPC;
- reclaim the separate process's per-database resident memory.

This is [[replication]]'s long-standing "own the LTX write path"
recommendation. It is Track 2, and it is the real answer: RPO=0 that is also
*fast* and *dense*. It supersedes both Litestream and the Track-1 patch when it
lands, and it restores the `curl | sh` install path because there is no longer
an external binary.

## The replication crate: `celld/crates/ltx`

Track 2 is a new crate, `celld/crates/ltx` (`celld-ltx`), the in-process write
and restore halves of Litestream. It was seeded on 2026-08-03 from a read-only
snapshot of rustyriver (github.com/mikenomitch/rustyriver, Apache-2.0) — a
from-scratch Rust reimplementation of Litestream v0.5 and the LTX format
(github.com/superfly/ltx) — which celld now owns and evolves; it does not track
an upstream branch. All three works are attributed in the crate's `README.md`.

The decisive reason to seed from rustyriver rather than port fresh is its test
suite: a `differential_xtool` oracle that checks our LTX read and write
**byte-for-byte against the real Litestream binary** in three directions
(our-write/their-restore, their-write/our-restore, byte-identical
cross-restore), plus property and fuzz suites. The locked engine suite and all
five differential tests pass against celld's pinned Litestream v0.5.11 binary.
The differential tests self-skip when the Litestream binary is absent, so the
fast CI stays green while the release gate runs the real oracle. That collapses
the biggest risk in the port — the WAL-read and
checkpoint state machine — because it is validated against the reference rather
than merely written.

What we drop from the snapshot: object-store lease fencing (celld owns fencing
through its epoch/CAS logic) and the URL/CLI surface. What we add on top is the
cross-database node-level `Replicator` and the durability gate described above —
the part rustyriver lacks and celld's design goals require.

### Interface

The crate presents a small, cross-database interface. It owns replication for a
whole node's worth of cells, not one database, so cross-cell scheduling and
resource sharing live inside it rather than being the caller's problem:

```
Replicator::open(bucket, node_id) -> Replicator     // one per node
  .register(cell, db_path, epoch)                   // begin replicating a cell
  .committed(cell, position)                         // celld signals a commit
  .await_durable(cell, position) -> Durable          // the output-gate wait
  .snapshot(cell)                                     // force a full snapshot
  .unregister(cell)                                   // stop; release resources
Restore::latest(bucket, cell) -> SqliteFile           // rebuild from the bucket
```

The defining property is that `committed` and `await_durable` are the whole
contract celld's request path needs: celld tells the replicator a cell
committed to position N, and later awaits position N being durable. Everything
about how that becomes object-store writes — batching, snapshotting, retention,
concurrency, back-pressure — is the crate's responsibility, hidden behind that
line. Cross-database concerns (fair scheduling of many hot cells, bounded total
fsync and upload concurrency per node, memory ceilings) are solved once, inside
the crate, because it sees the whole node.

### Design goals

These are targets the crate is measured against, not yet-achieved results.

**Durability latency.** A durable write's gate wait should approach one
object-store round-trip. Target: on R2-class storage, durable-commit
acknowledgment p50 ≤ ~50 ms and p99 ≤ a few hundred ms under realistic
per-cell write rates, and — critically — those numbers must hold under
concurrent write fan-out across ≥1,000 cells on one node, not just for a single
hot cell. The failure we are fixing is precisely that the current design's gate
would stretch to seconds under fan-out.

**Throughput and density.** A single hot cell must replicate at its own commit
rate (never fall behind under sustained writes) while ≥1,000 cells are resident
on the node. Per-node aggregate durable-commit throughput must scale with
object-store concurrency, not collapse under per-database fan-out.

**Memory.** The separate Litestream process costs on the order of 0.5 MB
resident per registered database (~450 MB at 1,000 cells, measured
2026-08-03). The in-process replicator must do materially better by sharing
celld's already-open SQLite connections and page state and holding only compact
per-cell replication metadata. Target: replication metadata well under
~50 KB/cell, so a 1,000-cell node spends tens of megabytes on replication, not
hundreds.

**Correctness first.** None of the above is worth a single lost or corrupted
write. The crate ports Litestream's WAL-read and checkpoint-coordination logic
faithfully — the committed-frame boundary, checkpoint/salt-reset detection, WAL
truncation handling, and TXID monotonicity — rather than simplifying it, and is
validated against the reference implementation and through the fleet fault
suite before it replaces Litestream anywhere.

### Why owning the writer makes this tractable

Most of Litestream's subtlety exists because it does not control the databases
it replicates and must defend against another writer overwriting the WAL. celld
is the sole writer and controls every SQLite connection, so it can enforce
`autocheckpoint(0)`, own checkpointing, and eliminate the worst
"another-process-raced-me" branches. Combined with an L0-plus-snapshot layout
(deferring multi-level compaction) and the no-checksum L0 flag Litestream
itself uses, the mandatory correctness surface is a few thousand lines
concentrated in one WAL-read-and-verify state machine — large but bounded, and
directly testable against the reference.

## Status — shipped 2026-08-04

Both tracks landed and are the default. Full progress is in [[log]]; the shape:

- **Output gate (Track 1), default-on.** The core models a gated write as
  `Event::Output { position: Some(...) } → Effect::AwaitDurable →
  Event::DurableReached → Effect::Release`, covered by DST. A bucket-backed
  proof also passes through ownership verification before the release. It gates
  HTTP DO writes, the
  **co-hosted (same-isolate) fast path** (a resident DO called from a co-located
  worker runs its `fetch` inline; that path bypassed the gate and was the source
  of a real steady-state loss until closed), and **WebSocket** broadcasts (a
  per-cell FIFO barrier holds the frames a `webSocketMessage` produces until its
  write is durable). `CELLD_OUTPUT_GATE=0` trades that guarantee for a write
  response that does not wait for object-store replication.
- **One choke point (2026-08-19).** The gate shipped as three mechanisms — the
  core for final responses, a websocket-only FIFO in the shell, and an
  in-handler positional predicate — and each was found wrong on its own
  ([[log]]: #138, #144, #145). They are now one: `Channel` names the six ways a
  cell's state leaves, every egress enters `State::output` carrying it, and the
  core never reads it, which is the model's own shape (`CelldPersistence.tla`
  quantifies one guard over `Channels`). The argument a reviewer checks lives in
  `celld/crates/logic/output_gate.rs`. An alarm write now opens a
  `GateOwner::Alarm` barrier in the same core map (#181), so a read on any
  channel trails it. A streamed response passes the gate once; later body chunks
  do not pass through the gate again.
- **In-process `celld-ltx` (Track 2), the only replicator.** The external
  Litestream backend was removed from the engine the next day (`a408050`;
  `CELLD_REPLICATOR` and `LITESTREAM_BIN` are no longer read — see
  [retire-fake-litestream](retire-fake-litestream.md)). Litestream survives
  only as the differential-test oracle in `celld/crates/ltx/tests`. The
  Litestream-patch path (#1420/#1421) in Track 1 above was **not** taken —
  ltx made it unnecessary.
- **The durability proof is a checkable position, not a trusted boolean.**
  `DurableReached` carries the position the replica actually proved durable, and
  the core acks only when it covers the gated write. This caught two real bugs
  before they shipped (a co-hosted coverage gap, and a batching optimization that
  credited durability it had not uploaded).
- **Validated.** On a live node against R2: rapid writes + immediate SIGKILL +
  wipe + cold restore recover **every** acknowledged write; 0 lost across the
  fleet and local kill tests.

### Measured results and remaining optimization

The design goals below were targets; here is where the numbers actually stand
(mac → real R2, gated writes):

- **Per-cell throughput** was the wall — concurrent writers to one cell each drove
  their own upload, capping ~16-20 writes/sec with a 6-13 s p99. A background sync
  loop that batches a cell's concurrent writes into one upload took it to
  **~190 writes/sec, p99 <1 s** (10× throughput, 6-14× tail). Correctness held:
  30/30 acked writes survive a kill.
- **Cross-cell** already scaled on the shared object_store client (~600 writes/sec)
  and is unchanged-to-better.
- **The single-write latency target (p50 ≤ ~50 ms) is NOT met and cannot be by
  batching** — one write still costs one R2 round-trip (~180 ms mac→R2), which is
  what durability-to-R2 means. This is the honest floor of the current design.
- **Memory** target (tens of MB/1,000 cells vs Litestream's ~450 MB) is expected
  from the in-process design but not yet measured at 1,000-cell scale.

Follow-ups, in the order they matter:

1. **Cross-cell loop tuning — structure landed, throughput win still unmeasured.**
   The unbounded per-cycle `spawn` and the await-the-whole-batch scan were
   replaced by a `Semaphore(64)` fan-out cap and independent self-rescheduling
   per-cell tasks (commit `perf(celld): bound sync fan-out …`). This removes two
   real fleet-scale hazards — ~1000 concurrent uploads under fan-out, and one
   slow cell stalling every other cell's next sync — and preserves RPO=0 (40/40
   kill). It is a *scale-safety* fix: the mac bench cannot put 1000+ hot cells
   behind the loop, so the cross-cell deltas stayed inside measurement noise
   (single-cell 82–160 w/s depending on isolate accumulation; cross-cell
   273–600). The remaining work is the actual before/after throughput+tail
   measurement on the fleet, where the head-of-line difference is exercisable.
2. **A fast durability tier — the real path to sub-round-trip latency.** Ack
   after replicating to a regional NVMe quorum over the overlay (single-digit ms),
   then flush to R2 asynchronously — the Durable-Objects-style sub-10 ms durable
   ack. The position contract already makes a two-speed replicator honest: it can
   report "durable up to position X" from the fast tier, and the core still
   rejects anything short. This is the largest remaining latency win.

   Design constraints adopted up front from Cellarium §6.5/§6.6
   (`raw/2026-08-06-cellarium-design-v1.8.md`; its v1.0 got each of
   these wrong once so we do not have to):
   - The witness set (which quorum acks) is recorded atomically with
     the cell's epoch and is immutable within it; on/off is an epoch
     transition, never a mid-epoch mode flip.
   - Degrading fast-tier → bucket-only is never an unconditional
     fallback: it requires proving `acked ≤ bucket-archived` first
     (flush the backlog, then switch) — the unconditional form loses
     acked writes.
   - Takeover of a fast-tier cell collects unarchived frames from the
     old epoch's recovery quorum and seals it before opening
     (write quorum ∩ recovery quorum ≠ ∅ across reconfigurations).
   - Owner plus the whole quorum lost before archive is declared
     outside the fault model; quorum placement is anti-correlated.
   See also [`write-ack-fencing.md`](write-ack-fencing.md): the tier's
   quorum certificates and a per-cell head CAS want the same protocol
   revision.
3. **Density measurement** at ≥1,000 resident cells (throughput, tail, and
   replication memory) to confirm the in-process design's memory and fan-out
   claims at scale.
