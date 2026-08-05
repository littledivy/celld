# P0-F: sans-IO core + deterministic simulation

> **Retired 2026-07-31.** `tests/p0/p0f` is deleted. The sans-IO core it
> prototyped now ships as the `celld-coord` crate (`celld/crates/coord/`), driven for
> real by the DST harness in `tests/dst` — which subsumed every p0f invariant,
> fault, and anti-vacuity tooth, and holds the migrated lazy-lease-shadow
> oracle (`tests/dst/src/lazy_shadow.rs`). The coverage proof lives in
> [`../../designs/p0f-coverage.md`](../../designs/p0f-coverage.md); the reification
> in [`../../designs/dst.md`](../../designs/dst.md). This page is kept as
> the historical record of *why* the core is sans-IO; its `p0f/src/*` links no
> longer resolve.

Closes the two v1 failure classes that no amount of bucket semantics fixes
([`../../engine/v1-failure-modes.md`](../../engine/v1-failure-modes.md)):

- **Class 5** — v1's lock became a 2,175-line async actor that owned the Deno
  process and litestream replication, and deadlocked twice (#106, #117, the
  latter "fixed" by adding worker threads).
- **Class 6** — v1 found concurrency bugs by watching CI fail intermittently:
  `flaky_test`, `wait_for_cluster_settle`, and a three-commit bisect series
  titled `(heartbeat, alarm, process) = (poll_fn, poll_fn, poll_fn) -> hang`.

---

## The core is sans-IO, and that is what makes class 5 impossible

`p0f/src/core.rs` (p0f has since been retired into `tests/dst`) — **147 lines**, versus v1's 2,175. It has:

- no `async`, no `await`, no futures
- no I/O, no S3 client, no sockets
- **no clock reads** — time is a parameter
- no channels, no locks, no `Arc`, no spawned tasks
- no ownership of processes or replication handles

It is one function: `on_event(now_mono, wall, Event) -> Vec<Action>`. The caller
performs the I/O and feeds results back as events.

**It cannot deadlock, because there is nothing in it to await.** That is not a
discipline to maintain; it is a property of the type signature. v1's deadlocks
required an actor that both decided ownership _and_ held the resource — this
core cannot hold a resource, so it cannot be the thing that blocks.

The design rule from [[v1-failure-modes]] — _the thing that decides ownership
must not also own the process_ — is enforced here by construction.

---

## Simulation results

Every run is seeded (`ChaCha8Rng`), so any failure is replayable from its seed.
The adversary injects, from the seed: network delays (1–60 ms), message drops
(6%), **event reordering**, node partitions that come and go (2%/step), and
**wall-clock steps of ±8 s** (30% of nodes start with ±5 s skew).

### Invariants

|        | property                                                           | why                                                                                                                  |
| ------ | ------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------- |
| **I1** | no two nodes ever serve the **same epoch**                         | two writers to one LTX prefix is the silent-corruption case measured in [`P0C-FENCING.md`](P0C-FENCING.md) Finding 2 |
| **I2** | epochs never decrease; any **change of owner** strictly increments | a reused epoch means a reused prefix                                                                                 |
| **I3** | the self-fence bounds overshoot to well under one TTL              | the duplicate-side-effect window ([`P0D-PROTOCOL.md`](P0D-PROTOCOL.md) §4)                                           |

### Results

| nodes | runs             | steps           | **violations** | max fence overshoot  | dual-serving observations | steps/s   |
| ----- | ---------------- | --------------- | -------------- | -------------------- | ------------------------- | --------- |
| 5     | 400,000          | **120,000,000** | **0**          | 39 ms (TTL 1,000 ms) | 13,481,663                | 1,070,709 |
| 3     | 100,000          | 40,000,000      | **0**          | 39 ms                | 2,203,569                 | 1,869,758 |
| 9     | 100,000          | 30,000,000      | **0**          | 39 ms                | 5,312,633                 | 529,347   |
| 5     | 50,000           | 15,000,000      | **0**          | 39 ms                | 1,672,859                 | 923,372   |
|       | **650,000 runs** | **205,000,000** | **0**          |                      | 22,670,724                |           |

**205 million scheduling steps** across 3, 5 and 9 nodes, under adversarial
interleaving, partitions, message loss and ±8 s clock steps — **zero
violations**. PLAN.md G1.1 asks for ≥10⁷; this is **20× that**.

Max fence overshoot is **39 ms at every node count** — it is a property of the
event gap, not of cluster size, exactly as the mechanism predicts.

### I4 — alarms fire exactly once, and the invariant has teeth

