# DST: nested actor-call scheduling & the Worker/cell isolate boundary

Status: **retired 2026-08-06**, with `celld_logic::schedule::route_worker_fetch`
and `tests/dst/src/actor_call.rs`. Step 8 of
[`deleting-the-pump.md`](deleting-the-pump.md) made a cell event an entry
driven by its own task, so nothing nests: there is no "isolate already
pumping an actor event" for a Worker fetch to collide with, and no routing
choice to get wrong. WORKER-NEVER-NESTED is now structural rather than
enforced, which is the outcome this model was written to protect.

The `twin_gate` DST test is what caught it — production stopped calling
`route_worker_fetch`, so the decision was tested by the simulator and run by
nobody. That is exactly the state the gate exists to refuse, and it refused
it the first time the corpus ran green.

What follows is kept for the reasoning, not as a description of the code.

Status: accepted 2026-08-01 (ry). Implements DST wishlist item "Nested
actor-call scheduling and fairness" from [`dst.md`](dst.md). Both the abstract
model (B) and the reification into `celld-logic` driven by production (A).

## The real mechanism being modeled

A cell isolate is single-threaded and runs **one event at a time**. Two kinds
of job land on its channel (`js.rs`):

- `CellJob::Fetch` — a **reentrant actor** event. A ring hop `A→B→A` or a
  self-call `A→A` is serviced *nested* by the run loop's reentrant pump
  (`service_reentrant` / `handle_reentrant_job`) while the outer event awaits a
  downstream reply.
- `CellJob::WorkerFetch` — a **top-level Worker** fetch that routed to this
  cell's isolate as a fast-path optimization (resident-isolate DO path beats
  the stateless pool). Two top-level Worker events must never run concurrently
  in one isolate.

The idle reservation usually keeps a `WorkerFetch` off a busy isolate, but under
enough overlap a queued one is **observed while the isolate is pumping a nested
actor event** (`js.rs:1016`). The correct transition — the fix the 256-ring warm
lab forced — is to **reschedule it to the stateless Worker pool preserving
`request_id`/`reply`** (`fallback_workers.send(WorkerJob::Fetch{…})`), *not*
reject it as "reentrant worker-fetch unsupported." That reschedule, and the
fairness of the pool + cell queues under a slow ring, is what the flaky
`actorFetchCyclesRemainReentrant` process test is really about.

## The scheduler as a sans-IO decision

Reify the scheduling decision as a pure function of state and event, matching
the `on_event` pattern:

    schedule::decide(&mut Sched, Event) -> Vec<Effect>

- **State** (`Sched`): per-isolate `Idle | RunningActor{ ring, depth }`
  (a Worker event may occupy an idle isolate but never coexists with an active
  actor event); a bounded stateless pool of `slots` plus a FIFO `queue`;
  per-request identity (`request_id`, origin ring/hop).
- **Events**: `WorkerFetch{ id, cell }`, `ActorCall{ from, to }` (a hop / a
  self-call), `Resume{ id }` (downstream returned), `Complete{ id }`, and
  `PoolFree{ slot }`.
- **Effects**: `RunActorOn{ cell }`, `RescheduleToPool{ id }` (identity carried),
  `AdmitToSlot{ id, slot }`, `SuspendCaller{ id }`, `DeliverReply{ id }`.

Nondeterminism (which isolate is scheduled next, pool timing, ring speed) stays
in the DST executor's seeded schedule and, in production, in tokio + the real
channels. The decision itself is pure and replayable.

## Invariants

1. **WORKER-NEVER-NESTED** — no isolate ever runs a Worker event while an actor
   event is active on it.
2. **RESCHEDULE-IDENTITY** — a Worker fetch that collides with a busy isolate is
   re-dispatched to the pool with the *same* `request_id`/`reply`; it is never
   dropped, errored, or duplicated.
3. **PROGRESS** — every dispatched request eventually delivers exactly one reply;
   actor callbacks keep advancing (no deadlock among mutually-waiting rings up to
   the residency bound — this is the wait-graph limit that ties to wishlist item
   "residency wait graphs").
4. **BOUNDED-STARVATION (strong)** — a fast ring completes within a fixed bound
   `B` of scheduler steps **regardless** of any number of simultaneously-stuck
   slow rings, given a free pool slot or an idle isolate on its path. Asserted as
   a concrete step bound, not merely "eventually."

## Teeth (each must be caught)

- **RejectOnCollision** — the historical bug: error "reentrant worker-fetch
  unsupported" instead of rescheduling → violates PROGRESS / RESCHEDULE-IDENTITY.
- **DropIdentity** — reschedule loses `request_id`/`reply` → reply lost.
- **RunNested** — admit a Worker event onto an isolate with an active actor
  event → violates WORKER-NEVER-NESTED.
- **UnfairSlot / UnboundedAdmit** — serve the pool LIFO, or admit all roots
  without reserving downstream progress, so a slow ring holds a fast one past
  `B` → violates BOUNDED-STARVATION.

## Plan (A and B)

- **B — abstract model in `tests/dst/src/actor_call.rs`.** Encodes `Sched` +
  `decide` semantics, seeded ring/worker schedules, all four invariants
  (including the concrete `B` step bound), and the four teeth. This is the
  executable spec and de-risks A. Anti-vacuity coverage asserts the schedule
  actually exercises collisions, reschedules, nested reentrancy, and a slow ring
  among fast ones.
- **A — reify + rewire.** Add `celld_logic::schedule` with the pure `decide`,
  matching B exactly. Rewire `js.rs`'s collision/fallback and `lib.rs`'s
  resident-isolate-vs-pool routing to drive it, so production applies the reified
  decision. Then point the DST sim at `celld_logic::schedule` so it ratchets the
  real code, not just the model. Corpus + deep gate must stay green; once A
  lands and the boundary is deterministic, re-enable `actorFetchCyclesRemain`
  `Reentrant` (the disabled process test) since its coverage now has a
  deterministic home.

## Phasing

0. This doc. ✓
1. B: the model + invariants + teeth in `tests/dst`. ✓ (`actor_call`)
2. A1: `celld_logic::schedule::route_worker_fetch` pure decision. ✓
3. A2: engine collision site (`js.rs`) asserts against the coord decision. ✓
4. A3: the DST drives the shipping decision directly; teeth are deviations
   from it. ✓
5. Re-enable the disabled reentrant process test — deferred (see scope note).

## Scope note (what A can and cannot reify)

Unlike `lease`/`cell`/`evict`, cell-isolate scheduling is mostly runtime
plumbing — mpsc channels, an idle-reservation semaphore, and the nested
reentrant pump — not a pure `(state, event) -> effects` decision. The one
load-bearing decision that *is* pure is the routing invariant
(`route_worker_fetch`): a Worker fetch meeting a busy isolate reschedules to the
pool, never runs nested. That is now reified in coord, asserted from the engine,
and driven directly by the DST — the same shape as the other coord decisions.

The pool's FIFO fairness (the BOUNDED-STARVATION property) is FIFO *by
construction* — production's shared mpsc queue — so there is no pure decision to
reify; the DST models the property the plumbing must satisfy, and asserts it.

Phase 5 stays deferred on purpose: `actorFetchCyclesRemainReentrant` was
disabled for **load flakiness** (a genuine timeout under ~2816 cold activations
over 4 slots), not a scheduling logic gap. Re-enabling it needs the load budget
addressed, which is orthogonal to this invariant. The DST now covers the
scheduling *decision* deterministically regardless.
