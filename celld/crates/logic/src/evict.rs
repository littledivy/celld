//! Maintenance-sweep decisions, reified sans-IO. The sweep in `main.rs` is the
//! densest remaining cluster of imperative coordination — idle/pressure
//! eviction, the alarm-pin residency gate, owed-alarm retry, death detection.
//! Each is a pure predicate over scalars the executor samples; the executor
//! keeps the locks, the registry, and the interleaving. This module grows one
//! decision at a time as the sweep is lifted.

use crate::Ms;

/// Whether an armed cell must stay resident, or may hibernate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlarmPin {
    /// Keep the cell resident: the alarm fires too soon to bother, or its wake
    /// entry is not yet durable to catch it after hibernation.
    Hold,
    /// The alarm is safely covered; the cell may hibernate.
    Lift,
}

/// The fail-closed hibernation gate for an armed cell. A cell hibernates only
/// when its alarm is far enough out to beat the stay-resident break-even AND
/// its wake entry is DURABLE in the bucket — no durable entry, no eviction, so
/// a lost index can never strand an armed alarm.
///
/// `next_alarm_ms < 0` means no alarm is armed: nothing pins the cell.
pub fn alarm_pin(
    next_alarm_ms: Ms,
    now_ms: Ms,
    resident_ms: Ms,
    wake_covered: bool,
) -> AlarmPin {
    if next_alarm_ms < 0 {
        return AlarmPin::Lift;
    }
    if next_alarm_ms - now_ms > resident_ms && wake_covered {
        AlarmPin::Lift
    } else {
        AlarmPin::Hold
    }
}

/// Whether the sweep evicts a cell on this pass, or keeps it resident.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Evict,
    Keep,
}

/// Ordinary recency eviction, with a pressure override. Under pressure the
/// sweep evicts regardless of how recently the cell was touched — shedding load
/// is the whole point; otherwise a cell is evicted only once it has been idle
/// for at least `idle_evict_s`. The armed-alarm pin is a separate, earlier gate
/// (`alarm_pin`); this decides an unpinned cell's fate.
pub fn idle(pressure_evict: bool, idle_s: u64, idle_evict_s: u64) -> Verdict {
    if pressure_evict || idle_s >= idle_evict_s {
        Verdict::Evict
    } else {
        Verdict::Keep
    }
}

/// The durability gate before hibernating a cell: never evict local state the
/// bucket cannot restore at the current epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplicaGate {
    /// The current epoch is verified durable in the bucket; hibernation may
    /// proceed.
    Durable,
    /// The epoch advanced since the replica check was sampled — the check is
    /// stale; retry next sweep, quietly.
    StaleCheck,
    /// The checked epoch has no bucket replica — replication is wedged; hold
    /// resident (the executor warns, deduplicated per epoch) rather than let the
    /// cell become unrestorable.
    Unreplicated,
}

/// `checked_epoch`/`replicated` come from a replica LIST taken earlier in the
/// sweep; `epoch` is the cell's epoch now. The epoch-staleness check wins first
/// — a moved epoch means the durability verdict is about the wrong lineage.
pub fn replica_gate(epoch: u64, checked_epoch: u64, replicated: bool) -> ReplicaGate {
    if epoch != checked_epoch {
        ReplicaGate::StaleCheck
    } else if !replicated {
        ReplicaGate::Unreplicated
    } else {
        ReplicaGate::Durable
    }
}

/// The pressure-eviction budget for one sweep pass — two counters that keep a
/// shed from overshooting or stalling. `to_evict` is the real cut needed to
/// reach the target; `to_nominate` is a small reserve beyond it so a pinned,
/// busy, or stale candidate cannot starve the pass. The load-bearing rule: the
/// real budget is spent ONLY on `commit`, called after a cell is actually
/// removed — spending it at nomination let candidates that never evicted eat the
/// cut and the controller settled below its floor.
#[derive(Clone, Copy, Debug)]
pub struct PressureBudget {
    to_evict: usize,
    to_nominate: usize,
}

impl PressureBudget {
    /// `reserve` (production: the hibernation concurrency) bounds how far past
    /// the real cut the pass may nominate candidates.
    pub fn new(resident_cells: usize, target: usize, reserve: usize) -> Self {
        let to_evict = resident_cells.saturating_sub(target);
        Self { to_evict, to_nominate: to_evict.saturating_add(reserve) }
    }