v1 died on alarms (classes 5/6): the recursive-alarm deadlock (#106) and a
run-then-reconcile order that fired an alarm twice when ownership moved
mid-flight. Added the alarm protocol to the core and an I4 invariant: **a given
alarm's externally visible handler runs at most once across the fleet, ever.**

The protocol is **claim-then-run**: before running the handler, write the
alarm's completion record with create-if-absent _at the current epoch_; only run
if the claim lands and we still hold the epoch after the round trip. The
opposite of v1, which ran first and reconciled after.

| ordering                                       | runs    | alarm handlers fired | I4 violations       |
| ---------------------------------------------- | ------- | -------------------- | ------------------- |
| **claim-then-run (v2)**                        | 500,000 | ~2.8 M               | **0**               |
| run-then-reconcile (v1, `--features v1_alarm`) | —       | —                    | **fails on seed 0** |

The v1 variant fails immediately, and the failures are v1's exact bugs:
`alarm 2 ran: [(3,2),(4,3)]` — two _different nodes_ at different epochs, i.e.
ownership moved between claiming and running; and `[(2,1),(2,1)]` — the _same
node_ twice, a retry with no idempotent claim. **This is the proof the invariant
is not vacuous**: the correct protocol passes 500k runs and the wrong one fails
in the first.

⇒ Design rule: **claim an alarm durably before running it, at your epoch;** a
fenced node's claim is rejected, so its handler never runs.

### CORRECTION 2026-07-23 — DO's alarm contract is at-least-once, not exactly-once

Read from the authoritative docs (`raw/do-docs-2026-07-23/api__alarms.md`):

> "Alarms have **guaranteed at-least-once execution** and are retried
> automatically when the `alarm()` handler throws. Retries use exponential
> backoff starting at 2 s, up to 6 retries." The handler receives `retryCount`
> and `isRetry`.

So exactly-once is the **wrong** target for DO compatibility — it is _stricter_
than what DO promises, and a ported app may **depend on the retry behaviour**
(idempotent handlers that watch `isRetry`, or that re-arm themselves to survive
a downstream outage past the 6-retry cap).

What the simulation actually proved is still valuable, restated correctly:

- **No two DIFFERENT nodes run the same alarm generation** (the ownership-moved
  double-fire, v1's real bug) — this must hold.
- **A single owner may retry** on handler failure, with `retryCount`/`isRetry`
  visible — this must be _allowed_, and our I4 wrongly forbade it.

The right invariant is therefore **"at most one node runs a given alarm at a
given epoch; retries by the current owner are permitted and surface
retryCount"** — matching DO. The claim-then-run mechanism still provides the
cross-node guarantee; the per-owner retry sits on top of it. The `v1_alarm`
failure signatures split accordingly: `[(3,2),(4,3)]` (two nodes) is the real
violation; `[(2,1),(2,1)]` (same node, same epoch) is _allowed_ under DO's
contract and our test was wrong to flag it.

⇒ **Rebuild the invariant before Stage 1**: forbid cross-node/cross-epoch
duplication, permit and count owner retries, expose `retryCount`/`isRetry`.
Alarms live at the exactly-once _coordination_ boundary but deliberately expose
at-least-once _execution_, because that is the contract customers wrote against.

### Two findings from the numbers

**1. Fence overshoot is exactly the inter-event gap.** Max overshoot was 39 ms
with a simulated maximum gap of 40 ms — the fence fires on the next event, never
between events. This reproduces the hardware measurement (647 ms overshoot with
a 1,000 ms renewal interval) in a completely independent implementation.

⇒ **The duplicate-side-effect window is `TTL + evaluation interval`**, and the
second term is under our control. Evaluate the fence on a fast timer, not on the
renewal tick.

**2. Concurrent serving is common, not exceptional.** Two or more nodes served
simultaneously — at _different_ epochs — in **13.5 million observations, ~11% of
all steps**. Data stays safe (I1 never fired), but this is not a rare edge case;
under churn it is a normal operating condition.

⇒ Reinforces the nameplate wording: **exactly-once state, at-least-once side
effects.** A design that assumes "only one node is ever live" is wrong ~11% of
the time under stress.

---

## Class 6, answered

v1 discovered concurrency bugs by watching CI fail intermittently over months.
This simulator explores **more interleavings in two minutes than v1's CI did in
its entire life**, and every failure arrives with a seed that reproduces it
exactly.

The first two runs are the demonstration: the simulator immediately rejected two
of my own invariants — first that epochs are strictly increasing (renewals
legitimately rewrite the same epoch), then that a serving node is _never_ past
TTL (the fence cannot fire between events). **Both were specification errors,
found in seconds.** That is the mechanism working: it disagrees with you before
production does.

---

## Honest limits

- The bucket is **modelled**, not real: `create`/`cas` implement
  If-None-Match/If-Match semantics faithfully, but not S3's ABA hazard on MD5
  ETags, 409-on-concurrent-delete, or read-after-write edge cases
  ([[ownership]]).
- LTX writes are not modelled — the simulation covers the **ownership**
  protocol, and [`P0C-FENCING.md`](P0C-FENCING.md) covers the data path
  separately. Their _interaction_ under concurrent takeover is still untested.
- Side effects are counted, not modelled; there is no test that an alarm fires
  exactly once end to end.
- The ownership core is a faithful but simplified version of `celld`. It does
  not model replication or hibernation. A separate lazy-lease supplement now
  models activation references, commit/abort, hibernation, renewal outcomes,
  release, restart, and fencing, but it still does not model the real process
  or a multi-node node-lease store.

### Lazy-lease supplement (2026-07-24)

The private simulator replays ten versioned decision cases (migrated to the
golden table in `tests/dst/src/lazy_shadow.rs`). They cover the real-process shadow
proposal/reset observations plus activation-before-authority, linger, renewal,
inactive expiry, release, and fencing. Each trusted-main smoke gate then runs:

- 300,000 arbitrary seeded decision snapshots;
- 300,000 seeded stateful lifecycle transitions, restarting after fences; and
- the existing 300,000-step adversarial multi-node ownership schedule.

The lifecycle transitions include acquisition success/failure, pending
activation commit/abort, hibernation, renewal success/error/takeover, lazy
release, continuous/shadow fencing, and process restart. The model rejects
serving without an active lease, release with active references, shadow-mode
authority changes, and mismatched pending/serving reference counts. A separate
unit case proves an idle lazy process performs no authoritative lease writes.

This supplement is intentionally not claimed as real-runtime proof. The
black-box process matrix covers actual `celld`, SQLite restore, alarms,
in-flight requests, and WebSockets. Real-provider faults, multi-node lazy soak,
and automatic intake of every canary disagreement remain required before lazy
leases can be enabled by default.

## Reproducing

```sh
cd p0/p0f && cargo run --release -- <runs> <nodes> <steps_per_run>
cargo run --release -- 400000 5 300     # the 120M-step run
```

A violation prints its seed; re-running that seed reproduces it exactly.



## 2026-07-24 — alarm wake for hibernated cells (wiki/alarms.md Phase 2 gate)

The "no hibernation, no alarms" limitation above is closed. The simulator now
models the full [[alarms]] lifecycle: alarm truth in the cell's replicated
storage (commit-lagged; a hard kill inside the lag loses the write — the
declared RPO window), wake entries, fail-closed hibernation, tier-2 heap
self-wake, tier-3 wakers running on EVERY node with no waker lease (the
worst case decision 4 permits), crash / clean-shutdown (deploys) / restart
with boot scan, demand-gated activation, and DO's 6-counted-retry
abandonment. Sticky and lazy linger alternate by seed; a third of schedules
run with zero background demand so liveness has to come from the wake
machinery alone.

New invariants: **I4'** — no (gen, attempt) runs twice and no alarm reruns
after its success is durable in the current lineage; **I5** — a claim never
happens before the due time by the claimant's clock (a backward step after
the decision cannot un-make it); **I6** — at quiescence every durable armed
alarm has fired, been abandoned, or is a declared crash-window orphan;
**I7** — a durable armed alarm is always held by a live node or covered by a
wake entry.

**Result: 100,000 adversarial schedules x 300 steps (30M steps), zero
violations.** 165,327 handler firings, 6,202 legal at-least-once refires
(all inside RPO windows), 72 abandonment paths, zero crash orphans, zero
advisory-presence authority divergence. Max true-time-early fire 24.6 s
against max clock skew 31.3 s — skew shifts firings, never creates them.

Teeth: `--features v1_alarm` (run-then-reconcile), `no_entry_with_truth`
(hint severed from truth durability), and `eager_entry_delete` (waker
deletes before the wake completes) each produce violations within 300 seeds.

**Design findings — the simulator changed the design four times before any
runtime code exists:**

1. **The wake entry must commit with the truth replication itself** (arm
   durable ⟹ entry exists). Writing entries only at hibernate/drain leaves a
   self-fenced resident owner's alarm permanently uncovered (found at seed 4
   of the first run). This replaces the sweep-flush; the hibernate-time PUT
   remains as belt-and-braces.
