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

use celld_logic::{CasOutcome, Effect, Event, RequestError, Route, State};
use std::collections::BTreeMap;

use crate::config;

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
    /// Terminal outcomes the core reported, by request.
    completed: BTreeMap<u64, Result<Route, RequestError>>,
}

impl Sim {
    /// `config` leaves the node lease requirement off: authority is the
    /// subject of the module next door, and the request path is the subject
    /// here.
    fn new(stall: Stall) -> Self {
        Sim {
            state: State::new("timed-node", config(64)),
            now_mono_ms: 0,
            now_ms: 1_000,
            stall,
            latency_ms: 5,
            seq: 0,
            pending: BTreeMap::new(),
            completed: BTreeMap::new(),
        }
    }

    fn ticket(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn absorb(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            let staged = match effect {
                Effect::ReadOwner { op, .. } => Some((op, Stall::ReadOwner)),
                Effect::CasOwner { op, .. } => Some((op, Stall::CasOwner)),
                Effect::Restore { op, .. } => Some((op, Stall::Restore)),
                Effect::StartRuntime { op, .. } => Some((op, Stall::StartRuntime)),
                Effect::Publish { op, .. } => Some((op, Stall::Publish)),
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
        let Some(key) = self.pending.keys().next().copied() else {
            return false;
        };
        let pending = self.pending.remove(&key).expect("pending present");
        self.now_ms = self.now_ms.saturating_add(key.0.saturating_sub(self.now_mono_ms));
        self.now_mono_ms = key.0;

        let op = pending.op;
        let effects = match pending.stage {
            Stall::ReadOwner => celld_logic::on_event(
                &mut self.state,
                Event::OwnerRead {
                    op,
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
                Event::RestoreCompleted { op, result: Ok(()) },
            ),
            Stall::StartRuntime => celld_logic::on_event(
                &mut self.state,
                Event::RuntimeStarted { op, result: Ok(()) },
            ),
            Stall::Publish => celld_logic::on_event(
                &mut self.state,
                Event::Published { op, result: Ok(()) },
            ),
            Stall::Never => Vec::new(),
        };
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
    /// stalled cases below fail for the reason under test and not because the
    /// harness cannot drive an activation at all.
    #[test]
    fn a_request_completes_when_every_effect_answers() {
        let mut sim = Sim::new(Stall::Never);
        let outcome = sim
            .run_request(1, "cell-a", BUDGET_MS)
            .expect("a healthy activation must complete");
        assert!(outcome.is_ok(), "and it must succeed, got {outcome:?}");
    }

    /// INV-REQUEST-TERMINATES, as it stands today: a request whose effect is
    /// swallowed never reaches an outcome, at any stage of activation.
    ///
    /// This is asserted in the direction the core actually behaves, because
    /// asserting the property we want would simply fail and tell nobody
    /// anything they could act on. Written this way it is a tripwire: when
    /// effects gain deadlines, this test breaks, and whoever added them can
    /// flip it to the assertion everyone wants.
    #[test]
    fn a_swallowed_effect_leaves_the_request_outstanding_forever() {
        for stage in STAGES {
            let mut sim = Sim::new(stage);
            let outcome = sim.run_request(1, "cell-a", BUDGET_MS);
            assert_eq!(
                outcome, None,
                "{stage:?}: the core has no operation deadline, so nothing \
                 completes this request. If this now fails, effects have \
                 gained deadlines and this test should become the positive \
                 assertion that a request always terminates."
            );
        }
    }

    /// The cost is not confined to the one unlucky caller. A second request
    /// for the same cell joins the stalled activation and is stranded with it,
    /// which is how a single swallowed effect becomes a queue.
    #[test]
    fn a_stalled_activation_strands_every_later_request_for_that_cell() {
        let mut sim = Sim::new(Stall::Restore);
        let first = sim.run_request(1, "cell-a", BUDGET_MS);
        assert_eq!(first, None, "the first request stalls on restore");

        let effects = celld_logic::on_event(
            &mut sim.state,
            Event::Request {
                request: 2,
                cell: "cell-a".into(),
            },
        );
        sim.absorb(effects);
        while sim.step() {}
        assert_eq!(
            sim.completed.get(&2),
            None,
            "a later request coalesces onto the stalled activation"
        );
    }

    /// A different cell is unaffected. Without this, the stall above could be
    /// a node-wide freeze rather than a per-cell one, and the distinction
    /// decides whether one bad object key can take out a node.
    #[test]
    fn a_stalled_cell_does_not_block_a_different_cell() {
        let mut sim = Sim::new(Stall::Restore);
        assert_eq!(
            sim.run_request(1, "stalled-cell", BUDGET_MS),
            None,
            "the first cell stalls"
        );
        // The stall is keyed by stage, so the second cell stalls too; what is
        // being checked is that it is not blocked *behind* the first, which
        // would show up as never reaching its own restore.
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
