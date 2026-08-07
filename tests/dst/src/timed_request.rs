//! Timed progress for a request.
//!
//! The lease model next door proved the node stops claiming authority on a
//! deadline. This asks the harder question: does a *request* ever finish?
//!
//! The distinction matters because the two have different safety nets. A lease
//! that cannot be renewed is fenced by an independent timer, so a hang there
//! costs the node and nothing worse. A request has no such timer. If an effect
//! it is waiting on never completes, there is nothing in the core to notice,
//! and the caller waits forever.
//!
//! celld shipped exactly that. It had no storage timeouts at all, so a
//! black-holed object store parked requests past ninety seconds, and the only
//! reason anyone found out was a fleet run that stopped making progress. The
//! state was never wrong. It simply never advanced.
//!
//! So this module walks a request through activation and, at each stage in
//! turn, stops the store answering. The property is deliberately weak and
//! entirely honest: **a request must reach a terminal outcome**. Succeed or
//! fail, but do not sit there. Anything stronger would be inventing a policy
//! the core has not chosen yet.
//!
//! What it finds is recorded rather than asserted away: the core has no
//! operation deadline, so a request whose effect is swallowed never completes.
//! That is not a bug the core is hiding — it is a decision it has not made,
//! and the test below states exactly which stages are affected so that adding
//! deadlines later has a place to prove itself.

use celld_logic::{CasOutcome, Effect, Event, RequestError, RestoreOutcome, Route, State};
use std::collections::BTreeMap;

use crate::deadline_config;

/// How long an activation effect may go unanswered before the core stops
/// waiting for it.
const DEADLINE_MS: u64 = 15_000;

/// Where in the activation sequence the store stops answering.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stall {
    /// Everything answers; the request should simply succeed.
    Never,
    ReadOwner,
    CasOwner,
    Restore,
    StartRuntime,
    Publish,
    /// Deliberately absent from `STAGES`. Stopping a runtime is local work,
    /// not a store round trip, so stalling it would test the harness rather
    /// than the store. It is answered here because the publish-failure path
    /// cleans up through it before it can answer the caller.
    StopRuntime,
}

const STAGES: [Stall; 5] = [
    Stall::ReadOwner,
    Stall::CasOwner,
    Stall::Restore,
    Stall::StartRuntime,
    Stall::Publish,
];

/// One outstanding effect, named by the stage that produced it.
#[derive(Clone, Copy, Debug)]
struct Pending {
    op: u64,
    stage: Stall,
}

struct Sim {
    state: State,
    now_mono_ms: u64,
    now_ms: u64,
    stall: Stall,
    latency_ms: u64,
    seq: u64,
    pending: BTreeMap<(u64, u64), Pending>,
    timers: BTreeMap<(u64, u64), celld_logic::Timer>,
    /// Terminal outcomes the core reported, by request.
    completed: BTreeMap<u64, Result<Route, RequestError>>,
}

impl Sim {
    /// `config` leaves the node lease requirement off: authority is the
    /// subject of the module next door, and the request path is the subject
    /// here.
    fn new(stall: Stall) -> Self {
        Sim {
            state: State::new("timed-node", deadline_config(64, DEADLINE_MS)),
            now_mono_ms: 0,
            now_ms: 1_000,
            stall,
            latency_ms: 5,
            seq: 0,
            pending: BTreeMap::new(),
            timers: BTreeMap::new(),
            completed: BTreeMap::new(),
        }
    }