    /// Room to nominate another eviction candidate this pass.
    pub fn may_nominate(&self) -> bool {
        self.to_nominate > 0
    }

    /// Nominate a candidate — spends the reserve, not the real cut.
    pub fn nominate(&mut self) {
        self.to_nominate = self.to_nominate.saturating_sub(1);
    }

    /// Room to actually evict — the real cut, so the sweep never dips below the
    /// target watermark.
    pub fn may_evict(&self) -> bool {
        self.to_evict > 0
    }

    /// Commit a real eviction. Call ONLY after the cell is removed.
    pub fn commit(&mut self) {
        self.to_evict = self.to_evict.saturating_sub(1);
    }
}

/// One cell as the sweep's candidate selection reads it — a snapshot the
/// executor gathers (under its locks) so the selection itself is pure. No I/O,
/// no locks here.
pub struct CellState {
    pub scope: String,
    pub idle_s: u64,
    /// A regular (non-hibernatable) WebSocket pins the actor.
    pub has_regular_websocket: bool,
    /// Live hibernatable-socket count — a handoff cannot move a live transport.
    pub websocket_count: usize,
    pub epoch: u64,
}

/// The sweep's Phase-1 output: cells to replica-verify, and the subset selected
/// for pressure eviction.
#[derive(Default)]
pub struct CandidatePlan {
    /// `(scope, epoch)` to check for a durable replica (the executor's I/O step).
    pub replica_candidates: Vec<(String, u64)>,
    /// Scopes nominated for pressure eviction (spent the reserve budget).
    pub pressure_candidates: std::collections::HashSet<String>,
}

/// Phase 1 of the maintenance sweep, reified: pick eviction candidates from
/// `cells` (given in eviction-priority — idle descending — order), nominating
/// pressure candidates against `budget`. Pure; the executor performs the
/// replica I/O and the eviction against this plan.
pub fn plan_candidates(
    cells: &[CellState],
    idle_evict_s: u64,
    lazy_leases: bool,
    pressure_release: bool,
    budget: &mut Option<PressureBudget>,
) -> CandidatePlan {
    let mut plan = CandidatePlan::default();
    for c in cells {
        let pressure_evict = budget.as_ref().is_some_and(|b| b.may_nominate());
        // Idle-young cells are only touched under pressure.
        if c.idle_s < idle_evict_s && !pressure_evict {
            continue;
        }
        if c.has_regular_websocket {
            continue;
        }
        // A live host transport cannot move with ownership: skip when a lazy
        // lease or a release-policy pressure handoff would migrate it.
        let pressure_handoff = pressure_evict && pressure_release;
        if (lazy_leases || pressure_handoff) && c.websocket_count > 0 {
            continue;
        }
        plan.replica_candidates.push((c.scope.clone(), c.epoch));
        if pressure_evict {
            plan.pressure_candidates.insert(c.scope.clone());
            if let Some(b) = budget.as_mut() {
                b.nominate();
            }
        }
    }
    plan
}

/// The eviction verdict after the executor has won the close exclusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostClose {
    /// Remove the cell and hibernate it.
    Evict,
    /// Put it back — it became active, or its alarm changed, during the replica
    /// I/O window.
    Abort,
}

