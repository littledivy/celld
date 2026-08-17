use super::{config, drive_to_publish, one, op};
use celld_logic::{
    on_event, ActivitySnapshot, CasOutcome, Effect, Event, NodeLeaseRecord, OwnerRecord, Phase,
    PresenceCell, PresenceSnapshot, RestoreOutcome, Route, State,
};

#[test]
fn presence_is_an_exact_projection_of_published_runtimes() {
    let mut state = State::new("node", config(2));
    assert_eq!(
        state.presence_snapshot(),
        PresenceSnapshot {
            serving: true,
            cells: Vec::new(),
            activity: ActivitySnapshot::default(),
            lazy_lease_shadow: Default::default(),
        }
    );

    let publish_b = drive_to_publish(&mut state, 1, "b");
    assert!(matches!(state.phase("b"), Some(Phase::Publishing { .. })));
    assert!(state.presence_snapshot().cells.is_empty());
    one(on_event(
        &mut state,
        Event::Published {
            op: op(&publish_b),
            result: Ok(()),
        },
    ));

    let publish_a = drive_to_publish(&mut state, 2, "a");
    one(on_event(
        &mut state,
        Event::Published {
            op: op(&publish_a),
            result: Ok(()),
        },
    ));

    assert_eq!(
        state.presence_snapshot(),
        PresenceSnapshot {
            serving: true,
            cells: vec![
                PresenceCell {
                    id: "a".into(),
                    epoch: 1,
                },
                PresenceCell {
                    id: "b".into(),
                    epoch: 1,
                },
            ],
            activity: ActivitySnapshot {
                acquired: 2,
                ..ActivitySnapshot::default()
            },
            lazy_lease_shadow: Default::default(),
        }
    );
}

#[test]
fn presence_keeps_a_runtime_visible_during_durability() {
    let mut state = State::new("node", config(1));
    let publish = drive_to_publish(&mut state, 1, "cell");
    one(on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    ));
    assert!(on_event(&mut state, Event::ActivityFinished { request: 1 }).is_empty());
    let effects = on_event(
        &mut state,
        Event::Evict {
            cell: "cell".into(),
        },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        celld_logic::Effect::EnsureDurable { cell, epoch: 1, .. } if cell == "cell"
    )));
    assert!(matches!(
        state.phase("cell"),
        Some(Phase::EnsuringDurability { epoch: 1, .. })
    ));
    assert_eq!(state.presence_snapshot().owned_cells(), 1);
}

#[test]
fn fencing_atomically_withdraws_serving_and_the_resident_inventory() {
    let mut state = State::new("node", config(1));
    let publish = drive_to_publish(&mut state, 1, "cell");
    one(on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    ));
    assert_eq!(state.presence_snapshot().owned_cells(), 1);

    let effects = on_event(&mut state, Event::NodeFenced);
    assert!(
        !effects.is_empty(),
        "fencing a resident must perform cleanup"
    );
    assert_eq!(
        state.presence_snapshot(),
        PresenceSnapshot {
            serving: false,
            cells: Vec::new(),
            activity: ActivitySnapshot {
                acquired: 1,
                ..ActivitySnapshot::default()
            },
            lazy_lease_shadow: Default::default(),
        }
    );
}

#[test]
fn lifecycle_activity_is_a_replayable_projection_of_core_decisions() {
    let mut state = State::new("node", config(2));

    let read = one(on_event(
        &mut state,
        Event::Request {
            request: 1,
            cell: "remote".into(),
        },
    ));
    let lease = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("peer".into()),
                epoch: 4,
                etag: "owner-4".into(),
            })),
        },
    ));
    assert!(matches!(lease, Effect::ReadNodeLease { .. }));
    assert_eq!(
        one(on_event(
            &mut state,
            Event::NodeLeaseRead {
                op: op(&lease),
                now_ms: 100,
                result: Ok(Some(NodeLeaseRecord {
                    node: "peer".into(),
                    addr: "peer:8080".into(),
                    expires_ms: 200,
                    peer_protocol: 2,
                    generation: "peer-generation".into(),
                    log_state: None,
                    etag: "lease-1".into(),
                })),
            },
        )),
        Effect::Complete {
            request: 1,
            result: Ok(Route::Remote {
                node: "peer".into(),
                addr: "peer:8080".into(),
                epoch: 4,
                peer_protocol: 2,
            }),
        }
    );
    assert_eq!(state.presence_snapshot().activity.proxied, 1);

    let read = one(on_event(
        &mut state,
        Event::Request {
            request: 2,
            cell: "takeover".into(),
        },
    ));
    let lease = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("dead-peer".into()),
                epoch: 1,
                etag: "owner-1".into(),
            })),
        },
    ));
    let acquire = one(on_event(
        &mut state,
        Event::NodeLeaseRead {
            op: op(&lease),
            now_ms: 100,
            result: Ok(None),
        },
    ));
    let restore = one(on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&acquire),
            result: Ok(CasOutcome::Applied),
        },
    ));
    assert_eq!(
        state.presence_snapshot().activity,
        ActivitySnapshot {
            acquired: 1,
            proxied: 1,
            expired_owner_leases: 1,
            restored: 0,
            advanced_epochs: 1,
        }
    );
    one(on_event(
        &mut state,
        Event::RestoreCompleted {
            op: op(&restore),
            result: Ok(RestoreOutcome {
                restored: true,
                alarm: None,
            }),
        },
    ));
    assert_eq!(state.presence_snapshot().activity.restored, 1);
    state.validate().unwrap();
}
