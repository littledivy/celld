//! Recovering a dead node's alarms, and not stealing a live one's cells.
//!
//! A hibernated cell with an armed alarm has nobody watching it. Its owner
//! wrote a wake entry at arm time, so the alarm is discoverable from the
//! bucket without activating anything -- but only if some process actually
//! looks. celld looked exactly once, at boot, which covers alarms that came
//! due before this node started and nothing after. A node that dies while
//! this one is already running leaves cells whose alarms simply never fire,
//! and an alarm that silently does not fire is the one thing a Durable Object
//! may not do.
//!
//! The scan is now periodic, which puts the weight on the two decisions the
//! core makes about each due entry. Both are here because a recurring scan is
//! what makes the second one dangerous: every node in a fleet re-examines
//! every due cell every cycle, so a core that reclaimed on sight would have
//! the whole fleet fighting over the same cells forever.
//!
//! Wake entries plus lazy takeover are the serving-safety mechanism these
//! tests pin. The shell separately garbage-collects `node-cells/` markers:
//! celld does not create them, but it must coexist with celld and historical
//! process generations in the same fleet bucket.

use celld_logic::{on_event, Effect, Event, NodeLeaseRecord, OwnerRecord, Phase, State};

use crate::{config, one, op};

/// A live owner elsewhere: lease held by `n2`, well clear of now.
fn live_lease() -> NodeLeaseRecord {
    NodeLeaseRecord {
        node: "n2".into(),
        addr: "10.0.0.2:8787".into(),
        expires_ms: 9_000,
        peer_protocol: 2,
        generation: "n2-generation".into(),
        log_state: None,
        etag: "lease-n2".into(),
    }
}

fn owned_by_n2() -> OwnerRecord {
    OwnerRecord {
        node: Some("n2".into()),
        epoch: 4,
        etag: "owner-e4".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recovery half. A wake entry names a cell whose owner is a node
    /// whose lease has run out; nobody is going to fire that alarm unless
    /// this node takes the cell. It does.
    #[test]
    fn a_wake_hint_reclaims_a_cell_whose_owner_is_dead() {
        let mut state = State::new("n1", config(4));
        let read = one(on_event(
            &mut state,
            Event::WakeHint {
                cell: "alarm-cell".into(),
            },
        ));
        let lease = one(on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&read),
                now_ms: 0,
                result: Ok(Some(owned_by_n2())),
            },
        ));
        assert!(
            matches!(lease, Effect::ReadNodeLease { ref owner, .. } if owner == "n2"),
            "the owner is another node, so its liveness decides: {lease:?}"
        );

        // The lease expired at 2_000 and it is now 8_000: n2 is gone.
        let acquire = one(on_event(
            &mut state,
            Event::NodeLeaseRead {
                op: op(&lease),
                now_ms: 8_000,
                result: Ok(Some(NodeLeaseRecord {
                    expires_ms: 2_000,
                    ..live_lease()
                })),
            },
        ));
        assert!(
            matches!(
                acquire,
                Effect::CasOwner { ref cell, epoch: 5, .. } if cell == "alarm-cell"
            ),
            "a dead owner's cell must be taken over so its alarm can fire: \
             {acquire:?}"
        );
    }

    /// The safety half, and the reason the recurring scan is not a hazard.
    /// The same wake entry is visible to every node in the fleet on every
    /// cycle. A core that reclaimed whenever it saw one would have every node
    /// stealing the cell from every other node, forever.
    #[test]
    fn a_wake_hint_never_steals_a_cell_whose_owner_is_alive() {
        let mut state = State::new("n1", config(4));
        let read = one(on_event(
            &mut state,
            Event::WakeHint {
                cell: "alarm-cell".into(),
            },
        ));
        let lease = one(on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&read),
                now_ms: 0,
                result: Ok(Some(owned_by_n2())),
            },
        ));
        // Lease good until 9_000; it is 5_000.
        let effects = on_event(
            &mut state,
            Event::NodeLeaseRead {
                op: op(&lease),
                now_ms: 5_000,
                result: Ok(Some(live_lease())),
            },
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::CasOwner { .. })),
            "a live owner's cell must never be reclaimed by a wake scan: \
             {effects:?}"
        );
        assert!(
            matches!(
                state.phase("alarm-cell"),
                Some(Phase::Remote { ref node, .. }) if node == "n2"
            ),
            "and the cell is left pointing at the node that owns it, got {:?}",
            state.phase("alarm-cell")
        );
    }

    /// A hint for a cell this node is already serving changes nothing. The
    /// scan reports what the bucket says is due, including entries for cells
    /// whose alarms this node is already responsible for; re-resolving them
    /// every cycle would be pointless ownership traffic.
    #[test]
    fn a_wake_hint_for_a_cell_already_served_here_is_ignored() {
        let mut state = State::new("n1", config(4));
        let publish = crate::drive_to_publish(&mut state, 1, "a");
        on_event(
            &mut state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        );
        let effects = on_event(&mut state, Event::WakeHint { cell: "a".into() });
        assert!(
            effects.is_empty(),
            "a resident cell needs no resolution: {effects:?}"
        );
    }
}

