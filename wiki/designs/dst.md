# DST: the real coordination core under simulation

> **Status: LANDED, 2026-07-31.** The plan below is built. The sans-IO
> coordination core ships as `celld-logic` (`celld/crates/logic/`); `tests/dst` drives
> it for real under the full fault model; `tests/p0/p0f` is deleted and its
> coverage — every invariant, fault, tooth, and the lazy-lease-shadow oracle —
> lives in `tests/dst` ([[p0f-coverage]]). The two sections here are the
> current state; the design record that got us here follows.

> **Post-promotion note (377ba9b, 2026-08-03).** The core was promoted to
> the in-tree engine and its leaf modules were folded together: `lease.rs`,
> `cell.rs`, `lifecycle.rs`, and `evict.rs` no longer exist — their
> transitions live in the unified machine `celld_logic::on_event`
> (`celld/crates/logic/lib.rs`), with `wake`, `pressure`, `alarm`, and
> `schedule` remaining as modules. `celld/src` is now the flat
> `celld/crates/celld/*.rs`; the aws-sdk S3 client became `object_store`
> behind `bucket.rs` ([[s3-client-dedup]]); and the Litestream subprocess
> was replaced by the in-process `celld-ltx` replicator ([[rpo-zero]]), so
> the durability-path punt below ("Litestream stays a subprocess") is
> superseded — capture is in-process now, though storage-DST over the real
> capture code remains open. `tests/dst/src/lazy_shadow.rs` was renamed to
> `lazy_node_lease.rs`. Old names below in the slice tracker and design
> record are the historical record; read them through this mapping.

> **Whole-system S0 note (2026-08-16).** The execution domain, steppable
> Actor, and record/replay tape substrate now exist. The
> [S0 boundary audit](../engine/dst-s0-boundary.md) classifies both Rust crates
> with zero unclassified sites. The smoke World adds no fault schedule, so the
> coverage claims below do not expand yet.

> **Whole-system S1 note (2026-08-18).** The
> [single-node World](../engine/dst-s1-single-node.md) now executes the real
> Actor, SQLite, LTX capture, bucket-proof output gate, C1 ownership reread,
> reset, compaction, and restore path over the staged `SimStore`. R1, R4, and
> R5 have an executable 1,000-seed shipping-policy gate and first-class teeth.
> Restore reads the newest complete LTX prefix and ignores legacy epoch-seal
> objects. V8 remains outside the World.

> **Whole-system S2 note (2026-08-18).** The
> [whole-node World](../engine/dst-s2-logical-crash.md) now executes local
> pressure, eviction, alarms, WakeFlusher, clean reload, and legacy no-fold
> dead-node cleanup. A production fence becomes a World quarantine, and a
> logical crash retains futures without destructors while it snapshots visible
> directory bytes without SQLite `-shm`. A successor in a fresh execution
> domain proves WAL recovery from that image. This is not a process-exit,
> process-kill, or physical-storage claim.

> **Whole-system S3 note (2026-08-19).** The
> [fleet World](../engine/dst-s3-fleet-world.md) now runs two or three real
> Actor, node-log, and follower executors behind the shipping member-transport
> seam. It exercises fleet and bucket proofs, member and store partitions,
> generation-qualified sessions, folded log recovery, and thirteen
> anti-vacuity teeth. The simulated transport does not execute PeerAuth or a
> real socket, and the retained-disk branch is an explicit clean-reload model.

## Coverage & confidence (what DST does and does not buy)

The detailed production-code audit is
[`dst-production-audit-2026-08-02.md`](../history/dst-production-audit-2026-08-02.md).
It separates tests of a shipping transition from tests that place one shipping
leaf inside a modeled executor, and from independent executable specifications.
That distinction is more useful than the raw test count when deciding what a
green DST run proves.

**High confidence, deliberately narrow.** `tests/dst` drives the coordination
*brain* — the ownership decision, the cell lifecycle, and the node-lease
authority, all transitions of `celld_logic::on_event` (phases, run-first
alarm, hibernation, wake tiers), plus the lazy-lease-shadow oracle
(`lazy_node_lease.rs`) and the wake/pressure transitions — under
a multi-node fault model (skew incl. backward steps, partition, replication lag,
brownout, crash-restart, wake-entry drop) with anti-vacuity teeth that prove the
checks bite. In *lines of celld* that is a few thousand out of a much larger
binary; in *distributed-systems risk* it is the crown jewels — the exact class
of bug that killed v1 (Class 5/6: the async lock that deadlocked, concurrency
bugs found only by watching CI flake).

The bounds on that confidence, honestly:

- **Part of the executor remains outside the World.** S1 and S2 drive the real
  Actor, wake, ownership, SQLite, LTX, and bucket adapters. `RuntimeManager`'s
  V8 registries, isolate lifecycle, peer wire, and process exit remain separate
  process or raw-V8 coverage. **This is the largest remaining executor gap.**
- **The store model's fidelity.** Differential tests compare `SimStore` with
  upstream `InMemory` for method, time-precondition, and invalid-range laws.
  A separate required CI gate runs the shipping `celld-ltx` S3 client against
  pinned VersityGW. Its local wrapper skips by default when Docker or the pinned
  image is absent. A cloud-specific S3 or R2 error mode can still be absent.
  Cloud backend conformance remains an external gate.
- **Physical durability is outside the model.** S1 and S2 drive real SQLite
  commits, LTX capture, upload, compaction, and restore. The logical crash
  copies visible bytes, so it does not model `fsync`, kernel page cache state,
  torn writes, a power failure, or a process kill.
- **V8 is outside the World by design** — cells are scripted event sources.
  The process and raw-V8 corpus covers JavaScript execution, streams,
  web-platform behavior, registries, and cancellation separately.
