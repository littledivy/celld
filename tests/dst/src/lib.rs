#![allow(dead_code)]

#[cfg(test)]
mod ack_fence;
#[cfg(test)]
mod activation_budget;
#[cfg(test)]
#[cfg(test)]
mod admission;
#[cfg(test)]
mod alarm_units;
#[cfg(test)]
mod cache_units;
#[cfg(test)]
mod capacity;
#[cfg(test)]
mod cron_oracle;
#[cfg(test)]
mod cron_units;
#[cfg(test)]
mod dead_node;
#[cfg(test)]
mod dead_node_reconciliation;
#[cfg(test)]
mod dead_node_reconciliation_units;
#[cfg(test)]
mod drain_units;
#[cfg(test)]
mod input_gate;
#[cfg(test)]
mod isolate_pool;
#[cfg(test)]
mod lease_safety;
#[cfg(test)]
mod lease_skew;
#[cfg(test)]
mod log_evict_units;
#[cfg(test)]
mod log_ship;
#[cfg(test)]
mod log_tier;
#[cfg(test)]
mod logic_predicates;
#[cfg(test)]
mod node_route_cache;
#[cfg(test)]
mod presence;
#[cfg(test)]
mod pressure;
#[cfg(test)]
mod pressure_units;
#[cfg(test)]
mod routing;
#[cfg(test)]
mod routing_units;
#[cfg(test)]
mod timed;
#[cfg(test)]
mod timed_release;
#[cfg(test)]
mod timed_request;
#[cfg(test)]
mod twin_gate;
#[cfg(test)]
mod wake_liveness;
#[cfg(test)]
mod wake_units;
#[cfg(test)]
mod websocket_close;
#[cfg(test)]
mod worker_routing;

use celld_logic::{
    on_event, AdoptedCell, CasGuard, CasOutcome, Config, Effect, Event, Failure, OpId, OwnerRecord,
    ProofSource, RequestError, RestoreOutcome, Route, State,
};
#[cfg(test)]
use celld_logic::{
    peer, Channel, LeaseCasOutcome, LocalCell, NodeLeaseRecord, NodeLeaseSpec, Phase, StopCause,
    Timer, WebSocketKind,
};
use std::collections::{BTreeMap, VecDeque};

/// A settled alarm emits its wake-entry effect alongside whatever else the
/// settle produced. Tests asserting a lifecycle effect drop it here; the ones
/// that care about the entry assert it directly.
pub(crate) fn without_wake_entry_effects(effects: Vec<Effect>) -> Vec<Effect> {
    effects
        .into_iter()
        .filter(|effect| !matches!(effect, Effect::ReconcileWakeEntry { .. }))
        .collect()
}

/// Every wake-entry effect in `effects`, as (cell, next_alarm_ms).
pub(crate) fn wake_entry_effects(effects: &[Effect]) -> Vec<(String, i64)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::ReconcileWakeEntry {
                cell,
                next_alarm_ms,
            } => Some((cell.clone(), *next_alarm_ms)),
            _ => None,
        })
        .collect()
}

fn one(effects: Vec<Effect>) -> Effect {
    assert_eq!(effects.len(), 1, "expected exactly one effect: {effects:?}");
    effects.into_iter().next().unwrap()
}

fn config(max_resident: usize) -> Config {
    Config {
        max_resident,
        max_activations: max_resident.max(1),
        max_evictions: 4,
        max_releases: 4,
        max_outbound_websockets: 32,
        alarm_resident_ms: 0,
        require_node_lease: false,
        peer_protocol: 2,
        // Untimed slices drive completions by hand, so a deadline would only
        // add timers they never fire. The timed modules opt in.
        operation_deadline_ms: None,
        // A cell stays until something needs the room.
        idle_evict_ms: None,
        // Sticky: these slices assert on phases, and a release would add a
        // second completion after every eviction that they never answer.
        ownership_on_evict: celld_logic::OwnershipOnEvict::Sticky,
        // No watermarks: capacity slices reason about the hard cap alone.
        // The pressure module opts in.
        pressure: celld_logic::pressure::PressureConfig::default(),
    }
}

/// A configuration whose activation effects are watched by a deadline, for
/// slices that model an executor which can fail to answer.
#[cfg(test)]
fn deadline_config(max_resident: usize, operation_deadline_ms: u64) -> Config {
    Config {
        operation_deadline_ms: Some(operation_deadline_ms),
        ..config(max_resident)
    }
}

#[cfg(test)]
fn node_config(max_resident: usize) -> Config {
    Config {
        max_resident,
        max_activations: max_resident.max(1),
        max_evictions: 4,
        max_releases: 4,
        max_outbound_websockets: 32,
        alarm_resident_ms: 0,
        require_node_lease: true,
        peer_protocol: 2,
        operation_deadline_ms: None,
        idle_evict_ms: None,
        pressure: celld_logic::pressure::PressureConfig::default(),
        ownership_on_evict: celld_logic::OwnershipOnEvict::Sticky,
    }
}

#[cfg(test)]
fn node_spec(ttl_ms: u64) -> NodeLeaseSpec {
    NodeLeaseSpec {
        addr: "127.0.0.1:8787".into(),
        peer_protocol: 2,
        generation: "generation-1".into(),
        resume_generation: None,
        ttl_ms,
    }
}

#[test]
fn peer_identities_cannot_smuggle_protocol_delimiters() {
    assert!(peer::valid_identity("node_17.abc-DEF9"));
    assert!(peer::valid_identity(&"a".repeat(128)));
    assert!(!peer::valid_identity(""));
    assert!(!peer::valid_identity(&"a".repeat(129)));
    assert!(!peer::valid_identity("has/slash"));
    assert!(!peer::valid_identity("has space"));
    assert!(!peer::valid_identity("percent%"));
}

#[test]
fn peer_clock_and_replay_windows_are_two_sided_and_nested() {
    assert!(peer::within_clock_window(1_000, 1_100, 100));
    assert!(peer::within_clock_window(1_000, 900, 100));
    assert!(!peer::within_clock_window(1_000, 1_101, 100));
    assert!(!peer::within_clock_window(1_000, 899, 100));
    for age in 0..=100 {
        assert!(peer::within_clock_window(1_000, 1_000 - age, 100));
        assert!(!peer::replay_entry_expired(1_000, 1_000 - age, 100));
    }
    assert!(peer::replay_entry_expired(1_000, 899, 100));
}

#[cfg(test)]
fn establish_node_lease(state: &mut State, ttl_ms: u64) -> Vec<Effect> {
    let read = one(on_event(
        state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec: node_spec(ttl_ms),
        },
    ));
    let write = one(on_event(
        state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_000,
            now_mono_ms: 0,
            result: Ok(None),
        },
    ));
    on_event(
        state,
        Event::NodeLeaseCasCompleted {
            op: op(&write),
            now_mono_ms: 0,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "lease-e1".into(),
            }),
            stamped_log_state: None,
        },
    )
}

/// The op, cell, and epoch a firing carries. `Event::AlarmFinished` reports
/// all three, because the gate the core opens for the consuming commit is
/// keyed by the cell and epoch the firing was dispatched against.
fn fired(effect: &Effect) -> (OpId, String, u64) {
    match effect {
        Effect::FireAlarm {
            op, cell, epoch, ..
        } => (*op, cell.clone(), *epoch),
        other => panic!("expected a firing alarm: {other:?}"),
    }
}

fn op(effect: &Effect) -> OpId {
    match effect {
        Effect::CloseWebSocket { .. } | Effect::CancelCellActivity { .. } => {
            panic!("a socket or activity cancellation carries no op")
        }
        Effect::ReconcileWakeEntry { .. } => panic!("a wake-entry mirror carries no op"),
        Effect::ReadSelfNodeLease { op }
        | Effect::CasNodeLease { op, .. }
        | Effect::ReadOwner { op, .. }
        | Effect::ReadNodeLease { op, .. }
        | Effect::RecoverNodeLog { op, .. }
        | Effect::ReadCapacityPeers { op, .. }
        | Effect::CasOwner { op, .. }
        | Effect::ReleaseOwner { op, .. }
        | Effect::AdoptReleased { op, .. }
        | Effect::VerifyOwnership { op, .. }
        | Effect::Restore { op, .. }
        | Effect::StartRuntime { op, .. }
        | Effect::Publish { op, .. }
        | Effect::EnsureDurable { op, .. }
        | Effect::AwaitDurable { op, .. }
        | Effect::StopRuntime { op, .. }
        | Effect::FireAlarm { op, .. } => *op,
        Effect::ScheduleTimer { .. }
        | Effect::ReadLocalCells
        | Effect::Complete { .. }
        | Effect::Release { .. }
        | Effect::CompleteWorker { .. }
        | Effect::Halt { .. } => {
            panic!("effect has no operation id")
        }
    }
}

fn begin(state: &mut State, request: u64, cell: &str) -> Effect {
    one(on_event(
        state,
        Event::Request {
            request,
            cell: cell.into(),
        },
    ))
}

fn drive_to_publish(state: &mut State, request: u64, cell: &str) -> Effect {
    drive_to_publish_in(state, request, cell, None)
}

/// The cold route through to the publish effect, reporting `isolate` as the
/// realm the shell gave the cell. Eviction order groups on it.
fn drive_to_publish_in(
    state: &mut State,
    request: u64,
    cell: &str,
    isolate: Option<usize>,
) -> Effect {
    let resolve = begin(state, request, cell);
    let acquire = one(on_event(
        state,
        Event::OwnerRead {
            op: op(&resolve),
            now_ms: 0,
            result: Ok(None),
        },
    ));
    let restore = one(on_event(
        state,
        Event::OwnerCasCompleted {
            op: op(&acquire),
            result: Ok(CasOutcome::Applied),
        },
    ));
    let start = one(on_event(
        state,
        Event::RestoreCompleted {
            op: op(&restore),
            result: Ok(RestoreOutcome {
                restored: false,
                alarm: None,
            }),
        },
    ));
    one(on_event(
        state,
        Event::RuntimeStarted {
            isolate,
            op: op(&start),
            result: Ok(()),
        },
    ))
}

#[test]
fn only_publication_makes_an_activation_routable() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 7, "a");
    assert!(matches!(state.phase("a"), Some(Phase::Publishing { .. })));

    let complete = one(on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    ));
    assert_eq!(
        complete,
        Effect::Complete {
            request: 7,
            result: Ok(Route::Local)
        }
    );
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));
    state.validate().unwrap();
}

#[test]
fn a_stale_completion_cannot_skip_an_activation_stage() {
    let mut state = State::new("n1", config(1));
    let resolve = begin(&mut state, 1, "a");
    let stale = op(&resolve);
    let acquire = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: stale,
            now_ms: 0,
            result: Ok(None),
        },
    ));
    assert!(on_event(
        &mut state,
        Event::Published {
            op: stale,
            result: Ok(())
        }
    )
    .is_empty());
    assert!(
        matches!(state.phase("a"), Some(Phase::Acquiring { op: current, .. }) if *current == op(&acquire))
    );
}