/// Phase 2's post-close decision: after `begin_close` succeeds, the sweep
/// re-reads the cell's idle time and alarm (both may have moved during the
/// replica verification I/O) and decides evict-or-abort. `alarm_unchanged` is
/// the fresh alarm compared against the value the pin decision saw — a change
/// means the coverage check is stale and a refire could be lost.
pub fn decide_post_close(
    current_idle: u64,
    idle_evict_s: u64,
    pressure_evict: bool,
    alarm_unchanged: bool,
) -> PostClose {
    if idle(pressure_evict, current_idle, idle_evict_s) == Verdict::Keep {
        return PostClose::Abort;
    }
    if !alarm_unchanged {
        return PostClose::Abort;
    }
    PostClose::Evict
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Ms = 100_000;
    const RESIDENT: Ms = 30_000;

    #[test]
    fn no_alarm_never_pins() {
        assert_eq!(alarm_pin(-1, NOW, RESIDENT, false), AlarmPin::Lift);
    }

    #[test]
    fn an_imminent_alarm_holds_even_when_covered() {
        // due in 10s, under the 30s break-even — evicting would just re-wake it.
        let due = NOW + 10_000;
        assert_eq!(alarm_pin(due, NOW, RESIDENT, true), AlarmPin::Hold);
    }

    // The load-bearing case: a far alarm with NO durable wake entry must hold.
    // Lifting here would strand the alarm — the fail-closed boundary.
    #[test]
    fn a_far_alarm_without_coverage_fails_closed() {
        let due = NOW + 60_000;
        assert_eq!(alarm_pin(due, NOW, RESIDENT, false), AlarmPin::Hold);
    }

    #[test]
    fn a_far_covered_alarm_may_hibernate() {
        let due = NOW + 60_000;
        assert_eq!(alarm_pin(due, NOW, RESIDENT, true), AlarmPin::Lift);
    }

    // The break-even is strict: an alarm exactly at the window still holds, so
    // the eviction only pays off when it strictly beats the re-wake cost.
    #[test]
    fn the_break_even_boundary_holds() {
        let due = NOW + RESIDENT;
        assert_eq!(alarm_pin(due, NOW, RESIDENT, true), AlarmPin::Hold);
    }

    #[test]
    fn a_recently_touched_cell_is_kept() {
        assert_eq!(idle(false, 10, 60), Verdict::Keep);
    }

    #[test]
    fn an_idle_cell_past_the_threshold_is_evicted() {
        assert_eq!(idle(false, 60, 60), Verdict::Evict); // boundary is inclusive
        assert_eq!(idle(false, 120, 60), Verdict::Evict);
    }

    // Pressure ignores recency: a just-touched cell is still shed.
    #[test]
    fn pressure_evicts_regardless_of_recency() {
        assert_eq!(idle(true, 0, 60), Verdict::Evict);
    }

    #[test]
    fn a_replicated_current_epoch_is_hibernatable() {
        assert_eq!(replica_gate(5, 5, true), ReplicaGate::Durable);
    }

    #[test]
    fn an_unreplicated_epoch_holds() {
        assert_eq!(replica_gate(5, 5, false), ReplicaGate::Unreplicated);
    }

    // A moved epoch is stale regardless of the (now irrelevant) replica bit —
    // the check described a different lineage.
    #[test]
    fn a_moved_epoch_is_stale_first() {
        assert_eq!(replica_gate(6, 5, true), ReplicaGate::StaleCheck);
        assert_eq!(replica_gate(6, 5, false), ReplicaGate::StaleCheck);
    }

    #[test]
    fn budget_nominates_a_reserve_beyond_the_real_cut() {
        let mut b = PressureBudget::new(100, 80, 3); // cut 20, reserve 3
        let mut nominated = 0;
        while b.may_nominate() {
            b.nominate();
            nominated += 1;
        }
        assert_eq!(nominated, 23);
        let mut evicted = 0;
        while b.may_evict() {
            b.commit();
            evicted += 1;
        }
        assert_eq!(evicted, 20);
    }

    // A nominated candidate that turns out unevictable spends the reserve but
    // NOT the real cut, so the full cut still reaches the target.
    #[test]
    fn only_committed_evictions_spend_the_real_cut() {
        let mut b = PressureBudget::new(10, 7, 2); // cut 3
        b.nominate();
        b.nominate(); // two candidates considered, both (say) pinned: no commit
        let mut committed = 0;
        while b.may_evict() {
            b.commit();
            committed += 1;
        }
        assert_eq!(committed, 3, "the cut still reaches the target");
    }

    #[test]
    fn post_close_aborts_on_a_reactivated_or_raced_alarm() {
        // pressure eviction ignores recency; ordinary eviction needs idle.
        assert_eq!(decide_post_close(0, 60, true, true), PostClose::Evict);
        assert_eq!(decide_post_close(100, 60, false, true), PostClose::Evict);
        // became active during the I/O window → abort (ordinary only).
        assert_eq!(decide_post_close(5, 60, false, true), PostClose::Abort);
        // alarm changed since the coverage check → abort even if idle/pressured.
        assert_eq!(decide_post_close(100, 60, true, false), PostClose::Abort);
    }

    /// A cell holding hibernatable sockets may be evicted, because hibernation
    /// keeps the transport — but only while ownership stays on this node. A
    /// lazy lease or a release-policy pressure handoff moves ownership, and a
    /// live host transport cannot move with it: the socket would be left
    /// attached to a node that no longer owns the cell, and every message on
    /// it is then a message the owner never sees.
    ///
    /// This is the guard that makes `run_ws_message`'s non-owner branch
    /// unreachable, and nothing covered it — every other case here sets
    /// `websocket_count: 0`.
    #[test]
    fn a_hibernatable_socket_blocks_only_a_handoff() {
        let cell = |sockets| CellState {
            scope: "socketed".into(),
            idle_s: 100,
            has_regular_websocket: false,
            websocket_count: sockets,
            epoch: 1,
        };
        let nominated = |sockets, lazy_leases, pressure_release| {
            let mut budget = Some(PressureBudget::new(10, 0, 4));
            let plan = plan_candidates(
                &[cell(sockets)],
                60,
                lazy_leases,
                pressure_release,
                &mut budget,
            );
            plan.pressure_candidates.contains("socketed")
        };

        // Sticky pressure keeps ownership here, so hibernating is safe.
        assert!(nominated(2, false, false));
        // A release-policy handoff would move ownership out from under the
        // socket. Skip it.
        assert!(!nominated(2, false, true));
        // A lazy lease migrates ownership the same way.
        assert!(!nominated(2, true, false));
        // Both gates are about the sockets: with none attached, either policy
        // may evict. Without this the assertions above would also hold for a
        // planner that simply never nominates under handoff.
        assert!(nominated(0, false, true));
        assert!(nominated(0, true, false));
    }

    #[test]
    fn plan_candidates_respects_idle_pressure_and_websocket_gates() {
        let cell = |scope: &str, idle_s, ws| CellState {
            scope: scope.into(),
            idle_s,
            has_regular_websocket: ws,
            websocket_count: 0,
            epoch: 1,
        };
        let cells = [cell("old", 100, false), cell("young", 1, false), cell("ws", 100, true)];
        // No pressure: only the idle-past-threshold, non-websocket cell.
        let mut off = None;
        let plan = plan_candidates(&cells, 60, false, false, &mut off);
        assert!(plan.pressure_candidates.is_empty());
        let scopes: Vec<&str> = plan.replica_candidates.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(scopes, ["old"]);
        // Under pressure the idle-young cell joins, up to the reserve; a regular
        // websocket still pins.
        let mut budget = Some(PressureBudget::new(3, 1, 0)); // cut 2, no reserve
        let plan = plan_candidates(&cells, 60, false, false, &mut budget);
        assert_eq!(plan.pressure_candidates.len(), 2);
        assert!(!plan.pressure_candidates.contains("ws"));
    }

    // The convergence property, over the REAL Phase-1 `plan_candidates` +
    // `PressureBudget`: a fleet under pressure with a pinned (unevictable) oldest
    // cell sheds to EXACTLY the low watermark and never dips below it. The
    // pre-fix accounting settled one below the floor ("honor low watermark").
    #[test]
    fn the_controller_converges_to_the_low_watermark_never_below() {
        use crate::pressure::Load;
        use crate::pressure::PressureConfig;
        use std::collections::HashSet;
        let cfg = PressureConfig {
            resident_high: Some(30),
            resident_low: 27,
            rss_high_bytes: None,
            cpu_high_x100: None,
        };
        // (scope, idle, pinned) — the oldest cell is alarm-pinned.
        let mut alive: Vec<(String, u64, bool)> =
            (0..30u64).map(|i| (i.to_string(), 30 - i, i == 0)).collect();
        let mut shedding = false;
        for _ in 0..10 {
            let resident = alive.len();
            let load = Load { resident_cells: resident, rss_bytes: 0, cpu_percent_x100: 0 };
            let Some(reason) = cfg.shedding_trigger(load, shedding) else {
                break; // relieved — stable
            };
            shedding = true;
            let target = cfg.release_target(resident, reason);
            let mut budget = Some(PressureBudget::new(resident, target, 1));
            alive.sort_by_key(|c| std::cmp::Reverse(c.1)); // oldest first
            let cells: Vec<CellState> = alive
                .iter()
                .map(|(scope, idle, _)| CellState {
                    scope: scope.clone(),
                    idle_s: *idle,
                    has_regular_websocket: false,
                    websocket_count: 0,
                    epoch: 1,
                })
                .collect();
            // Real Phase 1.
            let plan = plan_candidates(&cells, 0, false, false, &mut budget);
            let mut budget = budget.unwrap();
            let pinned: HashSet<&str> =
                alive.iter().filter(|c| c.2).map(|c| c.0.as_str()).collect();
            // Executor: evict nominated, non-pinned cells while the real cut lasts.
            let mut evicted: HashSet<String> = HashSet::new();
            for (scope, _) in &plan.replica_candidates {
                if plan.pressure_candidates.contains(scope)
                    && !pinned.contains(scope.as_str())
                    && budget.may_evict()
                {
                    budget.commit();
                    evicted.insert(scope.clone());
                }
            }
            alive.retain(|c| !evicted.contains(&c.0));
            assert!(alive.len() >= cfg.resident_low, "overshot the floor");
        }
        assert_eq!(alive.len(), 27, "converged to exactly the low watermark");
    }
}

