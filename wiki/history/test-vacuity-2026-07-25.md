# Can this test fail? — corpus audit, 2026-07-25

A second audit, asking one question of every test in the repo: **can it
fail?** Prompted by finding two instruments in a row that could not — the
simulator's `main()` exited 0 on violations, and its wake-entry model
described cleanup the runtime never implemented.

Method matters here. The strongest reviews below did not read tests and
grade them; they applied single-line mutations to the code under test,
recompiled, and recorded which mutations survived. One reviewer ran 31
mutations against the storage corpus: **18 caught, 13 survived.** A
surviving mutation is a test that cannot fail.

## The headline: the fail-closed hibernation gate has never been tested

`no_fail_closed` — the sabotage that hibernates a cell even when its wake
entry PUT failed — produces **zero violations at 20,000 seeds**. It was
already known to be toothless. What this audit establishes is *why*, and
the earlier hypothesis (an over-broad I6 crash-orphan exemption) was
**wrong**. It was disproved by implementing it: narrowing the exemption
changes nothing, because in the shipping build the exemption is
*unreachable* — `main.rs` sets `entry_ever = true` in the same statement
that makes an arm durable, so `bucket.truth == Some(gen)` always implies
`entry_ever`.

Three redundancies hide it, in order of importance:

1. **The model writes the wake entry atomically with the arm commit**, so
   by the time any cell hibernates, the entry the gate is supposed to
   guarantee already exists. The `PutWakeEntry` round trip is decorative.
   The runtime does not work this way: `reconcile()` runs on the 5 s
   sweep tick, and `wake.rs` documents the window explicitly — "arm
   durable ⟹ entry exists, *within one sweep tick* of the commit". The
   simulator models that window as zero-width.
2. **`alarm_held()` counted volatile state as coverage.** Three of its
   four disjuncts never mentioned the generation, so any live owner that
   was merely `resident` "covered" every alarm in the system. Fixed
   2026-07-25: it now requires the owner to be resident *and* hold that
   exact generation. Necessary, not sufficient.
3. **Sticky owners keep renewing while hibernated**, so the lease never
   lapses and tier-3 never has to find the absent entry.

Until a realistic sweep lag exists in the model, one of the four named
mechanisms in the simulator's own header is asserted by nothing. This was
the most important open item in the repo.

**Closed 2026-07-26.** The faithful entry timing is now the default
model, the legacy zero-width path is deleted, and `no_fail_closed`
violates — the fail-closed hibernation gate is asserted for the first
time since it was written. Getting there required fixing the hole the
faithful model exposed (see below); the two were the same piece of work,
which is why neither could land alone.

Two things surfaced on the way, both worth keeping.

**Fenced was terminal.** A self-fenced node halts by design, but the
model never restarted it, so a schedule that fenced every node left a
fleet dead forever — and "no alarm ever fired" was scored as a liveness
failure that said nothing about the design. It had been reachable all
along; nothing noticed because I6's bound (12 s) exceeded its own
cooldown (~11 s) and so could barely fire. Giving I6 a bound it can
reach immediately surfaced a gap that predated every change made this
week. A halted node now restarts and rejoins, which is what its
supervisor does.

**One sabotage lost its teeth**, and the reason is a result rather than
a regression: **`no_entry_with_truth` no longer violates anything.** With the owner-death sweep in place, a fleet that never
writes a wake entry still fires every alarm — cells fail closed and stay
resident, and an owner that dies is swept. Entries buy hibernation, not
correctness. It has been replaced in the teeth list by `no_death_sweep`,
which gives the new mechanism its own check.

## Model and runtime disagree about ownership

Worth its own section, because one item is a live hazard rather than a
gap. The simulator models a per-cell lease that the owner **renews**;
the runtime writes `cells/<cell>/own.json` **once and never renews it**,
proving liveness through a separate read of `nodes/<owner>.json`.