#[test]
fn foreign_ownership_is_routed_when_live_and_taken_over_when_dead() {
    let record = OwnerRecord {
        node: Some("n2".into()),
        epoch: 7,
        etag: "foreign-etag".into(),
    };

    let mut live = State::new("n1", config(1));
    let read = begin(&mut live, 1, "a");
    let lease = one(on_event(
        &mut live,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(record.clone())),
        },
    ));
    assert!(matches!(
        lease,
        Effect::ReadNodeLease { ref owner, .. } if owner == "n2"
    ));
    let routed = one(on_event(
        &mut live,
        Event::NodeLeaseRead {
            op: op(&lease),
            now_ms: 1_000,
            result: Ok(Some(NodeLeaseRecord {
                node: "n2".into(),
                addr: "10.0.0.2:8787".into(),
                expires_ms: 2_000,
                peer_protocol: 2,
                generation: String::new(),
                log_state: None,
                etag: String::new(),
            })),
        },
    ));
    assert_eq!(
        routed,
        Effect::Complete {
            request: 1,
            result: Ok(Route::Remote {
                node: "n2".into(),
                addr: "10.0.0.2:8787".into(),
                epoch: 7,
                peer_protocol: 2,
            }),
        }
    );

    let mut dead = State::new("n1", config(1));
    let read = begin(&mut dead, 2, "a");
    let lease = one(on_event(
        &mut dead,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(record)),
        },
    ));
    let claim = one(on_event(
        &mut dead,
        Event::NodeLeaseRead {
            op: op(&lease),
            now_ms: 1_000,
            result: Ok(Some(NodeLeaseRecord {
                node: "n2".into(),
                addr: "10.0.0.2:8787".into(),
                expires_ms: 1_000,
                peer_protocol: 2,
                generation: String::new(),
                log_state: None,
                etag: String::new(),
            })),
        },
    ));
    assert!(matches!(
        claim,
        Effect::CasOwner {
            guard: CasGuard::Match(ref etag),
            epoch: 8,
            takeover: true,
            ..
        } if etag == "foreign-etag"
    ));
    let restore = one(on_event(
        &mut dead,
        Event::OwnerCasCompleted {
            op: op(&claim),
            result: Ok(CasOutcome::Applied),
        },
    ));
    assert!(matches!(
        restore,
        Effect::Restore {
            spec: celld_logic::RestoreSpec {
                epoch: 8,
                fresh: false,
                took_over: true,
                resume_local: false,
                ref prior,
            },
            ..
        } if prior.as_deref() == Some("n2")
    ));
}

#[test]
fn a_live_incompatible_peer_is_not_mistaken_for_a_dead_owner() {
    let mut state = State::new("n1", config(1));
    let read = begin(&mut state, 1, "a");
    let lease = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("n2".into()),
                epoch: 7,
                etag: "foreign-etag".into(),
            })),
        },
    ));
    let result = one(on_event(
        &mut state,
        Event::NodeLeaseRead {
            op: op(&lease),
            now_ms: 1_000,
            result: Ok(Some(NodeLeaseRecord {
                node: "n2".into(),
                addr: "10.0.0.2:8787".into(),
                expires_ms: 2_000,
                peer_protocol: 1,
                generation: String::new(),
                log_state: None,
                etag: String::new(),
            })),
        },
    ));
    assert_eq!(
        result,
        Effect::Complete {
            request: 1,
            result: Err(RequestError::PeerIncompatible),
        }
    );
    assert_eq!(state.phase("a"), Some(&Phase::Inactive));
}

#[test]
fn remote_route_invalidation_is_scoped_to_the_observed_owner_generation() {
    let mut state = State::new("n1", config(1));
    let read = begin(&mut state, 1, "a");
    let lease = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("n2".into()),
                epoch: 7,
                etag: "foreign-etag".into(),
            })),
        },
    ));
    on_event(
        &mut state,
        Event::NodeLeaseRead {
            op: op(&lease),
            now_ms: 1_000,
            result: Ok(Some(NodeLeaseRecord {
                node: "n2".into(),
                addr: "10.0.0.2:8787".into(),
                expires_ms: 2_000,
                peer_protocol: 2,
                generation: String::new(),
                log_state: None,
                etag: String::new(),
            })),
        },
    );

    assert!(on_event(
        &mut state,
        Event::InvalidateRemote {
            cell: "a".into(),
            node: "n2".into(),
            epoch: 6,
        },
    )
    .is_empty());
    assert!(matches!(
        state.phase("a"),
        Some(Phase::Remote { epoch: 7, .. })
    ));
    assert!(on_event(
        &mut state,
        Event::InvalidateRemote {
            cell: "a".into(),
            node: "n2".into(),
            epoch: 7,
        },
    )
    .is_empty());
    assert_eq!(state.phase("a"), Some(&Phase::Inactive));
    assert!(matches!(
        begin(&mut state, 2, "a"),
        Effect::ReadOwner { .. }
    ));
}

#[test]
fn ambiguous_cas_is_reconciled_without_advancing_the_epoch_twice() {
    let mut state = State::new("n1", config(1));
    let read = begin(&mut state, 1, "a");
    let claim = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(None),
        },
    ));
    let reconcile = one(on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&claim),
            result: Err(Failure::Ambiguous),
        },
    ));
    assert!(matches!(reconcile, Effect::ReadOwner { .. }));

    let restore = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&reconcile),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("n1".into()),
                epoch: 1,
                etag: "landed".into(),
            })),
        },
    ));
    assert!(matches!(
        restore,
        Effect::Restore {
            spec: celld_logic::RestoreSpec {
                epoch: 1,
                fresh: true,
                took_over: false,
                resume_local: false,
                prior: None,
            },
            ..
        }
    ));
}

/// The v0 ambiguous-CAS window, closed: a takeover whose acquire the store
/// answered ambiguously and whose reconcile read confirmed it must name the
/// displaced owner in its restore spec exactly like a directly-confirmed
/// one — the node-log takeover interlock runs off that name, and losing it
/// here skipped recovery of the dead owner's acked tail.
#[test]
fn reconcile_confirmed_takeover_names_the_prior_owner() {
    let mut state = State::new("n1", config(1));
    let read = begin(&mut state, 1, "a");
    let lease = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("n2".into()),
                epoch: 7,
                etag: "foreign-etag".into(),
            })),
        },
    ));
    let claim = one(on_event(
        &mut state,
        Event::NodeLeaseRead {
            op: op(&lease),
            now_ms: 1_000,
            result: Ok(None),
        },
    ));
    assert!(matches!(
        claim,
        Effect::CasOwner {
            epoch: 8,
            takeover: true,
            ..
        }
    ));
    let reconcile = one(on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&claim),
            result: Err(Failure::Ambiguous),
        },
    ));
    assert!(matches!(reconcile, Effect::ReadOwner { .. }));
    let restore = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&reconcile),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("n1".into()),
                epoch: 8,
                etag: "landed".into(),
            })),
        },
    ));
    assert!(matches!(
        restore,
        Effect::Restore {
            spec: celld_logic::RestoreSpec {
                epoch: 8,
                fresh: false,
                took_over: true,
                resume_local: false,
                ref prior,
            },
            ..
        } if prior.as_deref() == Some("n2")
    ));
}

#[test]
fn capacity_is_reserved_fifo_and_released_after_cleanup() {
    let mut state = State::new("n1", config(1));
    let publish_a = drive_to_publish(&mut state, 1, "a");
    let completed_a = on_event(
        &mut state,
        Event::Published {
            op: op(&publish_a),
            result: Ok(()),
        },
    );
    assert!(matches!(
        completed_a.as_slice(),
        [Effect::Complete { request: 1, .. }]
    ));

    let resolve_b = begin(&mut state, 2, "b");
    assert!(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolve_b),
            now_ms: 0,
            result: Ok(None),
        }
    )
    .is_empty());
    assert_eq!(state.waiting(), vec!["b"]);
    assert_eq!(state.occupied(), 1);
    assert!(on_event(&mut state, Event::Evict { cell: "a".into() }).is_empty());

    let durable_a = one(on_event(&mut state, Event::ActivityFinished { request: 1 }));
    assert!(matches!(
        durable_a,
        Effect::EnsureDurable {
            ref cell,
            epoch: 1,
            ..
        } if cell == "a"
    ));
    let stop_a = one(on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durable_a),
            result: Ok(()),
        },
    ));
    let acquire_b = one(on_event(
        &mut state,
        Event::RuntimeStopped { op: op(&stop_a) },
    ));
    assert!(matches!(acquire_b, Effect::CasOwner { cell, .. } if cell == "b"));
    assert_eq!(state.occupied(), 1);
    state.validate().unwrap();
}

/// Resolve ownership for a cold request and park it in the capacity queue.
/// The caller guarantees the node is at its resident ceiling.
#[cfg(test)]
fn park_waiter(state: &mut State, request: u64, cell: &str) {
    let resolve = begin(state, request, cell);
    assert!(
        on_event(
            state,
            Event::OwnerRead {
                op: op(&resolve),
                now_ms: 0,
                result: Ok(None),
            },
        )
        .is_empty(),
        "expected {cell} to wait for capacity"
    );
}

/// Finish the resident `(cell, request)`; demand shedding then evicts the
/// idle resident to make room. Returns what the freed slot admits: the
/// `CasOwner` for the next waiter. The caller guarantees the capacity queue
/// is non-empty — with no waiter there is no demand and the resident stays.
#[cfg(test)]
fn release_resident(state: &mut State, (cell, request): &(String, u64)) -> Vec<Effect> {
    let request = *request;
    let durable = one(on_event(state, Event::ActivityFinished { request }));
    assert!(matches!(&durable, Effect::EnsureDurable { cell: c, .. } if c == cell));
    let stop = one(on_event(
        state,
        Event::DurabilityChecked {
            op: op(&durable),
            result: Ok(()),
        },
    ));
    on_event(state, Event::RuntimeStopped { op: op(&stop) })
}

/// Drive an admitted waiter's `CasOwner` through to a routed local request.
#[cfg(test)]
fn finish_admission(state: &mut State, acquire: &Effect, request: u64) {
    let restore = one(on_event(
        state,
        Event::OwnerCasCompleted {
            op: op(acquire),
            result: Ok(CasOutcome::Applied),
        },
    ));
    let start = one(on_event(
        state,
        Event::RestoreCompleted {
            op: op(&restore),
            result: Ok(RestoreOutcome {
                restored: false,
                alarm: None,
            }),
        },
    ));
    let publish = one(on_event(
        state,
        Event::RuntimeStarted {
            isolate: None,
            op: op(&start),
            result: Ok(()),
        },
    ));
    let complete = one(on_event(
        state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    ));
    assert!(matches!(
        complete,
        Effect::Complete {
            request: r,
            result: Ok(Route::Local),
        } if r == request
    ));
}

