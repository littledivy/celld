//! Clock skew and the node lease: what still overlaps, and by how much.
//!
//! The companion of `lease_safety.rs`, on the other side of its model
//! boundary. Heyang's TLC gave every node a perfect shared clock, so his
//! four traces need no skew; denoland/celld#132 (mizchi) is the finding
//! that lives outside that scope. A lease deadline is written from the
//! owner's wall clock and judged against a peer's wall clock, while the
//! owner's self-fence runs on its own monotonic clock — so a peer whose
//! clock runs ahead becomes entitled to take over before the owner
//! fences, and two owner epochs hold local authority at once.
//!
//! That overlap is not fixed, and these tests do not pretend it is. What
//! the lease-timing corrections bought is a *bound*: the owner fences at
//! `anchor + ttl` on its own monotonic clock, so the overlap lasts at
//! most the skew — never the unbounded window of BUG-1 — and with no
//! skew the hand-off is exact. Durability under the overlap is C1/C2/C3
//! (wiki/designs/coordination-hardening.md), proved in TLC, gated in the
//! shell.
//!
//! The demonstration test is an anti-vacuity ratchet: if a skew margin
//! ever lands in the entitlement test, it flips, and whoever flips it
//! rewrites this header.

use celld_logic::{
    on_event, Effect, Event, HaltReason, LeaseCasOutcome, NodeLeaseMode, NodeLeaseRecord,
    NodeLeaseSpec, OwnerRecord, State, Timer,
};

use crate::{config, node_config, one, op};

const TTL_MS: u64 = 90;
/// A acquires at this wall instant, mono 0; the record expires at
/// `ANCHOR_MS + TTL_MS` on every clock that reads it.
const ANCHOR_MS: u64 = 1_000;

/// Node A: a continuous node holding the lease the fleet reads.
fn owner_node() -> State {
    let mut a = State::new("n1", node_config(4));
    let read = one(on_event(
        &mut a,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: ANCHOR_MS,
            spec: NodeLeaseSpec {
                addr: "127.0.0.1:8787".into(),
                peer_protocol: 2,
                generation: "generation-1".into(),
                resume_generation: None,
                ttl_ms: TTL_MS,
                mode: NodeLeaseMode::Continuous,
                linger_ms: 0,
            },
        },
    ));
    let write = one(on_event(
        &mut a,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: ANCHOR_MS,
            now_mono_ms: 0,
            result: Ok(None),
        },
    ));
    on_event(
        &mut a,
        Event::NodeLeaseCasCompleted {
            op: op(&write),
            now_mono_ms: 0,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "lease-e1".into(),
            }),
            stamped_log_state: None,
        },
    );
    assert!(a.node_authoritative());
    a
}

/// The record A published, as node B reads it from the bucket.
fn a_lease() -> NodeLeaseRecord {
    NodeLeaseRecord {
        node: "n1".into(),
        addr: "127.0.0.1:8787".into(),
        expires_ms: ANCHOR_MS + TTL_MS,
        peer_protocol: 2,
        generation: "generation-1".into(),
        log_state: None,
        etag: "lease-e1".into(),
    }
}

/// Node B asks for a cell owned by A and reads A's lease at `now_ms` on
/// B's own wall clock. Returns what B does next: `CasOwner` is a
/// takeover, `Complete(Remote)` is deference.
fn b_reads_a_lease_at(now_ms: u64) -> Vec<Effect> {
    let mut b = State::new("n2", config(4));
    let read = one(on_event(
        &mut b,
        Event::Request {
            request: 1,
            cell: "a".into(),
        },
    ));
    let lease_read = one(on_event(
        &mut b,
        Event::OwnerRead {
            op: op(&read),
            now_ms,
            result: Ok(Some(OwnerRecord {
                node: Some("n1".into()),
                epoch: 1,
                etag: "owner-e1".into(),
            })),
        },
    ));
    assert!(
        matches!(lease_read, Effect::ReadNodeLease { ref owner, .. } if owner == "n1"),
        "routing to a foreign owner must check its lease: {lease_read:?}"
    );
    on_event(
        &mut b,
        Event::NodeLeaseRead {
            op: op(&lease_read),
            now_ms,
            result: Ok(Some(a_lease())),
        },
    )
}

fn is_takeover(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::CasOwner { .. }))
}

/// denoland/celld#132, reproduced: 5ms of skew, and B is entitled to
/// seize A's cell while A still holds local authority. Two owner epochs
/// authorize local work at once. This is the residual the wiki names —
/// the test exists so the claim "reachable via clock skew" stays checked
/// against the shipped core rather than remembered.
#[test]
fn a_skewed_peer_takes_over_while_the_owner_still_serves() {
    const SKEW_MS: u64 = 5;
    // 89ms of real time have passed since A's anchor. A's monotonic
    // clock says 89 < 90: still authoritative, one millisecond of
    // entitled service left.
    let mut a = owner_node();
    assert!(a.node_authoritative());

    // B's wall clock runs SKEW_MS ahead, so B reads A's record at
    // 1_089 + 5 = 1_094 >= 1_090 and is entitled to take over.
    let effects = b_reads_a_lease_at(ANCHOR_MS + TTL_MS - 1 + SKEW_MS);
    assert!(
        is_takeover(&effects),
        "a peer whose clock is past the published expiry is entitled: \
         {effects:?}"
    );

    // The overlap is real — and it is bounded by the skew, not by the
    // round trip. A fences at anchor + ttl on its own monotonic clock,
    // 1ms of real time later, no matter what B's clock says.
    let halt = on_event(
        &mut a,
        Event::TimerFired {
            timer: Timer::NodeLeaseFence { generation: 1 },
            now_ms: ANCHOR_MS + TTL_MS,
            now_mono_ms: TTL_MS,
        },
    );
    assert!(
        halt.contains(&Effect::Halt {
            code: 3,
            reason: HaltReason::NodeLeaseExpired,
        }),
        "the fence must end the overlap at anchor + ttl: {halt:?}"
    );
    assert!(!a.node_authoritative());
}

/// The other side of the boundary: with no skew the hand-off is exact.
/// One millisecond before the published expiry a peer defers; at the
/// expiry it is entitled — and that is the same instant A's fence fires
/// (`lease_safety::the_fence_fires_at_the_published_expiry_exactly`), so
/// no shared-clock trace overlaps.
#[test]
fn without_skew_the_hand_off_is_exact() {
    let before = b_reads_a_lease_at(ANCHOR_MS + TTL_MS - 1);
    assert!(
        !is_takeover(&before),
        "one millisecond before the expiry the peer must defer: {before:?}"
    );
    let at = b_reads_a_lease_at(ANCHOR_MS + TTL_MS);
    assert!(
        is_takeover(&at),
        "at the expiry the peer is entitled, exactly when the owner \
         fences: {at:?}"
    );
}
