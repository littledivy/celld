# DST production-code audit — 2026-08-02

## Verdict

Celld's deterministic suite is real-code DST at the decision layer, not a
whole-engine deterministic simulation. That is a valuable and honest boundary:
the suite directly drives the shipping ownership, lease, wake, routing,
pressure, eviction, restore-selection, cache, peer-auth, SQLite-failure, and
part of the activation lifecycle logic. It models S3, replication, clocks,
nodes, queues, and scripted cell behavior around those decisions. Tokio tasks,
AWS SDK behavior, registry/latch protocols, V8, WebSocket resources, and most
durability mechanics remain outside the deterministic executor.

The headline count needs that qualification. The current crate has **168
tests**. **158 live in modules that invoke at least one `celld-logic`
function** and ten are wholly independent executable specifications (`timed`,
seven tests; `websocket_registration`, three). Some tooth cases in the mixed
modules deliberately take a sabotaged model path instead of the shipping
function. More generally, "calls production code" ranges from
"the whole transition under test is the shipping `WakeCore`" to "a modeled
queue consults one shipping boolean." It is not a coverage percentage.

Raw lines tell the same cautionary story from the other direction:
`celld-logic` is 1,929 lines, the engine's Rust source is 26,960 lines, and the
DST crate's Rust source is 9,258 lines including its private unit-test modules.
The core is roughly seven percent of the engine by line count but contains a
larger share of distributed-systems decisions. Neither line ratio measures the
remaining adapter risk.

The useful confidence rule is:

> DST confidence transfers to production only when production uses the tested
> transition as its source of truth, and the adapter that applies its effects
> is separately pinned.

## Three kinds of test currently sharing the `dst` name

### 1. Shipping transition under a deterministic executor

These are the strongest tests. The state transition or decision driven by the
sim is the function the binary calls:

- ownership acquisition and epoch fencing: `cell::acquire`,
  `lifecycle::Cell::on_event`, and `lease::decide`;
- wake-entry state: `wake::WakeCore`, including ambiguous completion,
  arm-vs-delete, fail-closed coverage, op quiescence, and liveness across
  crash/takeover schedules;
- routing retry safety: `routing::Dispatcher`;
- pressure and eviction policy: `PressureConfig`, `PressureBudget`,
  `plan_candidates`, `decide_post_close`, and the pin/durability predicates;
- the small cache, restore, peer-auth, SQLite, alarm-retry, and dead-node
  classification decisions.

Even here, the executor is modeled. The ownership sim uses an in-memory CAS
store and modeled replication. The routing sim models the owner and node caches.
The pressure sim models releases and completions. These tests prove the shared
brain over the modeled effects; they do not prove the AWS, Tokio, registry, or
socket hands perform every effect faithfully.

### 2. Shipping leaf inside a modeled mechanism

These tests are useful executable design work, but their green result makes a
narrower production claim:

| area | shipping code actually driven | mechanism still modeled or duplicated |
| --- | --- | --- |
| actor-call scheduling | `schedule::route_worker_fetch` | isolate pump, Worker pool, identity transport, fairness; production only `debug_assert`s the fixed busy-isolate answer before independently enqueueing |
| admission under contention | `pressure::may_admit` | arrival queue, notifications, reservations, peer traversal, deadlines, and eviction completions |
| FIFO fairness | `pressure::admit` | **not wired into production**; the engine still uses `Notify` plus a reservation race |
| activation transaction | `lifecycle::on_event` through restore → runtime-ready → publish | startup timeout, activation latch, registry mutex, sender publication, accounting, and retry |
| lifecycle after activation | the `Cell` is inserted into `lifecycle_cells` | production never feeds it `Tick`, `ArmAlarm`, `AlarmOutcome`, `BeginHibernate`, `WakeEntry*`, or `NodeFenced`; eviction removes the mirror |
| wake store loop | `WakeCore` decisions | production's async `WakeFlusher::reconcile` and the generic `wake::reconcile<ObjectStore>` are parallel executors, not one shared implementation |
| fence and wake timeliness | lease/wake bounds inform the model | `timed.rs` models task topology; only the paired process tests bind watchdog and wake-task independence to the binary |

This category is where a test can accurately prove a policy and still leave the
shipped bug intact. The clearest current example is FIFO admission: the pure
policy and its starvation property are green while the measured production
starvation remains, because wiring was reverted when no runtime tooth could
distinguish starvation from overload.

### 3. Independent executable specifications

`timed.rs` and `websocket_registration.rs` do not call production transitions.
They are not worthless models: both found or clarified real mechanisms, and
their teeth show the stated properties are non-vacuous. Their role is to define
the intended invariant and the fault shape. A process conformance test or a
later reification step is what turns that invariant into a production
regression.