/// THE PROPERTY THE FLEET VIOLATED: no capacity waiter starves. Formerly
/// pinned against `pressure::admit`, a pure FIFO function production never
/// called — the live policy is the `capacity_waiters` queue this test
/// drives through `State`. Arrival order deliberately disagrees with id
/// order, so an implementation that "admits" by iterating a sorted map
/// fails; a late arrival joins the back rather than racing in.
#[test]
fn capacity_waiters_are_admitted_in_arrival_order_not_id_order() {
    let mut state = State::new(
        "n1",
        Config {
            max_activations: 8,
            ..config(1)
        },
    );
    let publish = drive_to_publish(&mut state, 1, "r");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    park_waiter(&mut state, 2, "z");
    park_waiter(&mut state, 3, "m");
    park_waiter(&mut state, 4, "a");
    assert_eq!(state.waiting(), vec!["z", "m", "a"]);

    let admitted = one(release_resident(&mut state, &("r".into(), 1)));
    assert!(matches!(&admitted, Effect::CasOwner { cell, .. } if cell == "z"));
    finish_admission(&mut state, &admitted, 2);
    // A continuous arrival: "q" is younger than every parked waiter and
    // must be served last, however early its id sorts.
    park_waiter(&mut state, 5, "q");

    let mut order = Vec::new();
    let mut resident = ("z".to_string(), 2_u64);
    for expected_request in [3, 4, 5] {
        let admitted = one(release_resident(&mut state, &resident));
        let Effect::CasOwner { cell, .. } = &admitted else {
            panic!("expected an admission, got {admitted:?}");
        };
        order.push(cell.clone());
        finish_admission(&mut state, &admitted, expected_request);
        resident = (cell.clone(), expected_request);
        state.validate().unwrap();
    }
    assert_eq!(order, vec!["m", "a", "q"]);
    // The queue is drained; the last resident's idle finish sheds nothing.
    assert!(state.waiting().is_empty());
    assert!(on_event(
        &mut state,
        Event::ActivityFinished {
            request: resident.1
        },
    )
    .is_empty());
    state.validate().unwrap();
}

/// One waiter, one victim. `shed_one` is reachable from every activity
/// finish and websocket close, so a queued waiter must not turn each of
/// those triggers into another eviction: an eviction already in flight
/// covers the waiter, and the cut is spent on commit, never on
/// nomination. Before the guard counted in-flight evictions, one waiter
/// on a full node of idle residents shed a victim per trigger -- seven
/// evictions for four admissions in the sticky conformance test.
#[test]
fn a_parked_waiter_sheds_one_victim_not_one_per_trigger() {
    let mut state = State::new(
        "n1",
        Config {
            max_activations: 8,
            ..config(2)
        },
    );
    for (request, cell) in [(1_u64, "a"), (2, "b")] {
        let publish = drive_to_publish(&mut state, request, cell);
        on_event(
            &mut state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        );
        on_event(&mut state, Event::ActivityFinished { request });
    }
    // Parking on a full node of idle residents nominates exactly one victim.
    let resolve = begin(&mut state, 3, "c");
    let effects = on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolve),
            now_ms: 0,
            result: Ok(None),
        },
    );
    assert_eq!(
        effects
            .iter()
            .filter(|e| matches!(e, Effect::EnsureDurable { .. }))
            .count(),
        1,
        "the waiter demands one eviction: {effects:?}"
    );
    // A redundant trigger while that eviction is in flight nominates nothing.
    let effects = on_event(&mut state, Event::ActivityFinished { request: 1 });
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::EnsureDurable { .. })),
        "an in-flight eviction already covers the waiter: {effects:?}"
    );
    state.validate().unwrap();
}

/// A rescue releases its eviction permit. A request that wins the race
/// with a voluntary eviction flips the victim back to Resident and makes
/// the durability completion harmless -- but the eviction permit taken
/// at nomination must come back too. Leaked, each rescue permanently
/// consumes one of `max_evictions`, and after enough rescues `shed_one`
/// stands down forever: waiters starve on a node full of idle residents.
/// The live form was the sticky conformance sweep -- four rescues, four
/// leaked permits, a wedged node.
#[test]
fn a_rescued_eviction_returns_its_permit() {
    let mut state = State::new(
        "n1",
        Config {
            max_activations: 8,
            ..config(2)
        },
    );
    for (request, cell) in [(1_u64, "a"), (2, "b")] {
        let publish = drive_to_publish(&mut state, request, cell);
        on_event(
            &mut state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        );
        on_event(&mut state, Event::ActivityFinished { request });
    }
    // Parking on a full node of idle residents nominates one victim.
    let resolve = begin(&mut state, 3, "c");
    let effects = on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolve),
            now_ms: 0,
            result: Ok(None),
        },
    );
    let durable = effects
        .iter()
        .find(|e| matches!(e, Effect::EnsureDurable { .. }))
        .expect("the waiter demands one eviction")
        .clone();
    let Effect::EnsureDurable { cell: victim, .. } = &durable else {
        unreachable!()
    };
    let victim = victim.clone();
    // A request for the victim wins the race and rescues it.
    let effects = on_event(
        &mut state,
        Event::Request {
            request: 4,
            cell: victim.clone(),
        },
    );
    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::Complete {
                request: 4,
                result: Ok(Route::Local)
            }
        )),
        "the rescued victim serves the request locally: {effects:?}"
    );
    // The stale durability completion is harmless either way; the permit
    // must be back so the parked waiter can still be served.
    on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durable),
            result: Ok(()),
        },
    );
    let effects = on_event(&mut state, Event::ActivityFinished { request: 4 });
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::EnsureDurable { .. })),
        "the freed trigger must nominate the other idle resident for the \
         still-parked waiter -- a leaked permit stands shedding down \
         forever: {effects:?}"
    );
    state.validate().unwrap();
}

/// The seeded form: under continuous random arrivals and releases, every
/// admission is exactly the oldest waiter — the bound that means a waiter
/// with `k` ahead of it is admitted within `k` releases, so no schedule
/// can starve it.
#[test]
fn capacity_admission_never_reorders_arrivals() {
    for seed in 0..64_u64 {
        let mut rng = seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1;
        let mut next = move || {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            rng >> 16
        };
        let mut state = State::new(
            "n1",
            Config {
                max_activations: 16,
                ..config(1)
            },
        );
        let publish = drive_to_publish(&mut state, 1, "c0");
        on_event(
            &mut state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        );
        let mut resident = ("c0".to_string(), 1_u64);
        let mut expected: VecDeque<(String, u64)> = VecDeque::new();
        let mut request = 1_u64;
        let mut cell_n = 0_u32;
        for _ in 0..40 {
            let park = expected.len() < 12 && (expected.is_empty() || next() % 5 < 3);
            if park {
                request += 1;
                cell_n += 1;
                // Ids decrease as arrivals get younger, so any ordering by
                // id instead of arrival is caught at once.
                let cell = format!("c{}", 1_000 - cell_n);
                park_waiter(&mut state, request, &cell);
                expected.push_back((cell, request));
            } else {
                let admitted = one(release_resident(&mut state, &resident));
                let (cell, req) = expected.pop_front().unwrap();
                assert!(
                    matches!(
                        &admitted,
                        Effect::CasOwner { cell: c, .. } if *c == cell
                    ),
                    "seed {seed}: admitted {admitted:?}, expected {cell}"
                );
                finish_admission(&mut state, &admitted, req);
                resident = (cell, req);
            }
            state.validate().unwrap();
        }
    }
}

#[test]
fn every_local_activity_pins_the_resident_until_it_finishes() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    assert_eq!(
        one(on_event(
            &mut state,
            Event::Request {
                request: 2,
                cell: "a".into(),
            },
        )),
        Effect::Complete {
            request: 2,
            result: Ok(Route::Local),
        }
    );

    let resolve_b = begin(&mut state, 3, "b");
    assert!(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolve_b),
            now_ms: 0,
            result: Ok(None),
        },
    )
    .is_empty());
    assert!(on_event(&mut state, Event::ActivityFinished { request: 1 },).is_empty());
    assert!(on_event(&mut state, Event::Evict { cell: "a".into() },).is_empty());
    assert!(matches!(
        one(on_event(
            &mut state,
            Event::ActivityFinished { request: 2 },
        )),
        Effect::EnsureDurable { cell, .. } if cell == "a"
    ));
}

#[test]
fn regular_websockets_pin_residency_until_the_exact_socket_closes() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(
        &mut state,
        Event::WebSocketOpened {
            cell: "a".into(),
            websocket: 9,
            kind: WebSocketKind::Regular,
        },
    );
    assert_eq!(state.websocket_count("a"), 1);
    assert!(on_event(&mut state, Event::ActivityFinished { request: 1 }).is_empty());

    let resolve_b = begin(&mut state, 2, "b");
    assert!(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolve_b),
            now_ms: 0,
            result: Ok(None),
        },
    )
    .is_empty());
    assert!(on_event(&mut state, Event::Evict { cell: "a".into() }).is_empty());

    assert!(matches!(
        one(on_event(
            &mut state,
            Event::WebSocketClosed {
                cell: "a".into(),
                websocket: 9,
            },
        )),
        Effect::EnsureDurable { cell, .. } if cell == "a"
    ));
    assert_eq!(state.websocket_count("a"), 0);
    state.validate().unwrap();
}

#[test]
fn hibernatable_websockets_do_not_pin_residency() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(
        &mut state,
        Event::WebSocketOpened {
            cell: "a".into(),
            websocket: 11,
            kind: WebSocketKind::Hibernatable,
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });

    assert!(matches!(
        one(on_event(&mut state, Event::Evict { cell: "a".into() })),
        Effect::EnsureDurable { cell, .. } if cell == "a"
    ));
    assert_eq!(state.websocket_count("a"), 1);
    state.validate().unwrap();
}

