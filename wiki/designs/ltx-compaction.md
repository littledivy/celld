# Litestream-aligned LTX compaction

**Status: additive L1 compaction is implemented as background maintenance,
2026-08-13.** celld still writes ordinary changes at L0. The Rust port now
contains the v0.5.2 codec and streaming compactor, Litestream's level model,
replica-level additive compaction, and a bounded node-wide L1 scheduler. The
remote handoff publishes one level-9 snapshot from the closed database. This
snapshot is an authority artifact, not maintenance compaction: it reads the
current image once and does not merge or delete remote history. The
implementation does not contain L2/L3 scheduling, periodic level-9 snapshots,
restore replanning, or retention.

This page defines the implementation order. The project will port Litestream's
proven compaction mechanics before it adds celld-specific scheduling. It will
adapt only the parts where celld's density, ownership epochs, or process model
are materially different.

This proposal does not change the bounded v0.2.0 release plan. A release-scope
change requires an explicit amendment to `release/v0.2.0-plan.md`.

## Decision

Port the compaction substrate in faithful layers:

1. Align the codec with `github.com/superfly/ltx@v0.5.2`. The new encoder uses
   its size-prefixed LZ4 blocks, and the decoder retains support for older LZ4
   frames.
2. Port `github.com/superfly/ltx@v0.5.2`'s streaming `Compactor` into
   `celld-ltx`.
3. Port the storage-independent level mechanics from Litestream v0.5.16:
   source selection, destination progress, consistency verification, and the
   canonical level definitions.
4. Require exact compacted-file bytes for the same ordered inputs. A file that
   only restores to equivalent SQLite state does not satisfy the port.

Those layers now pass the cross-implementation tests. The first celld
integration schedules L1 compaction for resident cells through one bounded
node-wide queue. It does not copy Litestream's one-monitor-per-database shape.

Retention and deletion are a later stage. The first production stage writes
additive compacted objects and leaves L0 intact. An uncertain compaction can
waste storage, but it cannot remove the only restore path.

## Why now

The 18-node fleet made the missing bound visible. Eight write-hot cells held
5,394 to 8,138 L0 objects each. Serial restore took 654 to 1,002 seconds, and a
later recovery selected chains above 8,400 objects. During those restores,
ownership had already moved, but requests to the affected cells continued to
time out.

Commit `490ff174` made independent GETs concurrent behind one node-wide
64-request semaphore. That correction bounds concurrency, not total work. A
takeover can still require thousands of object reads, allocate the complete
restore plan, and amplify bucket trouble while the fleet is already
recovering.

Compaction therefore addresses a demonstrated availability failure. It is not
only a storage-cost optimization.

## Current Rust state

The original Rust port deliberately shipped an L0-only scope:

- `Db::sync` writes an initial full snapshot and subsequent L0 increments.
- `Db::snapshot_to_writer` emits a valid full LTX snapshot covering
  `MinTXID=1` through the current position.
- `ReplicaClient` lists, reads, writes, and deletes any numeric level.
- `calc_restore_plan` checks level 9 first, then levels 8 through 0.
- Restore implements the compactor's page semantics while reconstructing a
  SQLite database: matching page sizes, final-commit truncation, and latest
  input wins.
- The object-store client preserves the standard `litestream-timestamp`
  metadata.

Commit `2595a71f` added exact LTX input-to-output compaction. The current
integration can publish additive L1 objects after a durable TXID threshold.
It limits each attempt to 256 source objects and 64 MiB of buffered input, and
it limits the node to two concurrent attempts by default. Source listing uses
the last compacted TXID as an object-store offset and stops at the object
limit, so a backlog does not require one unbounded L0 listing per attempt.
The compactor reads a matching local LTX file first and falls back to the
replica, which preserves Litestream's `LocalFileOpener` behavior.

The runtime gate is on by default. `CELLD_LTX_COMPACTION=0` disables it,
`CELLD_LTX_COMPACTION_MIN_TXIDS` controls the queue threshold, and
`CELLD_LTX_COMPACTIONS` controls node-wide background concurrency. This gate
protects a reader-first rollout because older celld binaries cannot read
v0.5.2 blocks.

A graceful remote handoff does not run maintenance compaction. Its final
durability pass uploads the L0 tail and then publishes one full L9 snapshot
from the closed SQLite image. The ownership release follows the completed
snapshot upload. A successor can therefore restore one authoritative object,
while the additive L0 chain remains a safe fallback. Shutdown work is
proportional to current database size instead of transaction history.

Two removed Rust modules do not alter that conclusion:

- `14be77` removed `leaser.rs`. That file implemented `lock.json` lease
  acquisition, renewal, release, and heartbeats. It had no compaction or
  retention behavior, and celld's owner record plus epoch prefix replaces its
  fencing role.
