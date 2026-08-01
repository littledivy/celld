//! Deterministic pressure-sweep schedules driving the shipping sans-IO
//! decisions. This is the release-lab low-watermark regression at the private
//! DST boundary: partial sweeps and failed candidates must converge to the
//! configured floor without crossing it.

use celld_coord::evict::{
    alarm_pin, decide_post_close, plan_candidates, replica_gate, AlarmPin, CellState, PostClose,
    PressureBudget, ReplicaGate,
};
use celld_coord::pressure::{Load, PressureConfig};
use std::collections::HashSet;

const NOW_MS: i64 = 100_000;
const ACCOUNTING_HIGH: usize = 100;
const ACCOUNTING_LOW: usize = 80;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bug {
    None,
    LoseLatchedReason,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n
    }
}

fn config(high: usize, low: usize) -> PressureConfig {
    PressureConfig {
        resident_high: Some(high),
        resident_low: low,
        rss_high_bytes: None,
        cpu_high_x100: None,
    }
}

struct SimCell {
    scope: String,
    idle_s: u64,
    has_regular_websocket: bool,
    websocket_count: usize,
    epoch: u64,
}

fn cells(alive: &[SimCell]) -> Vec<CellState> {
    alive
        .iter()
        .map(|cell| CellState {
            scope: cell.scope.clone(),
            idle_s: cell.idle_s,
            has_regular_websocket: cell.has_regular_websocket,
            websocket_count: cell.websocket_count,
            epoch: cell.epoch,
        })
        .collect()
}

/// Drive repeated production pressure decisions. Each sweep is allowed only a
/// small number of successful closes, forcing the controller through the
/// hysteresis band. Up to `reserve` earlier candidates fail at different real
/// gates, which exercises the distinction between nomination and commit.
fn run(seed: u64, bug: Bug) -> Result<(), String> {
    let mut rng = Rng(seed);
    let low = 16 + rng.below(105);
    let high = low + 1 + rng.below(40);
    let cfg = config(high, low);
    let initial = high + rng.below(41);
    let reserve = 1 + rng.below(8);
    // Keep some cells ineligible for pressure eviction, without making the
    // requested floor impossible to reach. Regular sockets always pin; live
    // hibernatable sockets pin only under release-policy pressure because the
    // host transport cannot move with ownership.
    let socket_bearing = 2 + rng.below((low - reserve).min(7));
    let pressure_release = rng.below(2) == 0;
    let mut alive: Vec<SimCell> = (0..initial)
        .map(|i| {
            let socket_bearing = i < socket_bearing;
            let regular = socket_bearing && i % 2 == 0;
            SimCell {
                scope: format!("cell-{i}"),
                idle_s: rng.below(121) as u64,
                has_regular_websocket: regular,
                websocket_count: usize::from(socket_bearing && !regular),
                epoch: 1 + rng.below(7) as u64,
            }
        })
        .collect();
    let mut shedding = false;

    for sweep in 0..256 {
        let resident = alive.len();
        let load = Load {
            resident_cells: resident,
            rss_bytes: 0,
            cpu_percent_x100: 0,
        };
        let Some(reason) = cfg.shedding_trigger(load, shedding) else {
            if resident == low {
                return Ok(());
            }
            return Err(format!(
                "seed {seed} sweep {sweep}: latch released at {resident}, expected {low}"
            ));
        };
        shedding = true;

        let reason = if bug == Bug::LoseLatchedReason && cfg.trigger(load).is_none() {
            "hysteresis"
        } else {
            reason
        };
        let target = cfg.release_target(resident, reason);
        let mut budget = Some(PressureBudget::new(resident, target, reserve));
        let plan = plan_candidates(&cells(&alive), 60, false, pressure_release, &mut budget);
        let mut budget = budget.unwrap();
        let failed = rng.below(reserve + 1);
        let close_limit = 1 + rng.below(8);
        let mut closed = 0;
        let mut attempted = 0;
        let mut removed = HashSet::new();

        for cell in &alive {
            if cell.has_regular_websocket || (pressure_release && cell.websocket_count > 0) {
                assert!(!plan.pressure_candidates.contains(&cell.scope));
            }
        }
        if sweep == 0 && !pressure_release {
            assert!(alive.iter().any(|cell| {
                cell.websocket_count > 0 && plan.pressure_candidates.contains(&cell.scope)
            }));
        }

        for (scope, checked_epoch) in &plan.replica_candidates {
            if !plan.pressure_candidates.contains(scope) || !budget.may_evict() {
                continue;
            }
            if attempted < failed {
                match attempted % 3 {
                    0 => assert_eq!(
                        replica_gate(*checked_epoch + 1, *checked_epoch, true),
                        ReplicaGate::StaleCheck
                    ),
                    1 => assert_eq!(
                        alarm_pin(NOW_MS + 60_000, NOW_MS, 30_000, false),
                        AlarmPin::Hold
                    ),
                    _ => assert_eq!(
                        decide_post_close(0, u64::MAX, true, false),
                        PostClose::Abort
                    ),
                }
                attempted += 1;
                continue;
            }
            if closed == close_limit {
                break;
            }
            attempted += 1;
            assert_eq!(
                replica_gate(*checked_epoch, *checked_epoch, true),
                ReplicaGate::Durable
            );
            assert_eq!(alarm_pin(-1, NOW_MS, 30_000, false), AlarmPin::Lift);
            assert_eq!(decide_post_close(0, u64::MAX, true, true), PostClose::Evict);
            removed.insert(scope.clone());
            budget.commit();
            closed += 1;
        }

        alive.retain(|cell| !removed.contains(&cell.scope));
        if alive.len() < low {
            return Err(format!(
                "seed {seed} sweep {sweep}: crossed pressure floor: {} < {low}",
                alive.len()
            ));
        }
        if closed == 0 {
            return Err(format!(
                "seed {seed} sweep {sweep}: pressure sweep made no progress at {}",
                alive.len()
            ));
        }
    }
    Err(format!("seed {seed}: did not converge from {initial}"))
}