#[test]
fn a_settled_alarm_always_says_what_the_bucket_entry_should_be() {
    // The bucket's wake entry has to follow the alarm, and an alarm settles
    // two ways: a request changes it, or a firing consumes it. Both arrive at
    // the same place in the core, so the core is the only thing that can say
    // "the entry should now be X" once rather than the shell remembering to
    // ask on each path separately. It forgot the firing path once, and the
    // entry outlived its alarm: every later due scan found a hint for an
    // alarm that had already fired and woke a cell with nothing to do.
    let mut state = State::new("n", config(4));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });

    // Arming says the entry should exist, at the due time.
    let armed = on_event(
        &mut state,
        Event::AlarmObserved {
            cell: "a".into(),
            at_ms: Some(1_500),
            covered: false,
            now_ms: 1_000,
            now_mono_ms: 50,
        },
    );
    assert_eq!(
        wake_entry_effects(&armed),
        vec![("a".to_string(), 1_500)],
        "an armed alarm must tell the shell to write its entry"
    );
    let _ = &armed;

    // An activity that leaves the alarm alone says nothing: re-stating it
    // would put a bucket round trip on the end of every request.
    let unchanged = on_event(
        &mut state,
        Event::AlarmObserved {
            cell: "a".into(),
            at_ms: Some(1_500),
            covered: false,
            now_ms: 1_100,
            now_mono_ms: 60,
        },
    );
    assert_eq!(
        wake_entry_effects(&unchanged),
        vec![],
        "an unchanged alarm must not re-state its entry"
    );

    // Fire it, then consume it. This is the path the shell used to miss.
    // Settling always re-versions the timer, so take the live one from the
    // most recent settle rather than the arm.
    let timer = unchanged
        .iter()
        .find_map(|effect| match effect {
            Effect::ScheduleTimer {
                timer: Timer::CellAlarm { cell, generation },
                ..
            } if cell == "a" => Some(Timer::CellAlarm {
                cell: cell.clone(),
                generation: *generation,
            }),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected an alarm timer: {unchanged:?}"));
    let fire = one(on_event(
        &mut state,
        Event::TimerFired {
            timer,
            now_ms: 1_500,
            now_mono_ms: 551,
        },
    ));
    let consumed = on_event(
        &mut state,
        Event::AlarmFinished {
            op: fired(&fire).0,
            cell: fired(&fire).1,
            epoch: fired(&fire).2,
            now_ms: 1_510,
            now_mono_ms: 561,
            result: Ok((None, false, None)),
        },
    );
    assert_eq!(
        wake_entry_effects(&consumed),
        vec![("a".to_string(), -1)],
        "a consumed alarm must tell the shell to delete its entry"
    );
}

#[test]
fn resident_alarms_are_explicit_versioned_timers_and_never_fire_early() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });

    let scheduled = one(without_wake_entry_effects(on_event(
        &mut state,
        Event::AlarmObserved {
            cell: "a".into(),
            at_ms: Some(1_500),
            covered: false,
            now_ms: 1_000,
            now_mono_ms: 50,
        },
    )));
    let Effect::ScheduleTimer { timer, at_mono_ms } = scheduled else {
        panic!("expected alarm timer")
    };
    assert_eq!(at_mono_ms, 550);
    assert!(on_event(&mut state, Event::Evict { cell: "a".into() },).is_empty());

    let corrected = one(on_event(
        &mut state,
        Event::TimerFired {
            timer: timer.clone(),
            now_ms: 1_499,
            now_mono_ms: 550,
        },
    ));
    assert!(matches!(
        corrected,
        Effect::ScheduleTimer {
            at_mono_ms: 551,
            ..
        }
    ));
    let fire = one(on_event(
        &mut state,
        Event::TimerFired {
            timer: timer.clone(),
            now_ms: 1_500,
            now_mono_ms: 551,
        },
    ));
    assert!(matches!(
        fire,
        Effect::FireAlarm {
            ref cell,
            scheduled_ms: 1_500,
            ..
        } if cell == "a"
    ));
    assert!(on_event(
        &mut state,
        Event::TimerFired {
            timer,
            now_ms: 1_500,
            now_mono_ms: 551,
        },
    )
    .is_empty());

    assert!(matches!(
        one(without_wake_entry_effects(on_event(
            &mut state,
            Event::AlarmFinished {
                op: fired(&fire).0,
                cell: fired(&fire).1,
                epoch: fired(&fire).2,
                now_ms: 1_510,
                now_mono_ms: 561,
                result: Ok((Some(2_000), false, None)),
            },
        ))),
        Effect::ScheduleTimer {
            at_mono_ms: 1_051,
            ..
        }
    ));
}

#[test]
fn an_unchanged_observation_cannot_redispatch_a_firing_alarm() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });

    let scheduled = one(without_wake_entry_effects(on_event(
        &mut state,
        Event::AlarmObserved {
            cell: "a".into(),
            at_ms: Some(1_500),
            covered: false,
            now_ms: 1_000,
            now_mono_ms: 50,
        },
    )));
    let Effect::ScheduleTimer { timer, .. } = scheduled else {
        panic!("expected alarm timer")
    };
    let fire = one(on_event(
        &mut state,
        Event::TimerFired {
            timer: timer.clone(),
            now_ms: 1_500,
            now_mono_ms: 550,
        },
    ));

    // The request that armed the alarm can remain on the output gate until
    // after the alarm starts. Its activity report observes the unchanged
    // cached deadline; it must not turn the live firing back into an arm.
    assert!(on_event(
        &mut state,
        Event::AlarmObserved {
            cell: "a".into(),
            at_ms: Some(1_500),
            covered: true,
            now_ms: 1_501,
            now_mono_ms: 551,
        },
    )
    .is_empty());
    assert!(on_event(
        &mut state,
        Event::TimerFired {
            timer,
            now_ms: 1_501,
            now_mono_ms: 551,
        },
    )
    .is_empty());

    let consumed = on_event(
        &mut state,
        Event::AlarmFinished {
            op: fired(&fire).0,
            cell: fired(&fire).1,
            epoch: fired(&fire).2,
            now_ms: 1_510,
            now_mono_ms: 560,
            result: Ok((None, true, None)),
        },
    );
    assert_eq!(
        wake_entry_effects(&consumed),
        vec![("a".to_string(), -1)],
        "the original firing must retain its claim through completion"
    );
    state.validate().unwrap();
}

#[test]
fn observing_an_alarm_retires_a_racing_eviction() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });
    let durability = one(on_event(&mut state, Event::Evict { cell: "a".into() }));

    assert!(matches!(
        one(without_wake_entry_effects(on_event(
            &mut state,
            Event::AlarmObserved {
                cell: "a".into(),
                at_ms: Some(2_000),
                covered: false,
                now_ms: 1_000,
                now_mono_ms: 0,
            },
        ))),
        Effect::ScheduleTimer { .. }
    ));
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));
    assert!(on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durability),
            result: Ok(()),
        },
    )
    .is_empty());
}

#[test]
fn a_covered_alarm_hibernates_and_reactivates_from_its_timer() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });
    let alarm_timer = one(without_wake_entry_effects(on_event(
        &mut state,
        Event::AlarmObserved {
            cell: "a".into(),
            at_ms: Some(1_500),
            covered: true,
            now_ms: 1_000,
            now_mono_ms: 0,
        },
    )));
    let Effect::ScheduleTimer { timer, .. } = alarm_timer else {
        panic!("expected alarm timer")
    };

    let durable = one(on_event(&mut state, Event::Evict { cell: "a".into() }));
    let stop = one(on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durable),
            result: Ok(()),
        },
    ));
    assert!(on_event(&mut state, Event::RuntimeStopped { op: op(&stop) },).is_empty());
    assert_eq!(state.phase("a"), Some(&Phase::Dormant { epoch: 1 }));

    let wake = on_event(
        &mut state,
        Event::TimerFired {
            timer,
            now_ms: 1_500,
            now_mono_ms: 500,
        },
    );
    let read = wake
        .iter()
        .find(|effect| matches!(effect, Effect::ReadOwner { .. }))
        .expect("alarm wake re-reads ownership");
    let retry_timer = wake
        .iter()
        .find_map(|effect| match effect {
            Effect::ScheduleTimer { timer, .. } => Some(timer.clone()),
            _ => None,
        })
        .expect("alarm wake keeps checking until publication");
    let claim = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(read),
            now_ms: 1_500,
            result: Ok(Some(OwnerRecord {
                node: Some("n1".into()),
                epoch: 1,
                etag: "owned-e1".into(),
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
    assert!(matches!(
        restore,
        Effect::Restore {
            ref spec,
            ..
        } if spec.epoch == 2 && !spec.fresh && !spec.took_over
    ));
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
    let republish = one(on_event(
        &mut state,
        Event::RuntimeStarted {
            isolate: None,
            op: op(&start),
            result: Ok(()),
        },
    ));
    assert!(on_event(
        &mut state,
        Event::Published {
            op: op(&republish),
            result: Ok(()),
        },
    )
    .is_empty());
    assert!(matches!(
        one(on_event(
            &mut state,
            Event::TimerFired {
                timer: retry_timer,
                now_ms: 1_600,
                now_mono_ms: 600,
            },
        )),
        Effect::FireAlarm { cell, .. } if cell == "a"
    ));
}

#[test]
fn a_boot_wake_hint_creates_activation_demand_without_a_request() {
    let mut state = State::new("n1", config(1));
    let read = one(on_event(
        &mut state,
        Event::WakeHint {
            cell: "alarm-cell".into(),
        },
    ));
    assert!(matches!(
        read,
        Effect::ReadOwner { ref cell, .. } if cell == "alarm-cell"
    ));
    let acquire = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("n1".into()),
                epoch: 7,
                etag: "owner-e7".into(),
            })),
        },
    ));
    assert!(matches!(
        acquire,
        Effect::CasOwner {
            ref cell,
            epoch: 8,
            ..
        } if cell == "alarm-cell"
    ));
}

#[test]
fn failed_durability_proof_cancels_eviction_and_keeps_routing() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });

    let durable = one(on_event(&mut state, Event::Evict { cell: "a".into() }));
    assert!(matches!(
        state.phase("a"),
        Some(Phase::EnsuringDurability { epoch: 1, .. })
    ));
    assert_eq!(state.residents(), vec!["a"]);
    assert!(on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durable),
            result: Err(Failure::Ambiguous),
        },
    )
    .is_empty());
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));
    assert_eq!(
        one(on_event(
            &mut state,
            Event::Request {
                request: 2,
                cell: "a".into(),
            },
        )),
        Effect::Complete {
            request: 2,
            result: Ok(Route::Local),
        }
    );
}

#[test]
fn a_request_retires_an_inflight_durability_proof() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });
    let durable = one(on_event(&mut state, Event::Evict { cell: "a".into() }));

    assert_eq!(
        one(on_event(
            &mut state,
            Event::Request {
                request: 2,
                cell: "a".into(),
            },
        )),
        Effect::Complete {
            request: 2,
            result: Ok(Route::Local),
        }
    );
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));
    assert!(on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durable),
            result: Ok(()),
        },
    )
    .is_empty());
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));
}

#[test]
fn a_request_arriving_during_eviction_reactivates_in_a_new_epoch() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });
    let durable = one(on_event(&mut state, Event::Evict { cell: "a".into() }));
    let stop = one(on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durable),
            result: Ok(()),
        },
    ));
    assert!(on_event(
        &mut state,
        Event::Request {
            request: 2,
            cell: "a".into(),
        },
    )
    .is_empty());

    let read = one(on_event(
        &mut state,
        Event::RuntimeStopped { op: op(&stop) },
    ));
    assert!(matches!(
        read,
        Effect::ReadOwner {
            ref cell,
            ..
        } if cell == "a"
    ));
    let claim = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&read),
            now_ms: 0,
            result: Ok(Some(OwnerRecord {
                node: Some("n1".into()),
                epoch: 1,
                etag: "owned-e1".into(),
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
    assert!(matches!(
        restore,
        Effect::Restore {
            ref cell,
            ref spec,
            ..
        } if cell == "a" && spec.epoch == 2 && !spec.fresh && !spec.took_over
    ));
}

#[test]
fn fencing_bypasses_an_inflight_durability_proof() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    on_event(&mut state, Event::ActivityFinished { request: 1 });
    let durable = one(on_event(&mut state, Event::Evict { cell: "a".into() }));

    let fenced = on_event(&mut state, Event::NodeFenced);
    assert!(fenced.iter().any(|effect| {
        matches!(
            effect,
            Effect::StopRuntime {
                cell,
                cause: celld_logic::StopCause::Fence,
                ..
            } if cell == "a"
        )
    }));
    assert!(on_event(
        &mut state,
        Event::DurabilityChecked {
            op: op(&durable),
            result: Ok(()),
        },
    )
    .is_empty());
    assert_eq!(state.phase("a"), Some(&Phase::Fenced));
}

#[test]
fn publish_failure_is_not_residency_and_cleanup_holds_the_slot() {
    let mut state = State::new("n1", config(1));
    let publish = drive_to_publish(&mut state, 1, "a");
    let effects = on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Err(Failure::Ambiguous),
        },
    );
    assert!(!effects
        .iter()
        .any(|effect| matches!(effect, Effect::Complete { .. })));
    let stop = effects
        .iter()
        .find(|effect| matches!(effect, Effect::StopRuntime { .. }))
        .unwrap();
    assert!(matches!(state.phase("a"), Some(Phase::Cleaning { .. })));
    assert_eq!(state.occupied(), 1);
    assert_eq!(
        on_event(&mut state, Event::RuntimeStopped { op: op(stop) }),
        vec![Effect::Complete {
            request: 1,
            result: Err(RequestError::PublishFailed),
        }]
    );
    assert_eq!(state.occupied(), 0);
    assert_eq!(state.phase("a"), Some(&Phase::Dormant { epoch: 1 }));
}

