# Whole-system DST S1 single-node World

Status: implemented on the S0 rolling checkpoint, 2026-08-18.

S1 runs the shipping `Actor` and the single-node durability path inside the
deterministic World. The World installs a shipper-less `LtxRepl`, so the real
output gate uses its bucket proof and performs the C1 ownership reread before
it releases a response. S1 does not exercise default-posture selection or
shipper installation.

The accepted lane uses the current reset contract and full-prefix restore. A
reset discards the unproved local database, and the next remote restore reads
the newest epoch's full contiguous LTX chain from transaction zero. Legacy
epoch-seal objects do not cap that chain.

## Executed production path

The S1 World executes these components:

- the real stepped `Actor` and its mailbox, effect, timer, output-gate, reset,
  and hibernatable WebSocket paths;
- the `Actor` through `CellHost::Scripted`, where every scripted write is a real
  SQLite commit;
- `LtxRepl`, `celld-ltx`, LTX capture and upload, the default compactor, and
  the shipping restore path;
- `bucket.rs` and `ownership_store.rs` over the injected object-store seam;
- SQLite through the host-callback VFS, so SQLite time, sleep, and entropy read
  the selected execution domain;
- `SimStore` as an upstream `object_store::ObjectStore` implementation.

The World records O1 client events, O2 escapes, the independent O3 durable
lineage, and O4 privileged state probes. `ResponseReleased` and
`ClientObserved` remain separate events. A bucket proof records both its proof
source and the C1 ownership record that authorized release.

V8 does not run in the World. `CellHost::Scripted` models the JavaScript arms,
and a separate raw-V8 corpus checks the boundary schema. The Actor-owned
hibernatable WebSocket barrier runs directly in the World, including the
failure close with code 1011.

## Schedule families

| family | production partial order exercised |
| --- | --- |
| R1 | timeout, response release, `StopRuntime(Reset)`, late bucket commit, and restore; both orders of `ClientObserved` and `RuntimeStopped`, and both legal restore cuts; a later restore reads the complete healed prefix |
| R4 | ownership loss rejects the acknowledgement, while a later full-prefix restore can expose the indeterminate committed write |
| R5 | a legacy zero-seal object remains visible to the store model but does not hide a late LTX upload from restore |
| ambiguous LTX | a held upload that commits and loses its response, and one that is dropped before commit; neither is acknowledged, and only the committed one survives the reset and restore |

The acceptance sweep requires at least 1,000 seeds for each of R1, R4, and R5.
The ambiguous-LTX family runs as a fixed pair of schedules, not in the sweep.
Each R1 seed selects one of the four client/runtime and restore-cut
combinations.
Smoke schedules, replay failures, and tooth failures run twice and require
identical tapes, traces, or errors.

The sweep is a repetition-based regression guard, not an exploration of the
schedule space. `next_step` is fixed-priority and consults no RNG, `TaskId`
carries no seed component, and the seed reaches the engine at only five sites:
SQLite entropy, the session id, the peer key, the generation, and the
conditional-write probe key. The World pins the generation, so raising the seed
count varies SQLite entropy and repeats one interleaving per family — it does
not reach an interleaving that a hand-written schedule does not already reach.
Exploring the schedule space needs a seed-driven choice point in the scheduler,
which S1 does not have and does not claim.

## Store model and conformance

`SimStore` models `Submitted`, `RejectedEarly`, `BodyAccepted`, `Committed`,
`RejectedAtCommit`, `Dropped`, `ResponseDelivered`, `ResponseLost`, and
`Silence`. It evaluates create and update conditions at commit time. An
ambiguous result can therefore hide either committed or non-committed truth.

The model also provides staged GET head and body delivery, page-at-delivery
LIST results, offsets, delimiters, per-key streaming deletes, multipart parts,
completion, abandonment, and all three caller-drop phases. Its committed truth
uses persistent copy-on-write roots. A semantic cut pins an immutable snapshot,
and an O3 check restores from a mutable scratch branch without changing that
root. Shared bodies, an operation journal, version materialization, and pin-aware
collection make the lifetime rules executable.

The injected store has a shipping CAS probe, the `celld-ltx` client suite,
successful method, timestamp-precondition, and invalid-range laws compared with
upstream `InMemory`, and snapshot, branch, version, and lifecycle laws. A
separate conformance lane runs the same `celld-ltx` integration cases against
the extended S3 fixture and the pinned VersityGW v1.7.0 container.

## Independent restore oracle

The O3 planner and page-frame applier do not import the shipping restore
planner, applier, or result. They parse the pinned store root independently and
select an epoch, a snapshot, and multi-level LTX inputs. The planner ignores
legacy epoch-seal objects, and the applier constructs a SQLite image from the
selected page frames.

