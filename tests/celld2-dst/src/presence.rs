use super::{config, drive_to_publish, one, op};
use celld_logic::{on_event, Event, Phase, PresenceCell, PresenceSnapshot, State};

#[test]
fn presence_is_an_exact_projection_of_published_runtimes() {
    let mut state = State::new("node", config(2));
    assert_eq!(
        state.presence_snapshot(),
        PresenceSnapshot {
            serving: true,
            cells: Vec::new(),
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
        }
    );
}