#[test]
fn fencing_invalidates_operations_and_stops_residents() {
    let mut state = State::new("n1", config(2));
    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );
    let resolving = begin(&mut state, 2, "b");
    let fence = on_event(&mut state, Event::NodeFenced);
    assert!(state.is_fenced());
    assert!(fence
        .iter()
        .any(|effect| matches!(effect, Effect::StopRuntime { cell, .. } if cell == "a")));
    assert!(fence.contains(&Effect::Complete {
        request: 2,
        result: Err(RequestError::NodeFenced),
    }));
    assert!(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolving),
            now_ms: 0,
            result: Ok(None)
        }
    )
    .is_empty());
    assert_eq!(state.phase("a"), Some(&Phase::Fenced));
    assert_eq!(state.phase("b"), Some(&Phase::Fenced));
}

#[test]
fn a_runtime_started_after_fencing_is_compensated() {
    let mut state = State::new("n1", config(1));
    let resolve = begin(&mut state, 1, "a");
    let acquire = one(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolve),
            now_ms: 0,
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

    let fenced = on_event(&mut state, Event::NodeFenced);
    assert!(fenced.contains(&Effect::Complete {
        request: 1,
        result: Err(RequestError::NodeFenced),
    }));
    let cleanup = one(on_event(
        &mut state,
        Event::RuntimeStarted {
            isolate: None,
            op: op(&start),
            result: Ok(()),
        },
    ));
    assert!(matches!(cleanup, Effect::StopRuntime { cell, epoch: 1, .. } if cell == "a"));
    assert_eq!(state.phase("a"), Some(&Phase::Fenced));
}

#[test]
fn node_authority_is_required_and_schedules_explicit_timers() {
    let mut state = State::new("n1", node_config(1));
    assert_eq!(
        one(on_event(
            &mut state,
            Event::Request {
                request: 1,
                cell: "a".into(),
            },
        )),
        Effect::Complete {
            request: 1,
            result: Err(RequestError::NodeUnavailable),
        }
    );

    let timers = establish_node_lease(&mut state, 90);
    assert!(state.node_authoritative());
    assert_eq!(
        timers,
        vec![
            Effect::ScheduleTimer {
                timer: Timer::NodeLeaseRenew { generation: 1 },
                at_mono_ms: 30,
            },
            // Exactly the published deadline: peers treat the record as dead
            // the instant `now_ms` reaches `expires_ms`.
            Effect::ScheduleTimer {
                timer: Timer::NodeLeaseFence { generation: 1 },
                at_mono_ms: 90,
            },
        ]
    );
    assert!(matches!(
        one(on_event(
            &mut state,
            Event::Request {
                request: 2,
                cell: "a".into(),
            },
        )),
        Effect::ReadOwner { .. }
    ));
}

#[test]
fn a_configured_node_restart_replaces_its_prior_process_generation() {
    let mut state = State::new("n1", node_config(1));
    let read = one(on_event(
        &mut state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec: node_spec(90),
        },
    ));
    let replace = one(on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_000,
            now_mono_ms: 0,
            result: Ok(Some(NodeLeaseRecord {
                node: "n1".into(),
                addr: "127.0.0.1:8787".into(),
                expires_ms: 10_000,
                peer_protocol: 2,
                generation: "prior-process".into(),
                log_state: None,
                etag: "prior-etag".into(),
            })),
        },
    ));
    assert!(matches!(
        replace,
        Effect::CasNodeLease {
            guard: CasGuard::Match(ref etag),
            ref record,
            ..
        } if etag == "prior-etag" && record.generation == "generation-1"
    ));
    assert!(!state.node_authoritative());
}

#[test]
fn a_clean_generation_handoff_resumes_local_epochs_without_owner_io() {
    let mut config = node_config(8);
    config.max_activations = 2;
    let mut state = State::new("n1", config);
    let mut spec = node_spec(90);
    spec.resume_generation = Some("prior-process".into());
    let read = one(on_event(
        &mut state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec,
        },
    ));
    let replace = one(on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_000,
            now_mono_ms: 0,
            result: Ok(Some(NodeLeaseRecord {
                node: "n1".into(),
                addr: "127.0.0.1:8787".into(),
                expires_ms: 1_090,
                peer_protocol: 2,
                generation: "prior-process".into(),
                log_state: None,
                etag: "prior-etag".into(),
            })),
        },
    ));
    let acquired = on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&replace),
            now_mono_ms: 0,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "new-etag".into(),
            }),
            stamped_log_state: None,
        },
    );
    assert!(acquired.contains(&Effect::ReadLocalCells));
    assert!(!state.ready_to_serve());

    let cells: Vec<_> = (0..8)
        .map(|index| LocalCell {
            id: format!("cell-{index}"),
            epoch: index + 1,
        })
        .collect();
    let mut effects = on_event(
        &mut state,
        Event::LocalCellsRead {
            result: Ok(cells.clone()),
        },
    );
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Restore { .. }))
            .count(),
        2,
        "local adoption must obey the activation ceiling"
    );
    assert!(!effects
        .iter()
        .any(|effect| matches!(effect, Effect::ReadOwner { .. } | Effect::CasOwner { .. })));

    let mut pending: VecDeque<_> = effects
        .drain(..)
        .filter(|effect| matches!(effect, Effect::Restore { .. }))
        .collect();
    let mut restored = 0;
    while restored < cells.len() {
        let restore = pending
            .pop_front()
            .expect("the bounded pump must keep advancing local cells");
        let Effect::Restore {
            op: restore_op,
            spec,
            ..
        } = restore
        else {
            unreachable!()
        };
        assert!(spec.resume_local);
        let start = one(on_event(
            &mut state,
            Event::RestoreCompleted {
                op: restore_op,
                result: Ok(RestoreOutcome {
                    restored: true,
                    alarm: None,
                }),
            },
        ));
        let publish = one(on_event(
            &mut state,
            Event::RuntimeStarted {
                isolate: None,
                op: op(&start),
                result: Ok(()),
            },
        ));
        pending.extend(on_event(
            &mut state,
            Event::Published {
                op: op(&publish),
                result: Ok(()),
            },
        ));
        restored += 1;
    }
    assert!(state.ready_to_serve());
    assert_eq!(state.residents().len(), cells.len());
}

#[test]
fn an_expired_clean_generation_never_resumes_local_cells() {
    let mut state = State::new("n1", node_config(1));
    let mut spec = node_spec(90);
    spec.resume_generation = Some("prior-process".into());
    let read = one(on_event(
        &mut state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec,
        },
    ));
    let replace = one(on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_000,
            now_mono_ms: 0,
            result: Ok(Some(NodeLeaseRecord {
                node: "n1".into(),
                addr: "127.0.0.1:8787".into(),
                expires_ms: 1_000,
                peer_protocol: 2,
                generation: "prior-process".into(),
                log_state: None,
                etag: "prior-etag".into(),
            })),
        },
    ));
    let acquired = on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&replace),
            now_mono_ms: 0,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "new-etag".into(),
            }),
            stamped_log_state: None,
        },
    );
    assert!(!acquired.contains(&Effect::ReadLocalCells));
    assert!(state.ready_to_serve());
}

#[test]
fn hung_renewal_cannot_block_the_monotonic_fence() {
    let mut state = State::new("n1", node_config(1));
    establish_node_lease(&mut state, 90);

    let publish = drive_to_publish(&mut state, 1, "a");
    on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    );

    let renew = one(on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 1 },
            now_ms: 500,
            now_mono_ms: 30,
        },
    ));
    assert!(matches!(renew, Effect::CasNodeLease { .. }));

    // The CAS completion never arrives. A backward wall step cannot suppress
    // the independent monotonic fence timer.
    let fenced = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseFence { generation: 1 },
            now_ms: 1,
            now_mono_ms: 91,
        },
    );
    assert!(state.is_fenced());
    assert!(fenced
        .iter()
        .any(|effect| matches!(effect, Effect::StopRuntime { cell, .. } if cell == "a")));
    assert!(fenced.contains(&Effect::Halt {
        code: 3,
        reason: celld_logic::HaltReason::NodeLeaseExpired
    }));
    assert!(on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&renew),
            now_mono_ms: 92,
            result: Ok(LeaseCasOutcome::Applied {
                etag: "late".into()
            }),
            stamped_log_state: None,
        },
    )
    .is_empty());
}

#[test]
fn ambiguous_node_lease_create_is_reconciled_by_exact_generation() {
    let mut state = State::new("n1", node_config(1));
    let read = one(on_event(
        &mut state,
        Event::StartNodeLease {
            now_mono_ms: 0,
            now_ms: 1_000,
            spec: node_spec(90),
        },
    ));
    let write = one(on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&read),
            now_ms: 1_000,
            now_mono_ms: 0,
            result: Ok(None),
        },
    ));
    let Effect::CasNodeLease { record, .. } = &write else {
        panic!("expected lease CAS")
    };
    let mut landed = record.clone();
    landed.etag = "landed".into();
    let reconcile = one(on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&write),
            now_mono_ms: 5,
            result: Err(Failure::Ambiguous),
            stamped_log_state: None,
        },
    ));
    let timers = on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&reconcile),
            now_ms: 1_005,
            now_mono_ms: 6,
            result: Ok(Some(landed)),
        },
    );
    assert!(state.node_authoritative());
    assert!(matches!(
        timers.as_slice(),
        [
            Effect::ScheduleTimer {
                timer: Timer::NodeLeaseRenew { .. },
                ..
            },
            Effect::ScheduleTimer {
                timer: Timer::NodeLeaseFence { .. },
                ..
            },
        ]
    ));
}

