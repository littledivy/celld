# celld-native rollout pacing

**Status: mechanisms 1 and 2 implemented and GKE-validated, 2026-08-14.**
The loaded paired rerun on the one-spare shape completed all 222,946
logical operations with zero terminal failures and zero forced exits,
against 43.5% headline (4.9% real) loss and two forced exits for the
direct predecessor on the identical same-day shape; the observation-log
entry on [[gke-kubernetes-rollout-log-2026-08-11]] carries the table and
the boundaries (a 1,400 RPS knee on 2026-08-14, and the unresolved
quiescing-pin defect that still bounds the no-spare shape). The first-readiness gate and the drain token landed together.
The v1 settled signal is the drain token alone — a live foreign claim means
a donor is mid-handoff — with the restore-backlog and peer-lifecycle
conditions deferred until the rerun shows they are needed. The token policy
lives in `celld_logic::drain` with its unit tests in
`tests/dst/src/drain_units.rs`; the bounded waits, events, and CAS
mechanics live in `celld/crates/celld/drain_token.rs` and the shutdown and
startup paths of `main.rs`, covered black-box by
`firstReadinessWaitsForASettledFleet` and
`simultaneousDonorsSerializeTheirDrains` in
`tests/runtime/modes_handoff.ts`. The engine renews a held token from the
drain loop, so only a dead holder lets it lapse. The 2026-08-14 GKE
campaign closed the question this page answers. Paced, demand-driven handoff does not need 100%
spare capacity; it needs the rollout to advance no faster than the fleet
recovers. Today that pacing lives outside celld — in spare nodes, affinity
policy, and whatever gate a deployer invents. This page moves it inside the
engine, behind the two signals every orchestrator already consumes: the
readiness probe and SIGTERM.

[[graceful-shutdown-rollout]] records the implemented drain and handoff
mechanism. [[zero-downtime-upgrades]] defines the upgrade contract and its
non-goals. [[kubernetes-rollout-experiment]] and
[[gke-kubernetes-rollout-log-2026-08-11]] hold the measurements cited here.

## What the 2026-08-14 evidence actually says

The published table reads as "three spare nodes reduce loss to 0.072%". The
raw bundles decompose differently. The driver counts an `overrun` when its
own 6,144-operation in-flight bound is full; the operation is never sent
(`tests/lab/kubernetes/driver-worker.ts`, `run()`). Overruns are open-loop
backlog rejection at the generator, not a server failure. Separating them:

| Restore design | Spares | Headline loss | Overrun | Real terminal | Real loss |
| -------------- | -----: | ------------: | ------: | ------------: | --------: |
| eager          |      1 |        24.78% |  87,175 |         6,553 |     1.73% |
| eager          |      3 |        29.00% |  68,761 |         6,509 |     2.51% |
| demand-driven  |      0 |        33.20% | 134,976 |         7,598 |     1.77% |
| demand-driven  |      1 |        14.23% |  28,255 |           325 |     0.16% |
| demand-driven  |      3 |        0.072% |     115 |            44 |     0.02% |

Real terminal outcomes are timeouts, terminal 503s, and connect failures.
The overruns still measure a real ~50-second latency excursion (logical p95
reached 16 s), but they measure the driver's bound, not client failure.

The per-Pod streams assign the real failures to one mechanism. Every
high-loss run ends at least one donor at the 75-second Kubernetes
termination grace with release permits pinned; every low-loss run completes
its drains early:

- Eager restore with three spares still force-killed two donors (76 s, 77 s;
  one at `quiescing=8` with 72 handoffs done). Doubling the fleet did not fix
  eager restore. Capacity is therefore not the fundamental requirement.
- Demand-driven restore with one spare completed all three drains in
  20-29 seconds with zero failed handoffs and zero forced exits. The
  mechanics are already clean at one spare.
- The N-1 steady control (two Pods, 1,500 RPS) had no terminal failure, so
  surviving capacity serves the load. What it cannot absorb is the entire
  1,000-cell migration compressed into one ~50-second window — which is what
  a Deployment produces, because an empty successor reports Ready in seconds
  and Kubernetes advances immediately. The three drains in the one-spare run
  overlapped at 20-39 s, 28-55 s, and 45-73 s.

The "100% extra capacity" reading is therefore three artifacts stacked: an
open-loop loss metric, a three-node fleet where one replacement removes a
third of capacity, and a rollout controller that outruns fleet recovery
because process readiness is its only gate. On the 18-node LAX shape, one
node is 5.6% of capacity and the arithmetic disappears.

## Decision

celld paces rollouts from inside the engine, using only the universal
orchestrator contract: stop one process with SIGTERM, wait for the
replacement to report ready, proceed. No spare-capacity requirement beyond
ordinary headroom, no ownership-aware gate, no `celld rollout` command, no
Kubernetes-specific controller.