- **The invariants are the ones we chose.** The teeth prove our checks *bite*;
  they do not prove our checks are *complete*. A safety property nobody thought
  to assert is invisible — the inherent limit of an invariant-based approach.

The mental model: **DST confidence is proportional to how much of the real code
path runs inside the sim.** The hardest kernel is in; the expansion program is
about widening the seam so more shipping code runs under the same lens.

## Expansion roadmap (ranked by leverage)

1. **Close the remaining executor seam.** Bring `RuntimeManager` registry and
   isolate mechanics, peer-wire delivery, and process termination under a
   deterministic adapter boundary. Step 3 of the design record and the
   executor-model decision both live here.
2. **Add physical storage and process-crash DST.** Extend the current
   in-process SQLite and LTX coverage with explicit persistence boundaries,
   torn-frame schedules, process kill, and restart from bytes that the storage
   contract proves durable.
   *Evidence it matters:* `51d4e19` (local sticky-hibernation cache — snapshot
   committed SQLite state outside Litestream's watched path, restore local vs
   R2) is a durability-path bug the coordination sim cannot reach; its
   correctness is filesystem/SQLite/Litestream fidelity, exactly what storage-DST
   would cover. It needed a process-level test instead (see below).
3. **A state-space coverage metric.** S2 records ready-set width and selected
   index, so its gate proves choice-sequence diversity. It does not measure
   semantic branch, liveness, or state coverage. Add those metrics over the FSM
   so the sweep's blind spots are visible.
4. **Differential-test the `ObjectStore` model** against real S3/R2/minio, so
   the store-fidelity bound above is held by evidence rather than assumption.
5. **stateright model-check the core FSM** (exhaustive, bounded) alongside the
   deep sim — the two-exercisers plan in the record below. Catches design bugs
   the random simulator's incompleteness can miss.

### Lab-derived DST wishlist

When a release-lab defect can only be ratcheted with a process test because the
current sans-IO boundary cannot express it, record the missing model surface
here. A process test remains the immediate regression; this list is the debt,
not a reason to delay the fix.

- **Capacity-peer traversal and admission reservations.** Model versioned/stale
  load samples, local reservations, authenticated capacity rejection, cache
  invalidation, and bounded traversal through distinct peers. The live bug
  fixed by `9b6b61b`/`83f7532` needed a four-process test: two admissions raced
  for A's final slot and the loser had to reject stale-full A and B before
  reaching spare C. Current DST covers ownership-CAS contention, not this
  routing/admission protocol. The 1,000-ring turnover lab exposed the next
  missing state: all ten peers could transiently advertise their high
  watermark while asynchronous pressure maintenance was already capable of
  evicting idle cells toward the low watermark. New-cell admission exhausted
  the stale peer traversal and leaked thousands of application-visible
  capacity errors instead of applying bounded backpressure until a shedding
  completion notification made a slot available. Model the maintenance effect
  loop, high/low hysteresis, admission wait deadline, and notification races;
  include the post-CAS activation-debt state, where a real local owner is
  nonresident and must wait locally rather than being misclassified as a new
  cell and capacity-forwarded to another peer;
  assert that an evictable idle fleet makes progress without a capacity error,
  while a genuinely pinned/full fleet fails at the bounded deadline. Teeth
  should retain a disproven peer, omit the pre-activation reservation, drop the
  shedding notification, or fail immediately at transient fleet saturation and
  must violate progress/capacity invariants.
- **Nested-call residency wait graphs.** The 2,000-ring/ten-hop lab offered
  20,000 fresh cells concurrently to a fleet capped near 10,000 residents and
  completed only one traversal. Upstream actor events remain active and
  resident while awaiting downstream actors; admission can therefore fill the
  fleet with non-evictable callers that are themselves waiting for another
  resident slot. The current model has neither invocation edges nor the
  executor's active-event residency hold, so it cannot distinguish ordinary
  transient pressure from this distributed wait-for cycle. Model nested call
  depth, active-event holds, fleet admission tokens/reservations, idle-eviction
  eligibility, and cancellation/deadline release. A wave whose total potential
  call depth exceeds residency must either make bounded forward progress under
  an explicit chain-aware admission policy or reject before partial chains
  consume the fleet; it must not strand nearly all callers until their client
  deadlines. Teeth should omit token propagation, admit one token per hop, leak
  a hold on cancellation, or let all roots enter without reserving downstream
  progress, and must violate the liveness/bounded-resource invariant.
- **Shared maintenance/restore contention and post-load recovery.** The same
  2,000-ring corpus showed that residency is not only a slot-count problem.
  Under the first fair c256 run with 16 hibernation workers, positive restore
  latency was p50 2.5 ms / p95 31 ms and the fleet completed 2,276 traversals.
  After a restart and another pressure wave, 32 workers produced p50 9.07 s /
  p95 10.73 s restores and only 339 successes; reverting to 16 workers did not
  restore the old regime (p50 8.55 s / p95 10.60 s, 134 successes). This does
  not isolate R2 from Litestream, SQLite, or local executor contention, but it
  proves that maintenance parallelism is not a monotonic throughput knob and
  that the shared durability path can remain degraded after offered load ends.
  DST currently treats storage effects as prompt independent completions and
  cannot express this feedback loop. Add a bounded shared effect executor with
  queued restore and hibernate work, concurrency-dependent completion latency,
  cancellation/deadline release, retry/backoff, and explicit post-load drain.
  Assert that background shedding cannot starve foreground restore, in-flight
  maintenance remains bounded, and the system returns to a quiescent latency
  regime after demand stops. Teeth should launch hibernations without a bound,
  give writes unconditional priority over restores, leak canceled effects, or
  make completion latency worsen with queue depth without admission feedback;
  each must violate bounded-progress or recovery invariants. Real storage-DST
  is still required to determine which executor/storage component supplies the
  production latency curve.
