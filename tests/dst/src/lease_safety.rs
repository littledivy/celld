//! The TLC counterexamples from Heyang Zhou's lease-safety review
//! (losfair/celld `tla-lease-safety-final`, pinned a5443ef8), ported as
//! DST scenarios so each fix is ratcheted in the harness that runs
//! per-commit. The model gave every node a perfect shared clock, so
//! none of these traces needs skew to occur; each was a real shipped
//! bug (wiki/designs/coordination-hardening.md).
//!
//! BUG-1  fence deadline anchored to the lease CAS's completion while
//!        `expires_ms` was sampled before the round trip.
//! BUG-2  a renewal landing at/after the prior expiry resurrected the
//!        lease behind a peer's in-flight takeover.
//! BUG-3  an initial acquisition slower than the TTL installed a lease
//!        already dead to every peer.
//! BUG-4  a continuous node whose first acquisition failed served
//!        nothing forever.

use super::op;
use celld_logic::{
    on_event, Effect, Event, Failure, HaltReason, LeaseCasOutcome, NodeLeaseMode, NodeLeaseSpec,
    RequestError, State, Timer,
};

const TTL_MS: u64 = 90;

fn state() -> State {
    State::new("n1", super::node_config(4))
}

fn spec() -> NodeLeaseSpec {
    NodeLeaseSpec {
        addr: "127.0.0.1:8787".into(),
        peer_protocol: 2,
        generation: "generation-1".into(),
        resume_generation: None,
        ttl_ms: TTL_MS,
        mode: NodeLeaseMode::Continuous,
        linger_ms: 0,
    }
}

fn one(effects: Vec<Effect>) -> Effect {
    assert_eq!(effects.len(), 1, "expected one effect: {effects:?}");
    effects.into_iter().next().unwrap()
}

/// Drive a continuous node to a held lease whose acquisition CAS lands
/// `round_trip_ms` after `expires_ms` was sampled. Returns the timer
/// effects the install produced.
fn acquire_with_round_trip(state: &mut State, round_trip_ms: u64) -> Vec<Effect> {
    let read = one(on_event(
        state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec: spec(),
        },
    ));
    let write = one(on_event(
        state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_000,
            now_mono_ms: 0,
            result: Ok(None),
        },
    ));
    on_event(
        state,
        Event::NodeLeaseCasCompleted {
            op: op(&write),
            now_mono_ms: round_trip_ms,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "lease-e1".into(),
            }),
            stamped_log_state: None,
        },
    )
}

// ── BUG-1: the fence deadline is anchored to the sample, not the write ──────

/// `expires_ms` is computed from the instant the acquisition began; the
/// record the fleet reads expires at anchor + ttl. A fence timer anchored
/// to the CAS's completion instead would let this node serve for the whole
/// round trip after every peer is entitled to declare it dead.
#[test]
fn the_fence_deadline_is_anchored_to_the_sample_not_the_cas_completion() {
    let mut state = state();
    // The acquisition round trip takes 40ms of the 90ms TTL.
    let timers = acquire_with_round_trip(&mut state, 40);
    assert!(state.node_authoritative());
    assert_eq!(
        timers,
        vec![
            Effect::ScheduleTimer {
                timer: Timer::NodeLeaseRenew { generation: 1 },
                at_mono_ms: TTL_MS / 3,
            },
            // anchor(0) + ttl(90), NOT completion(40) + ttl + 1 = 131.
            Effect::ScheduleTimer {
                timer: Timer::NodeLeaseFence { generation: 1 },
                at_mono_ms: TTL_MS,
            },
        ]
    );
}

/// The other half of BUG-1: authority ends the instant `now` reaches the
/// published expiry. A peer's liveness test is `expires_ms > now_ms`, so
/// serving through the equality millisecond overlaps an entitled takeover.
#[test]
fn the_fence_fires_at_the_published_expiry_exactly() {
    let mut state = state();
    acquire_with_round_trip(&mut state, 0);
    let effects = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseFence { generation: 1 },
            now_ms: 1_000 + TTL_MS,
            now_mono_ms: TTL_MS,
        },
    );
    assert!(
        effects.contains(&Effect::Halt {
            code: 3,
            reason: HaltReason::NodeLeaseExpired,
        }),
        "at now - last_ok == ttl the node must fence, not keep serving: \
         {effects:?}"
    );
    assert!(!state.node_authoritative());
}

// ── BUG-2: a renewal landing after the expiry fences, never resurrects ──────