- **The `seen_lease` rule must not be ported literally.** The simulator
  treats "etag unchanged for a full TTL" as proof the owner is dead. In
  the runtime that etag is unchanged for the entire lifetime of
  ownership, so the same rule would make every cell owned longer than a
  TTL instantly stealable. [alarms](../engine/alarms.md) and the P0 reports record
  this rule as sim-proven and the runtime hardening as pending — the
  pending work is not a port, it is a different mechanism.
- **The takeover TOCTOU is unmodelled.** `acquire_cell` reads `own.json`
  at etag E, then reads the owner's node record, then CASes at E. The
  owner can renew its *node* lease in between and the CAS still succeeds,
  because the owner never touches `own.json`. Both nodes then serve, and
  the old owner's `should_fence()` never fires. The simulator cannot
  express this: there, a renewal moves the etag and rejects the CAS.
- `(Owned, CasRejected) → Fenced` has no runtime counterpart. It is what
  makes I1/I3 hold promptly in the model.

## Invariants that cannot fail

- **I6 is arithmetically dead.** It fires when an alarm is 12 s past due
  at quiescence, but the cooldown is ~11 s; the worst value ever observed
  is 935 ms against a 12,000 ms threshold. It is also reached in 1.3% of
  seeds, and inspects only the single surviving `bucket.truth`, so every
  alarm but the last is outside its scope.
- **I5's claim-time check is structurally unfalsifiable** — it
  re-evaluates the same clock against the same skew that the emitting
  guard already tested; 0 hits in 3,000 seeds. Its aggregate companion
  was fixed earlier today (per-seed rather than max-across-seeds) but is
  still loose: once any seed's skew exceeds the maximum alarm horizon,
  the bound cannot bind.
- **I1 and I2 restate the bucket's CAS semantics.** No schedule the model
  can generate falsifies them. Useful as regression guards against edits
  to `core.rs`; not adversarial invariants.
- **I3's threshold is 26× looser than the mechanism's real bound**
  (fires at 1,000 ms; worst observed overshoot 38 ms). A regression
  making the fence 20× slower passes silently.
- **The advisory-presence parity check is a tautology.** `presence_latest`
  is written and read by nothing, so "presence cannot change authority"
  holds by the absence of any mechanism by which it could — at the cost
  of a full duplicate simulation per seed.
- **`lazy.rs::validate()` cannot fail for any input.** Every clause is
  the negation of how `decide()` constructed the outcome. The 900,000
  random snapshots and 900,000 random transitions in the release-gate
  summary line are guaranteed-passing; only the 10 hand-written corpus
  cases can fail. Worse, `decide()` is a reimplementation of the
  runtime's lifecycle logic and nothing compares the two — the runtime
  hardcodes two of the fields the invariants constrain.
- **Counters reported but never asserted:** `dual_serving_observations`
  (38,592), `max_fire_late_ms` (8,182), `rpo_refires`, `crash_orphans`,
  `spurious_wakes`. The first two deserve bounds; a duplicate-serving
  *duration* and an alarm-latency ceiling during cooldown are real
  properties. Also `rpo_lost_arms` silently folds lost `Consume` writes
  into the lost-arm count, and a lost consume is checked by nothing.

## Control plane: mutations that survived

The suites backed by Miniflare and real migrations are strong —
`operator_test`, `storage_export_test`, and most of `containment_test`
assert database post-conditions and die under obvious mutations. The rot
is concentrated in the pure-crypto layer and the metering fakes:

- **The session/OAuth signing secret was never proven to matter.**
  Replacing the key with a constant left all 95 tests green. Fixed today,
  mutation-verified.
- **Billing counters were compared against themselves** — the assertion
  deep-equals the code's output to the code's own output, so swapping
  class A and class B operations (different prices) passed.
- **Metering's fleet filter is invisible to the fake**, which returns all
  fleets for any SQL containing `FROM fleets`. Dropping the
  `storage_origin`/`storage_status` predicate — the same line implicated
  in the open "suspended fleets are unmetered" finding — passes.
- **Credential-revocation timestamps are self-comparisons**: the expected
  `revoked_at` is read from the row being asserted, so stamping every
  revocation at epoch 0 passes.
