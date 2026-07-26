# Alarms: wake-on-alarm for hibernated cells

> **Settled 2026-07-26: this design stays, and the subsystem is parked.**
> The redesign candidate ([[designs/wake-index-per-node]]) was modelled
> against this design under an identical adversary and needs *more*
> mechanisms, not fewer — ten versus nine on the discovery axis — with
> two of its central claims false
> ([[designs/wake-index-per-node-p0f]]). Discovery is at its floor rather
> than diverging ([[alarm-index-convergence]]), so alarms are treated as
> close enough to correct until other areas are further along. **No
> redesign work is pending; do not start one.**
>
> One idea from the prototype is on the shelf if this is reopened:
> publishing the discoverability record **at the arm** rather than on the
> reconcile sweep cut crash-window orphans 259 → 43 and the worst
> uncovered window 17.4 s → 3.4 s. It needs a local durable write rather
> than a bucket PUT, and it does not require replacing the index.

**Summary.** Alarm wake is shipped and **on by default**
(`CELLS_ALARM_WAKE=off` opts out entirely; `=shadow` observes without
lifting the pin). A hibernated cell with a pending alarm is woken and
fired with no request arriving: alarm truth stays in the cell's own
SQLite, a durable time-bucketed wake index
(`wake/<YYYY-MM-DDTHH:MM>/<cell>`) makes hibernation safe, the owning
node's timer heap wakes its own cells, and a per-fleet advisory waker
covers orphans. It exists because waking a sleeping object is the point
of the Alarms API — DO's docs headline "schedule future wake-ups…
guaranteed at-least-once execution" — and because alarm-driven fleets
are the agent market's dominant shape ([[agent-state-market]]).

**History.** Until 2026-07-25 the eviction sweep pinned every
alarm-bearing cell resident, which understated alarm-workload economics
4-40x and violated at-least-once on node death (and on every deploy:
armed alarms sat unfired until the next request). Designed, simulated,
built, gated, and defaulted on across 2026-07-24/25; trail in log.md.

## The contract (conformance target)

From `raw/do-docs-2026-07-23/` (anchors in parentheses):

- **One alarm per object**; many schedules = store them and reschedule
  from the handler (api__alarms.md:23,37).
- **At-least-once**, retried on uncaught exception with exponential
  backoff starting at 2 s, up to 6 retries, applying to the most recent
  `setAlarm()` (api__alarms.md:24-25,123). celld matches this
  (`storage::bump_alarm_with_policy`).
- **Only one `alarm()` invocation runs at a time per object**
  (api__alarms.md:122).
- **The alarm wakes a hibernated object**, and the **constructor runs
  before the handler** on such a wake (api__alarms.md:102,
  examples__durable-object-ttl.md:23). A *pending* alarm does not
  prevent DO hibernation; only alarm *delivery* counts as activity
  (best-practices__websockets.md:342). celld matches: alarm-bearing
  cells hibernate (the resident-pin era did not — see History).
- `getAlarm()` returns null during its own handler unless re-armed;
  `deleteAlarm()` inside the handler prevents retries best-effort only;
  `retryCount`/`isRetry` surface on the info object
  (api__alarms.md:89,109,120-121). All implemented and ported.
- **Precision: no numeric bound exists in the DO docs.** Late is
  spec-legal ("following a short delay"). Early is not: our own ledger
  asserts "the handler does not run before [scheduledTime]"
  (tests/workerd/js/actor-alarms-cases.md:16-17). **Fire late is legal;
  fire early is not.** Waking a cell early is fine — activation is not
  firing; the cell's own scheduler enforces the deadline. This is what
  makes coarse wake ticks and alarm pre-warm both conformant.
- Standing performance constraint from the same ledger: an
  implementation "must not busy-poll SQLite or scan actors globally"
  (actor-alarms-cases.md:27-29).

## How it works