/// The renewal CAS is guarded on the lease record's own ETag, which no
/// peer contends, so it succeeds even when the lease it replaces has
/// already expired -- and it cannot retract a takeover already in flight,
/// because the peer's ownership CAS guards the *ownership* record's ETag,
/// which a resident owner never touches. TLC's trace ends with two nodes
/// serving one cell. A late-landing renewal is a fence, not a hiccup.
#[test]
fn a_renewal_landing_after_the_expiry_fences_instead_of_resurrecting() {
    let mut state = state();
    acquire_with_round_trip(&mut state, 0);
    let renew = one(on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 1 },
            now_ms: 1_030,
            now_mono_ms: TTL_MS / 3,
        },
    ));
    assert!(matches!(
        renew,
        Effect::CasNodeLease {
            authority_expires_ms: Some(1_090),
            ..
        }
    ));
    // The write succeeds -- but lands 5ms after the prior lease expired,
    // when every peer was already entitled to seize this node's cells.
    let effects = on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&renew),
            now_mono_ms: TTL_MS + 5,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "lease-e2".into(),
            }),
            stamped_log_state: None,
        },
    );
    assert!(
        effects.contains(&Effect::Halt {
            code: 3,
            reason: HaltReason::NodeLeaseExpired,
        }),
        "a lease that lapsed must not be resurrected by a late write: \
         {effects:?}"
    );
    assert!(!state.node_authoritative());
}

/// A renew timer that fires after its lease already lapsed is not a
/// renewal opportunity either: authority is gone, and issuing the write
/// could resurrect the record behind a peer's in-flight takeover.
#[test]
fn a_late_renew_timer_fences_rather_than_writing() {
    let mut state = state();
    acquire_with_round_trip(&mut state, 0);
    // The renew timer itself is delivered after the expiry.
    let effects = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 1 },
            now_ms: 1_000 + TTL_MS + 5,
            now_mono_ms: TTL_MS + 5,
        },
    );
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::CasNodeLease { .. })),
        "no lease write may be issued after the lapse: {effects:?}"
    );
    assert!(effects.contains(&Effect::Halt {
        code: 3,
        reason: HaltReason::NodeLeaseExpired,
    }));
}

// ── BUG-3: an initial acquisition that lands expired is not installed ───────

/// The initial acquisition is two round trips (self-read, then CAS) and
/// `expires_ms` is sampled before both. Landing at or past the TTL means
/// the record is already dead to every peer; installing it would drain
/// the parked requests inline, ahead of the past-due fence timer. There
/// is nothing to fence -- the node owns nothing -- so the waiters fail
/// and the retry state takes over.
#[test]
fn an_initial_acquisition_landing_expired_is_not_installed() {
    let mut state = state();
    let effects = acquire_with_round_trip(&mut state, TTL_MS + 5);
    assert!(
        !state.node_authoritative(),
        "an expired lease must never become authority"
    );
    // No fence -- the node never served -- and a retry is armed at the
    // renewal cadence, because nothing else will ever ask again.
    assert!(!effects
        .iter()
        .any(|effect| matches!(effect, Effect::Halt { .. })));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::ScheduleTimer {
                timer: Timer::NodeLeaseRenew { .. },
                ..
            }
        )),
        "the failed install must arm a retry: {effects:?}"
    );
}

// ── BUG-4: a failed first acquisition retries instead of dying ──────────────

/// `StartNodeLease` is emitted exactly once, at process start. Without a
/// retry state, one rate-limited bucket response at startup left the
/// process up, holding no authority, answering every request
/// `NodeUnavailable` for as long as it ran. TLC's counterexample is three
/// states: start, one failed read, stutter forever.
#[test]
fn a_failed_initial_acquisition_retries_instead_of_dying() {
    let mut state = state();
    let read = one(on_event(
        &mut state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec: spec(),
        },
    ));
    let write = one(on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_000,
            now_mono_ms: 0,
            result: Ok(None),
        },
    ));
    let effects = on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&write),
            now_mono_ms: 1,
            result: Err(Failure::Definite),
            stamped_log_state: None,
        },
    );
    let retry_at = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::ScheduleTimer {
                timer: Timer::NodeLeaseRenew { generation },
                at_mono_ms,
            } => Some((*generation, *at_mono_ms)),
            _ => None,
        })
        .expect("a continuous node's failed first acquisition must arm a retry");
    assert_eq!(retry_at.1, 1 + TTL_MS / 3);
    // Requests parked on the acquisition fail now rather than hanging.
    // (None were parked in this trace; the retry is the point.)
    // The retry timer re-enters acquisition from the top.
    let reacquire = one(on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew {
                generation: retry_at.0,
            },
            now_ms: 1_031,
            now_mono_ms: retry_at.1,
        },
    ));
    assert!(
        matches!(reacquire, Effect::ReadSelfNodeLease { .. }),
        "the retry must restart acquisition: {reacquire:?}"
    );
    // And a request arriving between the failure and the retry is refused
    // rather than hung.
    let refused = one(on_event(
        &mut state,
        Event::Request {
            request: 9,
            cell: "a".into(),
        },
    ));
    assert!(matches!(
        refused,
        Effect::Complete {
            request: 9,
            result: Err(RequestError::NodeUnavailable),
        }
    ));
}

