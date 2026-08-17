use celld_logic::{on_event, Effect, Event, NodeLeaseRecord, OwnerRecord, Route, State};

use crate::{config, one, op};

fn owner() -> OwnerRecord {
    OwnerRecord {
        node: Some("peer".into()),
        epoch: 7,
        etag: "owner-e7".into(),
    }
}

fn lease(expires_ms: u64) -> NodeLeaseRecord {
    NodeLeaseRecord {
        node: "peer".into(),
        addr: "127.0.0.1:9000".into(),
        expires_ms,
        peer_protocol: 2,
        generation: "peer-generation".into(),
        log_state: None,
        etag: "lease-e1".into(),
    }
}

fn read_owner(state: &mut State, request: u64, cell: &str, now_ms: u64) -> Vec<Effect> {
    let read = one(on_event(
        state,
        Event::Request {
            request,
            cell: cell.into(),
        },
    ));
    on_event(
        state,
        Event::OwnerRead {
            op: op(&read),
            now_ms,
            result: Ok(Some(owner())),
        },
    )
}

#[test]
fn cells_share_a_live_node_lease_but_never_cross_its_expiry() {
    let mut state = State::new("ingress", config(4));
    let lease_read = one(read_owner(&mut state, 1, "a", 1_000));
    assert!(matches!(lease_read, Effect::ReadNodeLease { ref owner, .. } if owner == "peer"));
    let completed = one(on_event(
        &mut state,
        Event::NodeLeaseRead {
            op: op(&lease_read),
            now_ms: 1_000,
            result: Ok(Some(lease(2_000))),
        },
    ));
    assert!(matches!(
        completed,
        Effect::Complete {
            result: Ok(Route::Remote { ref node, .. }),
            ..
        } if node == "peer"
    ));

    let cached = one(read_owner(&mut state, 2, "b", 1_999));
    assert!(matches!(
        cached,
        Effect::Complete {
            result: Ok(Route::Remote { ref node, .. }),
            ..
        } if node == "peer"
    ));

    let expired = one(read_owner(&mut state, 3, "c", 2_000));
    assert!(matches!(expired, Effect::ReadNodeLease { .. }));
}

#[test]
fn an_observed_stale_route_invalidates_the_shared_node_lease() {
    let mut state = State::new("ingress", config(4));
    let lease_read = one(read_owner(&mut state, 1, "a", 1_000));
    one(on_event(
        &mut state,
        Event::NodeLeaseRead {
            op: op(&lease_read),
            now_ms: 1_000,
            result: Ok(Some(lease(2_000))),
        },
    ));
    assert!(matches!(
        one(read_owner(&mut state, 2, "b", 1_100)),
        Effect::Complete { .. }
    ));

    on_event(
        &mut state,
        Event::InvalidateRemote {
            cell: "a".into(),
            node: "peer".into(),
            epoch: 7,
        },
    );
    let reread = one(on_event(
        &mut state,
        Event::Request {
            request: 3,
            cell: "a".into(),
        },
    ));
    let refreshed = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&reread),
            now_ms: 1_200,
            result: Ok(Some(owner())),
        },
    ));
    assert!(matches!(refreshed, Effect::ReadNodeLease { .. }));
}