/// Share of the residency ceiling that may be pinned by outbound sockets.
/// Half: enough headroom that the sweep always has something it is allowed to
/// evict, without making a legitimate socket workload useless.
pub const MAX_OUTBOUND_PIN_PERCENT: usize = 50;

/// May another cell be pinned resident by an outbound WebSocket?
///
/// An outbound socket is not hibernatable, so `plan_candidates` refuses to
/// evict its cell for as long as it is open. That is correct — a live host
/// transport cannot survive hibernation — but it means every pinned cell is
/// permanently removed from the eviction pool. Pin the whole ceiling and the
/// sweep has nothing left to nominate: residency can never fall, admission
/// waits for capacity that cannot be freed, and the node serves
/// `capacity_exhausted` until an application happens to close a socket.
///
/// A per-cell ceiling does not bound this. One socket each across a thousand
/// cells pins a thousand cells. The budget has to be node-wide, counted in
/// pinned *cells* rather than sockets, because one socket is enough to pin.
pub fn may_pin_outbound(pinned_cells: usize, resident_high: Option<usize>) -> bool {
    resident_high.is_none_or(|high| {
        pinned_cells < high.saturating_mul(MAX_OUTBOUND_PIN_PERCENT) / 100
    })
}

#[cfg(test)]
mod outbound_pin_tests {
    use super::MAX_OUTBOUND_PIN_PERCENT;
    use super::may_pin_outbound;
    use super::{CellState, PressureBudget, plan_candidates};

