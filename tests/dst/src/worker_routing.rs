use super::{config, drive_to_publish, on_event, one, op};
use celld_logic::{Effect, Event, Failure, Phase, Route, State, Timer, WorkerRoute};

fn resident(state: &mut State, request: u64, cell: &str) {
    let publish = drive_to_publish(state, request, cell);
    assert_eq!(
        one(on_event(
            state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        )),
        Effect::Complete {
            request,
            result: Ok(Route::Local),
        },
    );
    assert!(on_event(state, Event::ActivityFinished { request }).is_empty());
}

fn worker_route(state: &mut State, request: u64) -> Option<WorkerRoute> {
    match one(on_event(state, Event::WorkerRequest { request })) {
        Effect::CompleteWorker {
            request: completed,
            route,
        } => {
            assert_eq!(completed, request);
            route
        }
        other => panic!("expected Worker completion, got {other:?}"),
    }
}

#[test]
fn top_level_workers_round_robin_over_idle_residents_and_pin_eviction() {
    let mut state = State::new("n1", config(2));
    resident(&mut state, 1, "a");
    resident(&mut state, 2, "b");

    assert_eq!(
        worker_route(&mut state, 10),
        Some(WorkerRoute {
            cell: "a".into(),
            epoch: 1,
            retired_durability: None,
        }),
    );
    assert!(state.is_active("a"));
    assert!(on_event(&mut state, Event::Evict { cell: "a".into() }).is_empty());

    assert_eq!(
        worker_route(&mut state, 11),
        Some(WorkerRoute {
            cell: "b".into(),
            epoch: 1,
            retired_durability: None,
        }),
    );
    assert_eq!(worker_route(&mut state, 12), None);

    assert!(on_event(&mut state, Event::ActivityFinished { request: 10 }).is_empty());
    assert_eq!(
        worker_route(&mut state, 13),
        Some(WorkerRoute {
            cell: "a".into(),
            epoch: 1,
            retired_durability: None,
        }),
    );
    state.validate().unwrap();
}

#[test]
fn worker_selection_retires_a_durability_proof_without_waiting_for_io() {
    let mut state = State::new("n1", config(1));
    resident(&mut state, 1, "a");
    let durability = one(on_event(&mut state, Event::Evict { cell: "a".into() }));
    assert!(matches!(
        state.phase("a"),
        Some(Phase::EnsuringDurability { .. })
    ));

    assert_eq!(
        worker_route(&mut state, 10),
        Some(WorkerRoute {
            cell: "a".into(),
            epoch: 1,
            retired_durability: Some(op(&durability)),
        }),
    );
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));
    assert!(on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durability),
            result: Err(Failure::Ambiguous),
        },
    )
    .is_empty());
    state.validate().unwrap();
}

#[test]
fn worker_selection_never_lands_on_an_isolate_firing_an_alarm() {
    let mut state = State::new("n1", config(2));
    resident(&mut state, 1, "a");
    resident(&mut state, 2, "b");
    let scheduled = one(crate::without_wake_entry_effects(on_event(
        &mut state,
        Event::AlarmObserved {
            cell: "a".into(),
            at_ms: Some(100),
            covered: true,
            now_ms: 0,
            now_mono_ms: 0,
        },
    )));
    let timer = match scheduled {
        Effect::ScheduleTimer { timer, .. } => timer,
        other => panic!("expected alarm timer, got {other:?}"),
    };
    assert!(matches!(timer, Timer::CellAlarm { .. }));
    assert!(matches!(
        one(on_event(
            &mut state,
            Event::TimerFired {
                timer,
                now_ms: 100,
                now_mono_ms: 100,
            },
        )),
        Effect::FireAlarm { cell, .. } if cell == "a"
    ));

    assert_eq!(
        worker_route(&mut state, 10),
        Some(WorkerRoute {
            cell: "b".into(),
            epoch: 1,
            retired_durability: None,
        }),
    );
    state.validate().unwrap();
}
