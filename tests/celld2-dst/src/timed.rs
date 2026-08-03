//! Timed liveness for the core.
//!
//! The suite next door asks whether the core can ever do the wrong thing. This
//! asks whether it does the right thing *in time*. Both matter, and they fail
//! differently: a safety bug corrupts, a liveness bug hangs, and a hang looks
//! healthy to every assertion that only inspects the final state.
//!
//! celld learned this expensively. Its self-fence was defeated because the
//! renewal future parked inside its own lock, so nothing independent was left
//! to notice the lease had lapsed — a node that had lost authority went on
//! serving. The state was never wrong; it just never advanced. Only a clock
//! could have caught it.
//!
//! The core here is built so that cannot be argued about: `NodeLeaseFence` is
//! a separate timer armed at `ttl + 1`, and it fences unless a renewal has
//! actually succeeded. This module holds that claim to a clock.
//!
//! The simulation is a discrete-event loop over virtual time. Nothing sleeps;
//! the clock jumps to whichever is next, a timer the core armed or an
//! in-flight operation completing, so a test that would take a minute of real
//! time takes microseconds and is exactly reproducible.

use celld_logic::{Effect, Event, LeaseCasOutcome, NodeLeaseSpec, State, Timer};
use std::collections::BTreeMap;

use crate::{node_config, node_spec};

/// How the modelled object store behaves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Storage {
    /// Answers every operation after `latency_ms`.
    Healthy,
    /// Accepts operations and never answers. The shape that matters: a fast
    /// error is easy to handle, silence is what strands a node.
    BlackHole,
}

/// Deviations from the shipping executor, so each property can be shown to
/// depend on something real rather than passing by construction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bug {
    None,
    /// An executor that arms the renewal timer but never the fence timer.
    /// This is celld's original defect expressed against this architecture:
    /// renewal is the only thing watching the lease, so when renewal itself
    /// stops answering, nothing fences.
    DropFenceTimer,
}

/// One operation the core asked for, waiting to complete.
#[derive(Clone, Debug)]
enum Pending {
    ReadSelfNodeLease { op: u64 },
    CasNodeLease { op: u64 },
}

struct Sim {
    state: State,
    now_mono_ms: u64,
    now_ms: u64,
    storage: Storage,
    bug: Bug,
    latency_ms: u64,
    seq: u64,
    /// When the lease was last written successfully. The core measures the
    /// TTL from this, so a property about *when* it fences must too.
    last_ok_mono_ms: u64,
    /// Virtual-time schedules, keyed so the earliest is always first and ties
    /// break deterministically by insertion order.
    timers: BTreeMap<(u64, u64), Timer>,
    completions: BTreeMap<(u64, u64), Pending>,
}

impl Sim {
    fn new(ttl_ms: u64, storage: Storage, bug: Bug) -> (Self, NodeLeaseSpec) {
        let mut sim = Sim {
            state: State::new("timed-node", node_config(64)),
            now_mono_ms: 0,
            now_ms: 1_000,
            storage,
            bug,
            latency_ms: 5,
            seq: 0,
            last_ok_mono_ms: 0,
            timers: BTreeMap::new(),
            completions: BTreeMap::new(),
        };
        let spec = node_spec(ttl_ms);
        let effects = celld_logic::on_event(
            &mut sim.state,
            Event::StartNodeLease {
                now_ms: sim.now_ms,
                spec: spec.clone(),
            },
        );
        sim.absorb(effects);
        (sim, spec)
    }