The core invariant: a cell is either resident (its own scheduler fires)
or hibernated with a durable wake entry. No third state. Entries are
advisory hints — like presence, they may be stale or duplicated;
correctness comes from CAS activation plus epoch-lineage fencing
against per-cell truth. A missing hint means a late alarm, and hints
can only be missing inside the same window where the alarm data itself
has not replicated: wake hints inherit the fleet's RPO.

- **Entries follow truth within one sweep tick.** Every committed
  `next_alarm_ms` change mirrors to the wake bucket on the eviction
  sweep, read from the lock-free mirror (`publish_alarm` semantics) —
  zero hot-path reads. Entry schema is `due_ms` only; retry state is
  truth-side. Failed PUTs retry — late, never silently absent. (Sim
  finding: hibernate-only entries leave a self-fenced owner's alarm
  uncovered, which is why the sweep mirrors proactively rather than only
  at hibernation.)

  **This is weaker than "arm-durable implies entry-exists", which this
  page claimed until 2026-07-25.** `reconcile()` iterates the registry,
  so it writes entries for *resident* cells only. An owner that dies or
  is fenced between the arm commit and its next sweep leaves a durable
  armed alarm with no entry, and nothing will ever write one — every
  recovery path (waker, boot scan) discovers work by LISTing entries, so
  the alarm fires only if a request later activates the cell. The gap
  was invisible because the simulator modelled the entry write as
  atomic with the arm; `--features sweep_lag` reproduces it. See
  [test-vacuity-2026-07-25](test-vacuity-2026-07-25.md).

  **Option 4, simulated 2026-07-25 — validated for coverage, blocked on a
  second bug.** The fix under evaluation is an *owner-death sweep*: when a
  node lease expires, a peer activates the cells it owned, since restoring
  truth is the only way to learn whether an alarm is armed. The cost basis
  is the argument for it — one LIST plus a GET per cell **per death**
  (~$0.04 at 100k cells) versus one PUT **per arm** (~$2,160/mo at 10k
  cells arming once a minute) for a synchronous arm-time entry write.
  Deaths are rare; arms are frequent; insuring the rare event at
  per-arm cost is backwards.

  Simulated first. `--features sweep_lag` alone violates I7 six times;
  adding `death_sweep` removes every one of them. That surfaced a second,
  independent bug the sweep cannot reach: a node wins the ownership CAS,
  its activation fails, and it holds the cell without running it — lease
  alive so the sweep skips it, no entry so the waker skips it. **Both are
  fixed and shipped 2026-07-26.**

  - `ownership::dead_nodes` LISTs `nodes/` and reports lapsed leases;
    `ownership::cells_owned_by` LISTs `cells/` and reads each `own.json`.
    The waker sweeps each newly dead node once, activating its cells.
  - `Ctx::owed_activations` records a cell whose ownership CAS won before
    its activation could fail, and the 5 s sweep retries it until it is
    resident. Ownership you do not honour is v1 failure class 5.

  Both directions verified against real minio and litestream on Linux:
  `wake-e2e.sh` phase 5 arms an alarm, kills the owner inside the sweep
  window, and requires the line `death sweep activated orphaned cell`
  specifically — accepting the boot scan there would let the feature be
  deleted and still pass. With the sweep removed the phase fails; with it
  the alarm fires.

  The simulator's faithful entry timing became the default on 2026-07-26
  and the zero-width model is gone. Consequences worth knowing: the
  fail-closed gate is finally asserted (`no_fail_closed` violates), and
  wake entries are now demonstrably a *cost* mechanism rather than a
  safety one — with the death sweep present, a fleet that never writes an
  entry still fires every alarm, it just never hibernates. The I6
  liveness bound and the model cooldown were reset from measurement
  (recovery worst case 11.7 s to fire, 15.4 s uncovered) rather than left
  at values that made the check unfalsifiable.
- **Replica-verified fail-closed eviction.** The sweep hibernates an
  alarm-bearing cell past the stay-resident threshold only after the
  wake-entry PUT succeeds and the replica txid is verified, and
  re-checks cell activity after `begin_close` returns. (Sim finding,
  seed 14641: an alarm can start firing inside the PUT round trip.)
  Any failure on this path means the cell stays resident.
