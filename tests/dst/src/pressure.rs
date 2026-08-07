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

use crate::{begin, config, drive_to_publish, one, op};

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
            rss_high_bytes: Some(high as u64),
            cpu_high_x100: None,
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
        cpu_percent_x100: 0,
    }
}

/// A sample carrying real memory pressure: `resident_cells` cells resident and
/// `rss_bytes` of RSS. Crossing the configured RSS ceiling is what drives a
/// walk down.
fn rss_load(resident_cells: usize, rss_bytes: u64) -> Load {
    Load {
        resident_cells,
        rss_bytes,
        cpu_percent_x100: 0,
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

/// A node whose pressure ceiling sits below its hard cap, so the two limits
/// can be told apart.
fn ceiling_below_cap(max_resident: usize, high: usize, _low: usize) -> Config {
    Config {
        pressure: PressureConfig {
            rss_high_bytes: Some(high as u64),
            cpu_high_x100: None,
        },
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
            Effect::StartRuntime { op, .. } => Event::RuntimeStarted { op, result: Ok(()) },
            Effect::Publish { op, .. } => Event::Published { op, result: Ok(()) },
            Effect::EnsureDurable { op, .. } => Event::DurabilityChecked { op, result: Ok(()) },
            Effect::StopRuntime { op, .. } => Event::RuntimeStopped { op },
            _ => continue,
        };
        queue.extend(on_event(state, event));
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
    fn a_cut_that_does_not_move_rss_stops_the_walk_down() {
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
    /// Now residency is a pure cap and only RSS/CPU sheds, so a full-but-idle
    /// node with no resource pressure gives nothing back.
    #[test]
    fn a_node_filled_to_its_cap_does_not_pressure_shed_below_it() {
        let mut state = State::new("n1", shedding_config(4, 2));
        for (r, c) in [(1u64, "a"), (2, "b"), (3, "c"), (4, "d")] {
            resident_and_idle(&mut state, r, c);
        }
        assert_eq!(state.occupied(), 4, "filled to the cap by demand");
        // A residency-only sample at the cap: no RSS, no CPU pressure.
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
}