#[test]
fn seeded_pressure_sweeps_converge_exactly_to_the_low_watermark() {
    for seed in 0..5_000 {
        if let Err(error) = run(seed, Bug::None) {
            panic!("{error}");
        }
    }
}

#[test]
fn lost_latched_reason_tooth_crosses_the_floor() {
    let caught = (0..5_000).any(|seed| run(seed, Bug::LoseLatchedReason).is_err());
    assert!(
        caught,
        "floor invariant did not catch the lost pressure reason"
    );
}

/// The second original defect: spending the real cut when a candidate is
/// nominated lets one permanently pinned oldest cell consume the last cut on
/// every pass. The shipping budget commits only after removal and converges;
/// the old accounting tooth stalls one above the floor.
fn run_nomination_accounting(spend_at_nomination: bool) -> usize {
    let mut alive: Vec<String> = (0..ACCOUNTING_HIGH).map(|i| format!("cell-{i}")).collect();
    for _ in 0..8 {
        let resident = alive.len();
        if resident == ACCOUNTING_LOW {
            break;
        }
        let mut budget = Some(PressureBudget::new(resident, ACCOUNTING_LOW, 1));
        let states: Vec<CellState> = alive
            .iter()
            .enumerate()
            .map(|(i, scope)| CellState {
                scope: scope.clone(),
                idle_s: (alive.len() - i) as u64,
                has_regular_websocket: false,
                websocket_count: 0,
                epoch: 7,
            })
            .collect();
        let plan = plan_candidates(&states, u64::MAX, false, false, &mut budget);
        let mut budget = budget.unwrap();
        let mut old_remaining = resident - ACCOUNTING_LOW;
        let mut removed = HashSet::new();
        for (scope, _) in plan.replica_candidates {
            if !plan.pressure_candidates.contains(&scope) {
                continue;
            }
            if spend_at_nomination {
                if old_remaining == 0 {
                    break;
                }
                old_remaining -= 1;
            } else if !budget.may_evict() {
                break;
            }
            if scope == "cell-0" {
                assert_eq!(
                    alarm_pin(NOW_MS + 60_000, NOW_MS, 30_000, false),
                    AlarmPin::Hold
                );
                continue;
            }
            removed.insert(scope);
            if !spend_at_nomination {
                budget.commit();
            }
        }
        alive.retain(|scope| !removed.contains(scope));
    }
    alive.len()
}

#[test]
fn removal_commit_converges_while_nomination_spend_tooth_stalls() {
    assert_eq!(run_nomination_accounting(false), ACCOUNTING_LOW);
    assert_eq!(run_nomination_accounting(true), ACCOUNTING_LOW + 1);
}