- **Indexed dead-node reconciliation as an effect loop.** RETIRED 2026-08-01
  by [`arm-time-wake.md`](arm-time-wake.md): arm-time durable wake entries
  ended the activation sweep, so the marker index lost its only reader and new
  processes no longer write it. The measured history that motivated this item
  (57.6-minute all-or-nothing sweeps, 1.90x cross-generation amplification,
  216-LIST-page scans) moved into that design page. What remains modelable is
  small: bounded marker GC over a paginated LIST with conditional deletes,
  retries with backoff, and node-record retirement once a prefix is clean —
  covered adequately by the existing `dead_node_reconciliation` retry ratchets
  plus process tests until the GC itself shows novel failure modes. The wake
  model's new always-checked invariant (`replicated_armed_truth_is_never_
  entryless`) now carries the lost-wake burden the sweep used to: it already
  caught two real executor orderings (delete-before-put on a moved entry, and
  batch continuation past a failed PUT) that each stranded an armed alarm
  entryless.
- **Deployment-aware reconciliation eligibility.** The actor bucket repeatedly
  restored old `BenchActor` sessions while the active deployment exported only
  `Counter`; startup correctly rejected the missing class and published no dead
  resident, but recovery still spent ownership epochs, R2 reads, activation
  slots, CPU, and memory retrying work that could not become routable. Extend
  the model with deployment generation, exported-class membership, and a
  durable/derived parked state. Drive deployment A→B→A, dead-owner discovery,
  partial class metadata, and concurrent explicit demand; unsupported classes
  must not consume activation admission or spin, while a later compatible
  deployment must make them recoverable without losing state. Current process
  coverage proves failed startup is not published, not this recovery-selection
  policy. The deduplicated recovery rollout exposed the reverse transition at
  larger scale: the active deployment exported `BenchActor`, while historical
  `Counter` and `ChatRoom` replicas restored and then failed actor-name
  validation because their namespace keys were absent. In the first 16 minutes,
  indexed markers fell from 217,286 to 215,468, but distinct cells moved only
  from 113,616 to 113,601; duplicate hints were retiring while incompatible
  cells remained deliberately unresolved. Extend the model with Wrangler class
  migrations (rename/delete), classification of transient metadata absence
  versus a terminally removed class, bounded retry/backoff or quarantine, and a
  deployment-change wakeup. An unsupported historical class must not consume
  unbounded ownership epochs, storage restores, or activation slots; neither may
  it be silently retired while an alarm-bearing lineage could become valid
  again. Teeth should retry a terminal class on every waker tick, permanently
  park a transiently missing class across a compatible redeploy, delete a
  lineage before its migration decision, or map a renamed class to the wrong
  namespace identity.
- **Registry/latch transition mechanism.** `activation_transaction` now models
  restore → runtime-ready → registry-publication and forbids dead residents,
  but it does not run the production activation latch, `begin_close`, registry
  mutex, sender channel, or accounting adapter. Reify reservation acquire/release,
  publish, close, and retry as effects so DST can catch adapter ordering and
  publication leaks rather than assuming those effects are faithful.
- **Atomic WebSocket pending→live publication.** The `c5af775` bug lived in two
  separately locked registries: a frame could arrive after pending drain but
  before live-sender publication. It has a 1,000-race process regression, not a
  DST test. Add an abstract connection-registration state machine (pending
  frames, live sender, close, emit) driven by the real registry transition;
  the tooth splits drain from publish and must strand a frame.
- **Nested actor-call scheduling and fairness.** Rings create dependency graphs
  of suspended actor events while later hops and reentrant callbacks run. The
  V8 handler stays outside DST, but `CellRuntime` can emit scripted
  call/suspend/resume/complete events. Model bounded Worker slots, per-actor
  serialization, reentrancy, cancellation, and one slow ring among many fast
  rings; assert global progress and bounded starvation. The 256-ring warm lab
  produced the first concrete failure: one top-level Worker fetch was observed
  while its chosen cell isolate was pumping a nested actor event and escaped
  as `reentrant worker-fetch unsupported`. Add top-level Worker dispatch and a
  stateless fallback queue to the model. The invariant is that a Worker event
  may never execute nested in the same isolate, but collision must reschedule
  it with the same request/reply identity while actor callbacks continue to
  make progress. A tooth that rejects instead of rescheduling must fail. The
  process suite immediately covers overlapping warm waterfalls; DST cannot
  yet express the Worker/cell queue boundary.

### Closing the seam — slice tracker (roadmap #1)

Slice tracker, kept as the record of how the seam closed (module names are
pre-377ba9b; the leaf modules named below now live inside
`celld_logic::on_event`). Each slice lifted one pure decision into
`celld-logic` and made production its executor. Easiest → highest-leverage:

**A. The sweep** (one decision each, low risk — the interleaving guards stay in
the executor):
- ✅ `evict::alarm_pin` — fail-closed hibernation gate for an armed cell.
- ✅ `evict::idle` — idle/pressure eviction: `(pressure_evict, idle_s,
  idle_evict_s) -> Evict|Keep`.
- ✅ `evict::replica_gate` — durability gate: stale-check vs unreplicated vs
  durable, so an epoch the bucket can't restore never hibernates.
- ✅ `alarm::alarm_retry` — the persisted alarm backoff + ceiling (storage.rs
  is its executor). *(B1: `on_event` now calls this too — one policy, counted-
  vs-uncounted modeled, due-time rescheduled forward as production does.)*
- ✅ `lease::node_liveness` / `lease_live` — the dead-node reconciliation classifier (live vs
  dead, with the reused-session generation rule); wired into `dead_nodes` and
  `retire_dead_node`.
- ✅ `evict::PressureBudget` — the eviction budget (nominate = reserve, commit =
  real cut, spent only after removal), fixing the release-lab overshoot.
- ✅ `evict::plan_candidates` — Phase 1 candidate selection over a `CellState`
  snapshot; the convergence property runs against it, not a modeled loop.
- ✅ `evict::decide_post_close` — Phase 2's post-close idle/alarm re-check verdict.

**Bucket A is complete, and the sweep's decisions are fully reified** — Phase 1
selection, the pre-close gates, the budget, and the post-close verdict all run
in production over `celld-logic`. The line this drew: what stays inline is the
concurrency PROTOCOL (activation latch, `begin_close`, registry lock, `spawn`) —
mechanism, not decision-content, and where no bug in this class has lived.
Modeling `begin_close` as an effect loop is possible but tests plumbing, not
correctness. What is left is structural (B) and verification (C).

**B. Wire `ensure_cell` onto `on_event`** (highest leverage). Today production
composes the lifecycle from leaf calls plus glue; `on_event` runs only in the
sim. Make `ensure_cell` build an `Event`, call `on_event`, and run the `Effect`s
through the existing tokio/S3 executor — the slice that makes production run the
code dst actually tests. Large; the sweep slices are the on-ramp.

The three structural divergences to reconcile (mapped against the code):
`on_event` bundles **create + takeover** (`GetMissing → CasCreate`;
`GetOwner → CasWrite`) where production splits `create_cell` / `acquire_cell`;
it bundles **serve + restore** into the `Owned` transition where production
splits `acquire_cell` (CAS) from `finish_activation` (`repl.activate` =
restore, `spawn_cell` = serve); and it holds **alarm truth in `Cell`** where
production holds it in SQLite. The flip is cutover-only — the CAS side effects
cannot be shadowed.

*First slice — acquisition cutover: ✅ LANDED.* `create_cell` and `acquire_cell`
are retired; one executor `ownership::acquire_via_core` drives the machine from
`Activate` to a terminal phase — production now runs the acquisition state
machine the simulator tests. Verified against the full CMCP activation gate
(real cell activation), not just units. The mapping it implements:

| `on_event` effect | executor performs | feeds back |
|---|---|---|
| `Get` | read `cells/<c>/own.json` | `GetMissing` / `GetOwner{owner,etag}` |
| `GetOwnerLease{node}` | read `nodes/<node>.json` | `OwnerLive{expires_ms > now}` |
| `IndexCellMarker` | `ensure_node_cell_marker` | — |
| `CasCreate` | PUT `if-none-match:*` | `CasOk{etag}` / `CasRejected` (412) |
| `CasWrite{etag,takeover}` | PUT `if-match:etag` | `CasOk{etag}` / `CasRejected` |
| `StartServing`/`RestoreTruth` | ignored — `Owned` reached | — |

Loop until `Phase::Owned{epoch}` (return `Some(epoch)`, `record_acquisition`) or
`Phase::Idle` (gave up — live owner or lost race — return `None`). Transient I/O
errors PROPAGATE via `?` (matching `create_cell`/`acquire_cell` today);
`on_event`'s `*Failed` events are the simulator's, not production's. Wire at
`finish_activation`'s `if fresh { create_cell } else { acquire_cell }` site;
retire both once the ownership conformance tests are green.

*Remaining slices — the per-scope `Cell` foundation (reify `Ctx` → `State`).*
Every flip past acquisition needs production to HOLD a `lifecycle::Cell` per
scope and make it the source of truth. The seam (mapped): `acquire_via_core`
returns the `Owned` `Cell`; store it in a new `Ctx.lifecycle_cells` map at
acquisition; `finish_activation` retrieves it (no threading through the spawn).
Then:

- *Slice 2 — restore → resident: ✅ LANDED.* `finish_activation` constructs a
  `lifecycle::Cell` (`Cell::owned`, the post-CasOk state) and drives it through
  `RestoreOk → RuntimeReady → PublishOk` as it performs `repl.activate`, isolate
  startup, and the registry publish; the effect sequence is asserted against the
  machine at each step, and the Cell is held in `Ctx.lifecycle_cells` (dropped on
  eviction). Behavior-neutral — the I/O is unchanged, the asserts are proven by
  the coord test `owned_constructor_drives_restore_to_resident`, and the deep-gate
  runs exercised the new path (activations logged `activated`, asserts never
  fired). Simplifications vs. the sketch, deferred by design: alarm truth is
  `RestoreOk{alarm: None}` (Slice 3 owns it); `DeleteWakeEntries` stays deferred
  to the sweep; and the Cell is constructed at `finish_activation` rather than
  threaded from `acquire_via_core` (object continuity is a Slice 4 concern). As
  intended, nothing reads the `Cell` yet — the payoff is Slice 3.
- *Slice 3 — alarm ownership.* The hard one: `fire_due_alarm` drives `on_event`
  (`Tick → RunAlarm`, `AlarmOutcome → ConsumeAlarm`/reschedule) with `Cell.alarm`
  as truth and `storage` as the executor of `ArmDurable`/`ConsumeAlarm`. This is
  a state-ownership MIGRATION — `Cell.alarm` replaces the SQLite value that
  `fire_due_alarm`, the sweep, and `watch_alarm`'s atomic all read today, so all
  those readers move to the `Cell`. Large; the SQLite impedance B1 flagged.
- *Slice 4 — hibernation.* The sweep feeds `BeginHibernate → PutWakeEntry`,
  gating eviction on `WakeEntryOk`.

Each slice is cutover-only on the critical activation/alarm paths — verify every
one against the full CMCP activation gate, as the acquisition cutover was. This
is a multi-slice project, not one pass.

**C. Adapter-faithfulness test** (orthogonal, cheap). A conformance test that
the executor performs each `Effect` correctly: `Fence ⇒ process::exit`,
`CasWrite ⇒ the conditional S3 call`, `ArmDurable ⇒ wake-entry write`,
`ConsumeAlarm ⇒ delete`. Closes "the hands do what the brain says" without a
refactor.

---

## Design record (how we got here)

The sections below are the original plan (2026-07-31), now built. Kept for the
rationale — why sans-IO, why the node-lease topology, why durability stays a
trait — and as the map of what remains (the durability punt, stateright).

## The gap then (why what we had was not true DST)

We have a *proper deterministic simulation* — but of a **model**, not the
production code. Two disconnected facts:

- **`tests/p0/p0f` is a standalone crate that does not import `celld`.** Its
  `core.rs` is a genuine sans-IO `on_event(state, event) -> Vec<Action>` state
  machine (no async, no I/O, no clock, no locks — `core.rs:1-13`), seeded
  (ChaCha8), fault-injecting (CAS 412 races, partitions, clock skew, replication
  lag, crashes), with BUGGIFY-style **teeth** flags and an anti-vacuity harness
  (`tests/run.ts:208-258`). It is real DST hygiene — of an **idealized invariant
  model**.
- **`celld/src` is tokio + real S3 + a Litestream subprocess, and never runs in
  the simulator.** There is no `Store`/`Clock`/`Rand` trait; the
  `aws_sdk_s3::Client` is threaded raw into every coordination function
  ([[ownership]] `ownership.rs`), the coordination *lifecycle* exists only as
  emergent side effects of imperative code in `main.rs` (the `Ctx` god-struct is
  ~15 `Mutex<HashMap>`s), and durability is a **black-box subprocess**
  (`replication.rs` shells out to `litestream`).

So the sim proves the **protocol design** (invariants I1–I7, RPO, the alarm
claim-then-run and fail-closed-hibernation lifecycle) but **not that production
implements it**, and it **cannot test the storage/recovery path at all** (torn
writes, lost-window-on-crash, restore of a stale epoch) because that path is a
process boundary. This is the FoundationDB/TigerBeetle bar we do not meet: *the
real cluster code runs unmodified in one deterministic process.*

There is also a fidelity bug in the model itself worth fixing regardless:
`p0f/core.rs` renews a **per-cell** CAS object every tick, but production's
authority unit is a **per-node lease** with a write-once `own.json`
(`ownership.rs:1-6`) — so a node fencing *all* its cells at once, and the
"idle cell costs zero bucket ops" economics, are simply unmodeled. (`p0f/lazy.rs`
*does* faithfully model the node-lease decision and even shares its golden
corpus with production `ownership.rs:573-621` — so half of it is already right.)

## Goal

The same **coordination** code runs:

- in **production** over tokio + real S3, and
- in a **deterministic simulator** over an in-memory CAS store, a virtual
  clock, and a seeded RNG,

single-threaded, `(seed) -> exact replay`, with V8 kept **outside** the boundary
(cells enter as scripted/adversarial event sources — the seam is already
channel + atomic mediated: a cell isolate talks to coordination only through an
`mpsc<CellJob>` and the `CellActivity`/`next_alarm_ms` atomics).

**Durability stays behind a trait, not in the core.** Production keeps the
Litestream subprocess unchanged; the sim gets a *modeled* replicator (the p0f
`REPL_LAG` / torn-write / lost-window approach). So this pass delivers true DST
of **coordination** — ownership, fencing, activation, alarms, the maintenance
sweep — while the storage path remains a model, to be made real later (the
durability punt, below). That is the deliberate 80/20: the coordination
lifecycle is where v1's bugs lived (cancellation/lifecycle races) and where the
current tests are weakest; the durability format is already battle-tested by
Litestream.

## Two techniques, both, at different layers (tooling)

Model checking and simulation are complements, not alternatives — and the two
efforts already split along this line.

- **Model checking (stateright).** Exhaustive BFS/DFS over a *small* abstract
  model, proving safety **and** liveness across **all** interleavings up to a
  bound. Ideal for the **core protocol** (ownership/fencing/alarm state space is
  small). This is Yusuke's bottom-up approach and it catches *design* bugs with
  a completeness a random simulator cannot. Limit: state explosion — only the
  abstract core fits.
- **Deterministic simulation (hand-rolled / madsim / turmoil).** Random **deep**
  schedules over the **real** code with fault injection — vastly more system
  behavior (RPO windows, retry storms, timing, the actual `main.rs` lifecycle),
  but not exhaustive. This is p0f's lineage (and TigerBeetle's VOPR, sled,
  Polar-Signals).

**Verdict: run both against one shared sans-IO core.** Model-check the core with
stateright (exhaustive, early, Yusuke's checkers); deep-simulate the *integrated
engine* — the shared core plus the real store/durability adapters, V8 stubbed —
with a hand-rolled driver descended from p0f (its faults, teeth, corpus). Same
core, two exercisers.

Tool notes (from [[deterministic-sim-testing]] plus this analysis):

- **stateright** — adopt for the core FSM model-check. Small models only.
- **sans-IO + hand-rolled driver** — the primary mechanism (TigerBeetle / sled /
  Polar-Signals). No framework lock-in; portable; it is what makes the core
  runnable under *both* stateright and the deep-sim driver. p0f's driver
  (`main.rs:478-700` adapter, `:1219-1325` checkers, `:1339-1426` faults) is the
  working reference to grow into THE driver.
- **madsim** — reconsider *later*, only for residual tokio I/O paths we choose
  not to factor into the core (it intercepts libc clock/getrandom so deps stay
  deterministic). Cost: single-vendor, chases tokio. Not the foundation.
- **turmoil** — do **not** adopt as the mechanism: it requires routing all I/O
  through turmoil types, which the sans-IO trait boundary subsumes more cleanly.
- **Antithesis** — out for now (partnership pricing).

## Architecture: the shared sans-IO core

Factor coordination into a pure core — `on_event(&mut State, Event) -> Vec<Effect>`,
no async/IO/clock/rng/locks — the exact shape `p0f/core.rs` already proves. Then:

- **Traits at the boundary** (the whole nondeterminism inventory routes through
  these):
  - `ObjectStore` — CAS: `get`, `put_if_none_match`, `put_if_match(etag)`,
    `list(prefix)`, `delete`, returning etags. This is the natural seam; today
    every `aws_sdk_s3` call is inline (`ownership.rs`, `wake.rs`) with etag/412
    semantics scattered. Wide but mechanical to lift.
  - `Clock` — split **wall** (`SystemTime`, advisory, skewable) from **mono**
    (`Instant`, the fence is monotonic by design, `ownership.rs:367`).
  - `Rand` — the load-bearing one is the **node-session id**
    (`main.rs:random_node_session_id`, `OsRng`) plus alarm generation; must be
    seeded.
  - `Replicator` — the durability path (next section).
  - `CellRuntime` — the V8 stub; the boundary already exists (`CellJob` channel
    + `CellActivity`/`next_alarm_ms` atomics), so cells become scripted event
    sources with minimal surgery.
- **Reify `Ctx` into plain `State`.** The ~15 `Mutex<HashMap>`s *are* the
  coordination state; make them owned fields the core mutates, and **invert
  control**: the lifecycle (`ensure_cell` / the maintenance sweep) emits
  `Effect`s (AcquireLease, ReadOwner, SpawnCell, Proxy, Hibernate, Fence…) that
  an executor performs — tokio in production, a deterministic loop in the sim.
- **Fix the topology.** Model authority at the **node** level (node lease lapses
  → all its cells fence), folding `p0f/lazy.rs`'s `decide()` (which production
  already mirrors) so the shared core matches production's per-node-lease +
  write-once-cell reality rather than p0f's per-cell idealization.
- **Fence becomes an Effect, not `process::exit`.** The renewal loop (its own OS
  thread + private tokio runtime + `std::process::exit(3)`, `ownership.rs`)
  becomes `tick(now) -> Option<Renew|Fence|Release>`; production's executor
  turns `Fence` into the process exit, the sim into a state transition.

## The durability punt (Litestream stays a subprocess, behind a trait)

Do **not** touch how durability works in production this pass. Litestream keeps
tailing the WAL as a sidecar; we only put it behind a `Replicator` trait so the
sim can substitute a model:

- `Replicator::activate(epoch)` / `hibernate()` / `epoch_replicated()` — the
  operations `replication.rs` already exposes. Production impl = the current
  Litestream subprocess, unchanged. Sim impl = an in-memory model applying
  `REPL_LAG`, torn-write, brownout, and stale-restore faults the p0f driver
  already knows how to inject.

**Accepted limitation:** the sim exercises a *model* of durability, not the real
capture code — it proves coordination correctness *given* a durability oracle,
but does not catch a bug in the WAL-capture/restore implementation itself. That
is the same coverage p0f has today (`REPL_LAG`, `rpo_lost`), except now driving
the **real coordination code** instead of a modeled one — a strict improvement,
and honest about what it does and doesn't verify.

### Later (not this pass): in-process capture for storage-DST

The way to close that last gap — and a product win independent of testing — is
to move WAL *capture* in-process (Turso/libSQL virtual-WAL style) while keeping
Litestream's LTX format, S3 replication/compaction, and restore. That yields the
exact commit to await before returning success (success ⇒ recoverable) and a
durability path the simulator can see and perturb (torn frames,
lost-window-on-crash become DST-testable against real code). Deferred
deliberately: it is the most invasive change and it is not where the
coordination bugs live. It slots behind the **same** `Replicator` trait, so the
sans-IO refactor is what makes it a later drop-in. A separate bottom-up effort
is already prototyping this; fold it in when the core lands.

A concrete case landed 2026-07-31: `51d4e19` (`fix(runtime): cache sticky
hibernations locally`) changes `replication.rs` to snapshot committed SQLite
state into a file outside Litestream's watched `*.sqlite` tree and restore it
locally without an R2 round trip, R2 still authoritative after node loss. Its
failure modes — a torn snapshot, a stale local cache winning over R2, the atomic
rename — are exactly what coordination-DST cannot see, because durability is a
*modeled* `Replicator` port there. So it needed a process-level regression
(`tests/runtime/fake_litestream` + `runtime_modes.ts`). In-process capture is what
would let this class be driven deterministically against the real capture code.
Contrast `4f4b8df` (the pressure controller) the same day: a *coordination* bug,
pure and latched, that the sans-IO sim is built to catch.

## Migration order (incremental; each subsystem lands behind a trait alone)

From the coordination-internals survey, easiest → hardest. Progress lives on the
`dst-sansio` branch; the core is `celld/src/sansio/` (ports in `mod.rs`).

1. ✅ **Prove the pattern on the pure bits** already sans-IO: `wake.rs`
   alarm-truth core and `PressureConfig::shedding`. **Done** — both extracted to
   `sansio::{wake,pressure}` and *wired into production* (`WakeFlusher`
   delegates to `WakeCore`; `main.rs` uses `sansio::pressure`), so the shipping
   code runs the extracted core, not a copy. A deterministic in-memory
   `ObjectStore` + seeded schedule prove the wake durability invariant.
2. **`ObjectStore` + `Clock` + `Rand` traits threaded through `ownership.rs`;**
   lease/takeover/death become deterministic directly (their decisions are tiny;
   the work is the trait + unifying the 5 near-duplicate list loops).
   - ✅ **Renewal loop is a step-function; `Fence` is an Effect.** Done —
     `sansio::lease::decide(LeaseTick) -> LeaseAction`; the loop is its executor
     (`Fence` → `process::exit(3)`, `Renew` → CAS). Monotonic-by-construction,
     unit-tested, at the node-lease topology.
   - ✅ **Per-cell acquisition decision extracted.** `sansio::cell::acquire`
     (Probing→Claiming: `GiveUp`/`NeedLiveness`/`Defer`/`Take{epoch,takeover}`)
     and `relinquish`; `acquire_cell`/`relinquish_cell` are the executors.
   - ⬜ Full `ObjectStore` port through the async CAS + list-loop unification
     entangles with the port's return shape (etag vs. last-modified); deferred
     with the executor-model decision.

**First DST result (`dst-sansio`, `celld/src/sansio/sim.rs`).** A deterministic
multi-node sim drives the *real* `cell::acquire` + `lease::decide` against a
modeled epoch-prefix store, with clock-skew and partition faults. Over thousands
of seeded schedules the real code upholds epoch-fenced durability (epoch
monotonic; one winner and one writer per epoch prefix); a BUGGIFY that breaks the
CAS/epoch discipline is caught (teeth). **Finding:** *serve-exclusion is not a
celld invariant* — a wall-skewed node can take over a briefly-partitioned peer
before that peer's monotonic self-fence fires, so two nodes transiently serve.
celld does not prevent this; it makes it safe by fencing durability at the epoch
prefix (and claim-then-run for alarms). The per-cell liveness gate is efficiency,
not safety. **Second result:** with a modeled replication lag, the sim proves
`INV-DURABLE-MONO` (replicated writes never regress — a superseded lineage never
becomes the restore target) *and* quantifies the RPO gap: writes acked to clients
but not yet replicated when ownership moves ARE lost. That tail — and only that
tail — is precisely what the deferred in-process WAL capture closes. **Third
result (alarms):** `service_due_alarm` is cell-local — celld runs no durable
claim-then-run at epoch — so alarm at-most-once rests on the same epoch-prefix
replication. The sim proves alarms are *at-least-once, not exactly-once* (like
Cloudflare DO): every due alarm fires and the surviving lineage consumes each
generation once (`INV-ALARM-CONSUME-MONO`), but a handoff that loses the
completion in the RPO tail re-fires the handler. Handlers must be idempotent.
3. **Reify `Ctx` → `State`; rewrite `ensure_cell` and the maintenance sweep as
   `decide -> Vec<Effect>`.** The 370-line sweep (alarm reconcile + owed-retry +
   tier-2 wake + replica verify + idle/pressure eviction, with close-CAS races)
   is the worst entanglement — its predicate is pure but current correctness
   leans on real interleavings.
4. **`Replicator` trait** — production impl wraps the current Litestream
   subprocess *unchanged*; sim impl is the modeled replicator. Small (it wraps
   what `replication.rs` already exposes); needed so the sim can run. In-process
   capture is deferred (the durability punt).
5. **`CellRuntime` stub** via the existing `CellJob`/atomic boundary — can be
   done early and independently.

## What it buys, and what it costs

Buys: the same **coordination** code model-checked (stateright) **and**
deep-simulated (p0f driver) with fault injection — true DST of ownership,
fencing, activation, alarms, and the sweep, where v1's bugs actually lived — and
the honest "run 10⁹ handoffs of the *real coordination code*" trust story,
turning "deterministic simulation of the protocol" from a claim about a model
into a claim about the shipping code. (Full storage-DST and synchronous
durability wait for in-process capture, later.) Costs: a multi-month, invasive
refactor of the coordination core — but incremental, subsystem by subsystem
behind traits, and each subsystem is testable the moment it lands behind a
trait.

## What NOT to do

- **Don't drop Litestream** — keep its format, S3 replication/compaction, and
  restore; only the capture moves in-process.
- **Don't make madsim/turmoil the foundation** — framework lock-in and a
  chase-tokio treadmill; sans-IO is portable and is what lets stateright and the
  deep-sim driver share one core. Reconsider madsim only for residual tokio I/O.
- **Don't run V8 in the sim** — foreign nondeterminism (JIT/GC); cells are
  scripted event sources, as every serious DST practitioner excludes.
- **Don't let p0f's per-cell topology leak into the shared core** — authority is
  a node concern; fixing this is a precondition, not an afterthought.

## Negating p0f: the reification design pass

### The realization (why the sim so far is not enough)

The `dst-sansio` branch drives exactly two pieces of real code — `cell::acquire`
and `lease::decide` — and re-models everything else (ownership lifecycle, the
epoch-prefix store, replication lag, alarm firing) inside `tests/dst/sansio_sim.rs`.
That sim is therefore **p0f's driver plus two real leaf functions plus a fresh
model of the rest** — not p0f negated. Its findings are real, but they came
mostly from the sim's model, not celld's code.

To *negate* p0f the real code must **be** what p0f hand-writes. p0f's `core.rs` is
a ~420-line `on_event(&mut State, Event) -> Vec<Action>` state machine
(Idle→Probing→Claiming→Owned→Fenced, alarm claim-then-run, tier-1/2/3 wake,
fail-closed hibernate). All of that must become the sans-IO footprint in celld;
then p0f's *driver* (fault injection, invariants, BUGGIFY, the deep schedule
engine) drives the real core and p0f's `core.rs` is **deleted**. The leaf
extractions were the foundation; the remaining work is the lifecycle.

### Where the core lives (resolving the tidiness tension)

Neither current bridge is right: `include!(env!(…))` is untidy (env-driven source
injection into celld's test binary), and making the celld *binary* also a lib
"just for tests" inverts the reason. **Recommendation: a third option — factor
the sans-IO core into its own library crate, `celld/core/` (`celld-logic`).**

- It is a *real* library, not a test artifact: the celld binary depends on it in
  production (`celld = { …, dependencies: celld-logic = { path = "core" } }`),
  because the pure coordination state machine is its natural boundary — no I/O,
  no tokio, no V8. Tests merely *also* depend on it.
- `tests/dst/` (the sim) and a repointed p0f driver depend on `celld-logic` by
  path — ordinary crate deps, no `include!`. The moat stays private (the driver
  lives in `tests/`, never exported); the core is public (it is real Apache-2.0 code and
  ships under `celld/` verbatim, `core/` included).
- It satisfies the invariants of this repo: `celld-logic` references no private
  path; `tests/` may reference `celld-logic`. No workspace is required (path deps
  work standalone), though `celld/Cargo.toml` may gain a `[workspace]` listing
  `core` for one-command builds.

Migration cost: move `celld/src/sansio/` → `celld/core/src/`, repoint `celld/src`
imports, delete the sim's `include!` mount for a normal path-dep test. Bounded and
mechanical; do it first so every later slice lands in the crate the driver reads.

### State / Event / Effect for the full lifecycle

Reify the coordination fields of `Ctx` (~15 `Mutex<HashMap>`s) into one owned
`State`, and the async orchestration (`ensure_cell`, the sweep, the renewal loop,
alarm firing) into `on_event(&mut State, Event) -> Vec<Effect>` — p0f's shape, at
the **node-lease** topology celld ships. Sketch (refined against `p0f/core.rs`):

- **Event** (what the executor feeds back): `Tick{now_mono,wall}`, `WakeHint`,
  `GetOwner{…}` / `GetMissing` / `GetFailed`, `CasOk{epoch,etag}` / `CasRejected`
  / `CasFailed`, `RestoreOk{alarm}` / `RestoreFailed`, `ArmAlarm{gen,due}`,
  `WakeEntryOk` / `WakeEntryFailed`, `AlarmOutcome{gen,ok}`, `BeginHibernate`,
  `LeaseLapsed`.
- **Effect** (what the executor performs — tokio in prod, deterministic in sim):
  `Get`, `CasCreate/Takeover/Renew`, `RestoreTruth`, `StartServing/StopServing`
  (StopServing IS the fence — `process::exit` in prod, a transition in sim),
  `ArmDurable`, `PutWakeEntry/DeleteWakeEntries`, `RunAlarm{gen,epoch}`,
  `ConsumeAlarm`, `Proxy{node}`, `Hibernate`.
- **State**: per-cell `{ phase: Idle|Probing|Claiming|Owned|Fenced, epoch, etag,
  resident, alarm, hibernating, … }` plus the node lease (`last_ok_mono`, ttl,
  mode). The renewal step-function (`lease::decide`, done) and the acquisition
  decision (`cell::acquire`, done) fold in as the Owned/Probing transitions.

Production wiring: `ensure_cell` becomes *build the Event, call `on_event`, run
the Effects through the existing tokio/S3/Litestream executor*; the registry,
latch, and semaphore stay in the executor, not the core.

### Repointing p0f's driver

p0f keeps its value — the fault model (REPL_LAG, torn write, brownout, partition,
skew), the invariant suite, BUGGIFY, and the deep seeded engine. It stops owning
a *model*: delete `p0f/core.rs`, add `celld-logic` as a path dep, and drive
`celld_logic::on_event` from the same driver. The `tests/dst/` sim and p0f
converge on one harness over the real core (fold the sim's epoch-prefix store and
RPO/alarm models into p0f's, now checking real transitions).

### Invariant reconciliation (real ≠ p0f's idealized)

p0f's I1–I7 assume the *idealized* mechanism it models (notably alarm
claim-then-run at epoch). The real core is weaker, and the driver must assert what
the code upholds, not the model's wish:

- **Survive unchanged:** epoch monotonicity, one-writer-per-epoch-prefix
  (INV-FENCE), durable-write non-regression (INV-DURABLE-MONO), no-lost-lease
  fence liveness.
- **Weaken (and must be restated):** alarm at-most-once → **at-least-once**
  (surviving lineage consumes once; external effect may repeat — celld does no
  epoch claim; handlers must be idempotent). Serve-exclusion is **not** an
  invariant (tolerated dual-serve window; safety is epoch-fenced durability).
- **Add:** the RPO bound (acked-but-unreplicated tail lost on handoff) as an
  explicit, quantified property — the exact gap deferred in-process capture
  closes.

These three are already established on `dst-sansio` (against the two real leaf
decisions); reification extends them to the whole lifecycle.

### Migration order (incremental, production-wired each step)

0. ✅ Extract `celld/core/` crate (mechanical move of `sansio/`).
1. ✅ Reify the **cell lifecycle** (Probing→Claiming→Owned→Fenced) as `on_event`;
   wire `ensure_cell`'s acquire path onto it.
2. ✅ Reify **alarm** arm/fire/consume + **wake** tiers + **fail-closed hibernate**
   into the same core — the sim's alarm/RPO models are now real code (`mnexec`).
3. ⬜ Reify the **maintenance sweep** (the worst entanglement) — owed-retry,
   replica verify, idle/pressure eviction — as sweep Effects. *(Roadmap #1: this
   is the largest remaining slice of the executor still outside the core.)*
4. ✅ Delete p0f's model; its driver's lineage (faults, teeth, corpus) lives in
   `tests/dst` (`mnexec`, `lazy_shadow`) over the real core.
5. ⬜ `Replicator` + `CellRuntime` traits for the residual I/O the core still
   names — pinned in `celld-logic::lib`, wired when the sweep and durability
   slices land (roadmap #2).

Steps 0–2 and 4 landed; each kept production green and became drivable by the
deterministic harness the moment it landed. What remains (3, 5) is the executor
seam and durability — the top of the expansion roadmap.
