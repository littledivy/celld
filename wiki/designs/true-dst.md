# True DST: run the real coordination and durability under simulation

> **Status: RESEARCH / direction-setting, 2026-07-31.** Extends
> [[deterministic-sim-testing]] (the 2026-07-16 ecosystem survey and intended
> architecture) with a concrete plan grounded in how the shipped code is
> actually structured, and reconciles it with Yusuke's bottom-up
> stateright + in-process-capture work. Not built yet.

## The gap today (why what we have is not true DST)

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

The same coordination **and durability** code runs:

- in **production** over tokio + real S3 + Litestream, and
- in a **deterministic simulator** over an in-memory CAS store, a virtual
  clock, a seeded RNG, and a controllable durability path,

single-threaded, `(seed) -> exact replay`, with V8 kept **outside** the boundary
(cells enter as scripted/adversarial event sources — the seam is already
channel + atomic mediated: a cell isolate talks to coordination only through an
`mpsc<CellJob>` and the `CellActivity`/`next_alarm_ms` atomics). **Litestream
stays** — we keep its LTX format, S3 replication/compaction, and restore; we
change only how changes are *captured* (below).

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

## The durability path: keep Litestream, make it simulatable

This is the biggest change and the one that unlocks DST *of storage* — and it is
exactly where Yusuke's work meets ours.

**Problem.** Litestream tails the SQLite WAL as a **sidecar subprocess** — a
black box the simulator cannot see or perturb, so the highest-stakes failure
modes (a crash inside the replication window losing an acknowledged write, a
torn LTX frame, restoring a superseded epoch) are untestable under DST. p0f
models this abstractly (`REPL_LAG`, `rpo_lost`) but against a fake, not the real
path.

**Yusuke's idea (Turso/libSQL virtual WAL).** Capture SQLite changes
**in-process** instead of tailing the WAL from outside. Two payoffs: (1) you know
the **exact commit** to wait for, so you can block the response until it is
durable — *success ⇒ recoverable even if the node dies* (a real RPO/product win,
not just a testing one); (2) the capture is in-process, so the **simulator
controls it** and storage/recovery faults become DST-testable.

**Reconciliation with "keep Litestream."** Litestream is more than WAL-tailing:
it is the LTX format, the S3 replication/compaction, and restore. Keep **all** of
that. Change only the **capture**: replace the sidecar's async WAL-tail with an
in-process hook (a VFS shim / WAL commit hook / virtual WAL) that produces the
same LTX frames and hands them to a `Replicator`:

- `Replicator::commit(frames) -> DurableWatermark` — production ships via
  Litestream's format/S3 (as a library or a tightly-driven child, not an
  independent tailer) and returns the watermark to await; the sim is an
  in-memory replica applying `REPL_LAG`, torn-write, brownout, and
  stale-restore faults the driver already knows how to inject.
- `Replicator::restore(epoch)`, `snapshot()` — same trait, both impls.

So Litestream stays for what it is good at (durable format, S3, compaction,
restore); capture moves in-process for **synchronous durability** and
**DST-visibility**. This is a product improvement independent of testing, which
is why it is worth the cost.

## Converging the two efforts

- **Yusuke (bottom-up):** an executable stateright model of the core
  ownership/fencing, several in-process SQLite-capture prototypes compared for
  tradeoffs, designed for DST throughout — but no JS runtime yet.
- **Cells (top-down):** a shipping engine (V8/DO/Litestream) and a deep p0f
  simulation of the *protocol model* — but production isn't run under it, and
  durability is a black box.

They meet in the middle at the trait boundary:

1. **One shared sans-IO core**, in Rust, designed to run under **both**
   stateright (Yusuke's exhaustive checkers) and the p0f-descended deep-sim
   driver (Cells' faults, teeth, corpus). Reuse p0f's `Event`/`Action` vocabulary
   and invariants; adopt production's node-lease topology; keep the golden
   `lazy-lease-shadow.json` corpus as the shared oracle.
2. **Yusuke's in-process capture becomes the `Replicator`'s production capture**,
   feeding Litestream (kept). Durability turns synchronous *and* simulatable.
3. **Cells supplies the integration**: the real `ObjectStore` (S3) adapter, the
   tokio executor, and V8-as-event-source; Yusuke supplies the model-checked
   core and the capture. First deliverable is the **agreed interface** — the
   `Event`/`Effect` enums and the `ObjectStore`/`Clock`/`Rand`/`Replicator`/
   `CellRuntime` trait signatures — since two people converging on one core need
   that pinned before parallel work.

## Migration order (incremental; each subsystem lands behind a trait alone)

From the coordination-internals survey, easiest → hardest:

1. **Prove the pattern on the pure bits** already sans-IO: `wake.rs` alarm-truth
   core (`ops`/`covered`/`due_cells`, already `now_ms`-injected) and
   `PressureConfig::state` (a pure function of a sample).
2. **`ObjectStore` + `Clock` + `Rand` traits threaded through `ownership.rs`;**
   lease/takeover/death become deterministic directly (their decisions are tiny;
   the work is the trait + unifying the 5 near-duplicate list loops). Turn the
   renewal loop into a step-function; `Fence` becomes an Effect.
3. **Reify `Ctx` → `State`; rewrite `ensure_cell` and the maintenance sweep as
   `decide -> Vec<Effect>`.** The 370-line sweep (alarm reconcile + owed-retry +
   tier-2 wake + replica verify + idle/pressure eviction, with close-CAS races)
   is the worst entanglement — its predicate is pure but current correctness
   leans on real interleavings.
4. **`Replicator` + in-process capture** — largest, but the storage-DST unlock
   and Yusuke's WIP.
5. **`CellRuntime` stub** via the existing `CellJob`/atomic boundary — can be
   done early and independently.

## What it buys, and what it costs

Buys: the same code model-checked (stateright) **and** deep-simulated (p0f
driver) with fault injection; a **simulatable durability path** (the failure
modes that actually lose data); **synchronous durability** (a product win); and
the honest "run 10⁹ handoffs of the *real engine*" trust story — turning
"deterministic simulation of the protocol" from a claim about a model into a
claim about the shipping code. Costs: a multi-month, invasive refactor of the
coordination core and the durability path — but incremental, subsystem by
subsystem behind traits.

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