    #[test]
    fn pinning_stops_at_the_share_of_the_ceiling() {
        assert!(may_pin_outbound(0, Some(100)));
        assert!(may_pin_outbound(49, Some(100)));
        assert!(!may_pin_outbound(50, Some(100)));
        assert!(!may_pin_outbound(5_000, Some(100)));
    }

    /// No residency ceiling means no eviction pressure to protect.
    #[test]
    fn an_uncapped_node_never_refuses() {
        assert!(may_pin_outbound(1_000_000, None));
    }

    /// The reason the budget exists: once every resident cell is pinned, a
    /// pressure sweep that wants to evict finds nothing it may nominate, so
    /// residency can never fall on its own.
    #[test]
    fn a_fully_pinned_node_can_evict_nothing() {
        let cells: Vec<CellState> = (0..8)
            .map(|index| CellState {
                scope: format!("pinned-{index}"),
                idle_s: 10_000,
                has_regular_websocket: true,
                websocket_count: 0,
                epoch: 1,
            })
            .collect();
        let mut budget = Some(PressureBudget::new(8, 4, 4));
        let plan = plan_candidates(&cells, 60, false, false, &mut budget);
        assert!(
            plan.pressure_candidates.is_empty(),
            "a pinned cell must never be nominated"
        );
        assert!(
            budget.as_ref().is_some_and(|b| b.may_evict()),
            "the budget still wants evictions it can never get"
        );
        // Which is exactly the state `may_pin_outbound` exists to keep the
        // node out of: at the ceiling, further pinning is refused.
        assert!(!may_pin_outbound(8, Some(8 * 100 / MAX_OUTBOUND_PIN_PERCENT)));
    }
}