The timed layer now follows this rule well: the virtual-time model states the
bound, while `watchdogAloneFencesWithinTheModelledBound` and
`dueAlarmsDispatchWhileMaintenanceIsLoaded` run the real binary and fail when
the production watchdog or dedicated wake tick is reverted. The WebSocket
registration model does not yet have the equivalent shared transition; its
1,000-race process test is the production tooth.

## What the recent bugs say

The fixes from July 30 through August 2 split into three instructive groups.

### Bugs current DST would now catch directly

| fix | why the current test has production teeth |
| --- | --- |
| `4f4b8df` pressure low-watermark overshoot | the corrected trigger, low-watermark target, budget, and candidate plan are shipping `celld-logic`; `pressure_floor` drives them through partial/failed sweeps |
| `c5710f0` arm racing a pending consume-delete | `WakeCore` owns cancellation and `take_delete`; the deterministic schedule drives the shipping state, and production consults it immediately before the delete |
| `b706441` safe redispatch after a never-connected forward | the binary uses the tested `routing::Dispatcher`; the sim covers ambiguous completion, cache invalidation, budgets, and at-most-once execution, with a process test for the actual cache adapter |
| `86b7dab` a waiter asserting pressure for the whole node | production uses the tested `may_admit`, and the seeded model restores the old latch write as a tooth |
| `7447c83` outbound sockets pinning the entire residency ceiling | the node-wide pin budget and candidate planner are shipping decisions; the process suite verifies the engine counts pinned cells at the call site |

These are the pattern to repeat: extract the smallest load-bearing decision,
make production call it, simulate it under faults, and keep a focused adapter
test where the mechanism can still lie.

### Bugs for which DST supplied the design but not the production regression

| fix | what DST contributes | why the binary still needs a conformance tooth |
| --- | --- | --- |
| `b57f928` / `c2762d3` publish only after isolate readiness, then bound the wait | lifecycle states the restore → runtime-ready → publish order | the readiness channel and its timeout are Tokio/executor behavior; an unbounded await satisfies the pure ordering forever |
| `542aaea` reroute a colliding Worker fetch | actor-call sim states never-nested, identity, progress, and starvation properties | the production pool and channels are modeled, and the real call site does not branch on the core result |
| `da79534` clear the activation-alarm latch and decouple tier-2 wake | `WakeCore` op-quiescence deterministically catches the stale hint; `timed` states the independent-tick requirement | task placement and maintenance concurrency are executor topology, so only the process cohort catches re-serialization |
| `4fe67ef` self-fence despite a hung renewal | lease decision and virtual-time model state the fence bound | independence from the very I/O being guarded is a thread/task property; a fast failure cannot reproduce a black-hole await |
| `b38de12` bound every storage operation | the model now includes ambiguous completion and bounded effects | actual AWS SDK timeout configuration and pooled-connection behavior are adapter properties |

This is the correct complement, not a failure of DST. The failure mode to avoid
is treating the model's revert tooth as though it reverted the production
executor.

### Bugs outside the useful current DST boundary

| fix | why modeling alone would have missed it | useful expansion, if any |
| --- | --- | --- |
| `c5af775` WebSocket pending → live registration gap | the model reproduced two registries, but production did not run a shared registry transition | reify a versioned registration state machine used by `js.rs`; until then the race test is the tooth |
| `9b6b61b` / `83f7532` capacity reservation and stale-peer traversal | no current state contains versioned peer load, per-peer reservation, exclusions, or traversal progress | the first high-value expansion below |
| `2afd19e` / `e614ae2` wait for shedding and keep owned activation local | admission model lacks ownership debt, notification races, deadlines, and routing interaction | the same residency/admission effect loop |
| `f8bf025` truncated peer body reported as success | the error vanished in Hyper body-stream plumbing after routing had already chosen a peer | retain the process stream tooth; optionally reify response completion classification, but a real stream error must still be injected |
| `417186d` Worker socket opened before the run-loop region leaked and deadlocked its own cleanup | the bug depends on synchronous JS before first await, region-frame installation, waitUntil lifetime, and host socket ownership | reify request-region resource adoption only if this family keeps recurring; the current abandoned-socket process test is higher fidelity |
| `f8b9db7` abnormal WebSocket close omitted error delivery | web-platform semantics in the JS harness, not distributed coordination | the workerd/conformance corpus is the right layer |

The lesson is not "put every bug in DST." A simulation of WebSocket close
semantics or a copied Hyper body state machine would mainly test a model. The
right expansion targets repeated coordination and executor-lifetime seams;
the conformance corpus remains the right tool for standards and concrete I/O
adapters.

## Expansion program, reordered by recent bug density

### P0 — one authoritative residency/admission effect loop

This is the highest-leverage next slice. In three days it produced the
reservation race, stale-peer traversal, transient-saturation failure, owned
activation misrouting, waiter-wide pressure, measured starvation, and the
outbound-socket pin interaction. Current coverage tests those decisions in
separate models; the bugs live in their composition.

Add a persistent `ResidencyCore` (name illustrative) whose input includes:

- exact owned/resident/pending counts and high/low watermarks;
- evictability, regular/hibernatable/outbound socket pins, and active-event
  holds;
- waiter identity, arrival order, owned activation debt, deadline, and
  cancellation;
- versioned peer load samples, local reservations, tried-peer exclusions, and
  authenticated capacity rejection;
- shedding started/completed notifications and in-flight eviction effects.

It should emit effects such as `ReserveLocal`, `WaitForRelease`, `ShedToLow`,
`TryPeer`, `ActivateOwnedLocal`, `RejectAtDeadline`, and feed completions back
with operation IDs. Production must branch on those effects; the deterministic
executor supplies completions, delays, stale samples, cancellation, and peer
failures.

Required invariants:

- resident plus reserved never exceeds the ceiling;
- a locally owned cell is never capacity-forwarded;
- an evictable fleet eventually admits without an application-visible capacity
  error;
- a genuinely pinned/full fleet rejects only at the bounded deadline;
- a waiter that observes `k` successful releases cannot be bypassed without
  bound (ready-oldest-first rather than a stuck strict FIFO head);
- reservations, holds, and tickets are released on every cancellation/failure;
- retries visit distinct viable peers and terminate.

Teeth should restore each recent defect independently: omit the pre-activation
reservation, retain a disproven peer, set node-wide pressure from one lost
reservation, drop the shedding completion, forward activation debt, admit a
newcomer ahead of an old ready waiter, or allow all evictable cells to become
pinned.

### P1 — make the per-cell lifecycle persistent and authoritative

`lifecycle::Cell` already contains ownership, restore, runtime publication,
alarms, hibernation, and fencing, but production currently uses it as two
short-lived assertions: acquisition and activation. After insertion into
`lifecycle_cells`, no production event advances it; eviction deletes it.

Turn that map into the source of per-cell coordination truth. Feed it alarm
arm/outcome, activity, WebSocket pin/unpin, replica-check completion,
begin-close result, hibernate completion, activation retry, and node-fence
events. Reify the current eviction TOCTOU protocol as versioned effects so a
socket attachment or activity after a replica check invalidates the stale
nomination. This closes the largest gap between the impressive lifecycle DST
and what the engine actually delegates to it.

### P2 — effect IDs and adapter conformance

Every async effect should carry a monotonically increasing operation ID (or
generation). A completion for an obsolete effect becomes an explicit stale
event, not an implicit race. This is the reusable mechanism behind arm/delete,
activation publication, replica checks, registry closing, and reservation
release.

For each effect vocabulary, keep a small real-process conformance matrix:

- effect emitted → exact adapter action occurs;
- success, definite refusal, transient failure, ambiguous completion, timeout,
  and cancellation map to the correct event;
- stale completion cannot commit newer state;
- fence/stop effects cannot be silently logged as success.

This is more valuable than trying to run Tokio or the AWS SDK inside the
deterministic simulator. It shrinks and pins the adapter while keeping the
core portable.

### P3 — deterministic task topology for the shared executor

Extend virtual time only after P0/P1 identify real effects. Model independent
lanes for lease watchdog, renewal I/O, foreground restore, wake dispatch, entry
maintenance, and eviction. Give effects deadlines, cancellation, queue bounds,
and ambiguous completions. The timed invariants should then consume the same
effect graph production executes, rather than a parallel `Task` topology.

Still pair every topology invariant with a binary conformance test. The
watchdog episode proved why: a simulated independent task says what must be
true; only a black-holed real request proves the watchdog is actually
independent.

### P4 — storage fidelity and state-space visibility

Keep the existing roadmap items after the seam work:

- in-process WAL capture / real storage DST for torn snapshots, local-cache
  freshness, and acknowledged-write RPO;
- differential tests for the in-memory object-store fault model against real
  S3/R2/MinIO behavior;
- state/transition coverage over seeded schedules, so seed count becomes a
  measurable exploration claim;
- bounded exhaustive checking of the shared FSM after the authoritative state
  is small enough to fit.

Storage is important, but the last three days' failures say the immediate
concentration of risk is the executor seam around residency, admission, and
resource lifetime. Widen real-code DST there before adding more detail to a
model production does not execute.

## Acceptance rule for future DST work

The clean-sheet experiment applying these rules is
[`designs/celld.md`](../designs/celld.md).

A new deterministic test should state all four of these in its header or
adjacent design record:

1. **Production transition:** the exact function/state production calls.
2. **Modeled effects:** everything the harness substitutes.
3. **Adapter tooth:** the process or conformance test that proves production
   performs the effect, or an explicit note that none exists yet.
4. **Revert tooth:** the production change (not merely a model parameter) that
   makes the relevant gate fail.

If item 1 is "none," call it an executable specification. If item 3 is absent,
do not claim the binary is pinned. If the revert changes only the simulator,
the test proves the invariant has teeth but not that production is bound to it.

That vocabulary preserves the value of models without letting them borrow the
confidence of shared production code.
