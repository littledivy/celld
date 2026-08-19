//! Load shedding, end to end through the core.
//!
//! `pressure_units` next door proves the classifier: given a sample and a
//! latch, what does the policy say? This asks the question the classifier
//! cannot, because it is the wiring that decides whether any of it matters --
//! does a node that is told it is overloaded actually stop admitting work and
//! start giving cells back?
//!
//! celld answered yes, but the part with the behaviour lived in the executor:
//! the latch was an `AtomicBool` in the shell, the sample came off a Tokio
//! ticker, and shedding was a loop nobody could replay. The policy was
//! deterministic and the thing built on it was not. Here the sample arrives
//! as an ordinary event and every decision that follows is a transition, so a
//! sequence of samples is a test case.
//!
//! What celld had before this was a cell count and nothing else. A node
//! could be at four cells and out of memory and would keep admitting, because
//! the only question it knew how to ask was whether it had used its slots.

use celld_logic::pressure::{Load, PressureConfig};
use celld_logic::{on_event, Config, Effect, Event, Phase, State, Timer, WebSocketKind};

use crate::{begin, config, deadline_config, drive_to_publish, drive_to_publish_in, one, op};

/// A node with no watermarks at all that releases cells after `idle_ms`.
fn idle_config(max_resident: usize, idle_ms: u64) -> Config {
    Config {
        idle_evict_ms: Some(idle_ms),
        ..config(max_resident)
    }
}

/// A node whose ceiling is `high` cells and whose latch releases at `low`.
/// An RSS ceiling of `high` bytes (low watermark derived at 80%). `load(n)`
/// below sets `rss_bytes` too, so a sample of `high` cells crosses it.
fn shedding_config(high: usize, _low: usize) -> Config {
    Config {
        pressure: PressureConfig {
            high_bytes: Some(high as u64),
            rss_hard_bytes: None,
        },
        ..config(high)
    }
}

/// A residency-only sample: cells resident, no resource pressure. Residency is
/// a hard cap, not a shed trigger, so this never provokes a walk down.
fn load(resident_cells: usize) -> Load {
    Load {
        resident_cells,
        rss_bytes: 0,
        in_use_bytes: 0,
    }
}

/// A sample carrying real memory pressure: `resident_cells` cells resident and
/// `rss_bytes` of RSS, all of which is in use. Crossing the configured ceiling
/// is what drives a walk down. A node whose allocator holds pages nothing uses
/// is `retained_load` below.
fn rss_load(resident_cells: usize, rss_bytes: u64) -> Load {
    Load {
        resident_cells,
        rss_bytes,
        in_use_bytes: rss_bytes,
    }
}

/// A sample from a node whose allocator keeps freed pages: RSS says
/// `rss_bytes`, but only `in_use_bytes` of it is memory a cell holds.
fn retained_load(resident_cells: usize, rss_bytes: u64, in_use_bytes: u64) -> Load {
    Load {
        resident_cells,
        rss_bytes,
        in_use_bytes,
    }
}

/// Advance the core's remembered clock.
///
/// The core never reads a clock, it remembers what events told it, so a test
/// that cares about time has to hand it some. An operation deadline for an op
/// that does not exist expires nothing and carries the timestamp.
fn tick(state: &mut State, now_mono_ms: u64) {
    on_event(
        state,
        Event::TimerFired {
            timer: Timer::OperationDeadline { op: u64::MAX },
            now_ms: 1_000 + now_mono_ms,
            now_mono_ms,
        },
    );
}

