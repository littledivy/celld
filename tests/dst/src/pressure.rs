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
use celld_logic::{on_event, Config, Effect, Event, Phase, State, Timer};

use crate::{begin, config, drive_to_publish, one, op};

/// A node with no watermarks at all that releases cells after `idle_ms`.
fn idle_config(max_resident: usize, idle_ms: u64) -> Config {
    Config {
        idle_evict_ms: Some(idle_ms),
        ..config(max_resident)
    }
}

/// A node whose ceiling is `high` cells and whose latch releases at `low`.
fn shedding_config(high: usize, low: usize) -> Config {
    Config {
        pressure: PressureConfig {
            resident_high: Some(high),
            resident_low: low,
            rss_high_bytes: None,
            cpu_high_x100: None,
        },
        ..config(high)
    }
}

fn load(resident_cells: usize) -> Load {
    Load {
        resident_cells,
        rss_bytes: 0,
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
fn ceiling_below_cap(max_resident: usize, high: usize, low: usize) -> Config {
    Config {
        pressure: PressureConfig {
            resident_high: Some(high),
            resident_low: low,
            rss_high_bytes: None,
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
                result: Ok(celld_logic::RestoreOutcome { restored: false, alarm: None }),
            },
            Effect::StartRuntime { op, .. } => Event::RuntimeStarted { op, result: Ok(()) },
            Effect::Publish { op, .. } => Event::Published { op, result: Ok(()) },
            Effect::EnsureDurable { op, .. } => {
                Event::DurabilityChecked { op, result: Ok(()) }
            }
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
        let effects = on_event(&mut state, Event::LoadSampled { load: load(1), now_mono_ms: 0 });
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

        // Sampled from what is actually resident, as the shell does. A load
        // the node does not have cannot drive a walk down that has to know
        // when to stop.
        let sample = load(state.occupied());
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
            "a node at its ceiling must start giving a cell back: {effects:?}"
        );
    }

    /// Admission and the ceiling are two different facts. A node holding the
    /// shedding latch refuses new residency even while it is under its hard
    /// cap, because the latch is the only thing entitled to say the node is
    /// overloaded -- and it says so from a measurement, not from a lost race.
    #[test]
    fn a_shedding_node_refuses_new_residency() {
        let mut state = State::new("n1", shedding_config(4, 2));
        resident_and_idle(&mut state, 1, "a");
        on_event(&mut state, Event::LoadSampled { load: load(4), now_mono_ms: 0 });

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
        on_event(&mut state, Event::LoadSampled { load: load(10), now_mono_ms: 0 });

        // Inside the hysteresis band: under the high mark, above the low one.
        on_event(&mut state, Event::LoadSampled { load: load(9), now_mono_ms: 0 });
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
        let effects = on_event(&mut state, Event::LoadSampled { load: load(5), now_mono_ms: 0 });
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
        // Request 1 is still active: no ActivityFinished.
        let effects = on_event(&mut state, Event::LoadSampled { load: load(2), now_mono_ms: 0 });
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
        let sample = load(state.occupied());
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

        // Now report the node as down to its target. One cell is still
        // resident and idle, so a candidate exists -- the only thing that can
        // stop another eviction is the target itself.
        let effects = on_event(&mut state, Event::LoadSampled { load: load(5), now_mono_ms: 0 });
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

        let sample = load(state.occupied());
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

    /// Shedding must stop at the low watermark. It must never empty the node.
    ///
    /// `pump_capacity` sheds one cell to make room whenever it cannot admit a
    /// waiter, which is right when the blocker is headroom and wrong when it
    /// is the shedding latch: the latch holds admission closed until residency
    /// reaches the low watermark, so the waiter can never be admitted and the
    /// loop's stopping condition is unreachable. Every completed eviction
    /// re-enters `pump_capacity` through `runtime_stopped` and starts another.
    /// One pressure sample that happens to coincide with a queued request
    /// therefore evicts the entire working set, and everything afterwards is a
    /// cold restore -- which is what a ring workload reports as heavy timeouts
    /// while every hard limit is still respected.
    #[test]
    fn shedding_stops_at_the_low_watermark_and_never_empties_the_node() {
        let mut state = State::new("n1", ceiling_below_cap(100, 20, 5));
        for i in 0..20 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }
        assert_eq!(state.occupied(), 20, "at the ceiling, well under the cap");

        // The sampler has latched: this is the ordinary state under sustained
        // load, not a corner.
        let sample = load(state.occupied());
        let latched = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 0,
            },
        );
        settle(&mut state, latched);
        assert!(state.shed_reason().is_some(), "the latch is hot");

        // A request for a new cell arrives and queues behind the ceiling.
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

        assert!(
            state.occupied() >= 5,
            "shedding ran past the low watermark and left {} cells resident; \
             the node discarded its working set to make room for one request",
            state.occupied()
        );
    }

    /// A queued request must be readmitted in a few samples, not tens.
    ///
    /// With demand shedding standing down under the latch, the sampler owns
    /// the walk down -- and it releases one cell per sample. A node fifteen
    /// cells above its low watermark therefore refuses every request for
    /// fifteen sampling periods, fifteen seconds at the default cadence,
    /// while sitting well under its hard cap. Bounded, unlike the cascade it
    /// replaced, but still an admission blackout measured in seconds.
    #[test]
    fn a_latched_node_readmits_queued_work_within_a_few_samples() {
        let mut state = State::new("n1", ceiling_below_cap(100, 20, 5));
        for i in 0..20 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }
        let sample = load(state.occupied());
        let latched = on_event(
            &mut state,
            Event::LoadSampled {
                load: sample,
                now_mono_ms: 0,
            },
        );
        settle(&mut state, latched);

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
        assert_eq!(state.waiting(), vec!["queued"], "it is waiting on the latch");

        let mut samples = 0;
        while state.waiting() == vec!["queued"] && samples < 60 {
            samples += 1;
            let sample = load(state.occupied());
            let effects = on_event(
                &mut state,
                Event::LoadSampled {
                    load: sample,
                    now_mono_ms: samples as u64 * 1_000,
                },
            );
            settle(&mut state, effects);
        }
        assert!(
            samples <= 3,
            "a queued request waited {samples} sampling periods to be admitted, \
             {samples}s at the default cadence, on a node under its hard cap"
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
        let mut state = State::new("n1", ceiling_below_cap(100, 20, 5));
        for i in 0..20 {
            resident_and_idle(&mut state, i, &format!("c{i:02}"));
        }

        // Take the sample but answer nothing, so every eviction it starts is
        // still in flight and can be counted.
        let sample = load(state.occupied());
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
            "one sample should fill the hibernation bound, got {in_flight} \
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
            5,
            "the walk down lands on the low watermark, not past it"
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
        let mut state = State::new("n1", ceiling_below_cap(100, 8, 2));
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
        let sample = load(state.occupied());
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
            "a node at its ceiling found nothing to shed: every cell is pinned"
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
        // and stays there. Four is the hibernation bound, so they can fill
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
            let sample = load(state.occupied());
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
        let sample = load(state.occupied());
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
            "a node at its ceiling must shed even a cell with a near alarm: \
             {pressed:?}"
        );
    }
}
