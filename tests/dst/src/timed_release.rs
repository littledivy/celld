//! Timed progress for the paths that give a cell back.
//!
//! The request module next door asks whether a caller ever gets an answer.
//! This asks the question that outlives the caller: does the node ever let go
//! of the cell?
//!
//! Two operations decide that. A durability proof runs before an eviction, so
//! a proof that never answers leaves the cell mid-eviction and the ownership
//! record claimed. A firing alarm holds the cell out of dormancy for the same
//! reason. Neither has a caller waiting on it, which is why both were left
//! outside the first round of deadlines -- and that reasoning was wrong. The
//! cost of a stuck release is not a slow request. It is a cell that no other
//! node in the fleet can ever take, because this one never admits it is done
//! with it.
//!
//! What makes a deadline safe here is that the core already knows how to fail
//! both. An unprovable snapshot leaves the cell resident, which is the one
//! outcome that cannot lose data. A failed alarm re-arms and retries, which is
//! the at-least-once contract the handler is written against. Expiry reuses
//! those paths rather than inventing a third.
//!
//! `StopRuntime` is deliberately absent. A stop has no failure to reuse -- it
//! cannot fail, only fail to finish -- so timing one out would mean declaring
//! a runtime gone while it may still be running. The gap is stated as a test
//! at the end rather than papered over.

use celld_logic::{
    AdoptedCell, CasOutcome, Config, Effect, Event, Failure, OpId, OwnershipOnEvict, Phase,
    RequestError, RestoreOutcome, Route, State, WebSocketKind,
};
use std::collections::BTreeMap;

use crate::deadline_config;

const DEADLINE_MS: u64 = 15_000;

/// Which release operation the executor stops answering.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stall {
    /// Everything answers.
    Never,
    Restore,
    EnsureDurable,
    FireAlarm,
    /// The ownership release write never answers.
    ReleaseOwner,
    /// The successor never acknowledges runtime publication.
    AdoptReleased,
}

struct Sim {
    state: State,
    now_mono_ms: u64,
    now_ms: u64,
    stall: Stall,
    latency_ms: u64,
    seq: u64,
    pending: BTreeMap<(u64, u64), Event>,
    timers: BTreeMap<(u64, u64), celld_logic::Timer>,
    /// How many times each release operation was attempted.
    durability_calls: u32,
    alarm_calls: u32,
    /// Answer this many release writes with an indefinite failure first.
    release_failures: u32,
    /// Cells whose owner record the core asked to release, in order.
    released_cells: Vec<String>,
    /// The operation ids of those releases, for hand-delivered completions.
    released_ops: Vec<OpId>,
    adopted_cells: Vec<String>,
    adopted_ops: Vec<OpId>,
    completed: BTreeMap<u64, Result<Route, RequestError>>,
    stalled_restore: Option<u64>,
    fenced_requests: Vec<u64>,
    cancelled_requests: Vec<u64>,
    closed_websockets: Vec<u64>,
}

impl Sim {
    fn new(stall: Stall) -> Self {
        Self::sized(stall, 1)
    }

    fn sized(stall: Stall, max_resident: usize) -> Self {
        Self::with_config(stall, deadline_config(max_resident, DEADLINE_MS))
    }

    /// Sticky evictions: the record survives the eviction. Idle eviction
    /// behaves the same way regardless of configuration, so this stands in
    /// for both states the drain's dormant walk exists for.
    fn sticky(stall: Stall) -> Self {
        Self::with_config(
            stall,
            Config {
                ownership_on_evict: OwnershipOnEvict::Sticky,
                ..deadline_config(1, DEADLINE_MS)
            },
        )
    }

    fn with_config(stall: Stall, config: Config) -> Self {
        Sim {
            state: State::new("release-node", config),
            now_mono_ms: 0,
            now_ms: 1_000,
            stall,
            latency_ms: 5,
            seq: 0,
            pending: BTreeMap::new(),
            timers: BTreeMap::new(),
            durability_calls: 0,
            alarm_calls: 0,
            release_failures: 0,
            released_cells: Vec::new(),
            released_ops: Vec::new(),
            adopted_cells: Vec::new(),
            adopted_ops: Vec::new(),
            completed: BTreeMap::new(),
            stalled_restore: None,
            fenced_requests: Vec::new(),
            cancelled_requests: Vec::new(),
            closed_websockets: Vec::new(),
        }
    }