/// Bring `cell` to resident and report the request as finished, so it is idle
/// and therefore eligible to be shed.
fn resident_and_idle(state: &mut State, request: u64, cell: &str) {
    let publish = drive_to_publish(state, request, cell);
    on_event(
        state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(state, Event::ActivityFinished { request });
}

/// The same, with the cell placed in a named isolate, the way the shell
/// reports placement once it has given the cell a realm.
fn resident_in_isolate(state: &mut State, request: u64, cell: &str, isolate: usize) {
    let publish = drive_to_publish_in(state, request, cell, Some(isolate));
    on_event(
        state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(state, Event::ActivityFinished { request });
}

/// A node whose pressure ceiling sits below its hard cap, so the two limits
/// can be told apart.
fn ceiling_below_cap(max_resident: usize, high: usize, _low: usize) -> Config {
    Config {
        pressure: PressureConfig {
            high_bytes: Some(high as u64),
            rss_hard_bytes: None,
        },
        ..config(max_resident)
    }
}

/// The shape every node actually runs, built the way a node builds it.
///
/// The watermarks come from `PressureConfig::from_limits` and not from a
/// hand-written pair, because a hand-written pair drifts. An earlier version of
/// this helper encoded "the cap is at least 125% of the ceiling", which is the
/// rule that put the cap at 100% of the machine and had to be removed -- so
/// every case below was exercising a geometry the shipped code cannot produce.
///
/// `high` names the ceiling wanted; the machine is sized so the default rule
/// lands there, which also gives the real spacing between the two watermarks.
fn production_shape(max_resident: usize, high: u64) -> Config {
    let machine = high / 4 * 5;
    let pressure = PressureConfig::from_limits(Some(machine), None);
    assert_eq!(
        pressure.high_bytes,
        Some(high),
        "the machine sizes the ceiling"
    );
    Config {
        pressure,
        ..config(max_resident)
    }
}

/// Answer every effect the way a healthy executor would, until the core has
/// nothing outstanding. An eviction only vacates once its durability proof
/// and runtime stop come back, so a test about shedding rate has to carry
/// them through rather than count the effects it asked for.
fn settle(state: &mut State, effects: Vec<Effect>) {
    let mut queue = effects;
    for _ in 0..10_000 {
        let Some(effect) = queue.pop() else { return };
        let event = match effect {
            Effect::ReadOwner { op, .. } => Event::OwnerRead {
                op,
                now_ms: 0,
                result: Ok(None),
            },
            Effect::CasOwner { op, .. } => Event::OwnerCasCompleted {
                op,
                result: Ok(celld_logic::CasOutcome::Applied),
            },
            Effect::Restore { op, .. } => Event::RestoreCompleted {
                op,
                result: Ok(celld_logic::RestoreOutcome {
                    restored: false,
                    alarm: None,
                }),
            },
            Effect::StartRuntime { op, .. } => Event::RuntimeStarted {
                op,
                isolate: None,
                result: Ok(()),
            },
            Effect::Publish { op, .. } => Event::Published { op, result: Ok(()) },
            Effect::EnsureDurable { op, .. } => Event::DurabilityChecked { op, result: Ok(()) },
            Effect::StopRuntime { op, .. } => Event::RuntimeStopped { op },
            _ => continue,
        };
        queue.extend(on_event(state, event));
    }
    panic!("effects never quiesced");
}

/// The one effect that is not a timer. A node with a deadline configured arms
/// one alongside every activation effect, so `one` cannot be used there.
fn only_work(effects: Vec<Effect>, armed: &mut Vec<(u64, Timer)>) -> Effect {
    arm(armed, &effects);
    let mut work: Vec<Effect> = effects
        .into_iter()
        .filter(|effect| !matches!(effect, Effect::ScheduleTimer { .. }))
        .collect();
    assert_eq!(work.len(), 1, "expected exactly one non-timer effect");
    work.pop().expect("checked length")
}

/// Bring `cell` to resident and idle on a node that arms deadlines.
fn resident_and_idle_timed(
    state: &mut State,
    request: u64,
    cell: &str,
    armed: &mut Vec<(u64, Timer)>,
) {
    let resolve = only_work(
        on_event(
            state,
            Event::Request {
                request,
                cell: cell.into(),
            },
        ),
        armed,
    );
    let acquire = only_work(
        on_event(
            state,
            Event::OwnerRead {
                op: op(&resolve),
                now_ms: 0,
                result: Ok(None),
            },
        ),
        armed,
    );
    let restore = only_work(
        on_event(
            state,
            Event::OwnerCasCompleted {
                op: op(&acquire),
                result: Ok(celld_logic::CasOutcome::Applied),
            },
        ),
        armed,
    );
    let start = only_work(
        on_event(
            state,
            Event::RestoreCompleted {
                op: op(&restore),
                result: Ok(celld_logic::RestoreOutcome {
                    restored: false,
                    alarm: None,
                }),
            },
        ),
        armed,
    );
    let publish = only_work(
        on_event(
            state,
            Event::RuntimeStarted {
                op: op(&start),
                isolate: None,
                result: Ok(()),
            },
        ),
        armed,
    );
    on_event(
        state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(state, Event::ActivityFinished { request });
}

/// Collect the timers an effect list asks for, the way a shell arms them.
fn arm(armed: &mut Vec<(u64, Timer)>, effects: &[Effect]) {
    for effect in effects {
        if let Effect::ScheduleTimer { timer, at_mono_ms } = effect {
            armed.push((*at_mono_ms, timer.clone()));
        }
    }
}

/// `settle`, keeping the timers the settling itself schedules.
fn settle_arming(state: &mut State, effects: Vec<Effect>, armed: &mut Vec<(u64, Timer)>) {
    let mut queue = effects;
    for _ in 0..10_000 {
        let Some(effect) = queue.pop() else { return };
        let event = match effect {
            Effect::ReadOwner { op, .. } => Event::OwnerRead {
                op,
                now_ms: 0,
                result: Ok(None),
            },
            Effect::CasOwner { op, .. } => Event::OwnerCasCompleted {
                op,
                result: Ok(celld_logic::CasOutcome::Applied),
            },
            Effect::Restore { op, .. } => Event::RestoreCompleted {
                op,
                result: Ok(celld_logic::RestoreOutcome {
                    restored: false,
                    alarm: None,
                }),
            },
            Effect::StartRuntime { op, .. } => Event::RuntimeStarted {
                op,
                isolate: None,
                result: Ok(()),
            },
            Effect::Publish { op, .. } => Event::Published { op, result: Ok(()) },
            Effect::EnsureDurable { op, .. } => Event::DurabilityChecked { op, result: Ok(()) },
            Effect::StopRuntime { op, .. } => Event::RuntimeStopped { op },
            _ => continue,
        };
        let next = on_event(state, event);
        arm(armed, &next);
        queue.extend(next);
    }
    panic!("effects never quiesced");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The baseline. A sample below every watermark asks for nothing, so the
    /// tests below fail for the reason under test rather than because any
    /// sample at all provokes an eviction.
    #[test]
    fn a_quiet_sample_sheds_nothing() {
        let mut state = State::new("n1", shedding_config(4, 2));
        resident_and_idle(&mut state, 1, "a");
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: load(1),
                now_mono_ms: 0,
            },
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "an unloaded node must not evict: {effects:?}"
        );
        assert!(matches!(state.phase("a"), Some(Phase::Resident { .. })));
    }

    /// A node at its ceiling gives a cell back without being asked. This is
    /// the capability celld did not have: shedding here is driven by measured
    /// load, not by another request wanting the slot, so a node that is out of
    /// memory with no queue still recovers.
    #[test]
    fn a_node_at_its_ceiling_sheds_without_being_asked() {
        let mut state = State::new("n1", shedding_config(2, 1));
        resident_and_idle(&mut state, 1, "a");
        resident_and_idle(&mut state, 2, "b");
        assert!(state.waiting().is_empty(), "nothing is queued for capacity");

        // RSS over the ceiling, sized from what is actually resident so the
        // walk down knows when to stop.
        let sample = rss_load(state.occupied(), 2);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 0,
            },
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "a node over its RSS ceiling must start giving a cell back: \
             {effects:?}"
        );
    }

    /// An unsatisfiable ceiling must not empty the node. Evicting only
    /// helps if it returns memory: when a completed cut leaves the next
    /// sample's RSS flat, another cut is futile, and repeating it walks the
    /// working set to zero while admission stays closed -- the ee447fd
    /// pathology, RSS-flavored, observed live as 1,000 residents spiraling
    /// to 48 under a ceiling below the process's memory floor. The latch
    /// holds (the node genuinely is over its ceiling) but the walk down
    /// stops until a sample moves; a rising sample re-arms it.
    #[test]
    fn a_cut_that_does_not_move_the_sample_stops_the_walk_down() {
        let mut state = State::new("n1", shedding_config(1_000, 800));
        for (request, cell) in [(1_u64, "a"), (2, "b"), (3, "c"), (4, "d"), (5, "e")] {
            resident_and_idle(&mut state, request, cell);
        }
        // Far over the ceiling: the first cut is legitimate.
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: rss_load(5, 2_000),
                now_mono_ms: 0,
            },
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "the first over-ceiling sample must start a cut: {effects:?}"
        );
        settle(&mut state, effects);
        let after_first_cut = state.occupied();
        assert!(after_first_cut < 5, "the first cut must vacate something");

        // The cut completed and RSS did not move: another cut is futile.
        for _ in 0..3 {
            let occupied = state.occupied();
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: rss_load(occupied, 2_000),
                    now_mono_ms: 0,
                },
            );
            assert!(
                !effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
                "a flat sample after a completed cut must not evict again:                  {effects:?}"
            );
            settle(&mut state, effects);
        }
        assert_eq!(
            state.occupied(),
            after_first_cut,
            "an unsatisfiable ceiling must hold residency, not empty it"
        );
        assert!(
            state.shedding(),
            "the node is still genuinely over its ceiling"
        );

        // The picture changed -- RSS rose -- so the walk down re-arms.
        let occupied = state.occupied();
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: rss_load(occupied, 3_000),
                now_mono_ms: 0,
            },
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "a moving sample must resume the walk down: {effects:?}"
        );
        settle(&mut state, effects);
        state.validate().unwrap();
    }

    /// A node that gave back its working set must admit again, whatever RSS
    /// says.
    ///
    /// jemalloc keeps freed pages rather than returning them to the operating
    /// system. A five-node fleet shed 98% of its cells and RSS fell only 10%,
    /// so every node stayed over the resume line and refused every cell for
    /// the twelve minutes the run was watched. Nothing recovered it but a
    /// restart, which dropped RSS from 5,390 MB to 31 MB with the same data in
    /// the bucket. The gate read a number the allocator controls.
    ///
    /// The rule this proves: pressure is the memory a cell holds. Shedding
    /// cannot return anything else, so nothing else may keep admission closed.
    #[test]
    fn a_node_whose_allocator_keeps_freed_pages_admits_again() {
        // Ceiling 1,000, so the resume line is 800.
        let mut state = State::new("n1", ceiling_below_cap(100, 1_000, 800));
        for i in 0..10 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }

        // Over the ceiling with every byte genuinely in use: the node latches
        // and starts giving cells back.
        let crossing = retained_load(state.occupied(), 1_200, 1_200);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: crossing,
                now_mono_ms: 0,
            },
        );
        settle(&mut state, effects);
        assert!(state.shedding(), "the node must latch on a real crossing");

        // A request for a new cell arrives and queues behind the latch.
        let resolve = begin(&mut state, 100, "queued");
        let queued = on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&resolve),
                now_ms: 0,
                result: Ok(None),
            },
        );
        settle(&mut state, queued);
        assert_eq!(
            state.waiting(),
            vec!["queued"],
            "the request waits while the node is latched"
        );

        // The cells are gone and the memory they held is free, but the
        // allocator keeps the pages, so RSS stays where it was.
        let retained = retained_load(state.occupied(), 1_150, 100);
        let relieved = on_event(
            &mut state,
            Event::LoadSampled {
                load: retained,
                now_mono_ms: 1_000,
            },
        );
        assert!(
            !state.shedding(),
            "WEDGE: the node holds 100 bytes of cells and still refuses work, \
             because RSS reports pages the allocator kept"
        );
        assert!(
            relieved
                .iter()
                .any(|effect| matches!(effect, Effect::CasOwner { .. })),
            "relief must hand the capacity to whoever was waiting: {relieved:?}"
        );
        settle(&mut state, relieved);
        state.validate().unwrap();
    }

    /// And the other direction still holds: allocator retention does not hide
    /// a node that really is full. A sample whose in-use bytes cross the
    /// ceiling sheds, however small the gap to RSS.
    #[test]
    fn retention_accounting_does_not_hide_a_real_crossing() {
        let mut state = State::new("n1", ceiling_below_cap(100, 1_000, 800));
        for i in 0..10 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }
        // Most of a large RSS is allocator retention; the rest is still over
        // the ceiling on its own.
        let crossing = retained_load(state.occupied(), 4_000, 1_100);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: crossing,
                now_mono_ms: 0,
            },
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "in-use bytes over the ceiling must still shed: {effects:?}"
        );
    }

    /// The production shape recovers, and that is what nothing tested before.
    ///
    /// Every `State` case here configured the absolute cap as `None`, so the
    /// two ceilings were never exercised together — which is exactly the shape
    /// every node runs. With one shared latch, an ordinary crossing armed the
    /// cap's low watermark, that watermark reads the resident set size, and a
    /// node that had given its cells back stayed closed on allocator retention.
    /// #36 again, at a different number.
    #[test]
    fn a_node_with_both_ceilings_recovers_when_the_allocator_retains() {
        // Ceiling 1,000, so the cap is 1,250 and its low watermark is 1,000.
        // An ordinary crossing therefore sits above the cap's low watermark,
        // which is the overlap that produced the wedge.
        let mut state = State::new("n1", production_shape(100, 1_000));
        for i in 0..10 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }

        // A real crossing: every byte is in use.
        let crossing = retained_load(state.occupied(), 1_100, 1_100);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: crossing,
                now_mono_ms: 0,
            },
        );
        settle(&mut state, effects);
        assert_eq!(
            state.shed_reason(),
            Some("memory"),
            "an ordinary crossing must not report the absolute cap"
        );

        // A request arrives and queues behind the latch.
        let resolve = begin(&mut state, 100, "queued");
        let queued = on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&resolve),
                now_ms: 0,
                result: Ok(None),
            },
        );
        settle(&mut state, queued);
        assert_eq!(state.waiting(), vec!["queued"]);

        // The cells are gone. The allocator keeps the pages, so the resident
        // set size stays above the cap's low watermark of 1,000.
        let retained = retained_load(state.occupied(), 1_050, 80);
        let relieved = on_event(
            &mut state,
            Event::LoadSampled {
                load: retained,
                now_mono_ms: 1_000,
            },
        );
        assert!(
            !state.shedding(),
            "WEDGE: the absolute cap's low watermark held the node on \
             retention that no cell owns"
        );
        assert!(
            relieved
                .iter()
                .any(|effect| matches!(effect, Effect::CasOwner { .. })),
            "relief must admit the waiter: {relieved:?}"
        );
        settle(&mut state, relieved);
        state.validate().unwrap();
    }

    /// A node latched on the absolute cap must not drain its working set.
    ///
    /// The walk down stops when a completed cut leaves the sample flat. That
    /// check has to read whichever number produced the reason: under the cap
    /// the in-use figure is small and moves freely, so comparing it finds every
    /// sample "not flat", re-arms the cut, and empties the node against a
    /// condition eviction cannot relieve.
    #[test]
    fn a_node_latched_on_the_absolute_cap_keeps_its_working_set() {
        let mut state = State::new("n1", production_shape(100, 1_000));
        for i in 0..20 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }

        // Over the cap (1,250) with almost nothing in use: retention the node
        // cannot give back.
        let crossing = retained_load(state.occupied(), 1_300, 60);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: crossing,
                now_mono_ms: 0,
            },
        );
        settle(&mut state, effects);
        assert_eq!(state.shed_reason(), Some("rss-hard"));
        let after_first_cut = state.occupied();

        // The resident set size does not move, because eviction cannot move
        // it. The in-use figure wanders, which must not re-arm the walk down.
        for round in 1..6u64 {
            let occupied = state.occupied();
            let sample = retained_load(occupied, 1_300, 40 + round * 7);
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: sample,
                    now_mono_ms: round * 1_000,
                },
            );
            settle(&mut state, effects);
        }
        assert_eq!(
            state.occupied(),
            after_first_cut,
            "the node drained its working set against a cap that eviction \
             cannot relieve; it held {} of 20 cells",
            state.occupied()
        );
    }

    /// A node over BOTH limits keeps shedding, because eviction relieves one
    /// of them.
    ///
    /// The reason names the cap, because it is the more serious crossing. The
    /// walk down must still work against the ordinary ceiling: eviction moves
    /// the in-use figure and may never move the resident set size at all, so
    /// reading the cap's number here stops the walk down exactly when the node
    /// most needs it. A first version made one cut and then held, with the
    /// in-use figure well above its ceiling and admission closed.
    ///
    /// The resident set size is pinned at 1,300 for the whole run, which is
    /// what allocator retention does. The in-use figure tracks the cells, which
    /// is what the fleet measured.
    #[test]
    fn a_node_over_both_limits_keeps_walking_down() {
        let mut state = State::new("n1", production_shape(100, 1_000));
        for i in 0..20 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }
        // The cells are the memory, as they are on the fleet: 10,000 cells
        // held 5,570 MB over a 25 MB floor. 20 cells is 1,200, over the
        // ceiling of 1,000.
        let in_use = |cells: usize| cells as u64 * 60;

        for round in 0..8u64 {
            let occupied = state.occupied();
            let sample = retained_load(occupied, 1_300, in_use(occupied));
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: sample,
                    now_mono_ms: round * 1_000,
                },
            );
            settle(&mut state, effects);
        }
        assert_eq!(
            state.shed_reason(),
            Some("rss-hard"),
            "the cap is the more serious crossing and stays the reported reason"
        );
        assert!(
            state.occupied() <= 14,
            "the node stopped at {} of 20 cells: the walk down read the cap's \
             pinned number instead of the one its own evictions move",
            state.occupied()
        );
    }

    /// A change of reason discards the old walk-down baseline.
    ///
    /// The baseline is one number and the walk down reads two, depending on
    /// which limit is latched. On this fleet the two sit within 2% of each
    /// other, so comparing across a reason change finds them "flat" by
    /// coincidence and suppresses every further cut -- a node crossing the
    /// absolute cap then takes no action at all.
    #[test]
    fn a_change_of_reason_does_not_carry_the_old_baseline() {
        let mut state = State::new("n1", production_shape(100, 1_000));
        for i in 0..20 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }

        // The real geometry from `from_limits` on a machine of 1,250: ceiling
        // 1,000, cap 1,140, and the cap's own low watermark at 912.
        //
        // Cross the ordinary ceiling first, staying under the cap: the baseline
        // is an in-use figure of 1,100.
        let first = retained_load(state.occupied(), 1_130, 1_100);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: first,
                now_mono_ms: 0,
            },
        );
        settle(&mut state, effects);
        assert_eq!(state.shed_reason(), Some("memory"));
        let after_first = state.occupied();
        assert!(after_first < 20, "the first crossing must cut");

        // Now the in-use figure falls under the ordinary low watermark of 800,
        // so that latch releases and only the cap holds the node. The walk down
        // therefore switches to the resident set size -- and 1,145 is within 5%
        // of the stale in-use baseline of 1,100, so a carried baseline reads as
        // flat and stops the walk down on a coincidence.
        let second = retained_load(state.occupied(), 1_145, 700);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: second,
                now_mono_ms: 1_000,
            },
        );
        settle(&mut state, effects);
        eprintln!(
            "DBG after second: reason={:?} occupied={}",
            state.shed_reason(),
            state.occupied()
        );
        assert_eq!(state.shed_reason(), Some("rss-hard"));
        assert!(
            state.occupied() < after_first,
            "the node crossed the absolute cap and cut nothing: it held {} cells, \
             because a stale baseline from the other measurement read as flat",
            state.occupied()
        );
    }

    /// A node that can reach its resume line by shedding must not stop above it.
    ///
    /// This is issue #50, sans I/O. The walk down used to stop when a completed
    /// cut left the sample within a percentage of what the last cut measured,
    /// which exists so an unsatisfiable ceiling cannot drain the working set.
    /// But the cut is a proportion of the *cells*, and the sample includes
    /// memory the cells do not own. Once the fixed part dominates, a 10% cut
    /// moves the sample by less than the band, the stop fires, and the node
    /// holds above its own resume line with hundreds of evictable cells in
    /// hand -- refusing every request for a cell, for as long as it is left
    /// alone. `the_fixed_part_dominates` below is the same wedge at the ratio
    /// a narrower band moved it to; the stopping condition now projects what
    /// shedding can still buy instead of banding the last two samples.
    ///
    /// Measured on a laptop at a ceiling of 120 MB: 243 resident cells, in use
    /// 110 MB against a resume line of 96 MB, unchanged after two minutes with
    /// no load, and a fresh cell request unanswered. Measured on a five-node
    /// fleet at 1,500 MB: 204 resident, in use 1,388 MB against 1,200 MB,
    /// unchanged for nine hours.
    #[test]
    fn a_node_that_can_reach_its_resume_line_does_not_stop_above_it() {
        // The ceiling is 150 and the resume line is 120. Each cell is worth one
        // byte of the sample over a fixed 80 that no eviction can return, which
        // is the shape of a process whose base memory dwarfs a single cell.
        let mut state = State::new(
            "n1",
            Config {
                pressure: PressureConfig {
                    high_bytes: Some(150),
                    rss_hard_bytes: None,
                },
                ..config(200)
            },
        );
        for i in 0..100 {
            resident_and_idle(&mut state, i, &format!("c{i:03}"));
        }
        let in_use = |cells: usize| 80 + cells as u64;

        // Sample until the node either recovers or stops moving. Forty rounds
        // is far more than the eleven cuts a 10% walk down needs to reach 40
        // cells from 100.
        for round in 0..40u64 {
            let occupied = state.occupied();
            let sample = rss_load(occupied, in_use(occupied));
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: sample,
                    now_mono_ms: round * 1_000,
                },
            );
            settle(&mut state, effects);
            if !state.shedding() {
                break;
            }
        }

        assert!(
            !state.shedding(),
            "WEDGE: the node holds {} cells and {} of sample against a resume \
             line of 120, and it has stopped shedding. Every one of those cells \
             is idle and evictable, so the node can reach its resume line and \
             refuses to.",
            state.occupied(),
            in_use(state.occupied()),
        );
    }

    /// The geometry of a walk down. The cases below differ only in this and in
    /// what they assert, so the loop that drives them is `walk_down` and not a
    /// shape each case repeats.
    struct WalkDown {
        /// The pressure ceiling. The latch releases at the resume line the
        /// ceiling derives, which is 80% of it.
        ceiling: u64,
        /// How many idle cells the node holds before the first sample.
        cells: usize,
        /// The part of the sample no eviction returns.
        fixed: u64,
        /// What one cell holds.
        per_cell: u64,
        /// How late the evicted memory comes back. The sample gives back a
        /// `1/lag` share of what the evicted cells still owe it on each round,
        /// so a lag of 1 is the instantaneous return.
        lag: u64,
        /// How many samples to feed before the walk down is called stuck.
        rounds: u64,
    }

    /// What a walk down left behind.
    struct Walked {
        state: State,
        /// What the node holds at the end.
        held: usize,
        /// The sample that residency implies, for a failure message.
        sample: u64,
        /// Whether the latch released.
        released: bool,
        /// What the node held after its first round, which is the one cut a
        /// ceiling out of reach is allowed to buy.
        after_first_cut: usize,
        /// How many rounds fed a sample, stayed shedding, and vacated nothing.
        /// A round like that is the stopping condition firing, but only
        /// because of what these geometries are: the node holds cells, every
        /// one of them is idle, and `settle` carries each eviction through to
        /// its vacancy. A node with nothing to evict, a cell eviction refuses,
        /// or a durability proof that fails would each vacate nothing for a
        /// reason of its own, and this count would not tell them apart.
        stalled: usize,
    }

    /// Fill a node and walk it down against a sample of the given geometry.
    ///
    /// Every case here models a sample that follows residency, either at once
    /// or late. A real allocator returns pages on its own schedule, so `lag`
    /// carries how far the sample trails what the node actually holds. `lag` is
    /// a stress value and not a measurement. A node that yields little
    /// *permanently* is instead a fixed part above the line.
    fn walk_down(geometry: WalkDown) -> Walked {
        let WalkDown {
            ceiling,
            cells,
            fixed,
            per_cell,
            lag,
            rounds,
        } = geometry;
        let mut state = State::new(
            "n1",
            Config {
                pressure: PressureConfig {
                    high_bytes: Some(ceiling),
                    rss_hard_bytes: None,
                },
                ..config(300)
            },
        );
        for i in 0..cells {
            resident_and_idle(&mut state, i as u64, &format!("c{i:03}"));
        }

        // What the sample still counts as cell-owned, in cells. It starts
        // honest and then trails residency down.
        let mut reported = cells;
        let mut after_first_cut = None;
        let mut released = false;
        let mut stalled = 0;
        for round in 0..rounds {
            let occupied = state.occupied();
            // At least one cell a round, so a gap smaller than `lag` still
            // closes rather than rounding to a standstill.
            reported -= (reported - occupied).div_ceil(lag as usize);
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: rss_load(occupied, fixed + reported as u64 * per_cell),
                    now_mono_ms: round * 1_000,
                },
            );
            settle(&mut state, effects);
            after_first_cut.get_or_insert_with(|| state.occupied());
            if !state.shedding() {
                released = true;
                break;
            }
            // `settle` carries every eviction through to its vacancy, so a
            // round that still holds what it started with started no cut.
            if state.occupied() == occupied {
                stalled += 1;
            }
        }

        let held = state.occupied();
        Walked {
            state,
            held,
            sample: fixed + held as u64 * per_cell,
            released,
            after_first_cut: after_first_cut.expect("a walk down feeds a sample"),
            stalled,
        }
    }

    /// The same wedge, at the ratio a narrower band moves it to.
    ///
    /// The node holds much more fixed memory than one cell holds. A cut of 10%
    /// of the cells therefore moves the sample by much less than 1%, so a band
    /// of any width calls the cut futile. The 1% band stops at 73 cells; the 5%
    /// band stops at 225. The line is 800, and 37 cells clear it.
    #[test]
    fn a_node_reaches_its_resume_line_when_the_fixed_part_dominates() {
        let walked = walk_down(WalkDown {
            ceiling: 1_000,
            cells: 250,
            // 760 of fixed memory no eviction returns, plus one byte per cell.
            fixed: 760,
            per_cell: 1,
            lag: 1,
            rounds: 80,
        });

        assert!(
            walked.released,
            "WEDGE: the node holds {} cells and a sample of {} against a resume \
             line of 800, and it has stopped shedding. Every one of those cells \
             is idle and evictable, and 37 of them clear the line.",
            walked.held, walked.sample,
        );
        walked.state.validate().unwrap();
    }

    /// The same wedge at the boundary: a projection that lands *on* the line.
    ///
    /// The latch releases at the resume line, so a projection that lands on the
    /// line describes a node that releases and the walk down must continue. A
    /// strict comparison calls that line unreachable and holds the node one
    /// byte short of relief.
    ///
    /// The fixed part is exactly the line, so the node must shed every cell.
    #[test]
    fn a_node_walks_down_to_a_resume_line_its_projection_lands_exactly_on() {
        let walked = walk_down(WalkDown {
            ceiling: 1_000,
            cells: 250,
            fixed: 800,
            per_cell: 1,
            lag: 1,
            rounds: 80,
        });

        assert!(
            walked.released,
            "WEDGE: the node holds {} cells and a sample of {} against a resume \
             line of 800 that shedding lands exactly on, and it has stopped \
             shedding. Every one of those cells is idle and evictable.",
            walked.held, walked.sample,
        );
        walked.state.validate().unwrap();
    }

    /// The other half: a ceiling shedding cannot reach must not drain the node.
    ///
    /// The two guards next to this one feed a flat sample, which any rule calls
    /// futile. Here every cut returns real memory and the line is still out of
    /// reach, because the process floor sits above it. A rule that reads "the
    /// sample fell" as "keep going" drains the node: the 1% band took 250 cells
    /// down to 60.
    ///
    /// The sample only falls here, so this pins the quiet node. A sample that
    /// climbs past the re-arming band costs one more cut on each rise, which no
    /// case covers.
    #[test]
    fn an_unsatisfiable_ceiling_holds_its_cells_though_every_cut_returns_memory() {
        let walked = walk_down(WalkDown {
            ceiling: 500,
            cells: 250,
            // The floor is 600, above the ceiling of 500. No number of
            // evictions brings this node under its ceiling, let alone to its
            // resume line.
            fixed: 600,
            per_cell: 1,
            lag: 1,
            rounds: 80,
        });

        assert!(
            !walked.released,
            "the node is still genuinely over a ceiling it cannot clear"
        );
        assert_eq!(
            walked.held, walked.after_first_cut,
            "the node drained its working set against a ceiling eviction cannot \
             satisfy: it holds {} of the 250 cells it started with, and every \
             cut it spent them on returned real memory that never reached the \
             line",
            walked.held,
        );
        walked.state.validate().unwrap();
    }

    /// A line the node can reach is still reached when the memory comes back
    /// late.
    ///
    /// A sample that trails residency makes the yield read low, so the stop
    /// fires early and then repeatedly. The node must not stay stopped, and it
    /// does not, because a stop takes no fresh baseline. The sample keeps
    /// falling against the `cut_bytes` the last cut recorded, so the memory
    /// that comes back late accumulates against that one number until the
    /// projection reads the whole yield and the walk down takes its next cut.
    ///
    /// `stalled` counts those stops, and this case asserts them rather than
    /// assuming them. A geometry that never stops is the instantaneous case
    /// above wearing a lag, and it proves nothing about a late return that has
    /// to survive a stop.
    ///
    /// The line is 80_000 and 66 cells clear it.
    #[test]
    fn a_late_return_still_walks_the_node_down_to_a_line_it_can_reach() {
        let Walked {
            state,
            held,
            released,
            stalled,
            ..
        } = walk_down(WalkDown {
            ceiling: 100_000,
            cells: 200,
            fixed: 60_000,
            per_cell: 300,
            lag: 7,
            rounds: 2_000,
        });

        assert!(
            released,
            "WEDGE: the node holds {held} cells against a resume line of 80_000 \
             that 66 of them clear, and it has stopped shedding because its \
             memory came back later than the sample that measured the cut"
        );
        // The node re-decides on a yield that has not landed, so it takes
        // another cut and gives back more than it must. This is the cost of a
        // trailing sample, and the number to watch if the interval changes.
        assert!(
            held <= 66,
            "the node kept {held} cells, which is more than the 66 the line \
             allows -- the latch cannot have released"
        );
        assert!(
            stalled > 0,
            "the walk down never stopped, so this case is the instantaneous \
             one and covers no late return: the node reached its line in \
             cuts alone"
        );
        state.validate().unwrap();
    }

    /// A node with nothing resident, over a ceiling it cannot do anything
    /// about.
    ///
    /// The one node that reaches the `removed == 0` arm of the projection.
    /// Every other walk down arrives there with a cut that vacated at least
    /// one cell, because the projection is only consulted once residency is at
    /// or below the floor the cut set, and that floor sits below the residency
    /// the cut measured. A residency of zero is where the two meet, so the cut
    /// vacated nothing and the projection has a zero to divide by.
    ///
    /// The node holds no cell and its memory is all memory no cell owns, so
    /// nothing shedding does relieves it. What it must do is keep taking
    /// samples without faulting on one, which is the whole of what this case
    /// holds. The projection has to stay defined for the one node that gets
    /// there.
    ///
    /// Two things it does not hold, so that nobody reads them into it. It does
    /// not hold which answer that arm gives: the node has no cell whose fate
    /// the answer changes, so both answers leave the same node behind and only
    /// the panic tells the arm apart from its absence. And it does not hold
    /// that the node can still be relieved. Relief is folded from the sample
    /// before the walk down is consulted at all, so no stopping condition can
    /// strand a node against a falling sample, and `pressure_units` next door
    /// owns that.
    #[test]
    fn a_node_over_its_ceiling_with_nothing_resident_keeps_sampling() {
        let mut state = State::new(
            "n1",
            Config {
                pressure: PressureConfig {
                    high_bytes: Some(1_000),
                    rss_hard_bytes: None,
                },
                ..config(300)
            },
        );

        for round in 0..8u64 {
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: rss_load(0, 5_000),
                    now_mono_ms: round * 1_000,
                },
            );
            settle(&mut state, effects);
        }

        assert!(
            state.shedding(),
            "the node is over a ceiling that no eviction can bring it under, \
             so every sample above reached the walk down rather than relief"
        );
        state.validate().unwrap();
    }

    /// A ceiling shedding cannot reach still keeps its cells when the memory
    /// comes back late.
    ///
    /// The other half, against the same trailing sample. A late return makes
    /// each cut look smaller than it is, and a rule that reads "bought little"
    /// as "keep going" drains the node. The 1% band gives back 102 of 200 cells
    /// here. The fixed part stays above the line however late the memory lands.
    #[test]
    fn a_late_return_does_not_drain_a_node_under_an_unsatisfiable_ceiling() {
        let Walked {
            state,
            held,
            released,
            ..
        } = walk_down(WalkDown {
            ceiling: 100_000,
            cells: 200,
            // 102_000 of fixed memory, above the line of 80_000: no eviction
            // reaches it.
            fixed: 102_000,
            per_cell: 90,
            lag: 7,
            rounds: 2_000,
        });

        assert!(!released, "no eviction clears a floor above the ceiling");
        assert_eq!(
            held, 180,
            "the node drained its working set against a ceiling eviction cannot \
             satisfy: it holds {held} of 200 cells, where one cut and a stop \
             leaves 180"
        );
        state.validate().unwrap();
    }

    /// Admission and the hard cap are two different facts. A node holding the
    /// shedding latch refuses new residency even while it is under its hard
    /// cap, because the latch is the only thing entitled to say the node is
    /// overloaded -- and it says so from a measurement, not from a lost race.
    #[test]
    fn a_shedding_node_refuses_new_residency() {
        let mut state = State::new("n1", shedding_config(4, 2));
        resident_and_idle(&mut state, 1, "a");
        on_event(
            &mut state,
            Event::LoadSampled {
                load: rss_load(1, 4),
                now_mono_ms: 0,
            },
        );

        let resolve = begin(&mut state, 2, "b");
        let effects = on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&resolve),
                now_ms: 0,
                result: Ok(None),
            },
        );
        assert!(
            effects.is_empty(),
            "a shedding node must not begin another activation: {effects:?}"
        );
        assert_eq!(
            state.waiting(),
            vec!["b"],
            "the request waits for the node to recover instead"
        );
    }

    /// The latch is what stops the node chattering at its own boundary. One
    /// sample below the ceiling is not relief; only reaching the low watermark
    /// is. Without this a node evicts one cell, drops under the ceiling,
    /// admits, crosses again, and spends its life oscillating.
    #[test]
    fn dropping_below_the_ceiling_is_not_yet_relief() {
        let mut state = State::new("n1", shedding_config(10, 5));
        resident_and_idle(&mut state, 1, "a");
        on_event(
            &mut state,
            Event::LoadSampled {
                load: rss_load(1, 10),
                now_mono_ms: 0,
            },
        );

        // Inside the hysteresis band: under the high mark (10), above the low
        // one (80% = 8).
        on_event(
            &mut state,
            Event::LoadSampled {
                load: rss_load(1, 9),
                now_mono_ms: 0,
            },
        );
        let resolve = begin(&mut state, 2, "b");
        assert!(
            on_event(
                &mut state,
                Event::OwnerRead {
                    op: op(&resolve),
                    now_ms: 0,
                    result: Ok(None),
                },
            )
            .is_empty(),
            "still shedding inside the band, so still not admitting"
        );

        // At the low watermark the latch releases and the waiter proceeds.
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: rss_load(1, 7),
                now_mono_ms: 0,
            },
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::CasOwner { .. })),
            "relief must hand the capacity to whoever was waiting: {effects:?}"
        );
    }

    /// Shedding never takes a cell that is serving a request. The pin is the
    /// same one demand shedding uses; a node under memory pressure is exactly
    /// when a wrongly evicted in-flight request would be hardest to explain.
    #[test]
    fn a_cell_serving_a_request_is_never_the_victim() {
        let mut state = State::new("n1", shedding_config(2, 1));
        let publish = drive_to_publish(&mut state, 1, "a");
        one(on_event(
            &mut state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        ));
        // Request 1 is still active: no ActivityFinished. RSS is over the
        // ceiling, so the walk down runs -- and finds nothing safe to take.
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: rss_load(1, 2),
                now_mono_ms: 0,
            },
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "the only resident cell is busy, so there is nothing safe to \
             shed: {effects:?}"
        );
        assert!(matches!(state.phase("a"), Some(Phase::Resident { .. })));
    }

    /// Shedding stops when the node is relieved, not when it runs out of
    /// cells. Reaching the low watermark releases the latch, and the next
    /// sample takes nothing further even though a perfectly good candidate is
    /// still sitting there.
    ///
    /// Two cells, deliberately: with only one the node runs out of candidates
    /// after the first eviction and the test passes for the wrong reason.
    #[test]
    fn reaching_the_low_watermark_stops_shedding() {
        let mut state = State::new("n1", shedding_config(10, 5));
        for i in 0..10 {
            resident_and_idle(&mut state, i, &format!("c{i}"));
        }
        let sample = rss_load(state.occupied(), 10);
        let shed = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 0,
            },
        );
        assert!(
            shed.iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "the ceiling crossing sheds one: {shed:?}"
        );

        // Now report RSS back under the relief mark (80% of 10). Idle
        // candidates still exist -- the only thing that can stop another
        // eviction is relief itself.
        let relief = rss_load(state.occupied(), 7);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: relief,
                now_mono_ms: 0,
            },
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "a relieved node must stop shedding even though it still has \
             something it could take: {effects:?}"
        );
    }

    /// Eviction order is least-recently-used, not whatever the cell map hands
    /// back first. Before this the candidate was the alphabetically first
    /// eligible cell, so a node under sustained pressure would evict its
    /// busiest cell over and over -- restoring it, shedding it again -- while
    /// an idle cell further down the alphabet was never touched.
    #[test]
    fn the_least_recently_used_cell_is_the_one_that_goes() {
        // Two cells at a ceiling of two, coming down to one: exactly one of
        // them goes, so which one is the whole question.
        let mut state = State::new("n1", shedding_config(2, 1));
        resident_and_idle(&mut state, 1, "a");
        resident_and_idle(&mut state, 2, "b");

        // "a" sorts first but is the one still in use.
        tick(&mut state, 10_000);
        on_event(
            &mut state,
            Event::Request {
                request: 3,
                cell: "a".into(),
            },
        );
        on_event(&mut state, Event::ActivityFinished { request: 3 });

        let sample = rss_load(state.occupied(), 2);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 0,
            },
        );
        let evicted = effects.iter().find_map(|effect| match effect {
            Effect::EnsureDurable { cell, .. } => Some(cell.clone()),
            _ => None,
        });
        assert_eq!(
            evicted.as_deref(),
            Some("b"),
            "the idle cell must go, not the one that sorts first"
        );
    }

    /// A cell nobody has touched is given back, with no pressure anywhere and
    /// nothing waiting for the slot. Without this a quiet node holds every
    /// cell it ever served until it hits a watermark, paying to keep runtimes
    /// alive for traffic that stopped hours ago.
    #[test]
    fn a_cold_cell_is_released_without_any_pressure() {
        let mut state = State::new("n1", idle_config(10, 30_000));
        resident_and_idle(&mut state, 1, "a");

        let early = on_event(
            &mut state,
            Event::LoadSampled {
                load: load(1),
                now_mono_ms: 29_000,
            },
        );
        assert!(
            !early
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "not yet cold: {early:?}"
        );

        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: load(1),
                now_mono_ms: 31_000,
            },
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "past the idle window the cell must be released: {effects:?}"
        );
    }

    /// And a cell still being used is not, however long the node has been up.
    /// The clock that matters is time since the cell was last touched, not
    /// time since it was activated.
    #[test]
    fn a_busy_cell_is_never_released_for_being_old() {
        let mut state = State::new("n1", idle_config(10, 30_000));
        resident_and_idle(&mut state, 1, "a");
        tick(&mut state, 100_000);
        on_event(
            &mut state,
            Event::Request {
                request: 2,
                cell: "a".into(),
            },
        );
        on_event(&mut state, Event::ActivityFinished { request: 2 });

        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: load(1),
                now_mono_ms: 110_000,
            },
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "a cell used ten seconds ago is not cold: {effects:?}"
        );
    }

    /// A resource walk down never empties the node. Each sample cuts a fixed
    /// proportion of what is resident, so the floor sits just below the current
    /// working set, not at some low watermark the node has to fall all the way
    /// to. A pressure sample that coincides with a queued request therefore
    /// gives back a slice and stops -- it does not discard the working set to
    /// make room for one request, the cold-restore storm a ring workload
    /// reported as heavy timeouts while every hard limit was still respected.
    #[test]
    fn a_walk_down_never_empties_the_node() {
        let mut state = State::new("n1", ceiling_below_cap(100, 20, 5));
        for i in 0..20 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }
        assert_eq!(state.occupied(), 20, "at the ceiling, well under the cap");

        // The sampler has latched: this is the ordinary state under sustained
        // load, not a corner.
        let sample = rss_load(state.occupied(), 20);
        let latched = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 0,
            },
        );
        settle(&mut state, latched);
        assert!(state.shed_reason().is_some(), "the latch is hot");

        // A request for a new cell arrives and queues behind the latch.
        let resolve = begin(&mut state, 100, "queued");
        let queued = on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&resolve),
                now_ms: 0,
                result: Ok(None),
            },
        );
        settle(&mut state, queued);

        // release_target(20) = 18: one slice off the top, not a collapse.
        assert!(
            state.occupied() >= 18,
            "the walk down cut past its proportional floor and left {} of 20 \
             cells; a queued request must not cost the working set",
            state.occupied()
        );
    }

    /// Evictions run concurrently, up to the configured bound and no further.
    ///
    /// Each carries a durability proof, which on real storage is a round trip.
    /// Draining single file costs the number of cells times that latency, so a
    /// node shedding a large working set refuses admission for as long as it
    /// takes to walk down one at a time. The bound is what makes the drain
    /// finish in a time anyone can reason about, and it is a bound rather than
    /// "as many as possible" because a whole working set proving durability at
    /// once is a thundering herd at the bucket.
    #[test]
    fn evictions_run_concurrently_up_to_the_bound() {
        // Forty cells, so a single 10% cut (release_target(40) = 36) asks for
        // four evictions -- exactly the eviction bound -- and the bound,
        // not the floor, is what caps the proofs in flight.
        let mut state = State::new("n1", ceiling_below_cap(100, 40, 5));
        for i in 0..40 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }

        // Take the sample but answer nothing, so every eviction it starts is
        // still in flight and can be counted.
        let sample = rss_load(state.occupied(), 40);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 0,
            },
        );
        let in_flight = effects
            .iter()
            .filter(|effect| matches!(effect, Effect::EnsureDurable { .. }))
            .count();
        assert_eq!(
            in_flight, 4,
            "one sample should fill the eviction bound, got {in_flight} \
             proofs in flight"
        );
        assert!(
            state.validate().is_ok(),
            "the bound is a core invariant: {:?}",
            state.validate()
        );

        // And the drain still stops where it should.
        settle(&mut state, effects);
        assert_eq!(
            state.occupied(),
            36,
            "the walk down lands on its proportional floor, not past it"
        );
    }

    /// A node cannot be pinned out of existence by its own applications.
    ///
    /// An outbound WebSocket registers against the cell that opened it and
    /// pins that cell resident, which is right -- a live transport cannot move
    /// with ownership. What is not right is letting it pin without limit. A
    /// Worker that opens one socket per cell holds every cell on the node, so
    /// nothing is shed-eligible, pressure cannot drain, and every request for
    /// a new cell queues behind a node that will never have room again. That
    /// is a denial of service written in ordinary application code.
    ///
    /// celld capped it at half the ceiling for exactly this reason.
    #[test]
    fn outbound_sockets_cannot_pin_the_whole_node() {
        // Hard cap 8, so the outbound pin budget is half of it -- four.
        let mut state = State::new("n1", shedding_config(8, 2));
        for i in 0..8 {
            resident_and_idle(&mut state, i, &format!("c{i}"));
        }
        // Every cell opens an outbound socket of its own.
        let mut pinned = 0;
        for i in 0..8 {
            on_event(
                &mut state,
                Event::WebSocketOpened {
                    cell: format!("c{i}"),
                    websocket: 1_000 + i as u64,
                    kind: celld_logic::WebSocketKind::Outbound,
                },
            );
            if state.is_active(&format!("c{i}")) {
                pinned += 1;
            }
        }
        // Exactly the budget: half of a ceiling of eight. Fewer would mean an
        // outbound socket no longer holds its cell -- and a live transport
        // whose cell is evicted underneath it is simply dropped. More would
        // mean the node can be wedged with no shed candidate left.
        assert_eq!(
            pinned, 4,
            "{pinned} of 8 cells are held by outbound sockets against a budget \
             of 4"
        );

        // And the node can still give something back under pressure.
        let sample = rss_load(state.occupied(), 8);
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 0,
            },
        );
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "a node over its ceiling found nothing to shed: every cell is pinned"
        );
    }

    /// A cell that cannot be proved durable must not become a wall.
    ///
    /// The durability gate returns an unprovable cell to residency, which is
    /// right. What must not happen is the walk down picking that same cell
    /// every time: the fleet's watcher covers only part of its residents, so
    /// a node can hold hundreds of cells that will never prove durable, and a
    /// selection that keeps choosing the least recently used one would retry
    /// it forever while cells it could actually shed sit behind it.
    #[test]
    fn an_unprovable_cell_does_not_block_shedding_the_rest() {
        // Four unprovable cells sort ahead of everything else, which is what
        // the fleet produces: a cell the watcher never registered is also a
        // cell nobody touches, so it settles at the head of the eviction order
        // and stays there. Four is the eviction bound, so they can fill
        // every permit between them.
        let mut state = State::new("n1", ceiling_below_cap(100, 8, 1));
        for i in 0..4 {
            resident_and_idle(&mut state, i, &format!("a{i}"));
        }
        for i in 4..8 {
            resident_and_idle(&mut state, i, &format!("c{i}"));
        }

        let mut evicted = Vec::new();
        for round in 0..6 {
            let sample = rss_load(state.occupied(), 8);
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: sample,
                    now_mono_ms: round * 1_000,
                },
            );
            // Answer every proof for "a" with a failure, everything else
            // succeeds -- the shape of a node whose watcher missed one cell.
            let mut queue = effects;
            while let Some(effect) = queue.pop() {
                let event = match effect {
                    Effect::EnsureDurable { op, ref cell, .. } => {
                        if cell.starts_with("a") {
                            Event::DurabilityChecked {
                                op,
                                result: Err(celld_logic::Failure::Definite),
                            }
                        } else {
                            evicted.push(cell.clone());
                            Event::DurabilityChecked { op, result: Ok(()) }
                        }
                    }
                    Effect::StopRuntime { op, .. } => Event::RuntimeStopped { op },
                    _ => continue,
                };
                queue.extend(on_event(&mut state, event));
            }
        }
        assert!(
            !evicted.is_empty(),
            "six sampling rounds shed nothing: the unprovable cell is chosen \
             every time and the node can never come down"
        );
    }

    /// A near alarm holds a cell -- but never at the cost of the node.
    ///
    /// Hibernating a cell whose alarm fires in a moment pays a full wake to
    /// save a moment of residency, so an idle node keeps it. The window
    /// defaults to an hour, though, and on an alarm-driven workload that would
    /// hold most of the node: a saved activation is not worth an admission
    /// failure, so under pressure the node takes the wake.
    #[test]
    fn a_near_alarm_holds_a_cell_until_the_node_needs_the_room() {
        let mut state = State::new(
            "n1",
            Config {
                alarm_resident_ms: 60_000,
                ..ceiling_below_cap(100, 2, 1)
            },
        );
        resident_and_idle(&mut state, 1, "a");
        resident_and_idle(&mut state, 2, "b");
        // Both alarms fire well inside the window, and both are covered, so
        // only the window itself can hold them.
        for cell in ["a", "b"] {
            on_event(
                &mut state,
                Event::AlarmObserved {
                    cell: cell.into(),
                    at_ms: Some(31_000),
                    covered: true,
                    now_ms: 1_000,
                    now_mono_ms: 1_000,
                },
            );
        }

        // Idle: the node keeps them rather than paying two wakes.
        let quiet = on_event(&mut state, Event::Evict { cell: "a".into() });
        assert!(
            !quiet
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "an idle node should keep a cell whose alarm is about to fire: \
             {quiet:?}"
        );

        // Under pressure it takes the wake, because the alternative is a node
        // that cannot admit anything.
        let sample = rss_load(state.occupied(), 2);
        let pressed = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 2_000,
            },
        );
        assert!(
            pressed
                .iter()
                .any(|effect| matches!(effect, Effect::EnsureDurable { .. })),
            "a node over its ceiling must shed even a cell with a near alarm: \
             {pressed:?}"
        );
    }

    /// Regression for the fleet wedge: cells kept busy (an in-flight request)
    /// while the node is latched, whose requests then finish and whose
    /// hibernatable client sockets then close, must become sheddable. A
    /// hibernatable socket does not pin, so once the request is finished the
    /// cell is idle; the latched walk has to reach the low watermark. If it
    /// cannot, the node pins itself at its ceiling and refuses all new work
    /// until restart -- the observed fleet behaviour.
    #[test]
    fn cells_that_go_idle_under_pressure_still_shed() {
        let mut state = State::new("n1", shedding_config(3, 1));
        let cells = [("a", 1u64, 10u64), ("b", 2, 11), ("c", 3, 12)];
        // Three resident cells, each with an in-flight request (busy) and a
        // hibernatable client socket.
        for (cell, req, ws) in cells {
            let publish = drive_to_publish(&mut state, req, cell);
            on_event(
                &mut state,
                Event::Published {
                    op: op(&publish),
                    result: Ok(()),
                },
            );
            on_event(
                &mut state,
                Event::WebSocketOpened {
                    cell: cell.into(),
                    websocket: ws,
                    kind: WebSocketKind::Hibernatable,
                },
            );
        }
        assert_eq!(state.occupied(), 3);

        // Latch on RSS. The busy cells are active, so nothing sheds.
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: rss_load(3, 3),
                now_mono_ms: 0,
            },
        );
        settle(&mut state, effects);
        assert_eq!(state.occupied(), 3, "busy cells are not shed");

        // Each request finishes and its socket closes while the node is latched.
        for (cell, req, ws) in cells {
            on_event(&mut state, Event::ActivityFinished { request: req });
            let effects = on_event(
                &mut state,
                Event::WebSocketClosed {
                    cell: cell.into(),
                    websocket: ws,
                },
            );
            settle(&mut state, effects);
        }

        // The latched walk, sampled each second, must now drain the freed
        // cells. RSS tracks residency (each eviction returns memory), which
        // keeps the walk down armed: a sample that does NOT move after a cut
        // is the futility case, covered by
        // a_cut_that_does_not_move_rss_stops_the_walk_down.
        for t in 1..10u64 {
            let occ = state.occupied();
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: rss_load(occ, occ as u64 + 1),
                    now_mono_ms: t * 1_000,
                },
            );
            settle(&mut state, effects);
        }
        assert!(
            state.occupied() <= 1,
            "WEDGE: node stuck at {} cells with RSS still over the ceiling",
            state.occupied()
        );
    }

    /// The doc's invariant (placement-sheds-at-the-watermark): a node that has
    /// legitimately filled to its hard cap by demand must STOP there, not
    /// pressure-shed itself back below the line it just reached. Before the
    /// residency/RSS split the cap doubled as a shed watermark, so a full node
    /// dropped a live cell it then had to place again elsewhere: the churn the
    /// runtime test `concurrentCapacityHandoffsReserveBeforeActivation` forbids.
    /// Now residency is a pure cap and only RSS sheds, so a full-but-idle
    /// node with no resource pressure gives nothing back.
    #[test]
    fn a_node_filled_to_its_cap_does_not_pressure_shed_below_it() {
        let mut state = State::new("n1", shedding_config(4, 2));
        for (r, c) in [(1u64, "a"), (2, "b"), (3, "c"), (4, "d")] {
            resident_and_idle(&mut state, r, c);
        }
        assert_eq!(state.occupied(), 4, "filled to the cap by demand");
        // A residency-only sample at the cap: no RSS pressure.
        let effects = on_event(
            &mut state,
            Event::LoadSampled {
                load: load(4),
                now_mono_ms: 0,
            },
        );
        assert!(
            !effects
                .iter()
                .any(|e| matches!(e, Effect::EnsureDurable { .. })),
            "a node at its cap must not shed a resident it just admitted: {effects:?}"
        );
    }

    /// The walk down must empty isolates, not spread its cuts over them.
    ///
    /// The memory a cell holds is mostly its isolate's V8 heap, and an
    /// eviction returns that heap only when it takes the isolate's last cell.
    /// `place_cell` fills the emptiest isolate, so a growing node spreads its
    /// cells over many. If eviction then picks purely by recency, it takes one
    /// cell from here and one from there, and the survivors hold every heap
    /// open: on the lab fleet, 93 cells left of about 2,000 held 49 heaps
    /// where 3 would hold them, which is most of the 751 MB that node could
    /// not give back (#50).
    ///
    /// It is also why no band on the sample can work. A cut returns a cell
    /// record of about 26 KB, or a whole heap of about 13 MB when it empties
    /// one. That yield is bimodal, so a rule projecting the next cut from the
    /// last reads a number that does not describe it.
    #[test]
    fn shedding_empties_isolates_rather_than_scattering_its_cuts() {
        // Forty cells over ten isolates, four to each, the way placement
        // fills them. Recency runs against placement: the cells are touched
        // in an order that leaves one cell of each isolate looking freshest,
        // which is what a fleet where every room gets traffic produces.
        const ISOLATES: usize = 10;
        const PER_ISOLATE: usize = 4;
        const CELLS: usize = ISOLATES * PER_ISOLATE;

        // What the node holds: a fixed floor, a heap for every isolate that
        // still has a cell in it, and the cell records. The heap dominates by
        // orders of magnitude, which is the whole reason placement decides
        // whether a cut returns anything.
        const FIXED: u64 = 5;
        const PER_HEAP: u64 = 13;
        const PER_CELL: u64 = 1;
        let heaps = |s: &State| {
            s.resident_isolates()
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        };
        let sample =
            |s: &State| FIXED + heaps(s) as u64 * PER_HEAP + s.occupied() as u64 * PER_CELL;

        // The ceiling sits under what the node grew to, and the resume line is
        // reachable only by giving heaps back: at ten heaps the sample cannot
        // fall under it however many cell records go.
        let mut state = State::new(
            "n1",
            Config {
                max_resident: 200,
                pressure: PressureConfig {
                    high_bytes: Some(150),
                    rss_hard_bytes: None,
                },
                ..config(200)
            },
        );
        for i in 0..CELLS {
            resident_in_isolate(&mut state, i as u64, &format!("c{i:03}"), i % ISOLATES);
        }
        assert_eq!(state.occupied(), CELLS, "the working set is resident");
        assert_eq!(heaps(&state), ISOLATES, "spread over every heap");
        assert!(
            FIXED + ISOLATES as u64 * PER_HEAP > 120,
            "the case is only meaningful if the heaps alone hold the node over \
             its resume line",
        );

        let mut trace = Vec::new();
        for round in 0..80u64 {
            let in_use = sample(&state);
            let occupied = state.occupied();
            trace.push((round, occupied, heaps(&state), in_use));
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: rss_load(occupied, in_use),
                    now_mono_ms: round * 1_000,
                },
            );
            settle(&mut state, effects);
            if !state.shedding() {
                break;
            }
        }

        let live = state.occupied();
        assert!(
            !state.shedding(),
            "SCATTERED: the node holds {live} cells over {} of {ISOLATES} heaps \
             and is still latched at a sample of {}, against a resume line of \
             120. It gave up {} of {CELLS} cells to get there. Only the cut \
             that takes an isolate's last cell returns a heap, so a walk down \
             ordered by recency alone spends the working set and frees nothing. \
             (round, cells, heaps, sample): {:?}",
            heaps(&state),
            sample(&state),
            CELLS - live,
            &trace[trace.len().saturating_sub(6)..],
        );
        assert!(
            live > 0,
            "the node must reach its line by giving heaps back, not by \
             emptying itself: {trace:?}",
        );
    }

    /// A queue that holds memory closes the gate that would drain it.
    ///
    /// `has_capacity` refuses admission while the latch holds, and the latch
    /// holds until the sample falls under the resume line. That is safe while
    /// the cells hold the memory: the walk down gives cells back, the sample
    /// falls, and the node opens again. It is a deadlock as soon as the queued
    /// activations hold any part of it. Each refused request parks a cell,
    /// each parked cell costs memory, and that memory keeps the sample above
    /// the line that would admit it.
    ///
    /// Nothing else can break it, because a parked cell has no deadline.
    /// `watch_operations` arms `Timer::OperationDeadline` per emitted effect,
    /// and a parked cell has emitted none -- that is what parked means. So the
    /// only exit is `Event::Cancel`, which needs the client to hang up and the
    /// shell to notice. The lab fleet held 1,181 of them on every node for
    /// twelve minutes after the last client disconnected.
    ///
    /// This models the deadlock alone, with the queue as the only weight, so
    /// the case stays about the circle rather than about any one term in the
    /// sample. It is not the whole of #50 and the numbers here are not the
    /// fleet's: that node's 751 MB is mostly retained isolate heaps, which
    /// `shedding_the_working_set_gives_the_isolate_heaps_back` covers. The
    /// queue is worth its own case because an immortal queue is wrong on its
    /// own terms, and because it makes any other retention unrecoverable.
    ///
    /// The exit is a deadline on the queue: a parked activation expires the
    /// way every other stalled operation expires, and answers
    /// `CapacityExhausted`, which already tells the caller to re-resolve. The
    /// node then drops the queue's weight, falls under its line, and opens.
    #[test]
    fn a_node_does_not_wedge_behind_a_queue_that_holds_its_memory() {
        // The ceiling is 1,000 and the latch releases at 800. Residency is not
        // the limit under test, so the cap is far above what the node holds,
        // and one activation at a time keeps the rest of the demand parked.
        let mut state = State::new(
            "n1",
            Config {
                max_resident: 4_000,
                max_activations: 1,
                pressure: PressureConfig {
                    high_bytes: Some(1_000),
                    rss_hard_bytes: None,
                },
                ..deadline_config(4_000, DEADLINE_MS)
            },
        );

        // What the process holds before any cell exists, and what one resident
        // cell and one parked activation each add to the sample. A parked
        // activation costing anything at all is the whole point: on the fleet
        // it holds a request, a route, and the isolate work already done.
        const FIXED: u64 = 30;
        const PER_CELL: u64 = 1;
        const PER_PARKED: u64 = 1;
        const DEADLINE_MS: u64 = 15_000;

        let mut armed: Vec<(u64, Timer)> = Vec::new();
        for i in 0..200u64 {
            resident_and_idle_timed(&mut state, i, &format!("c{i:04}"), &mut armed);
        }
        assert_eq!(state.occupied(), 200, "the working set is resident");

        // The demand that outruns the node. Every one of these cells is cold,
        // so each request that is not admitted parks.
        for i in 0..900u64 {
            let queued = on_event(
                &mut state,
                Event::Request {
                    request: 10_000 + i,
                    cell: format!("q{i:04}"),
                },
            );
            arm(&mut armed, &queued);
        }
        let parked = |s: &State| (s.waiting().len() + s.activation_waiting().len()) as u64;
        assert!(
            parked(&state) > 0,
            "the demand must park behind the gate for this to be the case under test",
        );

        // The sample the node actually reads: its floor, its residents, and
        // the queue it is holding. Nothing else contributes.
        let sample = |s: &State| FIXED + s.occupied() as u64 * PER_CELL + parked(s) * PER_PARKED;

        // Every client has gone. No new request arrives from here on, so the
        // only way the queue can shrink is for the node to serve it, and the
        // only way the sample can fall is for the node to give something back.
        // The shell arms whatever the core schedules and fires it when it is
        // due, so the queue's own deadline has to be carried here too. A
        // sample every second, and the clock reaches the deadline on the way.
        let mut trace = Vec::new();
        for round in 0..200u64 {
            let now_mono_ms = round * 1_000;
            let in_use = sample(&state);
            let occupied = state.occupied();
            trace.push((round, occupied, parked(&state), in_use));
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: rss_load(occupied, in_use),
                    now_mono_ms,
                },
            );
            arm(&mut armed, &effects);
            settle_arming(&mut state, effects, &mut armed);

            let (due, pending): (Vec<_>, Vec<_>) = std::mem::take(&mut armed)
                .into_iter()
                .partition(|(at, _)| *at <= now_mono_ms);
            armed = pending;
            for (_, timer) in due {
                let fired = on_event(
                    &mut state,
                    Event::TimerFired {
                        timer,
                        now_ms: 1_000 + now_mono_ms,
                        now_mono_ms,
                    },
                );
                arm(&mut armed, &fired);
                settle_arming(&mut state, fired, &mut armed);
            }
            if !state.shedding() {
                break;
            }
        }

        let (_, cells, queued, in_use) = *trace.last().expect("at least one sample");
        assert!(
            !state.shedding(),
            "WEDGE: the node holds {cells} cells and {queued} parked activations, \
             for a sample of {in_use} against a resume line of 800. It sheds its \
             cells and stays latched, because the queue it refuses to admit is \
             what holds the memory. Admission is closed until the sample falls, \
             and the sample cannot fall while admission is closed. First and \
             last five samples (round, cells, parked, sample): {:?} ... {:?}",
            &trace[..5.min(trace.len())],
            &trace[trace.len().saturating_sub(5)..],
        );
    }
}