    fn ticket(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn absorb(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            if let Effect::ScheduleTimer { timer, at_mono_ms } = effect {
                let ticket = self.ticket();
                self.timers.insert((at_mono_ms, ticket), timer);
                continue;
            }
            let staged = match effect {
                Effect::ReadOwner { op, .. } => Some((op, Stall::ReadOwner)),
                Effect::CasOwner { op, .. } => Some((op, Stall::CasOwner)),
                Effect::Restore { op, .. } => Some((op, Stall::Restore)),
                Effect::StartRuntime { op, .. } => Some((op, Stall::StartRuntime)),
                Effect::Publish { op, .. } => Some((op, Stall::Publish)),
                Effect::StopRuntime { op, .. } => Some((op, Stall::StopRuntime)),
                Effect::Complete { request, result } => {
                    self.completed.insert(request, result);
                    None
                }
                _ => None,
            };
            let Some((op, stage)) = staged else { continue };
            if stage == self.stall {
                // Swallowed. Nothing will ever answer for this operation, and
                // nothing in the core is watching it.
                continue;
            }
            let ticket = self.ticket();
            let at = self.now_mono_ms.saturating_add(self.latency_ms);
            self.pending.insert((at, ticket), Pending { op, stage });
        }
    }

    fn step(&mut self) -> bool {
        let io_at = self.pending.keys().next().map(|(at, _)| *at);
        let timer_at = self.timers.keys().next().map(|(at, _)| *at);
        let Some(at) = [io_at, timer_at].into_iter().flatten().min() else {
            return false;
        };
        self.now_ms = self
            .now_ms
            .saturating_add(at.saturating_sub(self.now_mono_ms));
        self.now_mono_ms = at;

        // A completion that lands on the same instant as its own deadline wins:
        // the answer arrived, so the deadline is stale.
        if io_at != Some(at) {
            let key = *self.timers.keys().next().expect("timer due");
            let timer = self.timers.remove(&key).expect("timer present");
            let effects = celld_logic::on_event(
                &mut self.state,
                Event::TimerFired {
                    timer,
                    now_ms: self.now_ms,
                    now_mono_ms: self.now_mono_ms,
                },
            );
            self.absorb(effects);
            return true;
        }
        let key = *self.pending.keys().next().expect("io due");
        let pending = self.pending.remove(&key).expect("pending present");

        let op = pending.op;
        let effects = match pending.stage {
            Stall::ReadOwner => celld_logic::on_event(
                &mut self.state,
                Event::OwnerRead {
                    op,
                    now_ms: self.now_ms,
                    result: Ok(None),
                },
            ),
            Stall::CasOwner => celld_logic::on_event(
                &mut self.state,
                Event::OwnerCasCompleted {
                    op,
                    result: Ok(CasOutcome::Applied),
                },
            ),
            Stall::Restore => celld_logic::on_event(
                &mut self.state,
                Event::RestoreCompleted {
                    op,
                    result: Ok(RestoreOutcome {
                        restored: false,
                        alarm: None,
                    }),
                },
            ),
            Stall::StartRuntime => celld_logic::on_event(
                &mut self.state,
                Event::RuntimeStarted { op, result: Ok(()) },
            ),
            Stall::Publish => {
                celld_logic::on_event(&mut self.state, Event::Published { op, result: Ok(()) })
            }
            Stall::StopRuntime => {
                celld_logic::on_event(&mut self.state, Event::RuntimeStopped { op })
            }
            Stall::Never => Vec::new(),
        };
        self.state.validate().expect("core invariant");
        self.absorb(effects);
        true
    }