#[test]
fn ambiguous_renewal_that_did_not_land_keeps_the_original_fence_deadline() {
    let mut state = State::new("n1", node_config(1));
    establish_node_lease(&mut state, 90);
    let renew = one(on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseRenew { generation: 1 },
            now_ms: 1_030,
            now_mono_ms: 30,
        },
    ));
    let reconcile = one(on_event(
        &mut state,
        Event::NodeLeaseCasCompleted {
            op: op(&renew),
            now_mono_ms: 31,
            result: Err(Failure::Ambiguous),
            stamped_log_state: None,
        },
    ));
    let retry = one(on_event(
        &mut state,
        Event::SelfNodeLeaseRead {
            op: op(&reconcile),
            now_ms: 1_031,
            now_mono_ms: 31,
            result: Ok(Some(NodeLeaseRecord {
                node: "n1".into(),
                addr: "127.0.0.1:8787".into(),
                expires_ms: 1_090,
                peer_protocol: 2,
                generation: "generation-1".into(),
                log_state: None,
                etag: "lease-e1".into(),
            })),
        },
    ));
    assert_eq!(
        retry,
        Effect::ScheduleTimer {
            timer: Timer::NodeLeaseRenew { generation: 1 },
            at_mono_ms: 61,
        }
    );
    assert!(state.node_authoritative());

    let fenced = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::NodeLeaseFence { generation: 1 },
            now_ms: 1,
            now_mono_ms: 91,
        },
    );
    assert!(fenced.contains(&Effect::Halt {
        code: 3,
        reason: celld_logic::HaltReason::NodeLeaseExpired
    }));
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    /// A value in `0..n`, as the ported sims expect.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

// ── Output gate (RPO=0) ──────────────────────────────────────────────────────
// An output is withheld until every write it can reveal is proven durable. The
// gate is modeled per request (Output → AwaitDurable → DurableReached →
// Release), not as a cell phase: the write commits inside the handler, after
// the route completed, and the cell must keep serving co-resident requests
// while one output is held.

/// The single non-timer effect. Deadline configs also emit a `ScheduleTimer`
/// alongside the operation effect; the tests care about the operation.
#[cfg(test)]
fn only_effect(effects: Vec<Effect>) -> Effect {
    let mut real: Vec<Effect> = effects
        .into_iter()
        .filter(|effect| !matches!(effect, Effect::ScheduleTimer { .. }))
        .collect();
    assert_eq!(real.len(), 1, "expected one non-timer effect: {real:?}");
    real.pop().unwrap()
}

#[test]
fn restore_outlives_the_aggregate_operation_deadline() {
    let mut state = State::new(
        "n1",
        Config {
            operation_deadline_ms: Some(100),
            ..config(1)
        },
    );
    let resolve = only_effect(on_event(
        &mut state,
        Event::Request {
            request: 7,
            cell: "a".into(),
        },
    ));
    let acquire = only_effect(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolve),
            now_ms: 0,
            result: Ok(None),
        },
    ));
    let effects = on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&acquire),
            result: Ok(CasOutcome::Applied),
        },
    );
    let restore = only_effect(effects.clone());
    assert!(matches!(restore, Effect::Restore { .. }));
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::ScheduleTimer {
                timer: Timer::OperationDeadline { op: timer_op },
                ..
            } if *timer_op == op(&restore)
        )),
        "a multi-object restore must not get one aggregate deadline"
    );

    assert!(on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::OperationDeadline { op: op(&restore) },
            now_ms: 100,
            now_mono_ms: 100,
        },
    )
    .is_empty());
    assert!(matches!(state.phase("a"), Some(Phase::Restoring { .. })));

    let start = only_effect(on_event(
        &mut state,
        Event::RestoreCompleted {
            op: op(&restore),
            result: Ok(RestoreOutcome {
                restored: true,
                alarm: None,
            }),
        },
    ));
    assert!(matches!(start, Effect::StartRuntime { .. }));
    assert!(matches!(state.phase("a"), Some(Phase::Starting { .. })));
}

#[test]
fn a_runtime_start_that_finishes_after_its_deadline_self_heals() {
    let mut state = State::new("n1", deadline_config(1, 100));
    let resolve = only_effect(on_event(
        &mut state,
        Event::Request {
            request: 7,
            cell: "a".into(),
        },
    ));
    let acquire = only_effect(on_event(
        &mut state,
        Event::OwnerRead {
            op: op(&resolve),
            now_ms: 0,
            result: Ok(None),
        },
    ));
    let restore = only_effect(on_event(
        &mut state,
        Event::OwnerCasCompleted {
            op: op(&acquire),
            result: Ok(CasOutcome::Applied),
        },
    ));
    let start = only_effect(on_event(
        &mut state,
        Event::RestoreCompleted {
            op: op(&restore),
            result: Ok(RestoreOutcome {
                restored: false,
                alarm: None,
            }),
        },
    ));
    let start_op = op(&start);

    let expired = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::OperationDeadline { op: start_op },
            now_ms: 100,
            now_mono_ms: 100,
        },
    );
    assert!(expired.contains(&Effect::Complete {
        request: 7,
        result: Err(RequestError::RuntimeFailed),
    }));
    assert!(matches!(state.phase("a"), Some(Phase::Starting { op, .. }) if *op == start_op));

    let retry = on_event(
        &mut state,
        Event::Request {
            request: 8,
            cell: "a".into(),
        },
    );
    assert_eq!(
        retry,
        vec![Effect::Complete {
            request: 8,
            result: Err(RequestError::RuntimeFailed),
        }],
        "a caller must not duplicate the still-running startup"
    );

    let publish = only_effect(on_event(
        &mut state,
        Event::RuntimeStarted {
            op: start_op,
            isolate: None,
            result: Ok(()),
        },
    ));
    assert!(matches!(publish, Effect::Publish { ref cell, epoch: 1, .. } if cell == "a"));
    assert!(on_event(
        &mut state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    )
    .is_empty());
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));

    assert_eq!(
        on_event(
            &mut state,
            Event::Request {
                request: 9,
                cell: "a".into(),
            },
        ),
        vec![Effect::Complete {
            request: 9,
            result: Ok(Route::Local),
        }]
    );
}

/// Drive a fresh cell to `Resident` with `request` completed locally, so the
/// request pins the cell in the active set. The fresh activation is epoch 1.
#[cfg(test)]
fn resident_local(state: &mut State, request: u64, cell: &str) {
    let resolve = only_effect(on_event(
        state,
        Event::Request {
            request,
            cell: cell.into(),
        },
    ));
    let acquire = only_effect(on_event(
        state,
        Event::OwnerRead {
            op: op(&resolve),
            now_ms: 0,
            result: Ok(None),
        },
    ));
    let restore = only_effect(on_event(
        state,
        Event::OwnerCasCompleted {
            op: op(&acquire),
            result: Ok(CasOutcome::Applied),
        },
    ));
    let start = only_effect(on_event(
        state,
        Event::RestoreCompleted {
            op: op(&restore),
            result: Ok(RestoreOutcome {
                restored: false,
                alarm: None,
            }),
        },
    ));
    let publish = only_effect(on_event(
        state,
        Event::RuntimeStarted {
            isolate: None,
            op: op(&start),
            result: Ok(()),
        },
    ));
    let complete = only_effect(on_event(
        state,
        Event::Published {
            op: op(&publish),
            result: Ok(()),
        },
    ));
    assert_eq!(
        complete,
        Effect::Complete {
            request,
            result: Ok(Route::Local)
        }
    );
    assert_eq!(state.phase(cell), Some(&Phase::Resident { epoch: 1 }));
}

#[test]
fn a_read_only_request_without_an_outstanding_write_is_released_immediately() {
    let mut state = State::new("n1", config(1));
    resident_local(&mut state, 7, "a");
    assert_eq!(
        on_event(
            &mut state,
            Event::Output {
                request: 7,
                channel: Channel::Response,
                position: None
            }
        ),
        vec![Effect::Release {
            request: 7,
            channel: Channel::Response,
            result: Ok(())
        }]
    );
    state.validate().unwrap();
}

#[test]
fn a_reader_starting_inside_the_durability_window_trails_the_write() {
    let mut state = State::new("n1", config(2));
    resident_local(&mut state, 7, "a");
    let gate = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    let gate_op = op(&gate);

    // The write has committed but its proof has not completed. A concurrent
    // reader starts in that window and can observe the write.
    assert_eq!(
        on_event(
            &mut state,
            Event::Request {
                request: 8,
                cell: "a".into(),
            },
        ),
        vec![Effect::Complete {
            request: 8,
            result: Ok(Route::Local)
        }]
    );
    assert!(on_event(
        &mut state,
        Event::Output {
            request: 8,
            channel: Channel::Response,
            position: None
        }
    )
    .is_empty());
    // Cancellation drops the activity while the proof is pending. The gate
    // keeps its own pin until it settles, so the follower cannot dangle.
    assert!(on_event(&mut state, Event::ActivityFinished { request: 8 }).is_empty());
    state.validate().unwrap();

    // One proof releases both the writer and the reader that revealed it.
    assert_eq!(
        on_event(
            &mut state,
            Event::DurableReached {
                op: gate_op,
                result: Ok(5),
                source: ProofSource::Fleet,
            },
        ),
        vec![
            Effect::Release {
                request: 7,
                channel: Channel::Response,
                result: Ok(())
            },
            Effect::Release {
                request: 8,
                channel: Channel::Response,
                result: Ok(())
            }
        ]
    );
    state.validate().unwrap();
}

#[test]
fn a_reader_follows_the_newest_of_two_open_gates_on_one_cell() {
    // Two writes can be outstanding on one cell at once -- the DO contract
    // permits concurrent requests, and logic/gate.rs says so outright. A read
    // that starts after both must trail the NEWER one: the older proof says
    // nothing about a position beyond it, so releasing on the older verdict
    // would acknowledge state that is still unproven.
    let mut state = State::new("n1", config(2));
    resident_local(&mut state, 7, "a");
    let first = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    let first_op = op(&first);

    assert_eq!(
        on_event(
            &mut state,
            Event::Request {
                request: 8,
                cell: "a".into(),
            },
        ),
        vec![Effect::Complete {
            request: 8,
            result: Ok(Route::Local)
        }]
    );
    let second = one(on_event(
        &mut state,
        Event::Output {
            request: 8,
            channel: Channel::Response,
            position: Some(9),
        },
    ));
    let second_op = op(&second);

    assert_eq!(
        on_event(
            &mut state,
            Event::Request {
                request: 9,
                cell: "a".into(),
            },
        ),
        vec![Effect::Complete {
            request: 9,
            result: Ok(Route::Local)
        }]
    );
    assert!(on_event(
        &mut state,
        Event::Output {
            request: 9,
            channel: Channel::Response,
            position: None
        }
    )
    .is_empty());

    // The older proof releases its own writer and nobody else. A reader bound
    // to the oldest gate rather than the newest would come out here instead,
    // one proof early and carrying a value position 5 does not cover.
    assert_eq!(
        on_event(
            &mut state,
            Event::DurableReached {
                op: first_op,
                result: Ok(5),
                source: ProofSource::Fleet,
            },
        ),
        vec![Effect::Release {
            request: 7,
            channel: Channel::Response,
            result: Ok(())
        }]
    );
    state.validate().unwrap();

    assert_eq!(
        on_event(
            &mut state,
            Event::DurableReached {
                op: second_op,
                result: Ok(9),
                source: ProofSource::Fleet,
            },
        ),
        vec![
            Effect::Release {
                request: 8,
                channel: Channel::Response,
                result: Ok(())
            },
            Effect::Release {
                request: 9,
                channel: Channel::Response,
                result: Ok(())
            }
        ]
    );
    state.validate().unwrap();
}