#[cfg(test)]
mod folded_readback_tests {
    use celld_logic::{
        on_event, Effect, Event, LeaseCasOutcome, NodeLeaseMode, NodeLeaseRecord, NodeLeaseSpec,
        State, Timer,
    };

    use crate::{node_config, one, op};

    /// The ambiguous-renewal readback must see a recovery fence (cold
    /// review, S2): write_dead_record preserves node, addr, expires,
    /// protocol, and generation, so the ONLY field that distinguishes
    /// "our record, untouched" from "our record, CASed to recovering by
    /// a peer" is the folded log state. A readback that ignored it
    /// adopted recovery's etag, resumed authority, and the next renewal
    /// un-fenced the recovery. Any log-state difference is authority
    /// loss.
    #[test]
    fn an_ambiguous_renewal_readback_treats_a_recovery_fence_as_authority_loss() {
        let mut state = State::new("n1", node_config(4));
        let read = one(on_event(
            &mut state,
            Event::StartNodeLease {
                now_mono_ms: 0,
                now_ms: 1_000,
                spec: NodeLeaseSpec {
                    addr: "127.0.0.1:8787".into(),
                    peer_protocol: 2,
                    generation: "generation-1".into(),
                    resume_generation: None,
                    ttl_ms: 90,
                    mode: NodeLeaseMode::Continuous,
                    linger_ms: 0,
                },
            },
        ));
        let write = one(on_event(
            &mut state,
            Event::SelfNodeLeaseRead {
                op: op(&read),
                now_ms: 1_000,
                now_mono_ms: 0,
                result: Ok(None),
            },
        ));
        let held = on_event(
            &mut state,
            Event::NodeLeaseCasCompleted {
                op: op(&write),
                now_mono_ms: 0,
                result: Ok(LeaseCasOutcome::Applied {
                    etag: "lease-e1".into(),
                }),
                stamped_log_state: None,
            },
        );
        assert!(state.node_authoritative());
        let renew_generation = held
            .iter()
            .find_map(|effect| match effect {
                Effect::ScheduleTimer {
                    timer: Timer::NodeLeaseRenew { generation },
                    ..
                } => Some(*generation),
                _ => None,
            })
            .expect("a held lease schedules its renewal");

        // The renewal fires and its CAS comes back ambiguous.
        let renew = on_event(
            &mut state,
            Event::TimerFired {
                timer: Timer::NodeLeaseRenew {
                    generation: renew_generation,
                },
                now_ms: 1_030,
                now_mono_ms: 30,
            },
        );
        let cas = renew
            .iter()
            .find(|effect| matches!(effect, Effect::CasNodeLease { .. }))
            .expect("the renewal issues a CAS");
        let readback = one(on_event(
            &mut state,
            Event::NodeLeaseCasCompleted {
                op: op(cas),
                now_mono_ms: 31,
                result: Err(celld_logic::Failure::Ambiguous),
                stamped_log_state: None,
            },
        ));
        assert!(
            matches!(readback, Effect::ReadSelfNodeLease { .. }),
            "an ambiguous CAS reads its own record back: {readback:?}"
        );

        // The readback finds OUR record — same node, addr, expiry,
        // protocol, generation — but a peer's recovery has fenced the
        // folded log to `recovering` and bumped the etag.
        on_event(
            &mut state,
            Event::SelfNodeLeaseRead {
                op: op(&readback),
                now_ms: 1_032,
                now_mono_ms: 32,
                result: Ok(Some(NodeLeaseRecord {
                    node: "n1".into(),
                    addr: "127.0.0.1:8787".into(),
                    expires_ms: 1_000 + 90,
                    peer_protocol: 2,
                    generation: "generation-1".into(),
                    log_state: Some(celld_logic::log_tier::LogState::Recovering),
                    etag: "lease-e2-recovery".into(),
                })),
            },
        );
        assert!(
            !state.node_authoritative(),
            "a recovery fence on the folded log must read as authority loss"
        );
    }

