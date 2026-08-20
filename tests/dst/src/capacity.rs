use super::{config, drive_to_publish, establish_node_lease, node_config, one, op};
use celld_logic::{
    on_event, CapacityPeer, CasOutcome, Effect, Event, OwnerRecord, Phase, RequestError, Route,
    State,
};

fn peer(node: &str, resident_cells: usize, sampled_ms: u64) -> CapacityPeer {
    CapacityPeer {
        node: node.into(),
        addr: format!("10.0.0.{}:8787", node.as_bytes()[0]),
        expires_ms: 10_000,
        peer_protocol: 2,
        sampled_ms,
        resident_cells,
        host_websockets: 0,
        rss_bytes: 1,
        in_use_bytes: Some(1),
        pressured: false,
        paced_handoff: true,
    }
}

fn fill(state: &mut State) {
    let publish = drive_to_publish(state, 1, "sentinel");
    assert_eq!(
        one(on_event(
            state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        )),
        Effect::Complete {
            request: 1,
            result: Ok(Route::Local),
        }
    );
}

fn begin_unowned(state: &mut State, request: u64, cell: &str) -> Effect {
    let owner = one(on_event(
        state,
        Event::Request {
            request,
            cell: cell.into(),
        },
    ));
    one(on_event(
        state,
        Event::OwnerRead {
            op: op(&owner),
            now_ms: 1_000,
            result: Ok(None),
        },
    ))
}

#[test]
fn full_ingress_selects_and_excludes_capacity_samples_deterministically() {
    let mut state = State::new("ingress", node_config(1));
    let _timers = establish_node_lease(&mut state, 10_000);
    fill(&mut state);

    let scan = begin_unowned(&mut state, 2, "burst");
    assert!(matches!(scan, Effect::ReadCapacityPeers { .. }));
    let first = one(on_event(
        &mut state,
        Event::CapacityPeersRead {
            op: op(&scan),
            now_ms: 1_000,
            result: Ok(vec![peer("a", 0, 7), peer("b", 1, 7), peer("c", 2, 7)]),
        },
    ));
    assert!(matches!(
        first,
        Effect::Complete {
            result: Ok(Route::Remote { ref node, epoch: 0, .. }),
            ..
        } if node == "a"
    ));

    on_event(
        &mut state,
        Event::InvalidateRemote {
            cell: "burst".into(),
            node: "a".into(),
            epoch: 0,
        },
    );
    let scan = begin_unowned(&mut state, 3, "burst");
    let second = one(on_event(
        &mut state,
        Event::CapacityPeersRead {
            op: op(&scan),
            now_ms: 1_001,
            result: Ok(vec![peer("a", 0, 7), peer("b", 1, 7), peer("c", 2, 7)]),
        },
    ));
    assert!(matches!(
        second,
        Effect::Complete {
            result: Ok(Route::Remote { ref node, epoch: 0, .. }),
            ..
        } if node == "b"
    ));

    on_event(
        &mut state,
        Event::InvalidateRemote {
            cell: "burst".into(),
            node: "b".into(),
            epoch: 0,
        },
    );
    let scan = begin_unowned(&mut state, 4, "burst");
    let third = one(on_event(
        &mut state,
        Event::CapacityPeersRead {
            op: op(&scan),
            now_ms: 1_002,
            result: Ok(vec![peer("a", 0, 7), peer("b", 1, 7), peer("c", 2, 7)]),
        },
    ));
    assert!(matches!(
        third,
        Effect::Complete {
            result: Ok(Route::Remote { ref node, epoch: 0, .. }),
            ..
        } if node == "c"
    ));
}