#[cfg(test)]
mod interlock_tests {
    use super::*;

    /// The takeover interlock as a core decision (lease-fold): a dead
    /// owner whose folded log state is not sealed holds acked writes only
    /// on its followers, and the core must order recovery BEFORE the
    /// claim — the seam the hole-proof audit measured at 1,304 lost acked
    /// writes, finally visible to this sim.
    #[test]
    fn a_takeover_over_an_open_log_recovers_before_it_claims() {
        let mut state = State::new("n1", config(4));
        let read = one(on_event(
            &mut state,
            Event::WakeHint {
                cell: "alarm-cell".into(),
            },
        ));
        let lease = one(on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&read),
                now_ms: 8_000,
                result: Ok(Some(owned_by_n2())),
            },
        ));
        let recover = one(on_event(
            &mut state,
            Event::NodeLeaseRead {
                op: op(&lease),
                now_ms: 8_000,
                result: Ok(Some(NodeLeaseRecord {
                    expires_ms: 2_000,
                    log_state: Some(celld_logic::log_tier::LogState::Open),
                    ..live_lease()
                })),
            },
        ));
        assert!(
            matches!(recover, Effect::RecoverNodeLog { ref owner, .. } if owner == "n2"),
            "an unsealed log must be recovered before any claim: {recover:?}"
        );
        let acquire = one(on_event(
            &mut state,
            Event::NodeLogRecovered {
                op: op(&recover),
                result: Ok(()),
            },
        ));
        assert!(
            matches!(
                acquire,
                Effect::CasOwner { ref cell, epoch: 5, .. } if cell == "alarm-cell"
            ),
            "the deferred claim proceeds against the same owner record: {acquire:?}"
        );
    }

    /// A sealed (or never-opened) log is a proof the bucket is complete:
    /// the claim proceeds with no recovery leg at all.
    #[test]
    fn a_sealed_log_takes_over_without_a_recovery_leg() {
        let mut state = State::new("n1", config(4));
        let read = one(on_event(
            &mut state,
            Event::WakeHint {
                cell: "alarm-cell".into(),
            },
        ));
        let lease = one(on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&read),
                now_ms: 8_000,
                result: Ok(Some(owned_by_n2())),
            },
        ));
        let acquire = one(on_event(
            &mut state,
            Event::NodeLeaseRead {
                op: op(&lease),
                now_ms: 8_000,
                result: Ok(Some(NodeLeaseRecord {
                    expires_ms: 2_000,
                    log_state: Some(celld_logic::log_tier::LogState::Sealed),
                    ..live_lease()
                })),
            },
        ));
        assert!(
            matches!(acquire, Effect::CasOwner { .. }),
            "sealed means complete; no recovery leg: {acquire:?}"
        );
    }

    /// A failed recovery must not claim: the cell resolves failed and a
    /// later resolution retries the whole ladder.
    #[test]
    fn a_failed_recovery_refuses_the_claim() {
        let mut state = State::new("n1", config(4));
        let read = one(on_event(
            &mut state,
            Event::WakeHint {
                cell: "alarm-cell".into(),
            },
        ));
        let lease = one(on_event(
            &mut state,
            Event::OwnerRead {
                op: op(&read),
                now_ms: 8_000,
                result: Ok(Some(owned_by_n2())),
            },
        ));
        let recover = one(on_event(
            &mut state,
            Event::NodeLeaseRead {
                op: op(&lease),
                now_ms: 8_000,
                result: Ok(Some(NodeLeaseRecord {
                    expires_ms: 2_000,
                    log_state: Some(celld_logic::log_tier::LogState::Recovering),
                    ..live_lease()
                })),
            },
        ));
        let effects = on_event(
            &mut state,
            Event::NodeLogRecovered {
                op: op(&recover),
                result: Err(celld_logic::Failure::Ambiguous),
            },
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::CasOwner { .. })),
            "an unproven recovery must never claim: {effects:?}"
        );
    }
}
