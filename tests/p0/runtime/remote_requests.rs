// `RemoteRequestRegistry` — the bookkeeping behind a forwarded peer fetch and
// the hang-up that abandons it.
//
// The registry exists because the two events race: a peer can send its abort
// before the forwarded fetch reaches the owner's cell. Every id it holds is
// therefore reachable only through the `pending` or `completed` queue that
// `prune` sweeps, and an id that reaches neither queue is never reclaimed.
// A forwarded fetch whose caller disconnects mid-flight is routine, and it is
// heaviest during the drains that pace a rollout, so a leak on that path grows
// without bound for the life of the process.
//
// These tests drive the registry directly, because the shipping path that
// reaches it needs a V8 isolate behind `RuntimeManager`.

use super::{RemoteRequestRegistry, RemoteRequestState, MAX_REMOTE_COMPLETIONS};

/// The first id the sweep below never touches, so a request under test is
/// never retired by the unrelated traffic that drives `prune`.
const UNSWEPT: u128 = MAX_REMOTE_COMPLETIONS as u128 + 2;

/// Retire enough unrelated ids to drive `prune` past its completion bound.
///
/// The bound is what makes reclamation observable without waiting out
/// `REMOTE_COMPLETION_TTL`, which is measured against the real clock.
fn force_completion_sweep(registry: &mut RemoteRequestRegistry, from: u128) {
    for offset in 0..=MAX_REMOTE_COMPLETIONS as u128 {
        registry.completed(from + offset);
    }
}

#[test]
fn an_aborted_active_fetch_is_reclaimed() {
    let request = UNSWEPT;
    let mut registry = RemoteRequestRegistry::default();
    registry.active(request);
    assert!(
        registry.aborting(request),
        "an active fetch must still be aborted"
    );
    force_completion_sweep(&mut registry, 1);
    assert!(
        !registry.states.contains_key(&request),
        "the aborted fetch was never reclaimed"
    );
}

#[test]
fn an_abort_fires_once_however_often_the_hang_up_is_reported() {
    let request = UNSWEPT + 1;
    let mut registry = RemoteRequestRegistry::default();
    registry.active(request);
    assert!(registry.aborting(request));
    assert!(
        !registry.aborting(request),
        "the same hang-up aborted the fetch twice"
    );
}

#[test]
fn a_fetch_that_outlives_its_abort_still_retires_its_id() {
    let request = UNSWEPT + 2;
    let mut registry = RemoteRequestRegistry::default();
    registry.active(request);
    assert!(registry.aborting(request));
    // The owner's `fetch_cell` reached its own `completed()` after all, so the
    // id is enqueued twice. `prune`'s generation guard must drop the stale
    // enqueue and reclaim the id on the live one.
    registry.completed(request);
    force_completion_sweep(&mut registry, 1);
    assert!(
        !registry.states.contains_key(&request),
        "the doubly retired fetch was never reclaimed"
    );
}

#[test]
fn an_abort_before_dispatch_is_remembered_and_reclaimed() {
    let request = UNSWEPT + 3;
    let mut registry = RemoteRequestRegistry::default();
    assert!(
        !registry.aborting(request),
        "there is nothing to abort before the fetch is dispatched"
    );
    assert!(
        matches!(
            registry.states.get(&request),
            Some(RemoteRequestState::PendingAbort(_))
        ),
        "the early abort must wait for the fetch"
    );
    // `fetch_cell` reads the tombstone, refuses the dispatch, and retires it.
    registry.completed(request);
    force_completion_sweep(&mut registry, 1);
    assert!(
        !registry.states.contains_key(&request),
        "the early abort was never reclaimed"
    );
}
