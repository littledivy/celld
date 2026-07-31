//! Maintenance-sweep decisions, reified sans-IO. The sweep in `main.rs` is the
//! densest remaining cluster of imperative coordination — idle/pressure
//! eviction, the alarm-pin residency gate, owed-alarm retry, death detection.
//! Each is a pure predicate over scalars the executor samples; the executor
//! keeps the locks, the registry, and the interleaving. This module grows one
//! decision at a time as the sweep is lifted (wiki/designs/dst.md, roadmap #1).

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
/// a lost index can never strand an armed alarm. This is the gate the sim's
/// `no_fail_closed` tooth breaks.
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
    // Lifting here is exactly the `no_fail_closed` sabotage.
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
}