#[test]
fn a_reset_from_one_gate_fails_the_follower_of_another() {
    // A failed proof dooms every gate on the cell at that epoch, not only its
    // own. That coupling is what makes "follow only the newest" sound: a
    // reader bound to the newest gate is still failed when an OLDER write on
    // the same cell cannot be proven, because the cell is reset out from under
    // both. Lose the coupling and the shortcut in read_output becomes a hole.
    let mut state = State::new("n1", config(2));
    resident_local(&mut state, 7, "a");
    let first = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));

    assert_eq!(
        on_event(
            &mut state,
            Event::Request {
                request: 8,
                cell: "a".into(),
            },
        ),
        vec![Effect::Complete {
            request: 8,
            result: Ok(Route::Local)
        }]
    );
    assert!(!on_event(
        &mut state,
        Event::Output {
            request: 8,
            channel: Channel::Response,
            position: Some(9)
        },
    )
    .is_empty());

    assert_eq!(
        on_event(
            &mut state,
            Event::Request {
                request: 9,
                cell: "a".into(),
            },
        ),
        vec![Effect::Complete {
            request: 9,
            result: Ok(Route::Local)
        }]
    );
    assert!(on_event(
        &mut state,
        Event::Output {
            request: 9,
            channel: Channel::Response,
            position: None
        }
    )
    .is_empty());
    // The reader's activity ends while both proofs are pending. Its gate pin
    // outlives the activity, so the reset below still has it to fail.
    assert!(on_event(&mut state, Event::ActivityFinished { request: 9 }).is_empty());
    state.validate().unwrap();

    let effects = on_event(
        &mut state,
        Event::DurableReached {
            op: op(&first),
            result: Err(Failure::Ambiguous),
            source: ProofSource::Fleet,
        },
    );
    assert_eq!(
        effects[0],
        Effect::Release {
            request: 7,
            channel: Channel::Response,
            result: Err(RequestError::DurabilityUnproven)
        }
    );
    assert_eq!(
        effects[1],
        Effect::Release {
            request: 8,
            channel: Channel::Response,
            result: Err(RequestError::DurabilityUnproven)
        }
    );
    assert_eq!(
        effects[2],
        Effect::Release {
            request: 9,
            channel: Channel::Response,
            result: Err(RequestError::DurabilityUnproven)
        }
    );
    assert!(
        matches!(
            effects[3],
            Effect::StopRuntime {
                cause: StopCause::Reset,
                ..
            }
        ),
        "the doomed cell must stop its runtime: {effects:?}"
    );
    assert_eq!(effects.len(), 4);
    state.validate().unwrap();
}

#[test]
fn a_write_response_is_withheld_until_durable() {
    let mut state = State::new("n1", config(1));
    resident_local(&mut state, 7, "a");
    let gate = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    let gate_op = op(&gate);
    // The only effect is the durability await -- the response is not released.
    assert_eq!(
        gate,
        Effect::AwaitDurable {
            op: gate_op,
            cell: "a".into(),
            epoch: 1,
            position: 5,
        }
    );
    // Success is emitted strictly after durability is proven. This is RPO=0.
    let release = one(on_event(
        &mut state,
        Event::DurableReached {
            op: gate_op,
            result: Ok(5),
            source: ProofSource::Fleet,
        },
    ));
    assert_eq!(
        release,
        Effect::Release {
            request: 7,
            channel: Channel::Response,
            result: Ok(())
        }
    );
    state.validate().unwrap();
}

#[test]
fn a_failed_durability_proof_fails_the_write_and_resets_the_cell() {
    // TLC (Heyang Zhou, CelldPersistence.tla, FailedIsNotServed): a cell left
    // resident after a failed proof serves the unproven write from local
    // memory on the very next read -- the node disagreeing with what it just
    // told the caller. The failed proof must release the error AND stop the
    // runtime, keeping no local snapshot.
    let mut state = State::new("n1", config(1));
    resident_local(&mut state, 7, "a");
    let gate = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    let effects = on_event(
        &mut state,
        Event::DurableReached {
            op: op(&gate),
            result: Err(Failure::Ambiguous),
            source: ProofSource::Fleet,
        },
    );
    assert_eq!(
        effects[0],
        Effect::Release {
            request: 7,
            channel: Channel::Response,
            result: Err(RequestError::DurabilityUnproven)
        }
    );
    let stop = effects[1].clone();
    assert!(
        matches!(
            stop,
            Effect::StopRuntime {
                cause: StopCause::Reset,
                cell: ref id,
                epoch: 1,
                ..
            } if id == "a"
        ),
        "a failed proof must reset the cell: {effects:?}"
    );
    assert_eq!(effects.len(), 2);
    // After the stop the cell is Inactive, not Dormant: the next request
    // re-reads the ownership record instead of trusting this node's claim.
    assert!(on_event(&mut state, Event::RuntimeStopped { op: op(&stop) }).is_empty());
    assert_eq!(state.phase("a"), Some(&Phase::Inactive));
    let reread = one(on_event(
        &mut state,
        Event::Request {
            request: 8,
            cell: "a".into(),
        },
    ));
    assert!(matches!(reread, Effect::ReadOwner { .. }));
    state.validate().unwrap();
}

#[test]
fn a_short_durable_position_fails_the_write_rather_than_acking() {
    // The structural invariant: a replicator that proves a position short of the
    // gated write has NOT made it durable, so the core must fail the write, not
    // acknowledge it. This is what makes "no early ack" a checkable property of
    // the core rather than a promise the durability adapter is trusted to keep.
    let mut state = State::new("n1", config(1));
    resident_local(&mut state, 7, "a");
    let gate = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    // The replica only reached position 4 — one short of the write at 5.
    let effects = on_event(
        &mut state,
        Event::DurableReached {
            op: op(&gate),
            result: Ok(4),
            source: ProofSource::Fleet,
        },
    );
    assert_eq!(
        effects[0],
        Effect::Release {
            request: 7,
            channel: Channel::Response,
            result: Err(RequestError::DurabilityUnproven)
        }
    );
    // A short proof is a failed proof: the cell resets rather than serving
    // the unproven tail from local memory.
    assert!(matches!(
        effects[1],
        Effect::StopRuntime {
            cause: StopCause::Reset,
            ..
        }
    ));
    assert_eq!(effects.len(), 2);
    state.validate().unwrap();
}

#[test]
fn fencing_fails_an_inflight_output_gate() {
    let mut state = State::new("n1", config(1));
    resident_local(&mut state, 7, "a");
    let gate = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    let gate_op = op(&gate);
    let fence = on_event(&mut state, Event::NodeFenced);
    assert!(fence.contains(&Effect::Release {
        request: 7,
        channel: Channel::Response,
        result: Err(RequestError::NodeFenced)
    }));
    assert_eq!(state.phase("a"), Some(&Phase::Fenced));
    // A late durability answer for the drained gate does nothing.
    assert!(on_event(
        &mut state,
        Event::DurableReached {
            op: gate_op,
            result: Ok(5),
            source: ProofSource::Fleet,
        }
    )
    .is_empty());
}

#[test]
fn an_output_gate_does_not_stall_a_coresident_request() {
    let mut state = State::new("n1", config(3));
    resident_local(&mut state, 7, "a");
    let _gate = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    // A second request to the same resident cell completes immediately, even
    // while request 7's response is held.
    let complete = one(on_event(
        &mut state,
        Event::Request {
            request: 8,
            cell: "a".into(),
        },
    ));
    assert_eq!(
        complete,
        Effect::Complete {
            request: 8,
            result: Ok(Route::Local)
        }
    );
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));
    state.validate().unwrap();
}

#[test]
fn a_gated_write_blocks_eviction_until_released() {
    let mut state = State::new("n1", config(1));
    resident_local(&mut state, 7, "a");
    let gate = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    // While the gate holds request 7 active, the cell is not an eviction
    // candidate -- no durability proof or stop is begun.
    let evict = on_event(&mut state, Event::Evict { cell: "a".into() });
    assert!(!evict.iter().any(|effect| matches!(
        effect,
        Effect::EnsureDurable { .. } | Effect::StopRuntime { .. }
    )));
    assert_eq!(state.phase("a"), Some(&Phase::Resident { epoch: 1 }));
    // Releasing and finishing the request unpins the cell.
    let _ = on_event(
        &mut state,
        Event::DurableReached {
            op: op(&gate),
            result: Ok(5),
            source: ProofSource::Fleet,
        },
    );
    let _ = on_event(&mut state, Event::ActivityFinished { request: 7 });
    assert!(!state.is_active("a"));
    state.validate().unwrap();
}

