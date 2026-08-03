//! Recovering a dead node's alarms, and not stealing a live one's cells.
//!
//! A hibernated cell with an armed alarm has nobody watching it. Its owner
//! wrote a wake entry at arm time, so the alarm is discoverable from the
//! bucket without activating anything -- but only if some process actually
//! looks. celld2 looked exactly once, at boot, which covers alarms that came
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
//! Note what is deliberately *not* ported. celld's dead-node reconciliation
//! garbage-collects `node-cells/` markers, and its own comments record that
//! new processes no longer write them and that "the index has no reader
//! beyond this GC". celld2 never wrote them, so there is nothing to collect;
//! porting it would be importing a legacy cleanup path for debris that cannot
//! exist. The capability that mattered was always the wake entries plus lazy
//! takeover, and that is what these tests pin.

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