    /// Drive until the request reaches a terminal outcome or the clock runs
    /// out. Returns the outcome, if one ever arrived.
    fn run_request(
        &mut self,
        request: u64,
        cell: &str,
        budget_ms: u64,
    ) -> Option<Result<Route, RequestError>> {
        let effects = celld_logic::on_event(
            &mut self.state,
            Event::Request {
                request,
                cell: cell.into(),
            },
        );
        self.absorb(effects);
        while self.now_mono_ms <= budget_ms {
            if let Some(outcome) = self.completed.get(&request) {
                return Some(outcome.clone());
            }
            if !self.step() {
                // Nothing left to deliver. Whatever the request is waiting on
                // is never coming, and no timer will notice.
                break;
            }
        }
        self.completed.get(&request).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET_MS: u64 = 120_000;

    /// The baseline. With every effect answering, a request completes — so the
    /// stalled cases below fail for the reason under test rather than because
    /// the harness cannot drive an activation at all.
    #[test]
    fn a_request_completes_when_every_effect_answers() {
        let mut sim = Sim::new(Stall::Never);
        let outcome = sim
            .run_request(1, "cell-a", BUDGET_MS)
            .expect("a healthy activation must complete");
        assert!(outcome.is_ok(), "and it must succeed, got {outcome:?}");
    }

    /// INV-REQUEST-TERMINATES. A request whose effect is never answered still
    /// reaches an outcome, at every stage of activation.
    ///
    /// This is the property celld could not state. It had no storage timeouts,
    /// so a black-holed object store parked requests past ninety seconds with
    /// every piece of state perfectly consistent and nothing watching. Here the
    /// deadline is armed from the same effect list the executor is handed, so
    /// an operation cannot be started without something waiting on it.
    #[test]
    fn a_swallowed_effect_still_reaches_an_outcome() {
        for stage in STAGES {
            let mut sim = Sim::new(stage);
            let outcome = sim.run_request(1, "cell-a", BUDGET_MS);
            assert!(
                outcome.is_some(),
                "{stage:?}: the request must terminate rather than wait forever"
            );
            assert!(
                sim.now_mono_ms <= DEADLINE_MS * 4,
                "{stage:?}: it must terminate on the deadline, not eventually;                  took {}ms",
                sim.now_mono_ms,
            );
        }
    }

    /// TOOTH. Without a deadline the same schedules hang, which is what the
    /// core did until deadlines existed. This keeps the property above honest:
    /// it passes because of the deadline and not because a swallowed effect
    /// somehow resolves itself.
    #[test]
    fn without_a_deadline_a_swallowed_effect_hangs_forever() {
        for stage in STAGES {
            let mut sim = Sim::new(stage);
            sim.state = State::new("timed-node", crate::config(64));
            let outcome = sim.run_request(1, "cell-a", BUDGET_MS);
            assert_eq!(
                outcome, None,
                "{stage:?}: with no deadline nothing completes this request"
            );
        }
    }

    /// A second request for the same cell coalesces onto the stalled
    /// activation, so it must be released by the same deadline rather than
    /// inheriting an unbounded wait from the request it joined.
    #[test]
    fn a_request_coalesced_onto_a_stalled_activation_is_released_too() {
        let mut sim = Sim::new(Stall::Restore);
        let effects = celld_logic::on_event(
            &mut sim.state,
            Event::Request {
                request: 1,
                cell: "cell-a".into(),
            },
        );
        sim.absorb(effects);
        // Join before the first request's effect has been abandoned.
        let effects = celld_logic::on_event(
            &mut sim.state,
            Event::Request {
                request: 2,
                cell: "cell-a".into(),
            },
        );
        sim.absorb(effects);
        while sim.step() {}

        assert!(
            sim.completed.contains_key(&1),
            "the first request must terminate"
        );
        assert!(
            sim.completed.contains_key(&2),
            "and so must the one that coalesced onto it"
        );
    }

    /// The damage stays inside the cell. Without this, a stall could be a
    /// node-wide freeze rather than a per-cell one, and that distinction
    /// decides whether one bad object key can take out a node.
    #[test]
    fn a_stalled_cell_does_not_block_a_different_cell() {
        let mut sim = Sim::new(Stall::Restore);
        let effects = celld_logic::on_event(
            &mut sim.state,
            Event::Request {
                request: 1,
                cell: "stalled-cell".into(),
            },
        );
        sim.absorb(effects);
        let effects = celld_logic::on_event(
            &mut sim.state,
            Event::Request {
                request: 2,
                cell: "other-cell".into(),
            },
        );
        let reached_own_work = effects
            .iter()
            .any(|effect| matches!(effect, Effect::ReadOwner { .. }));
        assert!(
            reached_own_work,
            "a second cell must begin its own activation rather than queue \
             behind an unrelated stalled one"
        );
    }
}