- `fadba7` removed the unused `store.rs`. That file contained pure retention
  selection functions copied from Litestream, including the keep-newest rule
  and L0 eligibility after L1 progress. It did not contain a compactor or a
  scheduler. The relevant selectors remain recoverable from Git when deletion
  begins.

## Upstream reference

The reference remains the same source family used by the Rust port:

| concern | pinned source | behavior to preserve |
| --- | --- | --- |
| LTX codec | `superfly/ltx@v0.5.2` `encoder.go` and `decoder.go` | size-prefixed LZ4 block writes, legacy frame reads, index offsets, checksums |
| LTX stream merge | `superfly/ltx@v0.5.2` `compactor.go` | header construction, TXID continuity, page merge, truncation, trailer checksum |
| level compaction | Litestream v0.5.16 `compactor.go` | compact level N-1 into level N and advance from the destination maximum |
| level schedule | Litestream v0.5.16 `compaction_level.go` | L1 at 30 seconds, L2 at 5 minutes, L3 at 1 hour, snapshots at level 9 |
| live snapshot | Litestream v0.5.16 `DB.SnapshotReader` and `DB.Snapshot` | create `1..P` from a consistent live database cut |
| retention | Litestream v0.5.16 `Compactor` and `DB` retention methods | retain covered history, preserve a contiguous tail, keep at least one usable object |
| restore | Litestream v0.5.16 `CalcRestorePlan` | select the newest usable snapshot and the longest contiguous compacted tail |

"Stay aligned" means that each ported unit names its upstream tag, file, and
function and carries the corresponding behavior tests. It does not mean that
celld automatically tracks Litestream's main branch or imports its process
architecture.

## Byte compatibility is the contract

The Rust compactor must produce exactly the bytes that
`superfly/ltx@v0.5.2` produces from the same ordered input bytes and header
flags. Compatibility includes:

- every output header field;
- size-prefixed LZ4 block bytes and page order;
- the encoded page index and its offsets;
- the empty page terminator;
- the post-apply and file checksums; and
- the complete trailer.

The test compares complete byte slices, not only decoded headers, checksums, or
restored SQLite images. A mismatch blocks the port even when both files decode
successfully. This requirement prevents two implementations from gradually
developing distinct encodings that happen to share a reader today.

The repository keeps a pinned Go oracle for this purpose. Every intentional
move to a newer `superfly/ltx` or Litestream source version must update the
source pin, regenerate the differential fixture, explain the byte change, and
prove old-object restore compatibility in both directions.

LTX v0.5.2 changed new page output from independent LZ4 frames to raw LZ4
blocks with a four-byte compressed-size prefix. The file version remains 3.
The decoder therefore distinguishes the representations through the page
header flag, not the file version. New Rust output must match the exact
`pierrec/lz4` v4.1.23 compressed bytes used by upstream. Merely producing a
valid raw LZ4 block is insufficient because another encoder can select
different matches and change the page index and file checksum.

The repository retains the older Litestream-generated fixtures. Every codec
and compactor change must continue to decode and compact those frame-based
objects.

Backward compatibility is reader compatibility, not forward compatibility for
old binaries. Celld and Litestream v0.5.16 read both page representations.
Litestream v0.5.11 rejects the new page flag, so it cannot read objects that a
v0.5.2 writer creates. The differential external-tool gate therefore pins
Litestream v0.5.16.

## Layer 0: the v0.5.2 codec

Port the page flag, compressed-size field, block decoder, and block encoder
before the compactor. Keep the older frame decoder. Add complete-file fixtures
from the pinned Go encoder, not fixtures generated by the Rust port.

The pinned block encoder is a small Rust port of the fast compressor in
`pierrec/lz4` v4.1.23. The crate must retain its BSD license and attribution.
Exact block vectors cover repetitive and mixed data, and complete-file vectors
cover offsets, the page index, and both checksums.

Do not switch ordinary L0 writes in the reader-compatibility change. An old
celld process rejects the new page flag. During a rolling deployment, that
process can take ownership from an upgraded node and then fail to restore its
new objects. A binary rollback has the same failure.

Use a reader-first migration:

1. Land and deploy the dual decoder while ordinary L0 writes remain framed.
2. Verify every possible takeover target runs the dual decoder.
3. Enable v0.5.2 L0 writes in a separate change.
4. Keep the dual decoder indefinitely and define the minimum rollback version.

The library compactor and the disabled runtime scheduler emit v0.5.2 blocks.
Operators must establish the reader floor before they enable the scheduler,
because restore can select its compacted output during a takeover.

## Layer 1: the LTX stream compactor

Add an isolated `compactor` module to `celld-ltx`. Its API accepts ordered LTX
readers and one output writer. It performs no bucket I/O and owns no scheduling
policy.

The implementation follows `superfly/ltx.NewCompactor`:

1. Decode and validate every input header.
2. Require one page size and a contiguous TXID chain.
3. Construct the output header from the first and last inputs:
   - `MinTXID` and `PreApplyChecksum` come from the first input;
   - `MaxTXID`, `Commit`, and `Timestamp` come from the last input;
   - `NodeID` is zero because one compacted file can span writer instances.
4. Merge inputs in page-number order.
5. For a page present in several inputs, write the newest value.
6. Drop pages above the last input's `Commit` value.
7. Preserve the last input's post-apply checksum.
8. Close every decoder so an invalid trailer or checksum fails the operation.
9. Emit a standard LTX file through the existing encoder.

The core stays streaming through Rust `Read` and `Write` interfaces. The first
object-store integration can still buffer or use a temporary file, but the
format algorithm must not require a database-sized in-memory map.

The initial port does not add celld epochs, object keys, retention, Tokio
tasks, or configuration. Those are outside the format layer.

## Layer 2: level mechanics

Port the storage-independent behavior of Litestream's `Compactor` over the
existing `ReplicaClient` interface:

- find the maximum file at a level;
- compact source level N-1 into destination level N;
- seek after the destination's maximum TXID so repeated passes are
  incremental;
- prefer a local LTX input when it exists and otherwise read the replica;
- publish the destination only after the output stream completes;
- optionally verify that each non-snapshot destination level is contiguous;
- return an ordinary no-work result when the destination is caught up.

Port the canonical level model as data, including validation and previous/next
level navigation. Do not start background work from this layer.

Level 9 remains special. Litestream creates a level-9 snapshot directly from
the live database rather than compacting level 3. The already-ported
`Db::snapshot_to_writer` is the Rust equivalent and remains the source of
level-9 objects.

## Celld integration

Litestream normally operates a small set of explicitly configured databases.
A celld node can hold thousands of resident cells. Copying its monitor loop
would create too many timers, listings, and simultaneous database scans.

Celld therefore adds one scheduler per node with these properties:

- a fixed, small number of compaction permits;
- one in-flight compaction per cell and epoch;
- fair selection across cells rather than a task or timer per cell;
- a trigger based on uncompacted object count and bytes, with time intervals as
  a backstop;
- no work on the output-gate path;
- no background compaction while a cell is activating or evicting;
- no maintenance compaction on the remote-handoff critical path;
- one full closed-database snapshot before a remote ownership release;
- reduced or suspended work while the node is restoring, pressured, or
  shedding;
- bounded temporary disk, memory, upload, and download use;
- cancellation when the resident cell closes or loses authority.

The first thresholds are operational hypotheses. The fleet must measure them
before they become defaults. The resulting contract is a bound on the restore
plan, not fidelity to a timer value chosen for a single-database daemon.

## Epochs and fencing

Compaction occurs inside `cells/<cell>/ltx/e<epoch>/`. It never combines two
epochs. A destination object cannot grant ownership and cannot let a stale
process acknowledge a write.

The compactor can publish only a cut that its source files already make
durable. A successful compacted PUT therefore does not participate in the
output gate; it creates another representation of an already-durable range.

Celld must still constrain destructive work:

- An active owner compacts only its current epoch.
- A sealed epoch is compacted only through the seal's maximum TXID.
- A stale or uncertain owner can abandon a compaction and leave duplicate
  objects. It cannot delete an input.
- A compaction that races a new epoch must not move data into that new epoch.
- Superseded-epoch GC remains separate from within-epoch compaction.

These rules wrap the upstream compactor. They do not change LTX bytes or level
semantics.

## Publication and deletion

Object creation is the commit point for a compacted range. The sequence is:

1. Select and fully identify the source range.
2. Produce and validate the compacted LTX stream.
3. Upload the immutable destination object.
4. Observe a successful object-store result.
5. Expose the object to ordinary restore planning.

A crash before step 4 leaves the old inputs authoritative. A crash after step
4 leaves two valid paths over the same transaction range. Both outcomes are
safe.

Deletion adds a reader race: a restore can select an input immediately before
retention deletes it. Before deletion is enabled, restore must be able to
discard a plan containing a newly missing object and calculate a fresh plan.
The retry is bounded and applies only before SQLite materialization begins.

The production stages are therefore:

1. **Library only, complete:** port and cross-test the compactor without
   runtime use.
2. **Additive L1, implemented but disabled:** compact bounded L0 prefixes and
   delete nothing. This bounds the L0 tail but not the number of L1 objects.
3. **Additive hierarchy:** schedule L2/L3 and periodic level-9 snapshots. This
   stage establishes a long-term bound on the complete restore plan.
4. **Restore replan:** tolerate an input disappearing after plan selection.
5. **L0 retention:** delete only old L0 objects covered by a published L1
   range, preserving Litestream's contiguous-tail and keep-newest rules.