#[test]
fn a_swallowed_durability_proof_releases_the_client_on_deadline() {
    let mut state = State::new("n1", deadline_config(1, 100));
    resident_local(&mut state, 7, "a");
    // Opening the gate arms an operation deadline for its op.
    let gate = only_effect(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    let gate_op = op(&gate);
    // The proof never answers; its deadline fires. The client is released as
    // failed -- ambiguous durability must never be reported as success -- and
    // the cell resets, because its local memory now holds a write the caller
    // was told failed.
    let effects = on_event(
        &mut state,
        Event::TimerFired {
            timer: Timer::OperationDeadline { op: gate_op },
            now_ms: 200,
            now_mono_ms: 200,
        },
    );
    assert_eq!(
        effects[0],
        Effect::Release {
            request: 7,
            channel: Channel::Response,
            result: Err(RequestError::DurabilityUnproven)
        }
    );
    assert!(matches!(
        effects[1],
        Effect::StopRuntime {
            cause: StopCause::Reset,
            ..
        }
    ));
    assert_eq!(effects.len(), 2);
}

#[test]
fn a_stale_durable_reached_is_ignored() {
    let mut state = State::new("n1", config(1));
    resident_local(&mut state, 7, "a");
    let gate = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    let _ = on_event(
        &mut state,
        Event::DurableReached {
            op: op(&gate),
            result: Ok(5),
            source: ProofSource::Fleet,
        },
    );
    // A duplicate answer for the same drained op produces nothing.
    assert!(on_event(
        &mut state,
        Event::DurableReached {
            op: op(&gate),
            result: Ok(5),
            source: ProofSource::Fleet,
        }
    )
    .is_empty());
}

#[test]
fn a_write_for_an_unpinned_request_fails_rather_than_gating() {
    let mut state = State::new("n1", config(1));
    resident_local(&mut state, 7, "a");
    // The request already finished, so it no longer pins its cell.
    let _ = on_event(&mut state, Event::ActivityFinished { request: 7 });
    // A stray write signal cannot prove durability for it: fail, do not gate.
    let release = one(on_event(
        &mut state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    assert_eq!(
        release,
        Effect::Release {
            request: 7,
            channel: Channel::Response,
            result: Err(RequestError::DurabilityUnproven)
        }
    );
}

#[derive(Clone, Copy)]
enum Bug {
    None,
    ReplyAfterRestore,
}

/// Seeded effect executor. It perturbs completion order, duplicates stale
/// completions, and fails every activation stage. V8 and storage are scripted
/// effects; the state machine under test is the shipping celld core.
fn simulate(seed: u64, bug: Bug) -> Result<(), String> {
    let mut rng = Rng(seed | 1);
    let mut state = State::new("n1", config(3));
    let mut scheduled: VecDeque<(u64, Event)> = VecDeque::new();
    let mut completed: BTreeMap<u64, Result<Route, RequestError>> = BTreeMap::new();
    let request_cells: BTreeMap<u64, String> = (0..24)
        .map(|request| (request, format!("cell-{request}")))
        .collect();
    let mut published = BTreeMap::<String, bool>::new();
    let mut owners = BTreeMap::<String, OwnerRecord>::new();
    let mut next_etag = 1_u64;

    let accept = |effect: Effect,
                  now: u64,
                  rng: &mut Rng,
                  scheduled: &mut VecDeque<(u64, Event)>,
                  completed: &mut BTreeMap<u64, Result<Route, RequestError>>,
                  request_cells: &BTreeMap<u64, String>,
                  published: &mut BTreeMap<String, bool>,
                  owners: &mut BTreeMap<String, OwnerRecord>,
                  next_etag: &mut u64|
     -> Result<(), String> {
        let delay = 1 + rng.next() % 5;
        let fail = rng.next().is_multiple_of(17);
        let event = match effect {
            Effect::CloseWebSocket { .. }
            | Effect::ScheduleTimer { .. }
            | Effect::ReadSelfNodeLease { .. }
            | Effect::CasNodeLease { .. }
            | Effect::ReadLocalCells
            | Effect::CompleteWorker { .. }
            | Effect::Halt { .. } => {
                return Err("unexpected node-authority effect in lease-disabled simulation".into());
            }
            // The mirror has no completion the core waits on: the entry lands
            // or the next settle re-states it. Nothing to schedule.
            Effect::ReconcileWakeEntry { .. } => return Ok(()),
            Effect::CancelCellActivity {
                cell,
                requests,
                websockets,
            } => {
                for request in requests {
                    scheduled.push_back((now + delay, Event::ActivityFinished { request }));
                }
                for websocket in websockets {
                    scheduled.push_back((
                        now + delay,
                        Event::WebSocketClosed {
                            cell: cell.clone(),
                            websocket,
                        },
                    ));
                }
                return Ok(());
            }
            Effect::ReadOwner { op, cell } => Event::OwnerRead {
                op,
                now_ms: 0,
                result: if fail {
                    Err(Failure::Definite)
                } else {
                    Ok(owners.get(&cell).cloned())
                },
            },
            Effect::ReadNodeLease { op, .. } => Event::NodeLeaseRead {
                op,
                now_ms: now,
                result: if fail {
                    Err(Failure::Definite)
                } else {
                    Ok(None)
                },
            },
            // The takeover interlock's recovery leg: the sim's recovery is
            // instantaneous and can fail like any storage-backed effect.
            Effect::RecoverNodeLog { op, .. } => Event::NodeLogRecovered {
                op,
                result: if fail {
                    Err(Failure::Ambiguous)
                } else {
                    Ok(())
                },
            },
            Effect::ReadCapacityPeers { op, .. } => Event::CapacityPeersRead {
                op,
                now_ms: now,
                result: if fail {
                    Err(Failure::Definite)
                } else {
                    Ok(Vec::new())
                },
            },
            Effect::ReleaseOwner { op, cell, epoch } => {
                // The sim's node owns every record it wrote, so a release
                // succeeds exactly when the record is still this node's at
                // the epoch being released.
                let releasable = owners
                    .get(&cell)
                    .is_some_and(|owner| owner.node.is_some() && owner.epoch == epoch);
                if releasable {
                    *next_etag += 1;
                    owners.insert(
                        cell.clone(),
                        OwnerRecord {
                            node: None,
                            epoch,
                            etag: format!("e{next_etag}"),
                        },
                    );
                }
                Event::OwnerReleased {
                    op,
                    result: Ok(if releasable {
                        CasOutcome::Applied
                    } else {
                        CasOutcome::Rejected
                    }),
                }
            }
            Effect::AdoptReleased {
                op, released_epoch, ..
            } => Event::SuccessorAdopted {
                op,
                result: Ok(AdoptedCell {
                    node: "n2".into(),
                    addr: "n2:8787".into(),
                    epoch: released_epoch + 1,
                    peer_protocol: 2,
                }),
            },
            Effect::CasOwner {
                op,
                cell,
                guard,
                epoch,
                ..
            } => {
                let guard_matches = match &guard {
                    CasGuard::Absent => !owners.contains_key(&cell),
                    CasGuard::Match(expected) => owners
                        .get(&cell)
                        .is_some_and(|owner| &owner.etag == expected),
                };
                let injected_rejection = rng.next().is_multiple_of(29);
                if !guard_matches || injected_rejection {
                    Event::OwnerCasCompleted {
                        op,
                        result: Ok(CasOutcome::Rejected),
                    }
                } else {
                    let failure = fail.then(|| {
                        if rng.next() & 1 == 0 {
                            Failure::Definite
                        } else {
                            Failure::Ambiguous
                        }
                    });
                    if failure != Some(Failure::Definite) {
                        let etag = format!("e{}", *next_etag);
                        *next_etag += 1;
                        owners.insert(
                            cell,
                            OwnerRecord {
                                node: Some("n1".into()),
                                epoch,
                                etag,
                            },
                        );
                    }
                    Event::OwnerCasCompleted {
                        op,
                        result: failure.map_or(Ok(CasOutcome::Applied), Err),
                    }
                }
            }
            Effect::Restore { op, cell, .. } => {
                if matches!(bug, Bug::ReplyAfterRestore) {
                    published.insert(cell, false);
                    return Err("INV-PUBLISH: executor replied local after restore".into());
                }
                Event::RestoreCompleted {
                    op,
                    result: if fail {
                        Err(Failure::Definite)
                    } else {
                        Ok(RestoreOutcome {
                            restored: false,
                            alarm: None,
                        })
                    },
                }
            }
            Effect::StartRuntime { op, .. } => Event::RuntimeStarted {
                op,
                isolate: None,
                result: if fail { Err(Failure::Definite) } else { Ok(()) },
            },
            Effect::Publish { op, cell, .. } => {
                if !fail {
                    published.insert(cell, true);
                }
                Event::Published {
                    op,
                    result: if fail {
                        Err(Failure::Ambiguous)
                    } else {
                        Ok(())
                    },
                }
            }
            Effect::EnsureDurable { op, .. } => Event::DurabilityChecked {
                op,
                result: if fail {
                    Err(Failure::Ambiguous)
                } else {
                    Ok(())
                },
            },
            Effect::AwaitDurable { op, position, .. } => Event::DurableReached {
                op,
                result: if fail {
                    Err(Failure::Ambiguous)
                } else {
                    Ok(position)
                },
                source: if rng.next().is_multiple_of(2) {
                    ProofSource::Fleet
                } else {
                    ProofSource::Bucket
                },
            },
            // C1's read for a bucket-proof gate; this schedule keeps
            // ownership intact, so an honest store answers yes.
            Effect::VerifyOwnership { op, .. } => Event::OwnershipVerified {
                op,
                result: if fail {
                    Err(Failure::Ambiguous)
                } else {
                    Ok(())
                },
            },
            // The gate's terminal signal. This lease-disabled schedule never
            // opens a barrier (it emits no `Output` carrying a position), so
            // reaching it is a bug.
            Effect::Release { .. } => {
                return Err("unexpected Release without an opened output gate".into());
            }
            Effect::StopRuntime { op, cell, .. } => {
                published.insert(cell, false);
                Event::RuntimeStopped { op }
            }
            // A firing that wrote nothing. Reporting no position keeps this
            // lease-disabled lane gate-free, which is what the
            // ReleaseResponse arm above asserts.
            Effect::FireAlarm {
                op, cell, epoch, ..
            } => Event::AlarmFinished {
                op,
                cell,
                epoch,
                now_ms: now,
                now_mono_ms: now,
                result: Ok((None, true, None)),
            },
            Effect::Complete { request, result } => {
                if result == Ok(Route::Local) {
                    let cell = request_cells
                        .get(&request)
                        .ok_or_else(|| format!("unknown request {request}"))?;
                    if published.get(cell) != Some(&true) {
                        return Err(format!(
                            "INV-PUBLISH: request {request} routed to unpublished cell {cell}"
                        ));
                    }
                }
                if completed.insert(request, result).is_some() {
                    return Err(format!("INV-ONCE: request {request} completed twice"));
                }
                scheduled.push_back((now + delay, Event::ActivityFinished { request }));
                return Ok(());
            }
        };
        scheduled.push_back((now + delay, event.clone()));
        if rng.next().is_multiple_of(11) {
            scheduled.push_back((now + delay + 7, event));
        }
        Ok(())
    };

    for request in 0..24_u64 {
        for effect in on_event(
            &mut state,
            Event::Request {
                request,
                cell: format!("cell-{request}"),
            },
        ) {
            accept(
                effect,
                0,
                &mut rng,
                &mut scheduled,
                &mut completed,
                &request_cells,
                &mut published,
                &mut owners,
                &mut next_etag,
            )?;
        }
    }

    for now in 0..2_000_u64 {
        let mut ready = Vec::new();
        let mut future = VecDeque::new();
        while let Some((at, event)) = scheduled.pop_front() {
            if at <= now {
                ready.push(event);
            } else {
                future.push_back((at, event));
            }
        }
        scheduled = future;
        if rng.next() & 1 == 0 {
            ready.reverse();
        }
        for event in ready {
            for effect in on_event(&mut state, event) {
                accept(
                    effect,
                    now,
                    &mut rng,
                    &mut scheduled,
                    &mut completed,
                    &request_cells,
                    &mut published,
                    &mut owners,
                    &mut next_etag,
                )?;
            }
            state.validate()?;
        }

        // Churn residents so queued cells must make progress.
        if now % 19 == 0 {
            if let Some(cell) = state.residents().into_iter().next() {
                for effect in on_event(&mut state, Event::Evict { cell }) {
                    accept(
                        effect,
                        now,
                        &mut rng,
                        &mut scheduled,
                        &mut completed,
                        &request_cells,
                        &mut published,
                        &mut owners,
                        &mut next_etag,
                    )?;
                }
            }
        }
        if completed.len() == 24 {
            return Ok(());
        }
    }
    Err(format!(
        "INV-PROGRESS: only {} of 24 requests completed",
        completed.len()
    ))
}

#[test]
fn seeded_schedules_drive_the_shipping_state_machine() {
    for seed in 0..512 {
        simulate(seed, Bug::None).unwrap_or_else(|error| panic!("seed {seed}: {error}"));
    }
}

#[test]
fn replying_before_publication_tooth_is_caught() {
    assert!((0..16).any(|seed| {
        simulate(seed, Bug::ReplyAfterRestore).is_err_and(|error| error.contains("INV-PUBLISH"))
    }));
}