- **CSRF gates are untested at 8 of 10 call sites**, including
  `approveInstanceClaim`, which mints R2 credentials.
- **Deploy-token revocation has no test at all**: deleting the
  `api_token_version` check passes. (That check is already known to be
  inert — nothing increments the version.)
- `provisioner_test.ts` has one test with **no assertions**; the
  provisioner's fetch stub ignores URL and method, so a cross-tenant
  field swap in the forwarded body is invisible.

## Shell and integration harnesses

- **`wake-e2e.sh`'s negative assertions passed when `mc` failed.**
  `mc ls | grep -q` reports "no stale entry" identically when the bucket
  cannot be listed at all. Fixed today: listings are captured and a
  failed list is a test failure.
- **It never exercised restore.** The runtime directory survived the
  phase-3 kill, so every assertion was served from local SQLite;
  litestream could have been `/bin/true` throughout. Partially addressed;
  the directory wipe is still open.
- **"Fired exactly once" broke the instant the counter reached 1**, so a
  double fire one tick later was never seen. Fixed: the count must hold.
- **`install_test.sh` has no positive control** for its non-execution
  markers, and never checks the installed file mode — drop the `chmod`
  and every case still passes with an unexecutable `celld`.
- **`bench-runtime.sh` will measure a stale process**: it checks the port
  before the PID, so a leftover listener yields a full set of plausible
  numbers attributed to the wrong binary. It also has no correctness
  gate — a build that 500s on 99% of requests publishes a great RPS.
- `real_litestream.ts` is the strongest harness in the repo: pinned
  version, injected 503s, stale uploads, truncated bodies, assertions on
  retry counts and epoch keys.

## What changed today

Fixed and verified: the teeth meta-test now requires an actual VIOLATION
line rather than a non-zero exit (a compile error previously read as
"correctly violated" — the same vacuity, reintroduced by the fix for it);
`alarm_held` requires resident + matching generation; the I6 orphan
exemption is bounded by the arm's age; `wake-e2e.sh` runs under `set -e`
with a port guard, honest negative assertions, and a hold-check on fire
counts; the empty-iterator assertion in `wake.rs` binds a shape; the
cross-fleet takeover fix and the signing-secret dependency both have
mutation-verified regression tests.

Not fixed, ranked: the simulator's zero-width entry write (the
fail-closed gate), the ownership model divergence and the `seen_lease`
hazard, I6's dead threshold, `lazy.rs`'s unfalsifiable validate, the
metering and containment self-comparisons, the CSRF call-site gaps, the
`wake-e2e` runtime-directory wipe, and `install_test.sh`'s missing
positive control.

## One more, found by the gate itself

The per-seed I5 bound added earlier the same day was **wrong, and it
broke the release gate**. Earliness spans two clocks — the arming node's,
which set the due time, and the firing node's, which decided the time had
come — so the bound is the sum of their skews, not one node's maximum.
It reported four false violations at 100,000 seeds and failed the deep
simulation step the moment that step was wired in.

Two things are worth recording about how it was found. The deep run had
been executed locally and reported "exit 0" — but the exit code read was
`rg`'s at the end of a pipeline, not the simulator's, and the log had
four violations in it the whole time. The gate caught what the author's
own verification had missed, which is the argument for the gate. And the
tighter formulation the audit recommends — `|skew[arming]| +
|skew[firing]|` captured at the moment of the fire, rather than a
whole-seed maximum — remains the right check and is still open.

## What the faithful model found: a real hole in alarm discovery

Making the simulator honest about entry timing did more than give the
gate teeth — it exposed a genuine gap in the shipped runtime.

The old model inserted the wake entry in the same statement that
committed the arm. The runtime does not: `reconcile()` writes entries on
the 5 s eviction sweep, **iterating the registry — resident cells only**.
Model that (`--features sweep_lag`) and the *correct* build violates I7,
repeatedly, with `entry_ever=false`.