6. **Cascading retention:** retain snapshots and lower levels according to an
   explicit product retention policy.
7. **Epoch GC:** remove superseded epoch prefixes only after a newer epoch is
   independently restorable.

Every ambiguous delete or eligibility observation fails toward retention.
Compaction can leak; it cannot guess that history is disposable.

## Retention product decision

Today celld retains LTX history indefinitely and exposes only latest-state
restore in its normal runtime path. The restore library can target a TXID, but
the product does not promise point-in-time recovery.

Before stage 4, decide and document one of these contracts:

1. Latest durable state only, with a short safety window.
2. Time-bounded point-in-time recovery.
3. Operator-owned retention through bucket lifecycle policy.

Litestream supports active retention and a mode where the provider owns
deletion. Celld should preserve that distinction where possible. It must not
silently convert indefinite history into latest-only retention as a side
effect of improving restore latency.

## Verification

The library port lands before the runtime scheduler. Its gates are:

- Identical ordered inputs and header flags produce byte-for-byte identical Go
  and Rust compacted LTX files.
- Rust writes the complete bytes produced by the v0.5.2 Go encoder.
- Rust decodes and compacts pre-v0.5.2 LZ4 frame objects.
- Go-generated LTX inputs compact in Rust and restore through Litestream.
- Rust-generated compacted files open, inspect, and restore through
  Litestream.
- Go-compacted files restore through Rust.
- Page size mismatch and non-contiguous TXID inputs fail.
- The latest version of a repeated page wins.
- Pages above the final commit are absent.
- The first pre-apply checksum, last post-apply checksum, and last timestamp
  survive.
- Truncated, corrupt, and missing inputs cannot publish a destination.
- A growing and checkpointing SQLite database remains valid after compaction.
- A compacted restore produces the same SQLite image as the complete L0 chain.

The runtime gates then add:

- cancellation and concurrency limits across many cells;
- compaction concurrent with writes;
- compaction concurrent with takeover and epoch sealing;
- a process crash at every publication and deletion boundary;
- restore replanning during retention;
- RPO=0 across owner loss immediately before and after compaction;
- provider fault injection for list, GET, PUT, and DELETE;
- a fleet cell with at least 10,000 durable L0 transactions followed by forced
  owner loss.

The negative control disables compacted-level selection and must recover the
large restore plan. A test that passes without using the compacted object does
not verify compaction.

### Test location

By explicit human decision on 2026-08-11, the upstream-port and LTX-format
tests for this work live in `celld/crates/ltx`. This crate is the public LTX
implementation, so its codec, compactor, property, fuzz, fixture, and
differential-oracle tests ship with it.

This is a narrow exception to the monorepo rule. Celld runtime, Worker,
ownership, fleet, and failure-integration tests continue to live under
`tests/`. The public compactor tests establish the portable file-format
contract; the private corpus establishes how the engine uses that contract.

## Telemetry and acceptance

Each attempt emits one wide event with:

- cell, epoch, source level, destination level, and the TXID range;
- input object count and bytes on success;
- local and remote input object counts on success;
- output bytes on success;
- queue time and total work time; and
- the result and error on failure.

Later stages can add phase timings, resource peaks, and destructive-decision
evidence when those operations exist. The additive stage performs no deletion.

The first fleet acceptance criteria are:

- no acknowledged write is lost across a forced owner failure;
- no compacted object changes the restored SQLite bytes;
- compaction causes no output-gate latency regression at steady load;
- the number of objects read for a hot-cell restore stays within the selected
  snapshot or compacted anchor plus a bounded tail;
- one cell's compaction cannot consume all restore or upload permits;
- a failed or cancelled compaction leaves an ordinary L0 restore path;
- retention converges without gaps only after the additive stage passes.

The thresholds and latency target remain measured outputs until the fleet
produces enough data to set honest defaults.

## Non-goals

- Do not restore the removed object-store leaser.
- Do not make compaction part of the durability acknowledgment path.
- Do not invent a celld-specific LTX level or object format.
- Do not use Parquet as replication authority or as a compaction manifest.
- Do not require the Managed Control Plane.
- Do not require successful compaction for a correct ownership handoff.
- Do not enable deletion in the same change that first produces compacted
  objects.

## Open questions

- Can the object-store adapter stream a compacted upload without changing the
  complete `ReplicaClient` surface, or should the first integration use a
  bounded temporary file?
- Which level and byte thresholds give the best restore bound at celld's
  thousands-of-databases density?
- How often can a live level-9 snapshot scan a large database without
  disturbing request latency?
- What retention contract belongs in the standalone product?
- When is a newer epoch independently restorable enough to delete every older
  epoch?
- Should compacted-object production pause during a clean binary reload, or
  can the successor safely resume the incomplete range from bucket state?