#[test]
fn stale_capacity_handoff_refuses_without_waiting_or_forwarding() {
    let mut state = State::new("target", config(1));
    fill(&mut state);
    let owner = one(on_event(
        &mut state,
        Event::CapacityRequestAt {
            request: 2,
            cell: "candidate".into(),
            now_mono_ms: 10,
        },
    ));
    let refusal = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&owner),
            now_ms: 1_000,
            result: Ok(None),
        },
    ));
    assert_eq!(
        refusal,
        Effect::Complete {
            request: 2,
            result: Err(RequestError::CapacityExhausted),
        }
    );
    assert!(state.waiting().is_empty());
}

#[test]
fn shutdown_handoff_acquires_dormant_and_restores_only_on_demand() {
    let mut state = State::new("target", node_config(8));
    let _timers = establish_node_lease(&mut state, 10_000);
    let owner = one(on_event(
        &mut state,
        Event::HandoffRequestAt {
            request: 1,
            cell: "cold".into(),
            now_ms: 1_000,
            now_mono_ms: 10,
        },
    ));
    let claim = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&owner),
            now_ms: 1_000,
            result: Ok(None),
        },
    ));
    let effects = on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&claim),
            result: Ok(CasOutcome::Applied),
        },
    );
    assert!(
        effects.is_empty(),
        "ownership-only handoff must not start a restore: {effects:?}"
    );
    assert_eq!(state.accepted_epoch("cold"), Some(1));
    assert!(matches!(
        state.phase("cold"),
        Some(Phase::Dormant { epoch: 1 })
    ));
    assert_eq!(
        state.occupied(),
        0,
        "a dormant handoff uses no runtime slot"
    );

    on_event(&mut state, Event::Cancel { request: 1 });
    let read = one(on_event(
        &mut state,
        Event::Request {
            request: 2,
            cell: "cold".into(),
        },
    ));
    assert!(matches!(read, Effect::ReadOwner { .. }));
    let claim = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 1_000,
            result: Ok(Some(OwnerRecord {
                node: Some("target".into()),
                epoch: 1,
                etag: "owner-e1".into(),
            })),
        },
    ));
    assert!(matches!(
        claim,
        Effect::CasOwner {
            epoch: 2,
            takeover: false,
            ..
        }
    ));
    let restore = one(on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&claim),
            result: Ok(CasOutcome::Applied),
        },
    ));
    assert!(matches!(restore, Effect::Restore { .. }));
}

#[test]
fn real_demand_joining_a_handoff_starts_the_restore() {
    let mut state = State::new("target", node_config(8));
    let _timers = establish_node_lease(&mut state, 10_000);
    let owner = one(on_event(
        &mut state,
        Event::HandoffRequestAt {
            request: 1,
            cell: "hot".into(),
            now_ms: 1_000,
            now_mono_ms: 10,
        },
    ));
    let claim = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&owner),
            now_ms: 1_000,
            result: Ok(None),
        },
    ));
    assert!(on_event(
        &mut state,
        Event::Request {
            request: 2,
            cell: "hot".into(),
        },
    )
    .is_empty());
    let restore = one(on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&claim),
            result: Ok(CasOutcome::Applied),
        },
    ));
    assert!(matches!(restore, Effect::Restore { .. }));
}

#[test]
fn a_full_node_placing_an_unowned_cell_does_not_shed_a_resident() {
    use celld_logic::Event;
    let mut state = State::new("target", node_config(2));
    let _timers = establish_node_lease(&mut state, 10_000);
    for (r, c) in [(1u64, "a"), (2u64, "b")] {
        let publish = crate::drive_to_publish(&mut state, r, c);
        on_event(
            &mut state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        );
        on_event(&mut state, Event::ActivityFinished { request: r });
    }
    assert_eq!(state.occupied(), 2, "filled to cap");
    let outcome = begin_unowned(&mut state, 3, "burst");
    assert!(
        !matches!(outcome, Effect::EnsureDurable { .. }),
        "a full node must route/refuse a placement, not shed a resident: {outcome:?}"
    );
    assert_eq!(
        state.occupied(),
        2,
        "residency unchanged by a declined placement"
    );
}