This narrows, and does not violate, the [[zero-downtime-upgrades]] non-goal.
celld still never initiates, orders, or rolls back a fleet mutation. It does
two things any disciplined stateful process does: its readiness signal tells
the truth about whether the fleet can afford to lose another node, and its
shutdowns serialize themselves. The non-goal should be restated as "celld
does not initiate fleet mutations."

The deployer's remaining obligations are capacity statements, not
procedure: point the readiness probe at `/__celld/health` (already
required), set termination grace at or above the drain bound, and size the
fleet so N-1 nodes hold the offered load.

## Mechanism 1: fleet-aware first readiness

`/__celld/health` today returns 200 when the process is not draining and
`ready_to_serve()` holds (`main.rs`, health arm; `logic/lib.rs`,
`ready_to_serve`). That is process truth. The Deployment reads it as fleet
truth, and that misreading is the direct cause of the compressed migration
window.

The change: a fresh process withholds its **first** health 200 until the
fleet is settled. After the first 200, fleet state never demotes readiness
again; only local conditions (draining, fenced, lost lease) do. One-shot
gating cannot flap Pods out of Service endpoints and cannot black-hole
ingress during a degraded steady state.

"Settled" is computed from state the engine already has:

- no peer node lease in a draining or handoff lifecycle state;
- no blank-owner backlog above a floor (cells released but not yet adopted);
- the local and reported restore backlog below the pressure ceiling.

A successor that is not yet ready still serves every cell it owns. Peers
forward to its advertised address directly; readiness only gates Service
ingress admission and — the point — the orchestrator's decision to take the
next donor.

The gate is bounded. `CELLD_READY_FLEET_GATE_MS` (default 120,000; 0
disables) caps the wait. On expiry the process falls open to ready and emits
one structured `ready_gate_expired` event carrying the unsatisfied
conditions. A permanently degraded fleet therefore delays a rollout by a
bounded time per node and leaves evidence, rather than wedging it silently.
The state is three-valued and monotonic:

```text
starting -> gated (fleet unsettled, bounded) -> ready (terminal for fleet reasons)
```

An orchestrator that ignores readiness, or a `kubectl delete --force`, gets
the already-defined bounded failure: lease expiry and immediate takeover for
blank-owner cells. The gate adds no new failure class.

## Mechanism 2: drain serialization

Readiness gating reaches only orchestrators that wait on readiness between
replacements. Node drains, cluster upgrades, and spot reclaims can SIGTERM
several celld processes at once. The donors themselves must serialize.

Before the release pump starts, a donor acquires a fleet drain token: one
well-known bucket object, written with the same conditional-write dialect as
every other lease, holding the holder node, a generation, and a TTL. Default
concurrency is one holder. The token is coordination through storage the
fleet already shares; no orchestrator API is involved.

Bounds, in order of authority:

1. A donor that cannot acquire the token keeps its resident cells serving
   and retries. This is a planned wait, not a stall, so it does not count
   against the handoff no-progress interval.
2. `CELLD_DRAIN_TOKEN_WAIT_MS` (default 30,000) caps the wait. On expiry the
   donor proceeds without the token and emits `drain_token_bypassed`. Grace
   is finite; an unserialized handoff is strictly better than a forced exit.
3. The token TTL covers a dead holder. Renewal rides the existing lease
   heartbeat cadence. Release happens at drain completion or process exit.
4. Same-node preserve mode does not take the token. It releases no
   ownership, so it does not contend for fleet handoff capacity.

Two donors racing one token is an ordinary CAS race with one winner. The
loser's bounded wait plus the winner's drain must fit the orchestrator
grace; the `drain_token_bypassed` event is the evidence when they do not.

The token format carries a version field. During a mixed-version rollout an
old binary that does not know the token simply never takes it; the property
degrades to today's behavior, never to something worse.

## Mechanism 3: paced background restore

Demand-driven acceptance (`df4b7484`) removed restore from the handoff
acknowledgement path. The residual latency excursion is one thousand first
requests each paying an L9 download inside one window. A successor
therefore warms its adopted-but-dormant cells in the background: strictly
lower priority than request work, bounded by the existing pressure and
restore-backpressure machinery, abandoned instantly when a real request
arrives for the cell. This attacks the excursion at its source instead of
spreading it.

This mechanism is a follow-on. It must not land before mechanisms 1 and 2
are measured, or the GKE comparison cannot attribute the improvement.

## Mechanism 4: retry smoothing

During a planned transition the engine returns `503 Retry-After` with a
machine-readable reason and jittered delay, per [[zero-downtime-upgrades]]
delivery phase 1. Synchronized client retries fed the measured overload;
jitter desynchronizes them. Unchanged in scope, restated here because the
gate and the token reduce, but do not remove, the transition window.

