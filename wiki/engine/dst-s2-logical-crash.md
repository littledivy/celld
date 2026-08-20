# Whole-system DST S2 whole-node World

Status: implemented on the rolling S1 checkpoint, 2026-08-18.

S2 extends the single-node World across additional local node mechanisms.
It also adds a logical crash and restart model. The model is intentionally
narrow: it quarantines Rust futures and copies visible directory bytes. It is
not a process exit, a process kill, or a physical-storage model.

## Mechanisms inside the World

The S2 World executes these additional production paths:

- `WakeFlusher` reconciliation, arm-time PUT coverage, consume deletes, and
  retry timers;
- Actor timer arms and due alarm dispatch through the scripted SQLite host;
- pressure sampling through scripted `HostServices` metrics and the real
  pressure, eviction, `EnsureDurable`, and `epoch_replicated` path;
- on-demand `.evicted` snapshot creation and reuse, including the guard against
  previous-epoch reuse after a takeover and a failed final durability pass;
- elected dead-node cleanup for legacy no-fold records, including role
  renewal, staged listing, retry suppression, marker deletion, and record
  retirement;
- clean-reload preparation, one-shot marker consumption, and local resume;
- the production Actor node-lease fence path for `Halt`, followed by World
  quarantine.

The World also runs eight concurrent requests through the real Actor executor.
It checks publication before a local reply, one terminal result per request,
and bounded progress. These checks complement the existing Layer A
decision-machine `simulate()` and do not replace it. The fast decision
scenarios and the TLC-derived ratchets also remain in `tests/dst`.

## Logical crash contract

`CrashLogical` occurs only at a World rendezvous. The World first quarantines
the node's store facade and execution domain. Quarantine removes all tasks and
timers from scheduling, rejects later facade calls, and retains each future and
timer without running a destructor. The node then enters a `ManuallyDrop`
graveyard.

An object-store operation registered before quarantine remains in `SimStore`.
An operation before `BodyAccepted` loses its byte source and cannot commit. An
operation after `BodyAccepted` can still commit independently of its dead
caller. Crash-during-eviction exercises the latter ordering against a real LTX
upload.

The retained-disk path copies the visible `data_dir` tree byte for byte and
excludes every SQLite `-shm` file. A successor always uses a different path,
domain, incarnation identity, RNG stream, counter set, task tree, and store
facade. A same-name successor consumes the copied image. A replacement with a
fresh disk restores from the shared object-store lineage.

The crash image must contain a nonempty WAL, and the database file without that
WAL must not contain a local-only sentinel. The same-disk successor opens the
copied image through SQLite and observes that sentinel without a matching
object-store replica. A fresh-disk successor restores the earlier durable row
but not the sentinel. This is evidence of real SQLite WAL recovery from the
copied bytes. The immediate-Drop harness tooth drops the node before the copy,
so the snapshot has no WAL. The missing-WAL vacuity probe then fails.

The trace hash and verdict become final before graveyard teardown. Teardown can
then drop the quarantined futures. No S2 result claims `SIGKILL`, kernel page
cache behavior, an `fsync` boundary, filesystem persistence, torn writes, or a
power-loss ordering.

## RuntimeManager classification

`CellHost::Scripted` deliberately bypasses V8 and parts of `RuntimeManager`.
The following classification prevents an Actor result from becoming a broader
runtime claim.

| mechanism | S2 classification |
| --- | --- |
| lifecycle effect ordering, publication before a local reply, one reply, request progress, output-gate durability, pressure eviction, stop, and Actor alarm timers | Actor-bound coverage in the real stepped Actor with scripted host completions |
| SQLite commits, LTX capture, durability proofs, local snapshot reuse, clean-reload files, and alarm consumption | host-bound coverage through `SimCellHost`, real SQLite, and `LtxRepl`; clean reload does not cover the production generation handoff |
| `RuntimeManager` starting and published registries | retained process coverage |
| the activation latch and its close/publication races | retained process coverage |
| the remote-abort registry and request-cancellation handoff | retained process coverage |
| isolate-pool admission waits, `Notify` wakeups, worker selection, and the reaper | retained process coverage |
| V8 isolate creation, cell queues, registry insertion and removal, alarm reporter ordering, and isolate cancellation | retained raw-V8 and process coverage |

