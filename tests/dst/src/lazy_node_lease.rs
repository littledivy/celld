use super::op;
use celld_logic::{
    on_event, CasOutcome, Effect, Event, Failure, LeaseCasOutcome, NodeLeaseMode, NodeLeaseSpec,
    Phase, RestoreOutcome, State, StopCause, Timer,
};

fn state() -> State {
    State::new("lazy-node", super::node_config(4))
}

fn spec(mode: NodeLeaseMode) -> NodeLeaseSpec {
    NodeLeaseSpec {
        addr: "127.0.0.1:8787".into(),
        peer_protocol: 2,
        generation: "lazy-generation".into(),
        resume_generation: None,
        ttl_ms: 90,
        mode,
        linger_ms: 0,
    }
}

fn only(effects: Vec<Effect>) -> Effect {
    assert_eq!(effects.len(), 1, "expected one effect: {effects:?}");
    effects.into_iter().next().unwrap()
}

fn acquire_for_request(state: &mut State, request: u64, cell: &str) -> Vec<Effect> {
    assert!(on_event(
        state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec: spec(NodeLeaseMode::Lazy),
        },
    )
    .is_empty());
    let read = only(on_event(
        state,
        Event::RequestAt {
            request,
            cell: cell.into(),
            now_ms: 1_001,
            now_mono_ms: 1,
        },
    ));
    assert!(matches!(read, Effect::ReadSelfNodeLease { .. }));
    let write = only(on_event(
        state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_001,
            now_mono_ms: 1,
            result: Ok(None),
        },
    ));
    assert!(matches!(write, Effect::CasNodeLease { .. }));
    on_event(
        state,
        Event::NodeLeaseCasCompleted {
            op: op(&write),
            now_mono_ms: 1,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "lease-1".into(),
            }),
            stamped_log_state: None,
        },
    )
}

fn drive_from_owner_read_to_resident(state: &mut State, effects: Vec<Effect>, cell: &str) {
    let read = effects
        .iter()
        .find(|effect| matches!(effect, Effect::ReadOwner { cell: id, .. } if id == cell))
        .expect("lease acquisition must release the request into ownership")
        .clone();
    let acquire = only(on_event(
        state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 1_001,
            result: Ok(None),
        },
    ));
    let restore = only(on_event(
        state,
        Event::OwnerCasCompleted {
            op: op(&acquire),
            result: Ok(CasOutcome::Applied),
        },
    ));
    let start = only(on_event(
        state,
        Event::RestoreCompleted {
            op: op(&restore),
            result: Ok(RestoreOutcome {
                restored: false,
                alarm: None,
            }),
        },
    ));
    let publish = only(on_event(
        state,
        Event::RuntimeStarted {
            isolate: None,
            op: op(&start),
            result: Ok(()),
        },
    ));
    let complete = only(on_event(
        state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    ));
    assert!(matches!(complete, Effect::Complete { result: Ok(_), .. }));
    assert!(matches!(
        state.phase(cell),
        Some(Phase::Resident { epoch: 1 })
    ));
}

fn hibernate(state: &mut State, request: u64, cell: &str) {
    assert!(on_event(state, Event::ActivityFinished { request }).is_empty());
    let durable = only(on_event(state, Event::Evict { cell: cell.into() }));
    let stop = only(on_event(
        state,
        Event::DurabilityChecked {
            op: op(&durable),
            result: Ok(()),
        },
    ));
    assert!(matches!(
        stop,
        Effect::StopRuntime {
            cause: StopCause::Evict { .. },
            ..
        }
    ));
    assert!(on_event(state, Event::RuntimeStopped { op: op(&stop) }).is_empty());
    assert!(matches!(
        state.phase(cell),
        Some(Phase::Dormant { epoch: 1 })
    ));
}