## Release-pump ordering note

The pump nominates hibernatable cells first, which is the wrong order for a
donor at risk of forced exit: the hot cells — the ones whose loss clients
observe — transfer last. With mechanisms 1 and 2 the risk window shrinks;
if forced exits still appear in the rerun, invert the nomination order so
hot cells transfer first and the force-cut tail is cold cells that recover
by cheap lease expiry.

## Required tests

All coverage lives in `tests/`, per the repo rule. The token is advisory
and never touches ownership, fencing, or the output gate, so the safety
coverage stays where it is; the new coverage pins the policy and the
lifecycle.

Deterministic (`tests/dst/src/drain_units.rs`):

- the pure token policy: claimable when absent, expired, or self-held;
  blocked by a live foreign claim; the exact liveness boundary at
  `expires_ms == now_ms`; the released record reads as absent.

Black-box runtime (`tests/runtime/modes_handoff.ts`, suite `handoff`):

- the first health 200 waits while a foreign token is live, opens when the
  token expires, never demotes afterward, and falls open at a short
  `CELLD_READY_FLEET_GATE_MS` with the `ready_gate_expired` event — while
  requests serve throughout;
- two donors SIGTERMed in the same instant serialize through the token:
  two acquisitions, no bypass, an observable second-donor wait, every cell
  on the survivor, no failed traffic, no lost increment, and an expired
  token left behind;
- the pre-existing demand-driven shutdown test passes unchanged with the
  token in the drain path.

Remaining: a rolling-replacement black-box test where the harness itself
waits on readiness between replacements, and a preserve-mode assertion that
the token is never contended.

## Local kind rehearsal, 2026-08-14

The kind and MinIO lab (`tests/lab/kubernetes`, three workers, required
anti-affinity, 1,000 cells, 100 offered writes per second) ran both
mechanisms under a real Kubernetes control plane on the implemented
revision `e546c78a`. MinIO proves the Kubernetes mechanics only, per the
lab contract; the GCS dialect and the loaded rates stay with the GKE
rerun.

- The paired control (`20260814T204717Z-control-fa85cee6`) had no failed
  attempt and an exact audit. Every pod opened its ready gate in 1-40 ms
  on the settled fleet, so the gate adds no startup latency.
- The measured rollout (`20260814T204859Z-binary-efe1f1e5`) replaced all
  three Pods with fully serialized terminating windows — 20-23 s, 27-35 s,
  and 39-47 s, no overlap, 4-9 s per drain against the 75 s grace. The
  harness default `max_attempts=1` permits no retries, and the run still
  terminally failed only 39 of 14,892 operations (0.26%: 35 HTTP 503, 4
  HTTP 500). The 2026-08-11 local baseline at the same rate and cell
  count recorded 203 failed attempts with a 30-attempt budget. The
  replacement Pods' gates opened in 1-2 ms because stop-first scheduling
  had already serialized the roll.
- A manual simultaneous kill (`20260814T205503Z-simkill-manual`) deleted
  two of the three Pods in one command — the node-drain shape a rolling
  update cannot produce. The token serialized the concurrent SIGTERMs
  exactly as designed: one donor claimed in 16 ms, the other recorded
  `drain_token_acquired waited_ms=3103` after the first donor's complete
  drain and release, with no bypass and both exits ~4 s after SIGTERM. An
  idempotent probe through the Service completed 1,176 of 1,176 logical
  operations across the window with three single retries.

The rehearsal validates the mechanisms in-cluster. It does not measure
the loaded one-spare claim; that remains the GKE rerun in phase 4.

Loaded GKE:

- rerun the one-spare and no-spare shapes with both mechanisms. Prediction:
  the one-spare result approaches the three-spare 0.072%, because that run's
  entire real loss (325 operations) sat inside the compressed window the
  gate removes. Report headline loss and the overrun/real decomposition
  side by side.

## Lab metric correction

`overrun` must be reported as its own column in every future comparison,
separate from server-side terminal failure, and the summary must state the
in-flight bound it derives from. The 30-plus-percent headline numbers on
[[gke-kubernetes-rollout-log-2026-08-11]] steered this design discussion
toward a capacity conclusion the raw bundles do not support. The client
ledger stays authoritative; the decomposition makes it readable.

## Phasing

1. **Done, 2026-08-14.** Fleet-aware first readiness: policy in
   `celld_logic::drain`, the gate task and fall-open event in the shell.
2. **Done, 2026-08-14.** Drain token acquisition beside the pre-drain wait,
   with renewal in the drain loop, the bypass bound, and the release.
3. **Done, 2026-08-14.** The simultaneous-SIGTERM and readiness-gate
   black-box tests; the gated-rolling harness test remains.