- **Tier 1 — resident.** Per-cell thread sleeps on its job channel
  against a cached deadline (no busy-poll), fires via `__fireAlarm`,
  hides the alarm during the handler, applies the 2s×2^n/6 retry
  policy with the user/infrastructure error split. Every job now ends
  with a free atomic-mirror deadline check — the fix for a
  pre-existing starvation bug where steady sub-500 ms traffic never
  reached the timeout-based alarm poll.
- **Tier 2 — hibernated, node up.** The node keeps an in-memory timer
  heap of the entries it wrote (one sleeping task, no polling). On due:
  re-acquire the cell at a bumped epoch with routes held for one tick,
  restore, spawn; the cell's own first poll fires the alarm.
- **Boot scan.** On startup a node LISTs the due and current wake
  buckets once and claims orphaned entries — restarts and full fleet
  replacement resume delivery at boot, no continuous role needed.
- **SIGTERM drain.** Clean shutdown (the exit-75 live-update path)
  flushes entries for every armed resident cell before exit.
- **Tier 3 — per-fleet advisory waker.** A leased role (same CAS lease
  machinery, self-fencing per [[p0/P0C-FENCING]]) LISTs the due
  time-bucket once per tick (default 60 s) with early stopping on the
  sorted minute buckets — O(due alarms), not O(cells) — plus one lease
  GET per node per tick. It fires through the same activation path. A
  dead waker fires late, never loses: the durable state is the cell's
  SQLite and the index, never the waker. A killed node's unexpired
  lease defers revival to the waker tick — takeover latency is lease
  TTL, as specified.
- **Deletion.** Only completed activation or durable consume deletes an
  entry; the waker never deletes on hint. (Sim finding: deletion on
  hint is a liveness hole when the activation attempt fails.) Stale
  entries cost one spurious wake each.

Pre-warm falls out for free: the index is readable ahead of the
deadline, so activating at T-restore-budget is a waker scheduling
choice, legal because early wake is not early fire.

## Decisions

1. **No centralized alarm database — invariant.** `setAlarm` must
   commit atomically with the cell's storage writes and roll back with
   its transaction (ported workerd behavior), which is only possible
   inside the cell's transaction domain; any external copy is a
   dual-write. A fleet-central alarm DB recreates the cell problem one
   level up (owner, fencing, replication, restore, shared-fate
   corruption) — the failure shape [[reliability-vs-cf]] argues
   against. The centralized thing is the *index*: ownerless, advisory
   bucket objects, O(due) via time-bucketed keys. **No future design
   may move alarm truth out of the cell's database.** (The index's
   *medium* is open, and under active question — see
   [[alarm-index-convergence]], which proposes replacing the bucket
   objects with a per-node replicated database while leaving this
   invariant untouched.)
2. **Alarm durability inherits the fleet RPO — declared conformance
   divergence.** DO makes `setAlarm` durable behind the output gate; we
   make it durable within replication lag (~1-1.5 s). Closing that gap
   means a bucket write on the alarm commit path — rejected (the 27.8%
   per-event-read lesson). Entries flush at replication cadence, so
   hint loss collapses into the same RPO window. Published in
   [[spec-sheet]]; users must not discover it.
3. **Clock skew is a documented tolerance, not an assumption.** Alarms
   are inherently wall-clock; skew can shift timing but never duplicate
   a fire, so the no-wall-clock-correctness law ([[object-storage-cas]])
   holds. A skewed-clock sim schedule asserts exactly that.
4. **Lease liveness is judged by observed renewal, not claimed
   expiry.** (Found by simulation: a fast-clocked node's claimed expiry
   defers takeover by its skew after it dies.) An etag unmoved for a
   full TTL on the observer's monotonic clock means the owner is dead —
   bounding alarm lateness to O(TTL) instead of O(skew). Applies to
   `acquire_cell` and the waker.

   **Still unimplemented, and must not be implemented as written.** The
   simulator models a per-CELL record that its owner renews; the runtime
   writes `own.json` once and never touches it again, so its etag is
   unmoved for the whole life of ownership. Ported literally, this rule
   would make every long-held cell stealable. Whatever lands must judge
   the per-NODE lease instead ([[test-vacuity-2026-07-25]], model/runtime
   divergences).