    fn ticket(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// Queue the completion an executor would eventually deliver.
    fn answer(&mut self, event: Event) {
        let ticket = self.ticket();
        let at = self.now_mono_ms.saturating_add(self.latency_ms);
        self.pending.insert((at, ticket), event);
    }

    /// Feed one event to the core and stage whatever it asks for.
    ///
    /// Every event is followed by a full invariant check. Production cannot
    /// afford that -- the check scans the cell table, so it costs about a
    /// millisecond per event at ten thousand resident cells -- which is
    /// exactly why it belongs here, where the cell counts are small and the
    /// schedules are adversarial.
    fn deliver(&mut self, event: Event) {
        let effects = celld_logic::on_event(&mut self.state, event);
        self.state.validate().expect("core invariant");
        self.absorb(effects);
    }

    fn absorb(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::ScheduleTimer { timer, at_mono_ms } => {
                    let ticket = self.ticket();
                    self.timers.insert((at_mono_ms, ticket), timer);
                }
                // The activation path is not under test here, so it always
                // answers and answers successfully.
                Effect::ReadOwner { op, .. } => self.answer(Event::OwnerRead {
                    op,
                    now_ms: self.now_ms,
                    result: Ok(None),
                }),
                Effect::CasOwner { op, .. } => self.answer(Event::OwnerCasCompleted {
                    op,
                    result: Ok(CasOutcome::Applied),
                }),
                Effect::Restore { op, .. } => {
                    if self.stall == Stall::Restore {
                        self.stalled_restore = Some(op);
                    } else {
                        self.answer(Event::RestoreCompleted {
                            op,
                            result: Ok(RestoreOutcome {
                                restored: false,
                                alarm: None,
                            }),
                        });
                    }
                }
                Effect::StartRuntime { op, .. } => self.answer(Event::RuntimeStarted {
                    op,
                    isolate: None,
                    result: Ok(()),
                }),
                Effect::Publish { op, .. } => self.answer(Event::Published { op, result: Ok(()) }),
                Effect::StopRuntime { op, .. } => self.answer(Event::RuntimeStopped { op }),
                Effect::EnsureDurable { op, .. } => {
                    self.durability_calls += 1;
                    if self.stall != Stall::EnsureDurable {
                        self.answer(Event::DurabilityChecked { op, result: Ok(()) });
                    }
                }
                Effect::FireAlarm {
                    op, cell, epoch, ..
                } => {
                    self.alarm_calls += 1;
                    if self.stall != Stall::FireAlarm {
                        let now_ms = self.now_ms;
                        let now_mono_ms = self.now_mono_ms.saturating_add(self.latency_ms);
                        let ticket = self.ticket();
                        self.pending.insert(
                            (now_mono_ms, ticket),
                            Event::AlarmFinished {
                                op,
                                cell: cell.clone(),
                                epoch,
                                now_ms,
                                now_mono_ms,
                                result: Ok((None, true, None)),
                            },
                        );
                    }
                }
                Effect::ReleaseOwner { op, cell, .. } => {
                    self.released_cells.push(cell.clone());
                    self.released_ops.push(op);
                    if self.stall != Stall::ReleaseOwner {
                        let result = if self.release_failures > 0 {
                            self.release_failures -= 1;
                            Err(Failure::Definite)
                        } else {
                            Ok(CasOutcome::Applied)
                        };
                        self.answer(Event::OwnerReleased { op, result });
                    }
                }
                Effect::AdoptReleased {
                    op,
                    cell,
                    released_epoch,
                } => {
                    self.adopted_cells.push(cell);
                    self.adopted_ops.push(op);
                    if self.stall != Stall::AdoptReleased {
                        self.answer(Event::SuccessorAdopted {
                            op,
                            result: Ok(AdoptedCell {
                                node: "successor".into(),
                                addr: "successor:8787".into(),
                                epoch: released_epoch + 1,
                                peer_protocol: 2,
                            }),
                        });
                    }
                }
                Effect::CancelCellActivity {
                    requests,
                    websockets,
                    ..
                } => {
                    self.cancelled_requests.extend(requests);
                    self.closed_websockets.extend(websockets);
                }
                Effect::Complete { request, result } => {
                    if result == Err(RequestError::NodeFenced) {
                        self.fenced_requests.push(request);
                    }
                    self.completed.insert(request, result);
                }
                _ => {}
            }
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

        // A completion landing on its own deadline wins: the answer arrived.
        let event = if io_at == Some(at) {
            let key = *self.pending.keys().next().expect("io due");
            self.pending.remove(&key).expect("io present")
        } else {
            let key = *self.timers.keys().next().expect("timer due");
            let timer = self.timers.remove(&key).expect("timer present");
            Event::TimerFired {
                timer,
                now_ms: self.now_ms,
                now_mono_ms: self.now_mono_ms,
            }
        };
        let effects = celld_logic::on_event(&mut self.state, event);
        self.state.validate().expect("core invariant");
        self.absorb(effects);
        true
    }