    /// The complement of the fence test (second cold review, finding 3):
    /// the shell stamps the folded log into the body at serialization,
    /// AFTER the core chose `desired`, so in steady-state fleet posture
    /// the bucket body carries `open` while a core that never learned it
    /// would still believe `None`. An ambiguous renewal whose readback
    /// shows exactly what this node's own attempt wrote must RESUME —
    /// a core comparing against its stale belief instead fences a
    /// healthy node on the first network blip.
    #[test]
    fn an_ambiguous_renewal_over_an_open_log_resumes_when_the_readback_is_our_own_write() {
        let open = Some(celld_logic::log_tier::LogState::Open);
        let mut state = State::new("n1", node_config(4));
        let read = one(on_event(
            &mut state,
            Event::StartNodeLease {
                now_mono_ms: 0,
                now_ms: 1_000,
                spec: NodeLeaseSpec {
                    addr: "127.0.0.1:8787".into(),
                    peer_protocol: 2,
                    generation: "generation-1".into(),
                    resume_generation: None,
                    ttl_ms: 90,
                    mode: NodeLeaseMode::Continuous,
                    linger_ms: 0,
                },
            },
        ));
        let write = one(on_event(
            &mut state,
            Event::SelfNodeLeaseRead {
                op: op(&read),
                now_ms: 1_000,
                now_mono_ms: 0,
                result: Ok(None),
            },
        ));
        let held = on_event(
            &mut state,
            Event::NodeLeaseCasCompleted {
                op: op(&write),
                now_mono_ms: 0,
                result: Ok(LeaseCasOutcome::Applied {
                    etag: "lease-e1".into(),
                }),
                stamped_log_state: None,
            },
        );
        let renew_generation = held
            .iter()
            .find_map(|effect| match effect {
                Effect::ScheduleTimer {
                    timer: Timer::NodeLeaseRenew { generation },
                    ..
                } => Some(*generation),
                _ => None,
            })
            .expect("a held lease schedules its renewal");

        // The log tier opens between renewals; the next renewal's body is
        // stamped `open` by the shell and it lands.
        let renew = on_event(
            &mut state,
            Event::TimerFired {
                timer: Timer::NodeLeaseRenew {
                    generation: renew_generation,
                },
                now_ms: 1_030,
                now_mono_ms: 30,
            },
        );
        let cas = renew
            .iter()
            .find(|effect| matches!(effect, Effect::CasNodeLease { .. }))
            .expect("the renewal issues a CAS");
        let applied = on_event(
            &mut state,
            Event::NodeLeaseCasCompleted {
                op: op(cas),
                now_mono_ms: 31,
                result: Ok(LeaseCasOutcome::Applied {
                    etag: "lease-e2".into(),
                }),
                stamped_log_state: open,
            },
        );
        assert!(state.node_authoritative());
        let renew_generation = applied
            .iter()
            .find_map(|effect| match effect {
                Effect::ScheduleTimer {
                    timer: Timer::NodeLeaseRenew { generation },
                    ..
                } => Some(*generation),
                _ => None,
            })
            .expect("a renewed lease schedules the next renewal");

        // The next renewal goes ambiguous; the readback finds precisely
        // the body this attempt serialized — new expiry, new etag, the
        // same `open` stamp.
        let renew = on_event(
            &mut state,
            Event::TimerFired {
                timer: Timer::NodeLeaseRenew {
                    generation: renew_generation,
                },
                now_ms: 1_060,
                now_mono_ms: 60,
            },
        );
        let cas = renew
            .iter()
            .find(|effect| matches!(effect, Effect::CasNodeLease { .. }))
            .expect("the renewal issues a CAS");
        let readback = one(on_event(
            &mut state,
            Event::NodeLeaseCasCompleted {
                op: op(cas),
                now_mono_ms: 61,
                result: Err(celld_logic::Failure::Ambiguous),
                stamped_log_state: open,
            },
        ));
        assert!(matches!(readback, Effect::ReadSelfNodeLease { .. }));
        let effects = on_event(
            &mut state,
            Event::SelfNodeLeaseRead {
                op: op(&readback),
                now_ms: 1_062,
                now_mono_ms: 62,
                result: Ok(Some(NodeLeaseRecord {
                    node: "n1".into(),
                    addr: "127.0.0.1:8787".into(),
                    expires_ms: 1_060 + 90,
                    peer_protocol: 2,
                    generation: "generation-1".into(),
                    log_state: open,
                    etag: "lease-e3".into(),
                })),
            },
        );
        assert!(
            state.node_authoritative(),
            "our own landed write, read back verbatim, must resume authority"
        );
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                Effect::ScheduleTimer {
                    timer: Timer::NodeLeaseRenew { .. },
                    ..
                }
            )),
            "a resumed lease keeps renewing: {effects:?}"
        );
    }
}
