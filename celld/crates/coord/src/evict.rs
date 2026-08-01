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

    // The convergence property, over the real `PressureConfig` + `PressureBudget`
    // decisions: a fleet under pressure with a pinned (unevictable) oldest cell
    // sheds to EXACTLY the low watermark and never dips below it. The pre-fix
    // accounting settled one below the floor (the "honor low watermark" bug).
    #[test]
    fn the_controller_converges_to_the_low_watermark_never_below() {
        use crate::pressure::Load;
        use crate::pressure::PressureConfig;
        let cfg = PressureConfig {
            resident_high: Some(30),
            resident_low: 27,
            rss_high_bytes: None,
            cpu_high_x100: None,
        };
        // 30 cells; idle age descending, the oldest one alarm-pinned.
        let mut cells: Vec<(u64, bool)> =
            (0..30u64).map(|i| (30 - i, i == 0)).collect();
        let mut shedding = false;
        for _ in 0..10 {
            let resident = cells.len();
            let load = Load { resident_cells: resident, rss_bytes: 0, cpu_percent_x100: 0 };
            let Some(reason) = cfg.shedding_trigger(load, shedding) else {
                break; // relieved — stable
            };
            shedding = true;
            let target = cfg.release_target(resident, reason);
            let mut budget = PressureBudget::new(resident, target, 1);
            cells.sort_by_key(|c| std::cmp::Reverse(c.0)); // oldest first
            // Phase 1: nominate candidates up to the reserve.
            let mut nominated = Vec::new();
            for i in 0..cells.len() {
                if !budget.may_nominate() {
                    break;
                }
                budget.nominate();
                nominated.push(i);
            }
            // Phase 2: evict nominated, non-pinned cells while the real cut lasts.
            let evicted: Vec<usize> = nominated
                .into_iter()
                .filter(|&i| {
                    let evict = !cells[i].1 && budget.may_evict();
                    if evict {
                        budget.commit();
                    }
                    evict
                })
                .collect();
            for i in evicted.into_iter().rev() {
                cells.remove(i); // descending indices: removal is stable
            }
            assert!(cells.len() >= cfg.resident_low, "overshot the floor");
        }
        assert_eq!(cells.len(), 27, "converged to exactly the low watermark");
    }
}
