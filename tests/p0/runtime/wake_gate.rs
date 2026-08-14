// The executor half of the arm gate: which wait a caller gets, and what
// releases it.
//
// `tests/dst/src/wake_units.rs` pins the core's predicates. These pin the
// `WakeFlusher` methods built on them, because the bug this guards against
// is a wiring one — an arm that waits on the wrong question still answers
// correctly, it just answers late, and only when the store is slow.
//
// The in-flight states are reached through `Reconcile`, the same plan the
// production executor drives, so a delete is handed out by `Reconcile::next`
// here exactly as it is there.
//
// No assertion here depends on a timer. `now_or_never` asks whether the
// future is ready at this instant, so "blocks" and "does not block" are
// decided by the state machine rather than by how loaded the machine is. A
// version that raced a sleep against the gate would be one more entry in
// issue #68. The one timeout below decides nothing: it only turns a hung
// CI job back into a failing test.

use futures_util::FutureExt;

/// A cell whose tracked entry's consume-delete is on the wire, and the key
/// that delete will erase. The plan comes back so the caller can settle the
/// delete through the executor's own path.
fn consume_delete_in_flight(
    flusher: &WakeFlusher,
    cell: &str,
    due_ms: i64,
) -> (celld_logic::wake::Reconcile, String) {
    let key = celld_logic::wake::entry_key(due_ms, cell);
    let mut core = flusher.core.lock().unwrap();
    core.confirm_put(cell, due_ms, key.clone());
    let mut plan = core.reconcile_plan(cell, -1, true);
    let Some(Step::Delete { key: handed }) = plan.next(&mut core) else {
        panic!("the plan must hand out the consume-delete")
    };
    assert_eq!(handed, key, "and hand out the tracked entry's key");
    assert!(
        core.delete_in_flight(cell),
        "the handed-out delete is on the wire"
    );
    drop(core);
    (plan, key)
}

/// A cell whose alarm moved off one minute onto another: the replacement PUT
/// has landed and retracked the entry, and the old key's delete is on the
/// wire. The key being erased is NOT the key the cell now tracks — the state
/// that distinguishes a cell-wide wait from a key-scoped one.
fn move_delete_in_flight(
    flusher: &WakeFlusher,
    cell: &str,
    from_ms: i64,
    to_ms: i64,
) -> (celld_logic::wake::Reconcile, String, String) {
    let old = celld_logic::wake::entry_key(from_ms, cell);
    let new = celld_logic::wake::entry_key(to_ms, cell);
    let mut core = flusher.core.lock().unwrap();
    core.confirm_put(cell, from_ms, old.clone());
    let mut plan = core.reconcile_plan(cell, to_ms, true);
    let Some(Step::Put { key, due_ms, .. }) = plan.next(&mut core) else {
        panic!("the replacement put must precede the move delete")
    };
    assert_eq!(key, new, "the replacement PUT writes the new minute's key");
    plan.put_done(&mut core, key, due_ms);
    let Some(Step::Delete { key: handed }) = plan.next(&mut core) else {
        panic!("the plan must hand out the move delete")
    };
    assert_eq!(handed, old, "the move delete erases the old minute's key");
    drop(core);
    (plan, old, new)
}

#[tokio::test]
async fn an_arm_waits_only_for_a_delete_of_its_own_key() {
    let flusher = WakeFlusher::new();
    let (_plan, erased) = consume_delete_in_flight(&flusher, "c", 60_000);
    let untouched = celld_logic::wake::entry_key(120_000, "c");

    assert!(
        flusher
            .await_key_deletable("c", &erased)
            .now_or_never()
            .is_none(),
        "an arm of the key being erased must wait: its PUT would race that \
         delete, and the store orders concurrent same-key writes arbitrarily"
    );
    assert!(
        flusher
            .await_key_deletable("c", &untouched)
            .now_or_never()
            .is_some(),
        "an arm of any other key must not wait: no delete of that key is on \
         the wire, so nothing can race its PUT"
    );
}

/// The two waits must differ in one state, or the cell-wide one is only
/// cell-wide by name. A move-delete supplies it: the key on the wire is not
/// the key the cell tracks, so a wait secretly scoped to the tracked entry
/// would sail through the assertion below.
#[tokio::test]
async fn a_reconcile_still_waits_for_the_whole_cell() {
    let flusher = WakeFlusher::new();
    let (_plan, _erased, tracked) = move_delete_in_flight(&flusher, "c", 60_000, 120_000);

    assert!(
        flusher.await_no_inflight_delete("c").now_or_never().is_none(),
        "a reconcile waits for any delete on the cell, including one of a \
         key it no longer tracks: the wait is wider than the same-key race \
         needs, and it is free on a sweep tick that holds no reply"
    );
    assert!(
        flusher
            .await_key_deletable("c", &tracked)
            .now_or_never()
            .is_some(),
        "while an arm of the tracked key proceeds in that same state — the \
         move delete cannot race a PUT of a key it does not name"
    );
}

#[tokio::test]
async fn retiring_the_key_releases_both_waits() {
    let flusher = WakeFlusher::new();
    let (mut plan, erased) = consume_delete_in_flight(&flusher, "c", 60_000);

    flusher.settle_delete(&mut plan, &erased);

    assert!(
        flusher
            .await_key_deletable("c", &erased)
            .now_or_never()
            .is_some(),
        "the settled delete releases the arm that waited on that key"
    );
    assert!(
        flusher.await_no_inflight_delete("c").now_or_never().is_some(),
        "and releases the cell-wide wait with it: nothing is on the wire"
    );
}

/// The wait must be released by a delete settling, not merely by the first
/// poll finding it already clear. A waiter parked on a busy cell has to be
/// woken, and `notify_waiters` reaches only the waiters that exist when it
/// runs — so this drives the real ordering rather than the fast path.
///
/// It settles through `settle_delete`, the one method the executor calls, so
/// a wakeup dropped from that pairing fails here instead of silently parking
/// every arm in production. The timeout is only a backstop: it decides
/// nothing, it stops a regression from hanging CI instead of failing it.
#[tokio::test]
async fn a_parked_arm_is_woken_when_its_delete_settles() {
    let flusher = std::sync::Arc::new(WakeFlusher::new());
    let (mut plan, erased) = consume_delete_in_flight(&flusher, "c", 60_000);

    let waiter = {
        let flusher = flusher.clone();
        let erased = erased.clone();
        tokio::spawn(async move { flusher.await_key_deletable("c", &erased).await })
    };

    // Let the waiter reach its await before the delete settles, so the
    // wakeup — not the initial check — is what completes it. `yield_now` is
    // enough because `#[tokio::test]` runs single-threaded by default: the
    // spawned task runs to its first pending poll before this one resumes.
    // Do not give this test a multi-thread flavour without replacing it.
    tokio::task::yield_now().await;
    assert!(!waiter.is_finished(), "the waiter must still be parked");

    flusher.settle_delete(&mut plan, &erased);

    tokio::time::timeout(std::time::Duration::from_secs(30), waiter)
        .await
        .expect("a settled delete must wake the parked arm, not strand it")
        .expect("the waiter must be woken by the settled delete");
}
