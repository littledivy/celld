# p0f → tests/dst coverage scorecard

The goal of the DST reification is a single, auditable outcome: **delete
`tests/p0/p0f/` and lose nothing, because `tests/dst/` covers everything it does
and more — driving the real code instead of a model.** This file is the
scorecard. When every row below is ✓ (or explicitly weakened-and-accepted), we
`git rm -r tests/p0/p0f`.

Legend: ✓ covered (real code) · ~ partial / modeled-not-real · ✗ gap.

## Invariants

p0f asserts these (`tests/p0/p0f/src/main.rs`). "Real?" = does `tests/dst` check
it while driving `celld-coord`, not a model?

| Inv | p0f asserts | tests/dst | Real? | Notes / plan |
|---|---|---|---|---|
| I1 | no two nodes serve the SAME epoch (one writer/epoch) | INV-ONE-PER-EPOCH, INV-FENCE | ✓ | via `cell::acquire` + CAS store |
| I2 | epochs never decrease; owner change strictly increments | INV-EPOCH-MONO + acquire model-check | ✓ | epoch+1 proven exhaustively |
| I3 | the fence bounds overshoot past TTL | `mnexec` (real) | ✓ | a serving node has renewed within TTL; holds *because* the fence is monotonic (survives the backward-skew fault) |
| I4′ | no rerun after **durable** success; no dup (gen,attempt) | `mnexec`: no-RESURRECTION (real) | ✓* | **celld does NOT satisfy I4′** — run-first, no claim, so a lingering pre-consume superseded owner re-runs even after durable consume. dst asserts the weaker truth that holds: *no FRESH owner (epoch ≥ consuming epoch) resurrects a consumed alarm*. See finding. |
| I5 | a handler never fires before its due time (firing clock) | `lifecycle` + `mnexec` (real) | ✓ | on_event fires only at `wall ≥ due` by the firing node's clock |
| I6 | liveness: every durable armed alarm eventually fires/abandons | `mnexec` (real) | ✓ | recovered by restart re-acquiring its own cell + wall-expiry takeover + tier-2 self-wake |
| I7 | a hibernated armed cell always has a wake entry | `mnexec` (real) | ✓ | fail-closed gate; `no_fail_closed` tooth (bypass) is caught |
| RPO | every lost arm died young (within the lag window) | quantified + **bounded** | ✓ | the loss on a handoff never exceeds the replication lag window (`rpo_loss_is_bounded_by_the_lag_window`); replicated writes never lost (INV-DURABLE-MONO) |

## State-machine scope (reified into `celld-coord`, driven real in `tests/dst`)

| Subsystem | Reified in celld-coord | Driven real in dst | Notes |
|---|---|---|---|
| Ownership (Idle→Probing→Claiming→Owned→Fenced) | ✓ `lifecycle::on_event` | ~ `tests/dst::executor` drives on_event end-to-end (single-owner); the multi-node fault sim still drives `cell::acquire` | fold the executor into the multi-node sim |
| Alarm (RUN-FIRST fire, attempt/backoff, retry ceiling, consume) | ✓ `lifecycle::on_event` | ✓ `mnexec` drives it multi-node under skew/partition/repl-lag (I5, no-resurrection, at-least-once) | I6 liveness still needs the wake/death-sweep slice |
| Wake tier-1 (resident scheduler) + tier-2 (hibernated self-wake) | ✓ `lifecycle::on_event` | ✓ `mnexec` (I6 via tier-2) | — |
| Wake tier-3 (orphan / death-sweep) | ✓ (via restart + wall-expiry takeover) | ~ | recovery proven (I6); a demand-gated wake-entry *waker* — the entry as the SOLE revival trigger — is a faithful refinement, not yet its own path |
| Fail-closed hibernation | ✓ `lifecycle::on_event` | ✓ `mnexec` (I7 + `no_fail_closed` tooth) | — |

## Fault model

| Fault | p0f | tests/dst | Plan |
|---|---|---|---|
| REPL_LAG (commit→durable lag) | ✓ (150ms) | ✓ | — |
| clock skew incl. **backward steps** | ✓ | ✓ (`mnexec` re-randomizes skew) | — |
| partition | ✓ | ✓ | — |
| brownout / repl-stall | ✓ | ✓ (`mnexec` stall window) | — |
| wake-entry drop | ✓ | ✓ (`mnexec` drop + sweep reconcile) | — |
| crash + restart (loses un-replicated writes) | ✓ | ✓ (`mnexec`) | boot-scan modeled as demand re-acquire |
| SWEEP_LAG (entry re-asserted by the sweep) | ✓ | ~ | modeled as the per-tick reconcile; not a separate lag |

## Teeth (anti-vacuity sabotage — each must produce a violation)

| Tooth | Breaks | p0f | tests/dst |
|---|---|---|---|
| `v1_alarm` (run-then-reconcile) | I4′ | ✓ | ✗ |
| `no_fail_closed` | I6 / I7 | ✓ | ✓ (`mnexec`) |
| `no_death_sweep` | I6 liveness | ✓ | ✓ (`mnexec`: perma-dead owner + no takeover) |
| `eager_entry_delete` | I7 wake | ✓ | ✓ (`mnexec`) |
| `NoEpochAdvance` | INV-FENCE (ownership) | ✗ | ✓ (dst "and more") |

## Reconciliation: real guarantees vs p0f's idealized invariants

Negating p0f means asserting what the code *actually* upholds. Established on the
foundation branch, driving the real decisions:

- **serve-exclusion is NOT an invariant** (tolerated dual-serve; safety is
  epoch-fenced durability). p0f's I1 is about *epoch* single-writer, which holds;
  it never claimed serve-exclusion.
- **alarms are at-least-once, and celld does NOT satisfy p0f's I4′.** The multi-
  node executor (`mnexec`) driving the real `on_event` found it: because
  `service_due_alarm` is cell-local (run-first, no claim-then-run at epoch), a
  superseded owner whose monotonic self-fence has not yet fired can re-run the
  handler *even after* the new owner durably consumed the alarm. p0f's I4′
  assumed the idealized claim-then-run design; celld ships run-first. The real,
  checkable guarantee is **no resurrection**: once epoch E consumes durably, no
  owner at epoch ≥ E re-fires (restore-highest sees the consumed truth); only a
  lingering pre-E superseded owner may rerun, bounded by its fence window.
  Handlers must be idempotent. Refined further by the multi-node executor under
  heavy churn: even a *higher*-epoch owner can rerun if it restored the armed
  alarm BEFORE the consume was durable and fires late. So the invariant is not
  about the firing epoch at all — it is **no stale restore**: a restore after
  the durable consume must return the consumed (None) truth. That is what holds;
  the `RestoreStale` tooth breaks it.
- **RPO gap is real and quantified** — the acked-but-unreplicated tail is lost on
  handoff; this is what in-process WAL capture (deferred) closes.

## Definition of done

`git rm -r tests/p0/p0f` is justified when: every Invariant row is ✓ or
weakened-and-accepted with the weaker form asserted in dst; the alarm/wake/
hibernation state machine is reified and driven real; the fault model and all
four teeth are reproduced in dst; and a final review confirms no p0f seed class
is unrepresented. Track progress by editing this file as rows flip.
