# DST: nested actor-call scheduling & the Worker/cell isolate boundary

Status: accepted 2026-08-01 (ry). Implements DST wishlist item "Nested
actor-call scheduling and fairness" from [`dst.md`](dst.md). Both the abstract
model (B) and the reification into `celld-coord` driven by production (A).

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
- **A — reify + rewire.** Add `celld_coord::schedule` with the pure `decide`,
  matching B exactly. Rewire `js.rs`'s collision/fallback and `lib.rs`'s
  resident-isolate-vs-pool routing to drive it, so production applies the reified
  decision. Then point the DST sim at `celld_coord::schedule` so it ratchets the
  real code, not just the model. Corpus + deep gate must stay green; once A
  lands and the boundary is deterministic, re-enable `actorFetchCyclesRemain`
  `Reentrant` (the disabled process test) since its coverage now has a
  deterministic home.

## Phasing

0. This doc.
1. B: the model + invariants + teeth in `tests/dst` (spec, no production change).
2. A1: `celld_coord::schedule` pure module matching B.
3. A2: rewire `js.rs`/`lib.rs` to drive it; verify corpus + deep gate.
4. A3: point the DST sim at the coord decision; retire the abstract copy.
5. Re-enable the disabled reentrant process test; record in `wiki/log.md`.
