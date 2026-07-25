# Alarms: wake-on-alarm for hibernated cells

**Summary.** Waking a sleeping object is the point of the Alarms API — DO's
docs headline it ("schedule future wake-ups… guaranteed at-least-once
execution"), and the TTL example only works because an alarm fires on an
object nobody is talking to. celld's scheduler is resident-only: the eviction
sweep refuses to hibernate any cell with a pending alarm
(`main.rs:2053-2058`), so alarms are never *lost* — they are *paid for*, at
full residency, forever. That stopgap breaks three things: the density story
(an alarm-driven agent fleet hibernates nothing), the published economics
(worked personas are understated 4-40x, the DO duty-cycle comparison inverts
by up to ~50x on our side), and — independent of cost — **conformance on node
death**: an owner that dies with alarms armed leaves them unfired until some
request happens to arrive; DO re-instantiates on another machine "following a
short delay." This page pins the contract, records the current state,
corrects the economics, fixes the design (the wiki currently contains two
incompatible waker sketches), lays out the engineering roadmap, and carries
the corrections ledger for code comments, wiki pages, and the landing page.

## The contract (conformance target)

From `raw/do-docs-2026-07-23/` (anchors in parentheses):

- **One alarm per object**; many schedules = store them and reschedule from
  the handler (api__alarms.md:23,37).
- **At-least-once**, retried on uncaught exception with exponential backoff
  starting at 2 s, up to 6 retries, applying to the most recent `setAlarm()`
  (api__alarms.md:24-25,123). celld matches this today
  (`storage::bump_alarm_with_policy`, log.md:1837).
- **Only one `alarm()` invocation runs at a time per object**
  (api__alarms.md:122).
- **The alarm wakes a hibernated object**, and the **constructor runs before
  the handler** on such a wake (api__alarms.md:102,
  examples__durable-object-ttl.md:23). A *pending* alarm does not prevent DO
  hibernation; only alarm *delivery* counts as activity
  (best-practices__websockets.md:342). Our resident pin is therefore the
  behavior [[do-cost-crossover]] calls "the meter you dodge" — DO does not
  pin, and neither may we.
- `getAlarm()` returns null during its own handler unless re-armed;
  `deleteAlarm()` inside the handler prevents retries best-effort only;
  `retryCount`/`isRetry` surface on the info object
  (api__alarms.md:89,109,120-121). All implemented and ported.
- **Precision: no numeric bound exists in the DO docs.** Late is spec-legal
  ("following a short delay"). Early is not: our own ledger asserts "the
  handler does not run before [scheduledTime]"
  (tests/workerd/js/actor-alarms-cases.md:16-17). **Fire late is legal; fire
  early is not.** Waking a cell early is fine — activation is not firing; the
  cell's own scheduler enforces the deadline. This is what makes coarse wake
  ticks and alarm pre-warm both conformant.
- Standing performance constraint from the same ledger: an implementation
  "must not busy-poll SQLite or scan actors globally"
  (actor-alarms-cases.md:27-29).

## Where celld is today

- **Resident path is complete and conformant.** Per-cell thread sleeps on its
  job channel against a cached deadline (no busy-poll), fires via
  `__fireAlarm`, hides the alarm during the handler, applies the 2s×2^n/6
  retry policy with the user/infrastructure error split
  (`main.rs:783-812`, `js.rs:941-975`, `storage.rs:2233-2258`). All four
  upstream workerd alarm suites are ported green (wiki/workerd-tests.md:173).
- **The pin**: eviction skips any cell with `next_alarm_ms >= 0`
  (`main.rs:2056`). Consequences: an alarm-bearing cell is resident forever
  (3.32 MB marginal + an OS thread + a node lease pinned awake), and a lazy
  node holding one can never release its lease
  ([[cmcp-roadmap]] M6 "Connected · idle · no lease required" is unreachable).
- **The orphan hole (conformance bug, P0).** Nothing scans for orphaned
  alarms. `own.json` holds only `{node, epoch}`; the alarm row lives inside
  the replicated SQLite, unreadable without a full restore. Owner dies with
  an alarm armed → the alarm fires only when the next request happens to
  activate the cell — possibly never. This violates at-least-once today,
  regardless of the residency stopgap. **And it is not a crash case: the
  exit-75 live-update restart is a clean shutdown after which activation is
  still request-driven, so every deploy suspends every armed alarm in the
  fleet until first touch.** Node replacement is routine operations, not
  disaster.
- **Assets already in hand** (why the fix is small):
  - `Cell.next_alarm_ms` — lock-free, transaction-aware mirror of the
    committed alarm time, maintained by `storage::publish_alarm` with zero
    hot-path reads, already read by the sweep (`main.rs:47`, `main.rs:2056`).
    The 27.8% RPS regression from per-event alarm reads
    (cmcp-roadmap.md:644-648) is already engineered around.
  - `ensure_cell` — CAS, epoch bump, restore, spawn: a complete
    wake-by-any-cause path. `spawn_cell`'s first poll fires a due alarm
    within 500 ms of spawn. Alarm wake needs a *caller*, not a mechanism.
  - Hibernatable-WebSocket message wake proves wake-a-hibernated-cell works
    end to end ([[websocket-hibernation]], measured).
  - Claim-then-run alarm fencing at the current epoch is designed and
    sim-validated: 2.8 M handler firings, zero cross-epoch duplications
    ([[../wiki/p0/P0F-SIMULATION]]:74-95). Runtime-untested — honest gap
    (log.md:1841-1844).

## Economics

### What the resident pin costs today (the "were we off?" answer)

Yes, for alarm-driven workloads, by one to two orders of magnitude:

- DESIGN.md:497 prices the ambient-agent persona (48 wakes/day) at
  $0.001-0.01/cell-mo. 48 wakes/day means an alarm is always pending ⇒
  resident 24/7 ⇒ ~$0.005-0.04/cell-mo depending on density basis. 4-40x
  understated.
- [[do-cost-crossover]]:88-94 builds the defensible 5-10x ratio on the
  customer's agent having a ~2% duty cycle. With resident-only alarms that
  same agent has a **100% residency duty cycle on celld**, so our column in
  those tables is understated by up to ~50x for alarm-driven fleets. The
  duty-cycle argument currently cuts against us, on the axis
  ([[design-principles]] #6 corrected) we named as our moat.
- 10k-hibernated-cells density claims are unreachable while any of those
  cells hold schedules — which, for the agent market ([[agent-state-market]],
  AGENTS-SURVEY.md:30: setAlarm in 9 of the surveyed repos), is most of them.

### What wake-on-alarm costs once built (all PREDICTED until REMEASURE)

Basis: S3 list prices as in [[idle-economics]]:92; landing/spec numbers noted
where they disagree.

- **Fleet waker**: one LIST per tick of the current due time-bucket. 60 s
  tick = 43,200 LIST/mo ≈ **$0.22/fleet-mo, flat** ([[idle-economics]]:83-88;
  ~$0.19 on R2). Independent of cell count. O(due alarms), not O(cells).
- **Wake cycle** (hibernated → fire → re-hibernate): cool activation 1 CAS
  PUT + ~12 GETs ≈ $0.00001 ([[idle-economics]]:96), plus wake-entry PUT and
  delete ≈ **~$0.00002/cycle, ~$20 per million alarm firings**. Restore
  latency is measured: p50 1.9 ms warm, 57 ms with LTX restore, 0.72 s at
  62 MB (REMEASURE-2026-07-24).
- **Break-even vs staying resident**: resident cost/cell-mo is $0.0052
  (landing math, 1,536 cells/box) to $0.04 (spec-sheet, 200/box). Break-even
  is therefore 260-2,000 wake cycles/mo — an alarm every ~20 min to ~3 h.
  **Policy: next alarm due within ~1 h ⇒ stay resident; later ⇒ hibernate
  with a wake entry.** Both branches cost pennies; neither has a cells×time
  term. The policy replaces the unconditional pin and DESIGN.md:471-475's
  imaginary LRU crossover.
- **Post-wake residency tax**: an alarm-woken cell resets the idle clock
  (`js::touch`) and sits resident for `CELLS_IDLE_EVICT_S` (300 s). At hourly
  alarms that is an 8% duty cycle — acceptable; a shorter post-alarm linger
  knob is an optimization, not a prerequisite.

### The amended invariant

"Zero idle bucket operations" survives **per cell** and is measured
(RUNTIME-PERF.md:49-51, REMEASURE:128-131). The fleet-level statement
becomes:

> Idle bucket operations are zero per cell and **O(1) per fleet per wake
> tick, paid only while any hibernated cell holds a pending alarm.** No cost
> term scales with cells × time.

This is the form every gate in [[cmcp-roadmap]] (M6:205, exit gates :629,
:639) and [[spec-sheet]] should carry. Precedent: node-lease PUTs are already
accepted as fleet-constant (REMEASURE:121-123).

## Design: three tiers, one durable index

The wiki currently contains **two incompatible waker designs**: the O(1)
time-bucketed wake index ([[idle-economics]]:83-88) and an O(N) "periodic
bucket scan of ownership records" ([[../wiki/designs/design-a-runtime]]:105).
This page resolves the conflict: **the time-bucketed index wins**; the
ownership scan is rejected (O(cells) LISTs is the cost shape
`ownership.rs:1-6` exists to avoid, and `own.json` cannot carry alarm state
without putting a PUT on the alarm hot path).

**Durable wake entries.** At hibernation, if the cell's committed
`next_alarm_ms >= 0`, write `wake/<YYYY-MM-DDTHH:MM>/<cell>` (body: due ms,
epoch) **before** releasing the cell; if the PUT fails, stay resident. The
invariant that makes this correct: a cell is either resident (its own
scheduler fires) or hibernated with a durable wake entry. No third state.
Entries are deleted lazily after activation. The value read at the sweep is
committed, transaction-reconciled state (`publish_alarm` semantics), so no
SQLite access is needed at eviction time.

**Hints are advisory; the claim is authoritative.** A wake entry is a wake
*hint*, exactly like presence: it may be stale or duplicated, and correctness
never depends on it. Firing correctness comes from normal CAS activation plus
claim-then-run at the current epoch (design-a-runtime.md:75-85); a woken cell
with no due alarm simply re-hibernates. A *missing* hint means a late alarm —
degraded, not incorrect — and hints are only missing inside the same window
where the alarm data itself has not yet replicated: **wake hints inherit the
fleet's RPO**, no new durability class.

- **Tier 1 — resident** (exists): per-cell cached-deadline sleep, ms
  precision, zero bucket ops.
- **Tier 2 — hibernated, node up**: each node keeps an in-memory timer heap
  of the wake entries it wrote (`Ctx`-style `Mutex<BTreeMap<(at_ms, scope)>>`
  + one sleeping task — no polling, no scan, satisfying
  actor-alarms-cases.md:27-29). On due: `begin_activation` →
  `acquire_cell` → restore → spawn; the cell's own first poll fires the
  alarm. Precision ≈ ms + restore. Zero recurring bucket ops.
- **Tier 3 — orphaned or unowned** (node died; lazy-lease node released; node
  restarted and lost its heap): one **waker role per fleet**, held via the
  same CAS lease machinery as everything else, LISTs the due time-bucket once
  per tick, plus carried-over past buckets after takeover. Fires by calling
  the same activation path. Precision ≤ tick + activation. The waker obeys
  self-fencing like any lease holder ([[../wiki/p0/P0C-FENCING]]) and must
  `begin_activation` on lazy nodes (reacquiring the node lease to fire).
  Failure model per [[idle-economics]]:76-79: a dead waker fires late, never
  loses — the durable state is the cell's SQLite and the index, never the
  waker.

### Decision: no centralized alarm database

Recorded because `alarmdb.rs` proposed it once and the idea will resurface.
Split the question: truth vs delivery index.

- **Truth stays in each cell's own SQLite — invariant.** `setAlarm` must
  commit atomically with the cell's storage writes, and a mutation inside a
  rolled-back transaction must roll back with it (ported workerd behavior:
  `alarm_write_is_transactional_with_storage_ops`,
  `rolled_back_alarm_change_does_not_cancel_handler_cleanup`). That is only
  possible inside the cell's transaction domain. Any external copy is a
  dual-write with inconsistency windows. **No future design may move alarm
  truth out of the cell's database.**
- **A fleet-central alarm DB recreates the cell problem one level up**: it
  needs an owner, fencing, replication, and restore; it is a write hot-spot
  on every alarm mutation (cf. the 27.8% per-event-read regression); it is a
  split-brain surface with fleet-wide stakes; and it is a shared component
  whose corruption loses every schedule — the exact failure shape
  [[reliability-vs-cf]] argues against. It also dies with the fleet in the
  node-replacement case unless bucket-replicated, at which point it is the
  same machinery with more failure modes and less transactionality.
- **The index is centralized — as ownerless bucket objects, not a
  database.** Derived and advisory (stale/duplicate entries are harmless;
  correctness comes from claim-then-run against per-cell truth), owned by no
  one, O(due) via time-bucketed keys, no compaction or schema, readable by
  the console for free. Workerd's own layering agrees: truth in actor
  storage, delivery via a reconciled alarm-manager layer (several of our
  ported-test skips exist because that layer is workerd-internal).
- A per-node durable index (the `alarmdb.rs` shape) is strictly dominated:
  the in-memory heap covers node-alive with zero I/O, and node-dead is the
  one case node-local storage cannot help with.

**Pre-warm falls out for free.** The index is readable ahead of the deadline,
so DESIGN.md:190-193's "restore BEFORE the deadline" is a waker scheduling
choice (activate at T-restore-budget), legal because early *wake* is not
early *fire*.

**Interactions.** Lazy leases: tier-3 is what makes M6's short/zero linger
compatible with alarms at all — without it, [[cmcp-roadmap]]:604 (free tier
defaults to zero linger) silently breaks at-least-once. WebSockets:
host-held sockets already pin residency until cross-owner forwarding exists;
unchanged. CMCP: may push advisory wake hints later for sub-tick precision
(consistent with M5 hint rules); never required — standalone fleets need the
waker regardless, so it ships in the MIT engine ([[product-shape]]:255's
"must ship a self-hosted waker" is satisfied by this design).

**Non-goals.** No per-alarm bucket writes on the setAlarm hot path (27.8%
lesson); no CMCP authority over firing; no precision promise tighter than
"tier-2 ms-class, tier-3 ≤ tick + activation" until measured; no cron
triggers (separate feature, [[runtime-choice]] scope line).

## Pre-implementation decisions (defaults adopted 2026-07-24)

The trusted base — the only code that must be perfect — is the
entry-commits-with-truth coupling in the replication path, the eviction
sweep's activity re-check AFTER the wake-entry PUT returns (the alarm can
start firing inside that window — p0f seed 14641), and the claim-then-run
check. Every decision below is arranged so that anything else failing
degrades to lateness or a wasted wake, never a wrong fire.

1. **Entry lifecycle (amended by simulation, 2026-07-24): the entry
   commits with the truth replication itself, and only completed activation
   or durable consume deletes it.** Arm-durable ⟹ entry-exists — writing
   entries only at hibernate leaves a self-fenced owner's alarm uncovered,
   and letting the waker delete on hint is a liveness hole when its
   activation attempt fails (both found and teeth-verified in p0f). The
   hibernate-time fail-closed PUT stays as belt-and-braces. Stale entries
   cost one spurious wake each — accepted. Entry schema is `due_ms` only:
   retry state is truth-side, and an epoch field would be untrustworthy by
   the time the waker read it.
2. **Clock skew: a documented tolerance, not an assumption.** Wake timing
   may be sloppy (early wake is legal). "Never fires early" holds within
   cross-node NTP skew — alarms are inherently wall-clock; this does not
   violate the no-wall-clock-correctness law ([[object-storage-cas]])
   because skew can only shift timing, never duplicate a fire. The sim gets
   a skewed-clock schedule asserting exactly that.
3. **Wake herd: paced drain.** Alarm wakes are not demand-paced the way
   request reactivation is; a mass-scheduled minute is a restore herd. Per-
   node activation concurrency cap on waker-driven wakes (value measured at
   Phase 2); per-fleet alarm-frequency budgets remain the free-tier control
   (DESIGN.md:259). The 1.5 s/cell serial-drain pathology (REMEASURE:187)
   must be fixed or bounded before the herd cap means anything.
4. **The waker lease is advisory.** It exists to avoid N nodes polling —
   cost, not correctness. Concurrent wakers race activation CAS harmlessly;
   the waker is outside the trusted base, so its handoff can be sloppy.
5. **Stay-resident threshold**: `CELLS_ALARM_RESIDENT_S`, default 3600
   (break-even band is ~20 min-3 h). Shadow mode logs policy divergence
   against the current pin before enforcement flips.
6. **Constructor-before-alarm across a real hibernation** (the TTL footgun:
   a constructor calling `setAlarm` clobbering the pending alarm) gets its
   evict → restore → fire test at the start of Phase 2 — the ported
   in-process tests cannot catch this divergence.
7. **Alarm durability inherits the fleet RPO — a declared conformance
   divergence.** DO makes `setAlarm` durable behind the output gate; we make
   it durable within replication lag (~1-1.5 s). Closing that gap means a
   bucket write on the alarm commit path — rejected (economics, the 27.8%
   lesson). Hints flush at replication cadence so the hint-loss window
   collapses into the same RPO window. Goes in [[spec-sheet]] when
   published; users must not discover it.
8a. **Runtime claim records deferred (2026-07-25).** Claim-then-run
   stays sim-validated but is not implemented in the runtime: epoch-
   lineage fencing already confines duplicate fires to at-least-once-
   legal windows (sim I4'), DO's contract does not promise exactly-once,
   and a bucket write per firing would tax every resident alarm.
   Revisit only if measured duplicate fires matter to a real workload.
8. **Simulation first — done 2026-07-24.** The p0f extension ran 100k
   adversarial schedules / 30M steps clean and changed this design four
   times before any runtime code existed (entry-with-truth commit, no waker
   deletion, post-PUT eviction re-check, renewal-observed lease liveness).
   Full results in [[p0/P0F-SIMULATION]].
9. **Lease liveness is judged by observed renewal, not claimed expiry**
   (found by simulation): a fast-clocked node's lease expiry defers takeover
   by its skew after it dies. Rule: an etag unmoved for a full TTL on the
   observer's monotonic clock means the owner is dead. Bounds alarm lateness
   to O(TTL) instead of O(skew); applies to `acquire_cell` and the waker.

## Engineering roadmap

Gates follow house rules: off by default → shadow → canary; no retry makes a
test green; five-number http-performance report before/after any request-path
change.

**Phase 1 — durable wake entries (shadow).** Write `wake/` entries at
hibernation decision time, on the sweep tick for changed `next_alarm_ms`,
and — because deploys are the common orphan case — **flushed for every armed
resident cell on clean shutdown (the exit-75 restart path)**, but keep the
residency pin. Log would-have-hibernated. New falsification check: every
pinned cell's entry matches bucket truth after crash/restart/deploy.
Exit: shadow disagreements = 0 over the sim corpus and a real churn run;
counting proxy shows O(changed alarms) PUTs, zero on quiet fleets; a
drain-then-restart cycle leaves no armed cell without an entry.

*Status 2026-07-25: COMPLETE AND ON BY DEFAULT (no production fleets
exist; `CELLS_ALARM_WAKE=off` opts out, `=shadow` observes). Phases 1-3
merged to cells main (dd92c50, 983c005, 9468873, 17367fd): durable wake
entries, replica-verified fail-closed pin lift, tier-2 wake with one-tick
route guards, boot scan, SIGTERM drain, per-fleet advisory waker with
O(due) early-stop scans. Gates green: full e2e (hibernate/wake/fire,
entry cleanup, kill/restart/revive) 4x on Linux with real
minio+litestream — including once with the flag entirely unset; 210
private conformance tests; 100k-schedule sim; quiet-fleet
zero-wake-write assertion in the black-box matrix. Fixed along the way:
pre-existing alarm starvation under steady sub-500ms traffic, and
eviction discarding local state the bucket does not hold. Known: idle
floor is now O(1)/fleet/tick plus a waker-lease GET/node/tick (the p0
zero-idle baselines need re-baselining; a fleet next-wake pointer can
restore near-zero); on macOS hibernation fails closed against the
litestream live-sync defect. The wiki corrections ledger below was
executed 2026-07-25; the landing-page items remain.*

**Phase 2 — tier-2 wake, pin lifted behind a flag.** Entry gate: the p0f
hibernate/alarm/entry states exist and run clean (decision 8).
`CELLS_ALARM_WAKE=on`:
eviction hibernates alarm-bearing cells (entry write fail-closed), node timer
heap wakes them; add the "activate without dispatch" entry point to
`ensure_cell`; stay-resident policy for alarms due within the break-even
window. Test enablement: the alarm fixture cannot currently exercise this
(2 s alarm vs 300 s evict) — run workerd alarm suites and the fixture with
`CELLS_IDLE_EVICT_S` ≈ 1 so arm → hibernate → wake → fire is the tested
path. **Include a boot-time orphan scan**: on startup a node LISTs the due
and current wake buckets once and claims any orphaned entries — one LIST,
no continuous role — so restarts and full fleet replacement resume alarm
delivery at Phase 2, before the Phase 3 waker exists. Tested: deploy-cycle
(exit 75) with an armed alarm fires on the restarted fleet within
boot + activation. Continuous-tick, partition, and fencing cases remain
Phase 3. Exit: all four alarm suites green under forced hibernation;
`workerd_alarm_*` precision assertions hold (never early); no RPS change on
the fixed-host gate; REMEASURE gains an alarm-precision distribution row.

**Phase 3 — tier-3 fleet waker.** Leased waker role; due-bucket LIST per
tick (default 60 s); carry-over scan on takeover; claim-then-run made
runtime-real (closing log.md:1841-1844); orphan case: kill -9 the owner with
an armed alarm, assert firing within tick + failover on a survivor with
`retryCount` intact. (The base p0f hibernate/alarm/entry states land as the
Phase 2 entry gate, decision 8 — the simulator today models neither
hibernation nor alarms, P0F-SIMULATION.md:178-181.) Rebuild invariant I4
per P0F-SIMULATION.md:126 (at-most-one-per-epoch, owner retries permitted).
Add `p0c/alarm-orphan.sh` to the falsification harnesses. Exit: the
Phase-2 sim corpus extended with waker crash/partition/clock-skew schedules,
clean at 300k steps; measured waker
cost matches the O(1) prediction on the counting proxy; M6 exit gates
re-run with the waker in play (destroying it must not interrupt serving —
mirror of the presence gate).

**Phase 4 — flip defaults and reconcile claims.** `CELLS_ALARM_WAKE=on` by
default; lift the M6 blocker; execute the corrections ledger below; publish
measured alarm-precision and waker-cost numbers in [[spec-sheet]] and the
landing page; re-run the density benchmark with alarm-bearing fleets.

## Corrections ledger

Runtime truth to reconcile against: log.md:2424-2427 and
cmcp-roadmap.md:605-610 (the two accurate statements of the stopgap).

### cells repo — apply now

- `crates/celld/src/alarmdb.rs` — dead file, never compiled, describes a
  central tokio scheduler that does not exist, stale schema and retry
  policy. **Delete.** (Tier-2/3 will be written fresh against
  `next_alarm_ms`, not this sketch.)
- `crates/celld/src/replication.rs:10` — header says "`hibernate`
  checkpoints"; the function's own doc at :209 says the opposite
  ("Crucially we do NOT checkpoint"). Fix the header.
- `crates/celld/src/main.rs:4-5` — "wake on the next request" is the only
  wake source and should say so (until Phase 2 makes it false the other way).
- `README.md:11` — "supports alarms and hibernation" implies composition;
  caveat until Phase 2 ships.
- `crates/celld/src/storage.rs:2131` ("no central scheduler") — accurate;
  becomes false at Phase 3. Marked here so it is not missed.
- `tests/workerd/cpp-ports/actor-cache-cases.md:230` — "Cells currently has
  one alarm failure class" is stale; the user/infrastructure split exists
  (`js.rs:1295-1318`) and is tested.

### wiki — highest priority first (EXECUTED 2026-07-25; kept for anchors)

- **[[design-principles]] #11 (:96-101)** — the hosted-waker
  "keystone/billing-meter" text stands verbatim despite being retracted in
  two other pages. Rewrite against this page.
- **[[idle-economics]]:107-116** — the "G0.1 FAILED… every idle-cost claim
  on this page is void" blockquote is superseded by RESULTS.md:14,89 (PASS,
  measured 0) and REMEASURE:128-131. Add the supersession note; a reader
  today believes the opposite of the measurement depending on stop point.
  Also :53-68 ("celld fires its own alarms", "needs no separate waker",
  "finds them on its ownership scan") — rewrite as the three-tier design;
  none of it is built and the ownership-scan half is now rejected.
- **[[../wiki/designs/design-a-runtime]]:105-109** — replace the O(N)
  ownership-scan waker with the time-bucketed index (decision above).
- **[[spec-sheet]]** — :39 hibernated RSS 2 KB (measured 3,582 kB —
  falsified, and alarm-bearing cells never hibernate at all); :45 10k/node
  "disk-bound" (measured ~6k, memory-bound); :104 waker "serverless only"
  (false under lazy leases — reprice as O(1)/fleet/tick); :304 CP-unreachable
  alarms row ("standing fleet unaffected" needs the waker caveat). Add rows:
  alarm precision (tier-2, tier-3), $/alarm-bearing hibernated cell.
- **[[pricing]]** — :174 already charges the waker in every persona,
  contradicting spec-sheet:104 (pricing was right); personas need the
  alarm-residency policy costs; :16-23 density basis (200/box vs measured
  ~1,800, and the hibernated column).
- **DESIGN.md** — :471-475 (LRU "approximates the crossover automatically" —
  it does not; the explicit policy replaces it); :497 ambient-agent persona
  (4-40x); :184-186 "linger=0 = zero idle footprint" (needs the O(1) tick
  amendment); :190-193 pre-warm (mark as Phase-3 capability, not present
  tense); :37-39 hosted-waker money framing (retracted).
- **[[product-shape]]** — :13, :70-73, :89-91, :106-110 (the wake index
  asserted as already in the bucket), :149-151: the "waker is not a
  standing-fleet component" correction needs re-correcting to the tier-3
  role; :255's OSS-waker requirement is satisfied by this design.
- **[[do-cost-crossover]]** — :47-49 and :67 our-column numbers assume
  hibernation that alarm cells cannot do; add the duty-cycle-inversion note
  (fixed by Phase 2/3); :121-122 linger=0 half.
- **PLAN.md** — :65 G0.1 gate statement (per-cell survives; add fleet-tick
  form); :107 G2.4 density gate (blocked by the pin; also see measured ~6k
  ceiling); :160-161 hosted waker.
- **[[cmcp-roadmap]]** — M6 :205 invariant text, :604 zero-linger default
  (now depends on Phase 3), :629/:639 exit gates extended to name wake-index
  ops explicitly.
- **[[websocket-hibernation]]:46-47** — "works for request/alarm cells" —
  the alarm half is the thing being built.
- **[[test-cluster]]:175, [[../wiki/designs/console]]:41-48,
  [[../wiki/designs/design-b-library]]:19-25** — waker/wake-index features
  described in present tense; retag as Phase-3.
- **[[adding-nodes]]:160,171** — shed cells "re-acquired on next demand, by
  whichever node the next request or alarm reaches" and "`linger=0` works
  for alarm-driven … cells": both assume tier-3. ([[installation-and-updates]]
  :208-211 is already accurate — it names the pin and the missing feature.)
