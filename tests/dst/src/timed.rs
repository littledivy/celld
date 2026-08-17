//! Timed liveness for the node lease.
//!
//! The suite next door asks whether the core can ever do the wrong thing. This
//! asks whether it does the right thing *in time*. The two fail differently: a
//! safety bug corrupts, a liveness bug hangs, and a hang looks healthy to every
//! assertion that only inspects final state.
//!
//! celld learned this expensively. Its self-fence was defeated because the
//! renewal future parked inside its own lock, leaving nothing independent to
//! notice the lease had lapsed, so a node that had lost authority kept serving.
//! The state was never wrong; it just never advanced. Only a clock catches that.
//!
//! This core is built so the question cannot be argued: `NodeLeaseFence` is a
//! separate timer armed at `ttl + 1` that fences unless a renewal actually
//! succeeded. What follows holds that claim to a virtual clock.
//!
//! # What this does and does not prove
//!
//! It drives the real `celld_logic::on_event` and the real timers the core
//! arms, against a modelled executor and a modelled store. So it proves the
//! *core* schedules and honours an independent fence. It cannot prove the
//! shipping Tokio executor keeps polling that timer while an S3 future is hung
//! — that needs a black-box process test, and the two are complementary.
//!
//! # Modelling rules
//!
//! * The store is coherent: it holds a record and an ETag, and a CAS is
//!   accepted only when its guard matches. A store answering `None` to every
//!   read cannot express a stale generation or a read-back.
//! * An outage is an interval, not a flag, so it can begin while an operation
//!   is already in flight, and it comes in two shapes because the core treats
//!   them completely differently. A store that ERRORS produces an event, and
//!   the core re-arms a renewal after `ttl/3`. A store that goes SILENT
//!   produces no event at all, and nothing in the core retries an outstanding
//!   operation — so a hung renewal fences at the TTL even if the store comes
//!   back. Modelling only one of these hides half the behaviour.
//! * Every scenario runs under both same-instant orderings. When a timer and
//!   an I/O completion land on the same virtual millisecond, Tokio promises no
//!   order, so neither may these properties.
//!
//! The first version of this file got the second rule wrong: its outage sat
//! entirely between operations, so the failing store was never actually
//! touched. It would have passed with recovery completely broken.

use celld_logic::{
    CasGuard, Effect, Event, Failure, LeaseCasOutcome, NodeLeaseRecord, State, Timer,
};
use std::collections::BTreeMap;

use crate::{node_config, node_spec};

/// Which of a timer and an I/O completion due at the same instant goes first.
/// The real executor promises nothing here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    TimerFirst,
    IoFirst,
}

const ORDERS: [Order; 2] = [Order::TimerFirst, Order::IoFirst];

/// Deviations from the shipping executor, so a property can be shown to depend
/// on something real rather than passing by construction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bug {
    None,
    /// An executor that arms the renewal timer but never the fence timer:
    /// renewal becomes the only thing watching the lease, so when renewal
    /// itself stops answering nothing fences. celld's original defect.
    DropFenceTimer,
}

/// One operation the core asked for, waiting to complete.
#[derive(Clone, Debug)]
enum Pending {
    Read {
        op: u64,
    },
    Cas {
        op: u64,
        guard: CasGuard,
        record: NodeLeaseRecord,
    },
}

/// How a store misbehaves during an outage. The distinction is not cosmetic:
/// an error is an event the core can act on, silence is the absence of one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fault {
    /// Answers with a definite failure. The core re-arms a renewal.
    Error,
    /// Answers nothing, ever. Nothing retries the outstanding operation.
    Silence,
}

/// A modelled object store: one lease object, plus a window of misbehaviour.
struct Store {
    lease: Option<NodeLeaseRecord>,
    next_etag: u64,
    /// Half-open `[start, end)` interval, in monotonic ms, and its shape.
    outage: Option<(u64, u64, Fault)>,
}

impl Store {
    fn fault_at(&self, at_mono_ms: u64) -> Option<Fault> {
        self.outage
            .filter(|(start, end, _)| at_mono_ms >= *start && at_mono_ms < *end)
            .map(|(_, _, fault)| fault)
    }

    /// The fault an operation spanning `[issued, completes]` runs into, if
    /// any. Checked across the whole window so an outage that begins
    /// mid-flight still catches the operation already in it.
    fn fault_across(&self, issued_at: u64, completes_at: u64) -> Option<Fault> {
        (issued_at..=completes_at).find_map(|at| self.fault_at(at))
    }
}