The independence is in the implementation, not in the selection rules. The
oracle's four-key tie-break — max_txid descending, min_txid ascending, level
descending, created_at ascending — is the same rule the shipping
`restore_candidate_better` encodes, and both take the highest epoch. A spec-level
selection bug would therefore yield identical plans and identical images, and
both the image and selected-key comparisons would stay green. The anchor rules
do diverge and have teeth: the oracle requires the snapshot to start at txid 1,
while shipping takes the last eligible L9 listing entry. The third leg, observed
rows from the World's own commit log, de-common-modes the shared rules only when
a schedule makes tie candidates content-divergent, which single-writer S1
schedules do not.

The oracle's pre- and post-apply database-checksum verification never runs on
production-shaped input, because every shipping writer sets
`HEADER_FLAG_NO_CHECKSUM`. A self-consistent but forked lineage is caught by the
observed-rows and differential legs alone.

The qualification corpus compares every golden cut with stock SQLite content,
anchors the Litestream L0 format, covers destructive changes and compactor
overlap, and rejects corrupt, truncated, range-mismatched, and non-contiguous
inputs. A harness probe holds one upload after the real SQLite commit, so the
live database differs from both valid restore results. The harness tooth then
replaces the observed-result expectation with shipping output. The
independent-image and selected-object comparisons stay active, while the
common-mode lineage defect becomes quiet. This tooth proves that ordinary O3
wiring does not share the shipping result.

## Scripted-host boundary

The boundary corpus pins eight rows: response, fetch, service RPC, service
fetch, cell fetch, cell RPC, hibernatable WebSocket, and self WebSocket. Each
row names its Actor input, successful gate position, alarm observation, escape
observation, cancellation contract, and process-level V8 twin.

The World executes request, gate-write, and WebSocket Actor inputs and records
alarms and post-gate escapes. Raw-V8 tests independently verify response and
alarm positions. Existing process tests remain the source of truth for the
four JavaScript-owned send paths and their exact cancellation behavior.

Each scripted event samples the shared SQLite position before its handler. An
overlap schedule proves that a read-only event gates another event's later
commit without claiming the other event's logical write set. The same schedule
covers an outbound fetch, the final response, and queued WebSocket output.

## Teeth and vacuity

| kind | sabotages that redden |
| --- | --- |
| engine | early ticket coverage; a short gate position; a hidden dirty cell; a suppressed Reset stop; an overwriting fresh create; a superseded restore epoch; a dropped compaction input |
| model | stale-token CAS; false clean rejection after commit; early multipart visibility; a commit before body acceptance; an acknowledgement without a position; a put response that answers the key rather than its own commit; an escape before its gate |
| harness | a tampered tape; a withheld terminal store response |

The common-mode O3 expectation wiring is the one tooth that runs the other way.
Arming it replaces the observed-result expectation with shipping output, which
makes an already-red probe go quiet, so the test asserts detectability
inversely.

The lifecycle vacuity probe observes every terminal store state and caller-drop
phase, against the model alone. Separate World schedules put the engine behind
late commits, resets, ambiguous committed and non-committed LTX responses,
multipart completion, cancellation during routing, cancellation while a response
gate is pending, and cancellation after a WebSocket barrier is queued.

`next_store_step` otherwise prefers the success-ordered stage, so the shipping
Actor and `LtxRepl` observe `RejectedEarly` and `Silence` only through the model
lane. The ambiguous-LTX family is what carries `Dropped` and `ResponseLost` into
the engine; `RejectedAtCommit` reaches it through a failed CAS precondition.

## Local verification

The focused S1 gate builds the private Rust corpus and runs the O3 legacy-seal
qualification, the record-and-replay smoke schedule, and the R1, R4, and R5
families. The store lane runs the simulated backend conformance suite.

The S1 landing procedure sets `CELLD_S1_SEEDS=1000`. The runner rejects a
smaller value unless `CELLD_S1_ALLOW_SHORT_SWEEP=1` explicitly marks a
diagnostic run. S1 does not add repository CI wiring because S4 owns that step.
Repository-wide formatting, Clippy, public tests, and private tests remain the
landing gates, so this audit does not preserve stale test-count measurements.

## Scope limits and external gates

S1 makes no fleet-proof, follower-fsync, bundle-credit, node-log recovery,
logical-crash, filesystem-persistence, or V8-in-World claim. A real R2 or cloud
S3 run needs credentials and is not a local acceptance gate. The CMCP
activation gate and a long nightly swarm also stay external. S2 adds whole-node
mechanisms and logical crash/restart on this checkpoint.
