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
    CasOutcome, Config, Effect, Event, Failure, OpId, OwnershipOnEvict, Phase, RequestError,
    RestoreOutcome, State,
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
    stalled_restore: Option<u64>,
    fenced_requests: Vec<u64>,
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
            stalled_restore: None,
            fenced_requests: Vec::new(),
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
                Effect::Complete {
                    request,
                    result: Err(RequestError::NodeFenced),
                } => self.fenced_requests.push(request),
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
            !matches!(sim.phase("a"), Some(Phase::Resident { .. })),
            "a released cell is no longer resident, got {:?}",
            sim.phase("a")
        );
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
        let mut peak = sim.state.evicting();
        while sim.now_mono_ms <= DEADLINE_MS * 4 && sim.step() {
            peak = peak.max(sim.state.evicting());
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

    /// An active cell is skipped, not dropped. The drain releases it the
    /// moment its activity finishes, so in-flight requests finish on the
    /// node that is serving them and the cell still leaves before exit.
    #[test]
    fn a_drain_holds_the_active_cell_until_its_activity_finishes() {
        let mut sim = Sim::sized(Stall::Never, 2);
        sim.make_resident(1, "a");
        sim.make_resident(2, "b");
        sim.deliver(Event::ActivityFinished { request: 2 });
        sim.settle();
        sim.deliver(Event::ReleaseAll);
        sim.run_until(DEADLINE_MS);
        assert_eq!(
            sim.released_cells,
            vec!["b".to_string()],
            "only the idle cell may be handed off while a is serving"
        );
        assert!(
            matches!(sim.phase("a"), Some(Phase::Resident { .. })),
            "the active cell must keep serving through the drain, got {:?}",
            sim.phase("a")
        );
        sim.deliver(Event::ActivityFinished { request: 1 });
        sim.run_until(DEADLINE_MS * 2);
        assert_eq!(
            sim.released_cells,
            vec!["b".to_string(), "a".to_string()],
            "the drain must pick the cell up the moment it goes idle"
        );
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
            matches!(sim.phase("a"), Some(Phase::Inactive)),
            "the released cell is forgotten, got {:?}",
            sim.phase("a")
        );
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
            matches!(sim.phase("a"), Some(Phase::Inactive)),
            "the dormant cell is forgotten once its record is blanked, got {:?}",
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
            matches!(sim.phase("a"), Some(Phase::Inactive)),
            "the retried release settles the cell, got {:?}",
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
            matches!(sim.phase("a"), Some(Phase::Inactive)),
            "the rejected cell is forgotten, got {:?}",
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

/// The resume-vs-release race (AckFenceV0.cfg, found 2026-08-13): a dormant
/// cell whose release write is still in flight must not resume at its old
/// epoch. The release can land after the resume and hand the record to a
/// successor whose released-record path skips node-log recovery, so a
/// fleet-proof ack taken by the resumed cell would be lost — C1's read does
/// not save it, because its argument assumed uploads precede the read and
/// write-behind broke that. The core re-reads ownership instead; the claim
/// that follows re-keys the cell to epoch+1 by CAS, settling the race at
/// the bucket. The waker is the sharp instance: it is not gated on drain.
#[test]
fn a_wake_during_an_inflight_release_reads_ownership_instead_of_resuming() {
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
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ReadOwner { .. })),
        "an in-flight release forbids the same-epoch resume; got {effects:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Restore { .. })),
        "the dormant fast path must not fire while releasing; got {effects:?}"
    );
}