struct Sim {
    state: State,
    now_mono_ms: u64,
    now_ms: u64,
    store: Store,
    bug: Bug,
    order: Order,
    latency_ms: u64,
    seq: u64,
    /// When the lease was last written successfully, at the *completion* of
    /// the CAS. The core anchors its fence to the instant `expires_ms` was
    /// sampled -- before the round trip -- so this trails the anchor by the
    /// store latency; properties about *when* the node fences compare against
    /// the published expiry, not this.
    last_ok_mono_ms: u64,
    timers: BTreeMap<(u64, u64), Timer>,
    completions: BTreeMap<(u64, u64), Pending>,
    /// Operations that will answer with a definite failure.
    failures: BTreeMap<(u64, u64), Pending>,
    /// Effects the model does not otherwise consume, so tests can assert what
    /// fencing actually did rather than only the flag it set.
    observed: Vec<Effect>,
}

impl Sim {
    fn new(ttl_ms: u64, order: Order, bug: Bug) -> Self {
        let mut sim = Sim {
            state: State::new("timed-node", node_config(64)),
            now_mono_ms: 0,
            now_ms: 1_000,
            store: Store {
                lease: None,
                next_etag: 1,
                outage: None,
            },
            bug,
            order,
            latency_ms: 5,
            seq: 0,
            last_ok_mono_ms: 0,
            timers: BTreeMap::new(),
            completions: BTreeMap::new(),
            failures: BTreeMap::new(),
            observed: Vec::new(),
        };
        let effects = celld_logic::on_event(
            &mut sim.state,
            Event::StartNodeLease {
                now_ms: sim.now_ms,
                now_mono_ms: 0,
                spec: node_spec(ttl_ms),
            },
        );
        sim.absorb(effects);
        sim
    }

    /// Establish authority against a healthy store before the property under
    /// test begins, so scenarios start from a node that genuinely holds a
    /// lease rather than one that never obtained one.
    fn held(ttl_ms: u64, order: Order, bug: Bug) -> Self {
        let mut sim = Sim::new(ttl_ms, order, bug);
        sim.run_until(sim.latency_ms * 4);
        assert!(
            sim.state.node_authoritative(),
            "the node must hold its lease before the property under test"
        );
        assert!(sim.last_ok_mono_ms > 0, "the lease must have been written");
        sim
    }