- **[[deterministic-sim-testing]]** — no alarm/wake states in the
  state-machine list; add them with Phase 3.

### landing page

- **App.tsx:578-580 — the highest-risk public string**, wrong three ways:
  "wake on request or alarm" (no alarm wake for hibernated cells), "cost
  only bytes" (false for alarm-bearing cells), "exactly once" (contract is
  at-least-once; ours too). Minimum honest fix now: "wake on request in
  milliseconds — one writer per ID"; restore the alarm claim when Phase 2
  ships, as at-least-once.
- App.tsx:57,84,101 — diagram wires and "leases + wakes" bucket label
  depict the unbuilt wake path. Defensible after Phase 1 writes real
  `wake/` keys; today it draws fiction.
- App.tsx:110-111,160,260-262 — "idle cells hibernate for ~nothing / the
  only axis is resident count" is the chart's load-bearing assumption and is
  false for alarm-driven fleets until Phase 2.
- App.tsx:400 — "Hibernated cells / node ~10k, disk-bound": falsified
  (measured ~6k, memory-bound). Labeled Predicted, but the measurement
  exists and says otherwise.
- App.tsx:410 — "Wake a hibernated cell 1.28 ms" under a **Measured**
  heading omits SQLite open + LTX restore; the real measured path is p50
  1.9 ms / p99 68 ms. Publish the honest pair.
- Adjacent (found during audit, not alarm-specific): SPEC.rps 90,357 is the
  non-DO hello path; measured DO-path numbers are 12.2-32.7k. The spec-sheet
  vs landing density bases (200 vs 1,536 cells/box) disagree by 7.7x.

## Sources

raw/do-docs-2026-07-23 (api__alarms, examples__alarms-api,
examples__durable-object-ttl, concepts__durable-object-lifecycle,
best-practices__websockets, platform__limits, platform__known-issues);
cells @ d125a22 (main.rs, storage.rs, js.rs, ownership.rs, replication.rs);
tests/workerd alarm suites + cases ledgers; [[idle-economics]];
[[do-cost-crossover]]; [[spec-sheet]]; [[pricing]]; [[design-principles]];
[[product-shape]]; [[cmcp-roadmap]]; wiki/p0/{RESULTS,REMEASURE-2026-07-24,
P0F-SIMULATION,P0C-FENCING}; log.md:1831-1844,2033-2039,2424-2427,2447-2449.