5. **The waker lease is advisory.** It exists to avoid N nodes polling
   — cost, not correctness. Concurrent wakers race activation CAS
   harmlessly; the waker sits outside the trusted base, so its handoff
   can be sloppy.
6. **Stay-resident threshold.** `CELLS_ALARM_RESIDENT_MS`, default 1 h:
   next alarm due within an hour ⇒ stay resident; later ⇒ hibernate
   with a wake entry. Sits inside the measured break-even band
   (~20 min-3 h); replaces the unconditional pin and DESIGN.md's
   imaginary LRU crossover.
7. **Runtime claim records deferred.** Claim-then-run is sim-validated
   (2.8 M firings, zero cross-epoch duplication) but not implemented:
   epoch-lineage fencing already confines duplicate fires to
   at-least-once-legal RPO windows (sim I4'), DO does not promise
   exactly-once, and a bucket write per firing would tax every resident
   alarm. Revisit only if measured duplicates matter to a real
   workload.

Trusted base — the only code that must be perfect: the
entry-commits-with-truth coupling, the eviction sweep's post-PUT
activity re-check, and the fail-closed hibernate path. Everything else
failing degrades to lateness or a wasted wake, never a wrong fire.

## Economics (shipped cost model)

Basis: S3 list prices as in [[idle-economics]]:92.

- **Fleet waker**: one LIST per tick of the due time-bucket, plus one
  LIST of `nodes/` and a GET per node for the owner-death sweep. 60 s
  tick = 43,200 LIST/mo ≈ **$0.44/fleet-mo, flat** (~$0.38 on R2), plus
  one lease GET per node per tick. Independent of cell count.
- **Owner-death sweep**: one LIST of `cells/` plus a GET per cell, once
  per newly dead node — ~**$0.04 at 100k cells, per death**. Paid on the
  rare event rather than on every arm: a synchronous entry PUT per
  `setAlarm` would cost ~$2,160/mo at 10k cells arming once a minute.

  **OPEN WORRY (2026-07-26, untested).** The dollar cost is right; the
  *burst* is unmeasured. The scan is O(all cells) GETs on whichever node
  holds the waker lease, and a rolling deploy kills every node in
  sequence — twenty nodes over 100k cells is twenty full-cell scans, ~2M
  GETs. Deploys are the common case in this system, and this mechanism
  was verified against a single cell in `wake-e2e.sh`. The `swept` set is
  also per-process, so a waker restart re-sweeps every dead node it has
  seen. **Measure this before trusting the sweep at scale.** This was
  previously parked as an argument for the index redesign; that redesign
  was declined ([alarm-index-convergence](alarm-index-convergence.md)),
  and the sweep would have survived it anyway — the prototype needed the
  same scan as its correctness backstop. So this is simply an open item
  now, and no longer blocked on anything.

  **OPEN WORRY (2026-07-26).** `Ctx::owed_activations` retries a failed
  activation every sweep tick with **no backoff and no give-up**. A cell
  that can never activate — corrupt state, a deployment that no longer
  exists — produces a warning and a bucket round trip every 5 s for the
  life of the process, and is never dropped from the set. Not a
  correctness problem; a noise and cost one. Wants exponential backoff
  and a give-up that logs loudly.
- **Wake cycle** (hibernated → fire → re-hibernate): cool activation
  1 CAS PUT + ~12 GETs, plus entry PUT and delete ≈
  **~$0.00002/cycle, ~$20 per million firings**. Restore latency
  measured: p50 1.9 ms warm, 57 ms with LTX restore, 0.72 s at 62 MB
  (REMEASURE-2026-07-24).
- **Break-even vs staying resident**: resident cost/cell-mo is $0.0052
  (landing math) to $0.04 (spec-sheet), so break-even is 260-2,000
  wake cycles/mo — an alarm every ~20 min to ~3 h. Decision 6's
  threshold implements this; both branches cost pennies and neither
  has a cells×time term.
- **Post-wake residency tax**: an alarm-woken cell resets the idle
  clock and sits resident for `CELLS_IDLE_EVICT_S` (300 s). Hourly
  alarms ⇒ 8% duty cycle — acceptable; a shorter post-alarm linger
  knob is an optimization.
- **The invariant, amended form**: idle bucket operations are zero per
  cell and O(1) per fleet per wake tick (plus the lease GET/node),
  paid only while any hibernated cell holds a pending alarm. No cost
  term scales with cells × time. The pre-alarm-wake p0 zero-idle
  baselines need re-baselining against this floor; a fleet next-wake
  pointer could restore near-zero on quiet fleets.

## Verification

- **Simulation ([[p0/P0F-SIMULATION]])**: 100k adversarial schedules /
  30M steps clean; teeth builds (v1 ordering, hint severed from truth,
  eager entry deletion) each fail within 300 seeds, as designed. The
  simulator changed the design four times before any runtime code
  existed (entry-with-truth commit, no waker deletion, post-PUT
  eviction re-check, renewal-observed liveness).
- **Linux e2e** (real minio + litestream, tests/p0/alarm/wake-e2e.sh):
  hibernate → wake → fire, entry cleanup, kill → restart → revive —
  green 4x, including once with `CELLS_ALARM_WAKE` entirely unset
  (default-on proof).
- **Conformance**: 210 private tests green; all four ported workerd
  alarm suites green under forced hibernation.
- **Quiet-fleet op gate**: the black-box matrix asserts an alarmless
  fleet produces zero wake-prefix bucket operations.
- **macOS fails closed**: litestream-HEAD's live-sync loop does not
  track WAL frames during a db's life on macOS, so hibernation refuses
  (replica txid verification) rather than silently losing the write
  tail. Linux is unaffected.

## Shipped / Remaining

Shipped (cells main dd92c50, 983c005, 9468873, 17367fd): everything in
"How it works" above, on by default; wiki corrections ledger executed.

Remaining:

- Alarm-precision measurement rows (tier-2, tier-3) for REMEASURE and
  [[spec-sheet]].
- Pre-warm scheduling (activate at T-restore-budget) — index supports
  it; no scheduler uses it yet.
- `acquire_cell` etag-staleness hardening per decision 4's
  renewal-observed rule.
- Landing-page ledger items (App.tsx alarm/density/latency strings) —
  still open; see log.md 2026-07-25.
- macOS litestream live-sync defect — upstream fix; until then macOS
  hibernation fails closed.

## Corrections ledger

Executed 2026-07-25 across the wiki (design-principles, idle-economics,
design-a-runtime, spec-sheet, product-shape, cmcp-roadmap, DESIGN.md,
PLAN.md, do-cost-crossover, and the rest). Landing-page items are
tracked separately (see Remaining). Full item-by-item trail: log.md,
entries of 2026-07-24/25.

## Sources

raw/do-docs-2026-07-23 (api__alarms, examples__alarms-api,
examples__durable-object-ttl, concepts__durable-object-lifecycle,
best-practices__websockets, platform__limits, platform__known-issues);
cells main @ dd92c50, 983c005, 9468873, 17367fd (wake.rs, main.rs,
storage.rs, js.rs, replication.rs); tests/workerd alarm suites + cases
ledgers; tests/p0/alarm/wake-e2e.sh; [[idle-economics]];
[[do-cost-crossover]]; [[spec-sheet]]; [[pricing]];
[[design-principles]]; [[product-shape]]; [[cmcp-roadmap]];
[[agent-state-market]]; wiki/p0/{RESULTS,REMEASURE-2026-07-24,
P0F-SIMULATION,P0C-FENCING}; log.md 2026-07-24/25 alarm entries.