    fn ticket(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn absorb(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::ScheduleTimer { timer, at_mono_ms } => {
                    if self.bug == Bug::DropFenceTimer
                        && matches!(timer, Timer::NodeLeaseFence { .. })
                    {
                        continue;
                    }
                    let ticket = self.ticket();
                    self.timers.insert((at_mono_ms, ticket), timer);
                }
                Effect::ReadSelfNodeLease { op } => self.issue(Pending::Read { op }),
                Effect::CasNodeLease {
                    op, guard, record, ..
                } => self.issue(Pending::Cas { op, guard, record }),
                other => self.observed.push(other),
            }
        }
    }

    fn issue(&mut self, pending: Pending) {
        let issued = self.now_mono_ms;
        let at = issued.saturating_add(self.latency_ms);
        match self.store.fault_across(issued, at) {
            // Accepted and never answered: the core is left holding an
            // operation that will not come back, and re-arms nothing.
            Some(Fault::Silence) => {}
            Some(Fault::Error) => {
                let ticket = self.ticket();
                self.failures.insert((at, ticket), pending);
            }
            None => {
                let ticket = self.ticket();
                self.completions.insert((at, ticket), pending);
            }
        }
    }

    fn next_at(&self) -> Option<u64> {
        [
            self.timers.keys().next().map(|(at, _)| *at),
            self.completions.keys().next().map(|(at, _)| *at),
            self.failures.keys().next().map(|(at, _)| *at),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn step(&mut self) -> bool {
        let Some(at) = self.next_at() else {
            return false;
        };
        self.now_ms = self
            .now_ms
            .saturating_add(at.saturating_sub(self.now_mono_ms));
        self.now_mono_ms = at;

        let timer_due = self.timers.keys().next().is_some_and(|(t, _)| *t == at);
        let io_due = self
            .completions
            .keys()
            .next()
            .is_some_and(|(t, _)| *t == at)
            || self.failures.keys().next().is_some_and(|(t, _)| *t == at);
        let take_timer = match (timer_due, io_due) {
            (true, true) => self.order == Order::TimerFirst,
            (timer, _) => timer,
        };

        let effects = if take_timer {
            let key = *self.timers.keys().next().expect("timer due");
            let timer = self.timers.remove(&key).expect("timer present");
            celld_logic::on_event(
                &mut self.state,
                Event::TimerFired {
                    timer,
                    now_ms: self.now_ms,
                    now_mono_ms: self.now_mono_ms,
                },
            )
        } else if self
            .completions
            .keys()
            .next()
            .is_some_and(|(t, _)| *t == at)
        {
            let key = *self.completions.keys().next().expect("completion due");
            let pending = self.completions.remove(&key).expect("completion present");
            self.deliver(pending)
        } else {
            let key = *self.failures.keys().next().expect("failure due");
            let pending = self.failures.remove(&key).expect("failure present");
            self.fail(pending)
        };
        self.absorb(effects);
        true
    }

    /// A definite failure: the operation did not commit, and the core is free
    /// to retry it.
    fn fail(&mut self, pending: Pending) -> Vec<Effect> {
        match pending {
            Pending::Read { op } => celld_logic::on_event(
                &mut self.state,
                Event::SelfNodeLeaseRead {
                    op,
                    now_ms: self.now_ms,
                    now_mono_ms: self.now_mono_ms,
                    result: Err(Failure::Definite),
                },
            ),
            Pending::Cas { op, record, .. } => celld_logic::on_event(
                &mut self.state,
                Event::NodeLeaseCasCompleted {
                    op,
                    now_mono_ms: self.now_mono_ms,
                    result: Err(Failure::Definite),
                    stamped_log_state: record.log_state,
                },
            ),
        }
    }

    fn deliver(&mut self, pending: Pending) -> Vec<Effect> {
        match pending {
            Pending::Read { op } => {
                let record = self.store.lease.clone();
                celld_logic::on_event(
                    &mut self.state,
                    Event::SelfNodeLeaseRead {
                        op,
                        now_ms: self.now_ms,
                        now_mono_ms: self.now_mono_ms,
                        result: Ok(record),
                    },
                )
            }
            Pending::Cas {
                op,
                guard,
                mut record,
            } => {
                let current = self.store.lease.as_ref().map(|held| held.etag.clone());
                let accepted = match (&guard, &current) {
                    (CasGuard::Absent, None) => true,
                    (CasGuard::Match(want), Some(have)) => want == have,
                    _ => false,
                };
                // The simulated shell stamps what it actually wrote, like
                // the engine's serialization-time snapshot does.
                let stamped_log_state = record.log_state;
                let outcome = if accepted {
                    let etag = format!("lease-e{}", self.store.next_etag);
                    self.store.next_etag += 1;
                    record.etag = etag.clone();
                    self.store.lease = Some(record);
                    self.last_ok_mono_ms = self.now_mono_ms;
                    LeaseCasOutcome::Applied { etag }
                } else {
                    LeaseCasOutcome::Rejected
                };
                celld_logic::on_event(
                    &mut self.state,
                    Event::NodeLeaseCasCompleted {
                        op,
                        now_mono_ms: self.now_mono_ms,
                        result: Ok(outcome),
                        stamped_log_state,
                    },
                )
            }
        }
    }

    fn run_until(&mut self, until_mono_ms: u64) {
        while self.next_at().is_some_and(|at| at <= until_mono_ms) {
            if !self.step() {
                break;
            }
        }
        if self.now_mono_ms < until_mono_ms {
            self.now_ms = self.now_ms.saturating_add(until_mono_ms - self.now_mono_ms);
            self.now_mono_ms = until_mono_ms;
        }
    }

    /// The instant at which the node had fenced, if it ever did.
    fn run_until_fenced(&mut self, deadline_mono_ms: u64) -> Option<u64> {
        while !self.state.is_fenced() {
            if self.next_at().is_none_or(|at| at > deadline_mono_ms) {
                self.run_until(deadline_mono_ms);
                return self.state.is_fenced().then_some(self.now_mono_ms);
            }
            self.step();
        }
        Some(self.now_mono_ms)
    }

    fn halted(&self) -> bool {
        self.observed
            .iter()
            .any(|effect| matches!(effect, Effect::Halt { .. }))
    }

    /// The deadline every peer reads from the lease now in the store, on the
    /// monotonic clock. Wall and mono advance in lockstep from a 1_000 offset,
    /// so the record's `expires_ms` maps directly. This is the instant the
    /// fence must fire: not later, since a peer takes over then, and not
    /// meaningfully earlier, since that forfeits availability.
    fn published_expiry_mono(&self) -> u64 {
        self.store
            .lease
            .as_ref()
            .expect("a lease is published")
            .expires_ms
            - 1_000
    }

    /// When the core will next touch the store, so a scenario can place an
    /// outage across that operation instead of harmlessly beside it.
    fn next_renewal_at(&self) -> u64 {
        self.timers
            .iter()
            .filter(|(_, timer)| matches!(timer, Timer::NodeLeaseRenew { .. }))
            .map(|((at, _), _)| *at)
            .next()
            .expect("a held lease always has a renewal armed")
    }

    /// Break the store from just before its next renewal until `until`, so the
    /// fault actually intersects an operation rather than sitting beside one.
    fn break_across_next_renewal(&mut self, until: u64, fault: Fault) {
        let renewal = self.next_renewal_at();
        self.store.outage = Some((renewal.saturating_sub(1), until, fault));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTL_MS: u64 = 10_000;
    /// The core arms the fence at exactly `last_ok + ttl` -- the published
    /// deadline. A peer treats the lease as live only while
    /// `expires_ms > now_ms`, so authority must end the instant `now` reaches
    /// the expiry, not one millisecond after it (TLC counterexample BUG-1,
    /// Heyang Zhou: the old `ttl + 1` overlapped a takeover already entitled
    /// to proceed). Virtual time has no scheduler jitter, so the deadline is
    /// exact; a loose bound would hide a substantial regression.
    const FENCE_AFTER: u64 = TTL_MS;

    /// INV-FENCE-TIMELY. A store that goes silent across the renewal costs the
    /// node its authority exactly when the lease lapses — not later, since a
    /// peer takes the cell over then and two writers must never overlap, and
    /// not earlier, since fencing on the first failed attempt would turn every
    /// transient blip into a fleet-visible ownership change.
    #[test]
    fn a_silent_store_fences_the_node_when_the_lease_lapses() {
        for order in ORDERS {
            let mut sim = Sim::held(TTL_MS, order, Bug::None);
            sim.break_across_next_renewal(u64::MAX, Fault::Silence);
            let last_ok = sim.last_ok_mono_ms;

            let expiry = sim.published_expiry_mono();
            let fenced_at = sim
                .run_until_fenced(last_ok + TTL_MS * 4)
                .unwrap_or_else(|| panic!("{order:?}: a node that cannot renew must fence"));

            assert_eq!(
                fenced_at, expiry,
                "{order:?}: fenced at {fenced_at}, published expiry {expiry}",
            );
            assert!(
                !sim.state.node_authoritative(),
                "{order:?}: a fenced node must not report authority"
            );
            assert!(sim.halted(), "{order:?}: fencing must halt the process");
        }
    }

    /// The same deadline holds when the store answers with errors rather than
    /// silence. The core retries every `ttl/3` and none of those retries may
    /// extend the lease it never managed to write.
    #[test]
    fn an_erroring_store_fences_on_the_same_deadline() {
        for order in ORDERS {
            let mut sim = Sim::held(TTL_MS, order, Bug::None);
            sim.break_across_next_renewal(u64::MAX, Fault::Error);
            let last_ok = sim.last_ok_mono_ms;

            let expiry = sim.published_expiry_mono();
            let fenced_at = sim
                .run_until_fenced(last_ok + TTL_MS * 4)
                .unwrap_or_else(|| panic!("{order:?}: repeated failure must fence"));

            assert_eq!(fenced_at, expiry, "{order:?}");
            assert!(sim.halted(), "{order:?}: fencing must halt the process");
        }
    }

    /// TOOTH, updated for the freshness predicate. Without the fence timer
    /// nothing halts — that liveness is what the timer buys, and dropping it
    /// must be visible here. But safety no longer rides on the timer:
    /// `node_authoritative` compares the monotonic clock against the lease
    /// anchor at ask time, so a request arriving after the published expiry
    /// is refused even though no fence ever fired. (The bare
    /// `node_authoritative()` call goes stale-true only because no event has
    /// advanced the core's clock — every real request carries `now_mono_ms`
    /// and advances it before the check.)
    #[test]
    fn without_the_fence_timer_nothing_halts_but_authority_still_expires() {
        for order in ORDERS {
            let mut sim = Sim::held(TTL_MS, order, Bug::DropFenceTimer);
            sim.break_across_next_renewal(u64::MAX, Fault::Silence);
            let last_ok = sim.last_ok_mono_ms;

            assert!(
                sim.run_until_fenced(last_ok + TTL_MS * 4).is_none(),
                "{order:?}: without the fence timer nothing fences"
            );
            let refused = celld_logic::on_event(
                &mut sim.state,
                Event::RequestAt {
                    request: 999,
                    cell: "past-expiry".into(),
                    now_ms: sim.now_ms,
                    now_mono_ms: sim.now_mono_ms,
                },
            );
            assert!(
                matches!(
                    refused.as_slice(),
                    [Effect::Complete {
                        result: Err(celld_logic::RequestError::NodeUnavailable),
                        ..
                    }]
                ),
                "{order:?}: a request after the published expiry must be \
                 refused even with no fence: {refused:?}"
            );
            assert!(
                !sim.state.node_authoritative(),
                "{order:?}: the request advanced the clock; authority is gone"
            );
        }
    }

    /// INV-RENEWAL-HOLDS. The mirror image, and the reason the deadline above
    /// is not satisfied by a core that simply fences on a timer.
    #[test]
    fn a_healthy_store_never_fences_the_node() {
        for order in ORDERS {
            let mut sim = Sim::held(TTL_MS, order, Bug::None);
            sim.run_until(TTL_MS * 10);
            assert!(
                !sim.state.is_fenced(),
                "{order:?}: renewals were succeeding"
            );
            assert!(sim.state.node_authoritative());
            assert!(!sim.halted(), "{order:?}: nothing should have halted");
        }
    }

    /// A store that ERRORS across a renewal and then recovers inside the TTL
    /// must leave the node holding its lease. The outage deliberately opens
    /// before the renewal so the failing store is actually touched; an outage
    /// that merely sits between operations proves nothing.
    #[test]
    fn an_erroring_renewal_recovers_when_the_store_returns() {
        for order in ORDERS {
            let mut sim = Sim::held(TTL_MS, order, Bug::None);
            let last_ok = sim.last_ok_mono_ms;
            let renewal = sim.next_renewal_at();
            sim.break_across_next_renewal(renewal + TTL_MS / 4, Fault::Error);

            sim.run_until(last_ok + TTL_MS * 3);

            assert!(
                !sim.state.is_fenced(),
                "{order:?}: the store came back inside the TTL, so the lease holds"
            );
            assert!(
                sim.last_ok_mono_ms > last_ok,
                "{order:?}: the lease must have been written again after recovery"
            );
            assert!(
                sim.state.node_authoritative(),
                "{order:?}: and the node can still serve"
            );
        }
    }

    /// A characteristic worth pinning rather than discovering later: nothing
    /// retries an operation that never answers. `Timer::NodeLeaseRenew` issues
    /// a write and re-arms only when that write completes, so a renewal lost
    /// to silence is never reissued and the node fences at the TTL even though
    /// the store recovered almost immediately.
    ///
    /// This is safe — fail-closed — but it is the whole argument for giving
    /// effects a deadline: on the lease path a hang costs the node, and on a
    /// request path the same shape would simply hang.
    #[test]
    fn a_silent_renewal_is_never_reissued_even_if_the_store_returns() {
        for order in ORDERS {
            let mut sim = Sim::held(TTL_MS, order, Bug::None);
            let last_ok = sim.last_ok_mono_ms;
            let renewal = sim.next_renewal_at();
            // Silence covers one renewal and lifts almost immediately.
            sim.break_across_next_renewal(renewal + 1, Fault::Silence);

            let expiry = sim.published_expiry_mono();
            let fenced_at = sim.run_until_fenced(last_ok + TTL_MS * 4);

            assert_eq!(
                fenced_at,
                Some(expiry),
                "{order:?}: a lost renewal is not retried, so the lease lapses"
            );
        }
    }

    /// What decides the lease is not when the store came back but whether a
    /// retry lands before the fence. The core re-arms after `ttl/3`, so a
    /// store that recovers between retries buys nothing until the next one.
    /// Both directions are asserted; either alone is satisfied by a core that
    /// always fences or never does.
    #[test]
    fn the_lease_survives_only_if_a_retry_lands_before_the_fence() {
        for order in ORDERS {
            // Recovers with retries still to come: one of them renews.
            let mut early = Sim::held(TTL_MS, order, Bug::None);
            let last_ok = early.last_ok_mono_ms;
            early.break_across_next_renewal(last_ok + TTL_MS / 2, Fault::Error);
            early.run_until(last_ok + TTL_MS * 3);
            assert!(
                !early.state.is_fenced(),
                "{order:?}: a retry had room to land, so the lease holds"
            );
            assert!(
                early.last_ok_mono_ms > last_ok,
                "{order:?}: and it was actually rewritten"
            );

            // Recovers with no time left for a round trip before the fence.
            let mut late = Sim::held(TTL_MS, order, Bug::None);
            let last_ok = late.last_ok_mono_ms;
            late.break_across_next_renewal(last_ok + FENCE_AFTER - 1, Fault::Error);
            late.run_until(last_ok + TTL_MS * 3);
            assert!(
                late.state.is_fenced(),
                "{order:?}: no retry could complete before the lease lapsed"
            );
            assert_eq!(
                late.last_ok_mono_ms, last_ok,
                "{order:?}: and nothing was written after the original lease"
            );
        }
    }
}