    /// Drain the answers already in flight, without waiting for any timer.
    /// A request has to finish reading the owner before it can discover there
    /// is no room for it.
    fn settle(&mut self) {
        while !self.pending.is_empty() {
            assert!(self.step(), "pending work must be deliverable");
        }
    }

    fn run_until(&mut self, budget_ms: u64) {
        while self.now_mono_ms <= budget_ms && self.step() {}
    }

    /// Bring `cell` all the way to resident, with every effect answering.
    fn make_resident(&mut self, request: u64, cell: &str) {
        self.deliver(Event::Request {
            request,
            cell: cell.into(),
        });
        while !matches!(self.state.phase(cell), Some(Phase::Resident { .. })) {
            assert!(self.step(), "activation stalled before residency");
        }
    }

    fn phase(&self, cell: &str) -> Option<&Phase> {
        self.state.phase(cell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Residency for `a`, a request queued for `b` behind it, and `a` idle.
    ///
    /// The waiter is what makes an eviction happen at all: shedding is demand
    /// driven, so a node with spare capacity never evicts and never reaches
    /// the path under test.
    fn crowded(stall: Stall) -> Sim {
        let mut sim = Sim::new(stall);
        sim.make_resident(1, "a");
        sim.deliver(Event::Request {
            request: 2,
            cell: "b".into(),
        });
        sim.settle();
        assert_eq!(sim.state.waiting(), vec!["b"], "b queues behind a");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim
    }

    /// The baseline. With every effect answering, the eviction runs to
    /// completion and the waiting request gets the capacity -- so the stalled
    /// cases below fail for the reason under test.
    #[test]
    fn an_eviction_completes_when_the_proof_answers() {
        let mut sim = crowded(Stall::Never);
        assert_eq!(sim.durability_calls, 1, "the proof was asked for");
        sim.run_until(DEADLINE_MS * 4);
        assert!(
            matches!(sim.phase("b"), Some(Phase::Resident { .. })),
            "an answered proof hands the capacity to b, got {:?}",
            sim.phase("b")
        );
    }

    /// INV-RELEASE-TERMINATES. A durability proof that never answers must not
    /// leave the cell mid-eviction. It goes back to resident, because refusing
    /// to evict what cannot be proven durable is the only safe direction, and
    /// a resident cell is at least one this node still serves. Left waiting,
    /// it holds an ownership record no other node can ever take.
    #[test]
    fn an_unanswered_proof_returns_the_cell_rather_than_stranding_it() {
        let mut sim = crowded(Stall::EnsureDurable);
        assert!(
            matches!(sim.phase("a"), Some(Phase::EnsuringDurability { .. })),
            "the eviction is waiting on a proof, got {:?}",
            sim.phase("a")
        );
        sim.run_until(DEADLINE_MS * 4);
        assert!(
            matches!(sim.phase("a"), Some(Phase::Resident { .. })),
            "the deadline must return the cell to residency rather than leave \
             it holding the ownership record mid-eviction, got {:?}",
            sim.phase("a")
        );
        assert!(
            sim.now_mono_ms <= DEADLINE_MS * 2,
            "and it must happen on the deadline, not eventually; took {}ms",
            sim.now_mono_ms
        );
    }

    /// The same property for the other holder. An alarm handler that never
    /// finishes must be re-armed and tried again, not silently dropped: the
    /// contract the handler is written against is at-least-once, so a lost
    /// alarm is a missed wake-up nobody reports.
    #[test]
    fn an_unfinished_alarm_is_retried_rather_than_lost() {
        let mut sim = Sim::new(Stall::FireAlarm);
        sim.make_resident(1, "a");
        let due = sim.now_ms as i64 + 100;
        sim.deliver(Event::AlarmObserved {
            cell: "a".into(),
            at_ms: Some(due),
            covered: true,
            now_ms: sim.now_ms,
            now_mono_ms: sim.now_mono_ms,
        });
        sim.run_until(DEADLINE_MS * 3);
        assert!(
            sim.alarm_calls > 1,
            "a stuck alarm must be re-armed and fired again, but it was \
             attempted {} time(s) and then forgotten",
            sim.alarm_calls
        );
    }

    /// The gap this used to state, now closed.
    ///
    /// Abandoning an eviction returns the cell but does not produce the
    /// capacity the eviction was going to free. The request behind it used to
    /// wait forever, because a capacity wait had no deadline of its own. It
    /// has one now, so the wait ends whatever the store is doing.
    ///
    /// That bound is what stops a node deadlocking against its own queue: a
    /// gate that closes on memory the queue holds cannot reopen while the
    /// queue is immortal.
    #[test]
    fn a_request_behind_an_abandoned_eviction_stops_waiting() {
        let mut sim = crowded(Stall::EnsureDurable);
        sim.run_until(DEADLINE_MS * 4);
        assert_eq!(
            sim.state.waiting(),
            Vec::<String>::new(),
            "a capacity wait must terminate on its deadline rather than \
             outlive the eviction it is waiting for"
        );
    }

    /// Shutdown handoff. `ReleaseAll` releases every resident cell's owner
    /// record, so a peer takes over at once rather than waiting out the node
    /// lease. This is the mechanism graceful shutdown rests on
    /// (`wiki/designs/graceful-shutdown-rollout.md`).
    #[test]
    fn release_all_hands_every_resident_cell_to_a_peer() {
        let mut sim = Sim::new(Stall::Never);
        sim.make_resident(1, "a");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.settle();
        // The handoff releases through a durability proof, so pump the sim
        // until the release effect lands.
        sim.deliver(Event::ReleaseAll);
        sim.run_until(DEADLINE_MS * 4);
        assert_eq!(
            sim.released_cells,
            vec!["a".to_string()],
            "release_all must release the resident cell's owner record"
        );
        assert!(
            matches!(sim.phase("a"), Some(Phase::Remote { node, .. }) if node == "successor"),
            "a handed-off cell routes to its authoritative successor, got {:?}",
            sim.phase("a")
        );
        assert_eq!(sim.state.presence_snapshot().activity.handed_off, 1);
    }

    /// A preserve restart keeps the warm resident inventory even when a cold
    /// request is rebuilding a long replica. The restore has no published
    /// runtime to save, so it must not consume the whole shutdown grace and
    /// force every warm cell through remote reconstruction on the replacement.
    #[test]
    fn preserve_retires_a_restore_without_discarding_residents() {
        let mut sim = Sim::sized(Stall::Never, 2);
        sim.make_resident(1, "warm");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.settle();

        sim.stall = Stall::Restore;
        sim.deliver(Event::Request {
            request: 2,
            cell: "cold".into(),
        });
        while !matches!(sim.phase("cold"), Some(Phase::Restoring { .. })) {
            assert!(sim.step(), "cold request must reach the stalled restore");
        }
        let restore = sim.stalled_restore.expect("restore effect observed");
        assert_eq!(sim.state.activating(), 1);

        sim.deliver(Event::BeginPreserve);
        assert!(matches!(sim.phase("warm"), Some(Phase::Resident { .. })));
        assert!(matches!(
            sim.phase("cold"),
            Some(Phase::Dormant { epoch: 1 })
        ));
        assert_eq!(sim.state.activating(), 0);
        assert_eq!(sim.fenced_requests, vec![2]);

        // The shell cannot cancel an object-store future. Its late success is
        // stale and cannot recreate activity after reload preparation began.
        sim.deliver(Event::RestoreCompleted {
            op: restore,
            result: Ok(RestoreOutcome {
                restored: true,
                alarm: None,
            }),
        });
        assert!(matches!(
            sim.phase("cold"),
            Some(Phase::Dormant { epoch: 1 })
        ));
        assert_eq!(sim.state.activating(), 0);
    }

    /// The handoff is pumped, not fanned out. A node holding more cells
    /// than `max_releases` must keep exactly that many proofs in flight --
    /// never more, which is the restore storm shutdown exists to avoid, and
    /// never fewer while residents remain, which is a stall against the
    /// stop grace.
    #[test]
    fn a_drain_pumps_releases_bounded_by_the_release_ceiling() {
        let mut sim = Sim::sized(Stall::Never, 8);
        for request in 1..=8u64 {
            sim.make_resident(request, &format!("c{request}"));
            sim.deliver(Event::ActivityFinished { request });
        }
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        let mut peak = sim.state.quiescing()
            + sim.state.evicting()
            + sim.state.releasing()
            + sim.state.adopting();
        while sim.now_mono_ms <= DEADLINE_MS * 4 && sim.step() {
            peak = peak.max(
                sim.state.quiescing()
                    + sim.state.evicting()
                    + sim.state.releasing()
                    + sim.state.adopting(),
            );
        }
        assert_eq!(
            peak, 4,
            "the pump must saturate max_releases and never exceed it"
        );
        let mut released = sim.released_cells.clone();
        released.sort();
        let all: Vec<String> = (1..=8).map(|i| format!("c{i}")).collect();
        assert_eq!(released, all, "every resident cell must be handed off");
    }

    /// The release ceiling covers successor ownership admission, not only the
    /// donor's storage write.
    #[test]
    fn a_handoff_permit_is_held_until_successor_acceptance() {
        let mut sim = Sim::with_config(
            Stall::AdoptReleased,
            Config {
                max_releases: 1,
                ..deadline_config(2, DEADLINE_MS)
            },
        );
        for (request, cell) in [(1, "a"), (2, "b")] {
            sim.make_resident(request, cell);
            sim.deliver(Event::ActivityFinished { request });
        }
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        sim.settle();
        assert_eq!(sim.state.adopting(), 1);
        assert_eq!(
            sim.released_cells.len(),
            1,
            "the second release must wait for the first successor acceptance"
        );

        let first = sim.adopted_ops[0];
        sim.deliver(Event::SuccessorAdopted {
            op: first,
            result: Ok(AdoptedCell {
                node: "successor".into(),
                addr: "successor:8787".into(),
                epoch: 2,
                peer_protocol: 2,
            }),
        });
        sim.settle();
        assert_eq!(
            sim.released_cells.len(),
            2,
            "the acknowledgement releases exactly one permit for the next cell"
        );
        assert_eq!(sim.state.adopting(), 1, "the second handoff now holds it");
    }

    /// Requests which race a shutdown batch do not revive the stopped runtime.
    /// They wait on the same ownership acknowledgement and then receive the
    /// successor route.
    #[test]
    fn a_request_during_handoff_waits_for_the_successor_route() {
        let mut sim = Sim::new(Stall::AdoptReleased);
        sim.make_resident(1, "a");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        sim.settle();
        assert!(matches!(sim.phase("a"), Some(Phase::Adopting { .. })));

        sim.deliver(Event::Request {
            request: 2,
            cell: "a".into(),
        });
        assert!(
            !sim.completed.contains_key(&2),
            "the racing request must wait for successor acceptance"
        );
        let op = sim.adopted_ops[0];
        sim.deliver(Event::SuccessorAdopted {
            op,
            result: Ok(AdoptedCell {
                node: "successor".into(),
                addr: "successor:8787".into(),
                epoch: 2,
                peer_protocol: 2,
            }),
        });
        assert_eq!(
            sim.completed.get(&2),
            Some(&Ok(Route::Remote {
                node: "successor".into(),
                addr: "successor:8787".into(),
                epoch: 2,
                peer_protocol: 2,
            }))
        );
    }

    /// An active cell is reserved, not skipped. New traffic waits for the
    /// successor, so a continuously hot cell cannot consume the complete
    /// orchestrator grace while the donor looks for an idle instant.
    #[test]
    fn a_drain_quiesces_an_active_cell_and_routes_new_work_to_its_successor() {
        let mut sim = Sim::sized(Stall::Never, 2);
        sim.make_resident(1, "a");
        sim.make_resident(2, "b");
        sim.deliver(Event::ActivityFinished { request: 2 });
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        assert_eq!(
            sim.cancelled_requests,
            vec![1],
            "quiescing must ask the shell to interrupt the active request"
        );
        sim.run_until(DEADLINE_MS);
        assert_eq!(
            sim.released_cells,
            vec!["b".to_string()],
            "only the idle cell can finish its handoff while a is serving"
        );
        assert!(
            matches!(sim.phase("a"), Some(Phase::Resident { .. })),
            "the active cell must remain resident until its admitted work ends, got {:?}",
            sim.phase("a")
        );
        assert_eq!(
            sim.state.quiescing(),
            1,
            "the active cell must reserve a bounded handoff permit"
        );
        sim.deliver(Event::Request {
            request: 3,
            cell: "a".into(),
        });
        assert!(
            !sim.completed.contains_key(&3),
            "new work must wait instead of extending the donor's activity"
        );
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.run_until(DEADLINE_MS * 2);
        assert_eq!(
            sim.released_cells,
            vec!["b".to_string(), "a".to_string()],
            "the reserved cell must leave the moment its admitted work ends"
        );
        assert_eq!(
            sim.completed.get(&3),
            Some(&Ok(Route::Remote {
                node: "successor".into(),
                addr: "successor:8787".into(),
                epoch: 2,
                peer_protocol: 2,
            })),
            "queued work must receive the successor route"
        );
    }

    /// A regular WebSocket predates the drain and pins its runtime. Its close
    /// handler must run on that runtime before the socket can release the pin.
    /// Treating the close as new traffic creates a cycle: it waits for a
    /// successor which cannot restore until the same socket closes.
    #[test]
    fn an_existing_websocket_can_close_while_its_cell_is_quiescing() {
        let mut sim = Sim::new(Stall::Never);
        sim.make_resident(1, "a");
        sim.deliver(Event::WebSocketOpened {
            cell: "a".into(),
            websocket: 9,
            kind: WebSocketKind::Regular,
        });
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.settle();

        sim.deliver(Event::ReleaseAll);
        assert_eq!(sim.state.quiescing(), 1);
        assert_eq!(
            sim.closed_websockets,
            vec![9],
            "quiescing must close a socket which cannot survive pod exit"
        );
        assert!(matches!(sim.phase("a"), Some(Phase::Resident { .. })));

        sim.deliver(Event::WebSocketRequestAt {
            request: 2,
            cell: "a".into(),
            websocket: 10,
            now_ms: sim.now_ms,
            now_mono_ms: sim.now_mono_ms,
        });
        assert!(
            !sim.completed.contains_key(&2),
            "an unregistered identity must not bypass the quiescing gate"
        );
        sim.deliver(Event::Cancel { request: 2 });

        sim.deliver(Event::WebSocketRequestAt {
            request: 3,
            cell: "a".into(),
            websocket: 9,
            now_ms: sim.now_ms,
            now_mono_ms: sim.now_mono_ms,
        });
        assert_eq!(sim.completed.get(&3), Some(&Ok(Route::Local)));
        sim.deliver(Event::ActivityFinished { request: 3 });
        sim.deliver(Event::WebSocketClosed {
            cell: "a".into(),
            websocket: 9,
        });
        sim.run_until(DEADLINE_MS * 2);

        assert_eq!(sim.released_cells, vec!["a".to_string()]);
        assert!(matches!(sim.phase("a"), Some(Phase::Remote { .. })));
    }

    /// The drain must not report done while a release write is in flight.
    ///
    /// A released cell leaves `occupied` the moment its runtime stops, before
    /// the record write commits — so a shell that exits on occupancy alone
    /// aborts its own release mid-flight, and the successor waits out the
    /// node lease for a record the drain meant to blank. The GCE run caught
    /// exactly this (wiki/history/gce-run-friction-2026-08-10.md): a local
    /// fixture answers inside the 50ms drain poll and hides the race, a real
    /// bucket does not.
    #[test]
    fn a_drain_reports_the_release_until_its_write_commits() {
        let mut sim = Sim::new(Stall::ReleaseOwner);
        sim.make_resident(1, "a");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        sim.settle();
        assert_eq!(sim.released_cells, vec!["a".to_string()]);
        assert_eq!(sim.state.occupied(), 0, "the evicted cell left occupancy");
        assert_eq!(
            sim.state.releasing(),
            1,
            "the unanswered release must stay visible: the shell exits on \
             occupied == 0 && releasing == 0, and without this count it \
             exits with the write in flight"
        );
        let op = *sim.released_ops.last().expect("release op recorded");
        sim.deliver(Event::OwnerReleased {
            op,
            result: Ok(CasOutcome::Applied),
        });
        assert_eq!(sim.state.releasing(), 0, "a committed release is done");
        assert!(
            matches!(sim.phase("a"), Some(Phase::Adopting { .. })),
            "the handoff permit remains held through successor acceptance, got {:?}",
            sim.phase("a")
        );
        assert_eq!(sim.state.adopting(), 1);
        sim.settle();
        assert!(matches!(sim.phase("a"), Some(Phase::Remote { .. })));
        assert_eq!(sim.state.adopting(), 0);
    }

    /// The drain also blanks the record an earlier eviction kept.
    ///
    /// A sticky or idle eviction leaves the cell `Dormant` with the record
    /// still naming this node, so a later request can resume locally. On a
    /// leaving node that record only makes a successor wait out the node
    /// lease — the drain has to release it even though the cell was never
    /// resident during the drain.
    #[test]
    fn a_drain_releases_the_record_an_earlier_eviction_kept() {
        let mut sim = Sim::sticky(Stall::Never);
        sim.make_resident(1, "a");
        sim.deliver(Event::Request {
            request: 2,
            cell: "b".into(),
        });
        sim.settle();
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.run_until(DEADLINE_MS);
        assert!(
            matches!(sim.phase("a"), Some(Phase::Dormant { .. })),
            "a sticky eviction keeps the record, got {:?}",
            sim.phase("a")
        );
        assert!(
            sim.released_cells.is_empty(),
            "a sticky eviction writes no release"
        );
        sim.deliver(Event::ActivityFinished { request: 2 });
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        sim.run_until(DEADLINE_MS * 2);
        let mut released = sim.released_cells.clone();
        released.sort();
        assert_eq!(
            released,
            vec!["a".to_string(), "b".to_string()],
            "the drain must release the dormant record alongside the resident one"
        );
        assert!(
            matches!(sim.phase("a"), Some(Phase::Remote { .. })),
            "the dormant cell routes to its successor after publication, got {:?}",
            sim.phase("a")
        );
    }

    /// A release that fails indefinitely is retried while the drain is open.
    /// Fire-and-forget was the old contract, and it is exactly what left
    /// records behind: the drain window exists to spend on these writes.
    #[test]
    fn a_failed_release_is_retried_while_the_drain_is_open() {
        let mut sim = Sim::new(Stall::Never);
        sim.release_failures = 1;
        sim.make_resident(1, "a");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        sim.run_until(DEADLINE_MS);
        assert_eq!(
            sim.released_cells,
            vec!["a".to_string(), "a".to_string()],
            "an indefinite failure must be retried while the drain is open"
        );
        assert_eq!(sim.state.releasing(), 0, "the retry committed");
        assert!(
            matches!(sim.phase("a"), Some(Phase::Remote { .. })),
            "the retried release completes its successor handoff, got {:?}",
            sim.phase("a")
        );
    }

    /// A rejection settles a draining cell rather than looping. Rejected
    /// means the record no longer names this node at this epoch — nothing
    /// here blocks a successor, and re-reading a record this node can never
    /// blank would spin until the drain deadline.
    #[test]
    fn a_rejected_release_settles_the_drain() {
        let mut sim = Sim::new(Stall::ReleaseOwner);
        sim.make_resident(1, "a");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        sim.settle();
        let op = *sim.released_ops.last().expect("release op recorded");
        sim.deliver(Event::OwnerReleased {
            op,
            result: Ok(CasOutcome::Rejected),
        });
        sim.settle();
        assert_eq!(sim.state.releasing(), 0, "a rejection is final on a drain");
        assert_eq!(
            sim.released_cells.len(),
            1,
            "the record is someone else's; the pump must not re-read it"
        );
        assert!(
            matches!(sim.phase("a"), Some(Phase::Remote { .. })),
            "the current owner acknowledges publication, got {:?}",
            sim.phase("a")
        );
    }

    /// The rollout signal. A cell parked in a capacity wait is cold work a
    /// rollout must wait out, even though the activation queue is empty --
    /// the exact state the 2026-08-09 collapse sat in while a queue-only
    /// metric read zero.
    #[test]
    fn the_restore_backlog_counts_cells_waiting_for_capacity() {
        let sim = crowded(Stall::EnsureDurable);
        assert_eq!(
            sim.state.activation_backlog(),
            1,
            "a capacity waiter is part of the restore backlog"
        );
    }

    /// A caller that hangs up takes its capacity wait with it. The shell
    /// now delivers `Event::Cancel` when a client disconnects mid-route;
    /// this is the state that must unwind -- abandoned capacity waiters
    /// were the backlog that congested the 2026-08-10 fleet incident.
    #[test]
    fn a_cancelled_capacity_wait_is_unqueued_not_retained() {
        let mut sim = crowded(Stall::EnsureDurable);
        sim.deliver(Event::Cancel { request: 2 });
        assert!(
            sim.state.waiting().is_empty(),
            "the abandoned request must leave the capacity queue"
        );
        assert_eq!(
            sim.state.activation_backlog(),
            0,
            "an abandoned wait must not read as restore backlog"
        );
        assert!(
            !matches!(sim.phase("b"), Some(Phase::WaitingCapacity)),
            "the cell must not stay parked for a caller that is gone, got {:?}",
            sim.phase("b")
        );
        // And the cancel must not strand the node: the stalled eviction of
        // `a` still expires on its deadline and returns the cell.
        sim.run_until(DEADLINE_MS * 4);
        assert!(
            matches!(sim.phase("a"), Some(Phase::Resident { .. })),
            "the eviction deadline path is unaffected, got {:?}",
            sim.phase("a")
        );
    }
}

#[cfg(test)]
mod cancelled_route_leak {
    use super::*;

    /// A Local-routed reply can race its caller's death: the route completes
    /// and activates the request, the reply is never consumed, and the
    /// executor's only signal is `Event::Cancel` from the dropped route
    /// guard. The activity must be released there, because no activity guard
    /// exists and no `ActivityFinished` will ever arrive. A leaked entry
    /// pins its cell forever, so a later quiesce can never reach eviction —
    /// the 2026-08-14 GKE drain-wedge signature: stall pins whose core
    /// request has no shell record (`wiki/designs/celld-native-rollout-pacing.md`).
    #[test]
    fn a_cancelled_unconsumed_local_route_releases_its_activity() {
        let mut sim = Sim::new(Stall::Never);
        sim.make_resident(1, "a");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.settle();
        // The second request routes Local immediately; the caller dies
        // before it consumes the reply.
        sim.deliver(Event::Request {
            request: 2,
            cell: "a".into(),
        });
        assert_eq!(sim.completed.get(&2), Some(&Ok(Route::Local)));
        sim.deliver(Event::Cancel { request: 2 });
        // The drain must still hand the cell off.
        sim.deliver(Event::ReleaseAll);
        sim.run_until(DEADLINE_MS * 4);
        assert_eq!(
            sim.released_cells,
            vec!["a".to_string()],
            "a cancelled unconsumed route must not pin its cell"
        );
        assert_eq!(sim.state.presence_snapshot().activity.handed_off, 1);
    }

    /// The ordinary orderings stay no-ops: a cancel after the guard already
    /// reported finished (the handoff-accept Local arm sends both), and a
    /// cancel for a request the core never routed.
    #[test]
    fn cancel_after_activity_finished_changes_nothing() {
        let mut sim = Sim::new(Stall::Never);
        sim.make_resident(1, "a");
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.deliver(Event::Cancel { request: 1 });
        sim.deliver(Event::Cancel { request: 99 });
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        sim.run_until(DEADLINE_MS * 4);
        assert_eq!(sim.released_cells, vec!["a".to_string()]);
        assert_eq!(sim.state.presence_snapshot().activity.handed_off, 1);
    }
}

/// Every dormant wake re-reads ownership and claims epoch+1. This also closes
/// the resume-vs-release race from AckFenceV0.cfg: the new CAS wins or loses
/// against the old release at the bucket, so no resumed writer can remain in
/// the epoch the release can blank.
#[test]
fn a_wake_during_an_inflight_release_claims_a_new_epoch() {
    let mut sim = Sim::new(Stall::ReleaseOwner);
    sim.make_resident(1, "a");
    sim.deliver(Event::ActivityFinished { request: 1 });
    sim.settle();
    sim.deliver(Event::ReleaseAll);
    sim.settle();
    assert_eq!(sim.state.releasing(), 1, "the release write is in flight");
    let effects = celld_logic::on_event(
        &mut sim.state,
        Event::WakeHintAt {
            cell: "a".into(),
            now_mono_ms: sim.now_mono_ms,
        },
    );
    sim.state.validate().expect("core invariant");
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Restore { .. })),
        "the dormant fast path must not fire while releasing; got {effects:?}"
    );

    // Vehicle two: a pressure release without a drain admits the wake and
    // must resolve ownership rather than resume the released epoch.
    let mut sim = Sim::with_config(
        Stall::ReleaseOwner,
        Config {
            pressure: celld_logic::pressure::PressureConfig {
                high_bytes: Some(1),
                rss_hard_bytes: None,
            },
            ownership_on_evict: OwnershipOnEvict::Release,
            ..deadline_config(4, DEADLINE_MS)
        },
    );
    sim.make_resident(1, "a");
    sim.deliver(Event::ActivityFinished { request: 1 });
    sim.settle();
    sim.deliver(Event::LoadSampled {
        load: celld_logic::pressure::Load {
            resident_cells: 1,
            rss_bytes: 2,
            in_use_bytes: 2,
        },
        now_mono_ms: sim.now_mono_ms,
    });
    sim.settle();
    assert_eq!(
        sim.state.releasing(),
        1,
        "the pressure release is in flight"
    );
    let effects = celld_logic::on_event(
        &mut sim.state,
        Event::WakeHintAt {
            cell: "a".into(),
            now_mono_ms: sim.now_mono_ms,
        },
    );
    sim.state.validate().expect("core invariant");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ReadOwner { .. })),
        "every dormant wake must re-read ownership; got {effects:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Restore { .. })),
        "the dormant fast path must not fire while releasing; got {effects:?}"
    );
}