#[test]
fn idle_lazy_startup_is_io_free_and_failed_acquire_precedes_cell_ownership() {
    let mut state = state();
    assert!(on_event(
        &mut state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec: spec(NodeLeaseMode::Lazy),
        },
    )
    .is_empty());

    let read = only(on_event(
        &mut state,
        Event::RequestAt {
            request: 1,
            cell: "blocked".into(),
            now_ms: 2_000,
            now_mono_ms: 1_000,
        },
    ));
    let write = only(on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 2_000,
            now_mono_ms: 1_000,
            result: Ok(None),
        },
    ));
    let failed = only(on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&write),
            now_mono_ms: 1_001,
            result: Err(Failure::Definite),
            stamped_log_state: None,
        },
    ));
    assert!(matches!(
        failed,
        Effect::Complete {
            request: 1,
            result: Err(celld_logic::RequestError::NodeUnavailable)
        }
    ));
    assert_eq!(state.phase("blocked"), None, "cell routing never began");

    let retry = only(on_event(
        &mut state,
        Event::RequestAt {
            request: 2,
            cell: "blocked".into(),
            now_ms: 3_000,
            now_mono_ms: 2_000,
        },
    ));
    assert!(matches!(retry, Effect::ReadSelfNodeLease { .. }));
}

#[test]
fn lazy_lease_renews_while_resident_then_releases_after_eviction() {
    let mut state = state();
    let acquired = acquire_for_request(&mut state, 1, "cell");
    drive_from_owner_read_to_resident(&mut state, acquired, "cell");

    let renew = only(on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 1 },
            now_ms: 1_031,
            now_mono_ms: 31,
        },
    ));
    assert!(matches!(renew, Effect::CasNodeLease { .. }));
    let timers = on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&renew),
            now_mono_ms: 32,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "lease-2".into(),
            }),
            stamped_log_state: None,
        },
    );
    assert_eq!(timers.len(), 2);

    hibernate(&mut state, 1, "cell");
    let release = only(on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 2 },
            now_ms: 1_062,
            now_mono_ms: 62,
        },
    ));
    assert_eq!(release, Effect::ObserveNodeLeaseReleased);
    assert!(!state.node_authoritative());
}

#[test]
fn shadow_release_is_recorded_once_per_active_lifecycle_without_releasing() {
    let mut state = state();
    let read = only(on_event(
        &mut state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec: spec(NodeLeaseMode::Shadow),
        },
    ));
    let write = only(on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_000,
            now_mono_ms: 0,
            result: Ok(None),
        },
    ));
    assert_eq!(
        on_event(
            &mut state,
            Event::NodeLeaseCasCompleted {
                op: op(&write),
                now_mono_ms: 0,
                result: Ok(LeaseCasOutcome::Applied {
                    etag: "shadow-1".into(),
                }),
                stamped_log_state: None,
            },
        )
        .len(),
        2
    );

    let first = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 1 },
            now_ms: 1_030,
            now_mono_ms: 30,
        },
    );
    assert!(first.contains(&Effect::ObserveNodeLeaseShadowRelease { sequence: 1 }));
    let first_write = first
        .iter()
        .find(|effect| matches!(effect, Effect::CasNodeLease { .. }))
        .unwrap();
    on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(first_write),
            now_mono_ms: 30,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "shadow-2".into(),
            }),
            stamped_log_state: None,
        },
    );

    let second_idle = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 2 },
            now_ms: 1_060,
            now_mono_ms: 60,
        },
    );
    assert!(!second_idle
        .iter()
        .any(|effect| matches!(effect, Effect::ObserveNodeLeaseShadowRelease { .. })));
    let second_write = second_idle
        .iter()
        .find(|effect| matches!(effect, Effect::CasNodeLease { .. }))
        .unwrap();
    on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(second_write),
            now_mono_ms: 60,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "shadow-3".into(),
            }),
            stamped_log_state: None,
        },
    );

    let owner = only(on_event(
        &mut state,
        Event::RequestAt {
            request: 7,
            cell: "cell".into(),
            now_ms: 1_061,
            now_mono_ms: 61,
        },
    ));
    drive_from_owner_read_to_resident(&mut state, vec![owner], "cell");
    hibernate(&mut state, 7, "cell");

    let third = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 3 },
            now_ms: 1_090,
            now_mono_ms: 90,
        },
    );
    assert!(third.contains(&Effect::ObserveNodeLeaseShadowRelease { sequence: 2 }));
    assert!(state.node_authoritative());
    let batch = state.presence_snapshot().lazy_lease_shadow;
    assert_eq!(batch.dropped, 0);
    assert_eq!(
        batch
            .decisions
            .iter()
            .map(|decision| decision.sequence)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(batch.decisions.iter().all(|decision| {
        decision.snapshot.mode == NodeLeaseMode::Shadow
            && decision.snapshot.active_cells == 0
            && decision.expected.shadow_release
    }));
}
