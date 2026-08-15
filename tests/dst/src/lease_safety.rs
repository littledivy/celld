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