2. **The waker never deletes entries** — deletion on hint is a liveness hole
   when the activation attempt fails. Entries are consumed by completed
   activation or durable consume only; stale entries cost one spurious wake.
3. **Eviction must re-check cell activity AFTER the wake-entry PUT round
   trip** (seed 14641): the alarm can start firing inside the PUT window,
   and completing eviction anyway hibernates a mid-handler cell, whose
   re-wake restores stale truth and refires after the consume lands. For
   celld: `begin_close()` re-verified after the entry write, before
   `registry.remove`.
4. **Lease liveness must be judged by observed renewal, not claimed
   expiry**: a fast-clocked node writes a lease expiring far in everyone's
   future, dies, and defers takeover by its skew. Rule: if the same etag has
   not moved for a full TTL on the observer's monotonic clock, the owner is
   dead. Bounds alarm lateness to O(TTL) instead of O(skew); belongs in
   `acquire_cell` and the waker.

Also confirmed load-bearing: every wake re-acquires at epoch+1 (a same-epoch
restore lets a superseded lineage's late replication land in the new one),
and the hibernate sync-wait makes pending consumes durable before release —
both already celld behavior, now invariant-backed.

Reproduce: `P0F_TRACE=1 cargo run --release -- 1 5 300 <seed>` traces one
seed's full alarm lifecycle.