    fn ticket(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// Turn the effects the core just emitted into future virtual-time events.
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
                Effect::ReadSelfNodeLease { op } => {
                    self.enqueue(Pending::ReadSelfNodeLease { op });
                }
                Effect::CasNodeLease { op, .. } => {
                    self.enqueue(Pending::CasNodeLease { op });
                }
                // Everything else is outside what these properties observe.
                _ => {}
            }
        }
    }

    fn enqueue(&mut self, pending: Pending) {
        if self.storage == Storage::BlackHole {
            // Accepted and never answered. No completion is scheduled, which
            // is the whole point: the core is left holding an operation that
            // will not come back.
            return;
        }
        let ticket = self.ticket();
        let at = self.now_mono_ms.saturating_add(self.latency_ms);
        self.completions.insert((at, ticket), pending);
    }

    fn next_at(&self) -> Option<u64> {
        let timer = self.timers.keys().next().map(|(at, _)| *at);
        let completion = self.completions.keys().next().map(|(at, _)| *at);
        match (timer, completion) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Advance to the next scheduled thing and deliver it. Returns false when
    /// nothing is scheduled, which is quiescence rather than progress.
    fn step(&mut self) -> bool {
        let Some(at) = self.next_at() else {
            return false;
        };
        self.now_ms = self.now_ms.saturating_add(at.saturating_sub(self.now_mono_ms));
        self.now_mono_ms = at;

        let timer_key = self.timers.keys().next().copied().filter(|(t, _)| *t == at);
        if let Some(key) = timer_key {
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

        let key = self
            .completions
            .keys()
            .next()
            .copied()
            .expect("a completion is due");
        let pending = self.completions.remove(&key).expect("completion present");
        let effects = match pending {
            Pending::ReadSelfNodeLease { op } => celld_logic::on_event(
                &mut self.state,
                Event::SelfNodeLeaseRead {
                    op,
                    now_ms: self.now_ms,
                    now_mono_ms: self.now_mono_ms,
                    result: Ok(None),
                },
            ),
            Pending::CasNodeLease { op } => {
                self.last_ok_mono_ms = self.now_mono_ms;
                celld_logic::on_event(
                &mut self.state,
                Event::NodeLeaseCasCompleted {
                    op,
                    now_mono_ms: self.now_mono_ms,
                    result: Ok(LeaseCasOutcome::Applied {
                        etag: format!("lease-{op}"),
                    }),
                },
                )
            }
        };
        self.absorb(effects);
        true
    }

    /// Run until `until_mono_ms`, or until nothing is left to do.
    fn run_until(&mut self, until_mono_ms: u64) {
        while self.next_at().is_some_and(|at| at <= until_mono_ms) {
            if !self.step() {
                return;
            }
        }
        self.now_ms = self
            .now_ms
            .saturating_add(until_mono_ms.saturating_sub(self.now_mono_ms));
        self.now_mono_ms = self.now_mono_ms.max(until_mono_ms);
    }

    /// The first instant at which the node had fenced, if it ever did.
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
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTL_MS: u64 = 10_000;

    /// Bring the lease to Held, so the properties below start from a node that
    /// genuinely holds authority rather than one that never obtained it.
    fn held(storage: Storage, bug: Bug) -> Sim {
        let (mut sim, _spec) = Sim::new(TTL_MS, Storage::Healthy, bug);
        // The read and the CAS both complete; authority is established.
        sim.run_until(sim.latency_ms * 4);
        assert!(
            sim.state.node_authoritative(),
            "the node must hold its lease before the property under test"
        );
        sim.storage = storage;
        sim
    }

    /// INV-FENCE-TIMELY. A node whose store stops answering must stop claiming
    /// authority within the lease TTL. Not eventually — by a deadline the rest
    /// of the fleet is entitled to rely on, because a peer takes the cell over
    /// once the lease lapses and two writers must never overlap.
    #[test]
    fn a_silent_store_fences_the_node_within_the_ttl() {
        let mut sim = held(Storage::BlackHole, Bug::None);
        let last_ok = sim.last_ok_mono_ms;
        let fenced_at = sim
            .run_until_fenced(sim.now_mono_ms + TTL_MS * 4)
            .expect("a node that cannot renew must fence");
        // Measured from the last successful lease write, which is what the
        // core measures: the lease is valid for a TTL from when it was
        // written, not from when the store happened to go quiet.
        let held_for = fenced_at - last_ok;
        assert!(
            held_for <= TTL_MS + 1_000,
            "kept authority {held_for}ms past its last write, TTL is {TTL_MS}ms"
        );
        // Two-sided on purpose. A core that fenced the moment one renewal
        // failed would satisfy the deadline above and make every transient
        // blip a fleet-visible ownership change.
        assert!(
            held_for > TTL_MS,
            "fenced {held_for}ms after its last write, before the lease lapsed"
        );
        assert!(
            !sim.state.node_authoritative(),
            "a fenced node must not report authority"
        );
    }

    /// TOOTH. The fence must not depend on renewal noticing anything. An
    /// executor that arms only the renewal timer leaves the node claiming
    /// authority forever once renewal itself stops answering — celld's
    /// original defect, which no amount of state inspection would catch.
    #[test]
    fn without_an_independent_fence_timer_the_node_never_fences() {
        let mut sim = held(Storage::BlackHole, Bug::DropFenceTimer);
        let started = sim.now_mono_ms;
        assert!(
            sim.run_until_fenced(started + TTL_MS * 4).is_none(),
            "this models the bug: without the fence timer nothing fences"
        );
        assert!(
            sim.state.node_authoritative(),
            "and the node is still claiming authority long past its TTL"
        );
    }

    /// INV-RENEWAL-HOLDS. The mirror image, and the reason the deadline above
    /// is not satisfied by a core that simply fences on a timer: a healthy
    /// store must keep the node authoritative indefinitely.
    #[test]
    fn a_healthy_store_never_fences_the_node() {
        let mut sim = held(Storage::Healthy, Bug::None);
        sim.run_until(TTL_MS * 10);
        assert!(
            !sim.state.is_fenced(),
            "a node renewing successfully must never fence"
        );
        assert!(sim.state.node_authoritative());
    }

    /// A store that recovers before the deadline must leave the node holding
    /// its lease. Without this, "fences within the TTL" could be satisfied by
    /// fencing on the first failed attempt, which would make every transient
    /// blip a fleet-visible ownership change.
    #[test]
    fn a_brief_outage_does_not_fence_the_node() {
        let mut sim = held(Storage::BlackHole, Bug::None);
        sim.run_until(sim.now_mono_ms + TTL_MS / 4);
        assert!(!sim.state.is_fenced(), "a short outage must not fence");
        sim.storage = Storage::Healthy;
        // Re-arm whatever the core asks for next, then let it recover.
        sim.run_until(sim.now_mono_ms + TTL_MS * 3);
        assert!(
            !sim.state.is_fenced(),
            "a node whose store came back must keep its lease"
        );
        assert!(
            sim.state.node_authoritative(),
            "and must still be able to serve"
        );
    }
}