S2 therefore proves the Actor contract against a production-compatible host
boundary. It does not prove the internal registry and isolate mechanisms that
implement the V8 arm.

The dead-node case is also compatibility coverage. It drives deletion and
retirement for a legacy record without a folded node log. Current folded-log
records retain their log state and use tombstones, so this case does not prove
their recovery or retirement path.

## Teeth and vacuity

| tooth | required red result |
| --- | --- |
| drop Actor timer arms | both the node-lease fence and cell-alarm liveness checks fail deterministically |
| ignore `took_over` while selecting a previous-epoch `.evicted` file | a takeover reuses stale previous-epoch local state and violates R6 |
| skip the arm-time wake PUT | an armed alarm has no durable wake entry |
| ignore a consumed alarm during restore | the consumed generation appears armed again |
| drop the crash node immediately | the WAL-recovery vacuity probe reports that the crash snapshot has no WAL |

The `IgnoreAlarmConsumeOnRestore` tooth synthesizes a stale restored alarm in
a test-only branch. The positive schedule tests the shipping reconcile task,
but this tooth does not independently disable that task.

The takeover tooth applies only to a previous-epoch `.evicted` candidate.
A clean process reload can reuse the same epoch because it retains the live
database and the complete LTX metadata. An eviction snapshot has no LTX
metadata, so its wake must advance the epoch and treat the snapshot as the
previous epoch's baseline.

Each tooth runs twice and produces the same failure. The positive crash
schedule also runs twice and produces the same trace hash. Additional probes
require the accepted eviction upload to commit after its caller dies, the
pre-acceptance upload to stay uncommitted, local reuse to consume the
`.evicted` file in a fresh epoch without replica-prefix reads, the due alarm to
remove its SQLite row, the failed durability pass to leave the cell resident,
and the legacy dead-node cleanup to perform exactly one delayed retry.

## Local verification

The focused S2 test selection builds the private Rust corpus and runs the
mechanism, tooth, crash, and service cases. A separate accepted command sets
`CELLD_S2_SEEDS=64` and rotates 16 schedule seeds through each of the timer,
pressure, local-reuse, and executor-progress families. Each family keeps its
World seed fixed, runs each schedule twice, and requires branching ready sets,
non-first choices, distinct choice fingerprints, and distinct trace hashes.
The scheduler chooses among ready steps, but each pending store operation
exposes only its default or state-determined stage. The sweep does not explore
alternative store fault outcomes such as a drop, a lost response, silence, or
a truncated body.
The ordinary repository tasks do not set the variable in S2, so they skip the
sweep. The runner rejects fewer than 64 cases unless
`CELLD_S2_ALLOW_SHORT_SWEEP=1` explicitly marks a diagnostic run.

Repository-wide formatting, Clippy, public tests, and private tests remain the
landing gates. This audit does not preserve aggregate test counts.

## Scope limits and external gates

S2 has one node and no peer transport. It makes no takeover-peer,
follower-fsync, node-log recovery, bundle-credit, fleet-proof, real-HTTP,
physical-disk, process-exit, or process-kill claim. Its fence case observes
the production Actor fence and then quarantines the World; it does not run the
process shell.

The CMCP activation gate, credentialed R2 and cloud S3 probes, release-lab
runs, and long soak or nightly swarms remain external. S3 adds multiple nodes,
authenticated World transport, ownership takeover, and fleet schedule
families. Later storage slices add process-kill and filesystem-fault evidence
without retroactively widening this logical-crash claim.