The scenario is not a transient window. An owner arms an alarm; the
truth replicates; the owner crashes or is fenced **before its next sweep
tick**. The cell now has a durable armed alarm and no wake entry. Nothing
will ever write one, because the only code that writes entries runs over
cells that are resident on the writing node, and this cell is resident
nowhere. Discovery is entry-driven — the waker LISTs entries, the boot
scan LISTs entries — so the alarm is invisible to every recovery path and
fires only if a request happens to activate the cell.

This is the fence-orphan class that [alarms](../engine/alarms.md) records as
*fixed*, by the decision "entries commit WITH truth replication". The
implementation does not achieve that. It writes the entry within one
sweep tick of the commit, which is a different and weaker property, and
the zero-width model is why no test ever noticed the difference.

Three ways out, none free:

1. **PUT the entry when the alarm is armed**, synchronously with
   `setAlarm`. Achieves the stated design property and closes the hole
   completely. Costs a bucket write on the request path — which
   `wake.rs` explicitly set out to avoid ("the flusher never touches the
   request path") — and a Class A op per arm.
2. **Trigger a reconcile immediately on arm** instead of waiting for the
   next tick. The write still happens on the sweep task, off the request
   path, but the window shrinks from ~5 s to the PUT latency, which is
   the same order as the already-declared replication window. Does not
   eliminate the hole; makes it comparable to RPO.
3. **Declare it.** State plainly that an alarm armed within one sweep
   tick of its owner's death is discoverable only by a request. This is
   the honest version of the status quo, and it is a larger and
   differently-caused window than the RPO divergence currently declared.

Recommendation: (2), and update [alarms](../engine/alarms.md) to describe what the
code does rather than what the decision intended. (1) is the only
complete fix, and worth it only if alarms must survive owner death with
the same guarantee as committed state.

The faithful model ships behind `--features sweep_lag` rather than as
the default, so the gate stays green and the demonstration is
reproducible: `cargo run --release --features sweep_lag -- 3000 5 300`.
It is deliberately **not** wired into the teeth list — it is a known
failure documenting an open bug, not a check that must pass.

## Simulating the fix found a second bug

Option 4 was modelled before any runtime change (`--features
sweep_lag,death_sweep`). It does what it was designed to do: **all I7
coverage violations go away.** What remains is four I6 liveness
failures with a different cause, and they are worth stating plainly
because the death sweep cannot reach them.

A node wins the ownership CAS and its activation fails. It now holds the
cell without running it: not resident, no alarm in memory, lease alive
and renewing. The waker cannot find the cell (no entry). The death sweep
cannot find it (the lease is not expired). The alarm is stranded under a
live owner, and the node's in-flight request latch is still set, so it
never retries on its own.

Two lessons. First, *acquiring ownership and then failing to activate
must not leave the cell owned* — this is class 5 from
[v1-failure-modes](../engine/v1-failure-modes.md), coordination state outliving
the resource it is supposed to represent. Second, an in-flight latch
with no timeout is a wedge; real clients time out, and a model that
never does will hide the state a real system reaches.

**Resolved 2026-07-26.** The retry would not fire because a *sticky*
owner renews its lease every tick, and the renewal sets the same
`inflight` latch the retry was gated on — the guard starved it forever.
Ungating the retry (backed off by one TTL, because an immediate retry can
restore inside the window where a completed alarm's consume has not
replicated and resurrect it) closed the liveness gap. A third defect
surfaced on the way: two activations can be in flight at once, and the
late `RestoreOk` re-armed an alarm the completed run had already cleared,
which then reran after durable success. A restore we are no longer
waiting for is now ignored.

The lesson worth keeping is about method, not alarms. All three were
found by dumping the full state at the violating seed instead of
reasoning about what *should* happen — the first two hypotheses were
wrong, and cost more than the trace would have.

## The rule this produces

[design-principles](../design-principles.md) already says no retry makes a
test green. Add: **a test earns its place by failing.** New invariants
and new suites ship with the mutation that breaks them, recorded next to
them. Coverage that has never been observed to fail is a claim, not
evidence.
