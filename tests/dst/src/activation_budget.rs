use celld_logic::{on_event, CasOutcome, Effect, Event, Failure, Phase, RestoreOutcome, Route};

use crate::{config, one, op, State};

fn activation_config(limit: usize) -> celld_logic::Config {
    celld_logic::Config {
        max_activations: limit,
        ..config(16)
    }
}

#[test]
fn cold_routes_are_admitted_fifo_before_the_first_io() {
    let mut state = State::new("node-a", activation_config(1));
    let first = one(on_event(
        &mut state,
        Event::Request {
            request: 1,
            cell: "first".into(),
        },
    ));
    assert!(matches!(first, Effect::ReadOwner { ref cell, .. } if cell == "first"));
    assert_eq!(
        state.activation_backlog(),
        1,
        "the rollout signal must include admitted ownership reads",
    );

    assert!(on_event(
        &mut state,
        Event::Request {
            request: 2,
            cell: "second".into(),
        },
    )
    .is_empty());
    assert!(on_event(
        &mut state,
        Event::Request {
            request: 3,
            cell: "third".into(),
        },
    )
    .is_empty());
    assert_eq!(state.activating(), 1);
    assert_eq!(state.activation_waiting(), ["second", "third"]);
    assert_eq!(state.activation_backlog(), 3);
    assert_eq!(state.phase("second"), Some(&Phase::WaitingActivation));

    let released = on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&first),
            now_ms: 0,
            result: Err(Failure::Definite),
        },
    );
    assert!(matches!(
        released.as_slice(),
        [Effect::Complete { request: 1, .. }, Effect::ReadOwner { cell, .. }]
            if cell == "second"
    ));
    assert_eq!(state.activating(), 1);
    assert_eq!(state.activation_waiting(), ["third"]);
    assert_eq!(state.activation_backlog(), 2);
}

#[test]
fn a_slot_covers_the_complete_cold_route_not_only_ownership() {
    let mut state = State::new("node-a", activation_config(1));
    let owner = one(on_event(
        &mut state,
        Event::Request {
            request: 1,
            cell: "first".into(),
        },
    ));
    assert!(on_event(
        &mut state,
        Event::Request {
            request: 2,
            cell: "second".into(),
        },
    )
    .is_empty());

    let acquire = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&owner),
            now_ms: 0,
            result: Ok(None),
        },
    ));
    assert!(matches!(acquire, Effect::CasOwner { .. }));
    let restore = one(on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&acquire),
            result: Ok(CasOutcome::Applied),
        },
    ));
    assert!(matches!(restore, Effect::Restore { .. }));
    let start = one(on_event(
        &mut state,
        Event::RestoreCompleted {
            op: op(&restore),
            result: Ok(RestoreOutcome {
                restored: false,
                alarm: None,
            }),
        },
    ));
    assert!(matches!(start, Effect::StartRuntime { .. }));
    let publish = one(on_event(
        &mut state,
        Event::RuntimeStarted {
            isolate: None,
            op: op(&start),
            result: Ok(()),
        },
    ));
    assert!(matches!(publish, Effect::Publish { .. }));
    assert_eq!(state.activating(), 1);
    assert_eq!(state.activation_waiting(), ["second"]);

    let completed = on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    assert!(matches!(
        completed.as_slice(),
        [
            Effect::Complete {
                request: 1,
                result: Ok(Route::Local)
            },
            Effect::ReadOwner { cell, .. }
        ] if cell == "second"
    ));
    assert_eq!(state.activating(), 1);
    assert!(state.activation_waiting().is_empty());
}

#[test]
fn coalescing_and_cancellation_do_not_leak_activation_admission() {
    let mut state = State::new("node-a", activation_config(1));
    let first = one(on_event(
        &mut state,
        Event::Request {
            request: 1,
            cell: "first".into(),
        },
    ));
    assert!(on_event(
        &mut state,
        Event::Request {
            request: 2,
            cell: "first".into(),
        },
    )
    .is_empty());
    assert_eq!(state.activating(), 1);

    assert!(on_event(
        &mut state,
        Event::Request {
            request: 3,
            cell: "queued".into(),
        },
    )
    .is_empty());
    assert!(on_event(&mut state, Event::Cancel { request: 3 }).is_empty());
    assert!(state.activation_waiting().is_empty());
    assert_eq!(state.phase("queued"), Some(&Phase::Inactive));

    let completions = on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&first),
            now_ms: 0,
            result: Err(Failure::Definite),
        },
    );
    assert_eq!(
        completions
            .iter()
            .filter(|effect| matches!(effect, Effect::Complete { .. }))
            .count(),
        2
    );
    assert_eq!(state.activating(), 0);
}