4. **Done, 2026-08-14.** The paired GKE rerun: the one-spare shape is
   lossless under pacing and remains heavily lossy on the predecessor; the
   no-spare shape is bounded by the quiescing-pin defect on both engines.
   Recorded on [[gke-kubernetes-rollout-log-2026-08-11]].
5. **Root-caused, fixed, and field-validated, 2026-08-15.** The
   quiescing-pin wedge is a leaked core activity, not stuck live work. The
   paired no-spare A/B on [[gke-kubernetes-rollout-log-2026-08-11]] shows
   the pre-fix engine reproducing the wedge (two donors killed at the
   grace, 7.75% real loss) and the fixed engine completing every drain
   with no forced exit and 0.12% real loss. See "The quiescing-pin root
   cause" below.
6. Paced background restore, then the retry-smoothing 503 contract, then
   the drain-hazard inventory below.

## The quiescing-pin root cause, 2026-08-14

The GKE stall projection identified the pin exactly. The wedged donor's
`shutdown_handoff_stalled` event carried twelve pins across its eight
quiescing cells, and every one had the same signature: a live
`core_request_id` with no shell record — `requestId: null`,
`phase: "unknown"`, `outputGateCount: 0`, no response state. The IDs split
into two old generations (about 7,000 and 45,000 in a run that reached
55,000), and none of the twelve ever emitted a completed request
lifecycle. The pins were not stuck requests. They were bookkeeping ghosts
from earlier load episodes, and the drain merely required the exact zero
they made impossible.

The leak is a race between a route completion and its caller's death. A
request routes `Local`, so `complete_request` activates it
(`logic/lib.rs`, `active_requests`), and the actor sends the `Routed`
reply. The reply send succeeds while the caller's future still exists —
and then hyper drops that future, on the same connection churn the wedge
logs show (about 1,000 `incomplete_message` failures per second). The
`Routed` value dies unread, so no activity guard is ever created and no
`ActivityFinished` can ever arrive. The dropped future's route-cancel
guard sends `Event::Cancel` — and `cancel` cleaned every queue except
`active_requests`. The activity leaked forever, invisibly, until a
quiesce required the cell to go idle. The reply-send-failed compensation
already existed; the sent-but-unread window did not.

The fix is one core transition: `cancel` releases a request that is still
in `active_requests` through the same path as `activity_finished`. The
shell contract makes this safe in every ordering — a consumed route
disarms its cancel guard before returning, a guard that reported finished
has already left `active_requests`, and the actor processes its mailbox
serially — so the release cannot double-fire. The deterministic
reproducer (`tests/dst/src/timed_release.rs`,
`a_cancelled_unconsumed_local_route_releases_its_activity`) wedges the
old core and passes the fixed one; a sibling case pins the no-op
orderings.

## Known drain hazards, inventoried 2026-08-14

The root-cause investigation mapped the remaining paths that can hold a
quiescing cell, none of which explain the measured wedge but all of which
deserve their own work:

- A `gate_write` await ignores its guard's cancellation at all three call
  sites; a dead caller holds the activity until the replication ack or the
  15-second operation deadline. Bounded, but 15 seconds per write during a
  60-second drain window is expensive.
- `Effect::CancelCellActivity` fires once, at nomination. Activity created
  afterward — most notably per-message WebSocket work, which routes to a
  quiescing resident and can open fresh gated writes — is never cancelled.
- The output-gate dispatch path resolves a fresh route before it gates. On
  a quiescing cell that route queues forever while the write's handler
  holds the activity the quiesce is waiting out: a circular wait between
  the route, the eviction, and the handler.
- The internal listener has no connection-level abort registry (the public
  listener's `ConnectionWorkerRequests` is not wired there), and guards
  built by `activity()` carry no request ID, so several dispatch paths are
  structurally unreachable by an abort.
- The JavaScript handler budget (300 seconds) exceeds the drain's
  no-progress interval five-fold, and post-answer `waitUntil` work is
  neither cancellable nor budgeted.

## Sources

- [[graceful-shutdown-rollout]] — implemented drain, handoff, release pump,
  demand-driven acceptance.
- [[zero-downtime-upgrades]] — upgrade contract, non-goals, delivery phases.
- [[kubernetes-rollout-experiment]] — experiment design and run matrix.
- [[gke-kubernetes-rollout-log-2026-08-11]] — the measured observations,
  including the 2026-08-14 capacity table this page decomposes.
- Raw bundles under `~/.celld-kubernetes-lab/results/`:
  `20260814T000732Z-binary-1b7644d9` (demand, 0 spares),
  `20260814T012551Z-binary-0c14d808` (demand, 1 spare),
  `20260814T004406Z-binary-c5e3e730` (demand, 3 spares),
  `20260814T011247Z-binary-305719e3` (eager, 1 spare),
  `20260814T013348Z-binary-41cf7407` (eager, 3 spares).
