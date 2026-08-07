// `CallOrder` — the failure paths, which are the whole risk of it.
//
// The happy path is pinned end-to-end by
// `cellEventOrderingSurvivesConcurrency` in `tests/runtime/runtime_modes.ts`.
// What that test cannot reach is a call that never arrives: the chain is
// shared mutable state on a per-request path, and every way a call can die
// is a way to strand the calls behind it. These drive the type directly.

use super::{enter_call_order, CallOrder, IoContext};

/// Poll a future to completion on a current-thread runtime, or give up.
///
/// A stranded waiter is the failure this file exists to catch, and it looks
/// like a hang. `None` is that hang, caught.
fn settles<F: std::future::Future<Output = ()>>(future: F) -> bool {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("test runtime")
        .block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), future)
                .await
                .is_ok()
        })
}

fn deliver(mut order: CallOrder) {
    order.delivered();
}

#[test]
fn the_first_call_of_a_chain_waits_for_nothing() {
    let caller = IoContext::new();
    let mut first = enter_call_order(caller, "cell");
    assert!(settles(async move { first.wait().await }));
}

#[test]
fn a_call_waits_until_the_one_before_it_is_delivered() {
    let caller = IoContext::new();
    let first = enter_call_order(caller.clone(), "cell");
    let mut second = enter_call_order(caller, "cell");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("test runtime");
    runtime.block_on(async {
        // Still held: the first call has not been delivered.
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), second.wait())
                .await
                .is_err(),
            "the second call must wait for the first",
        );
        deliver(first);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(500), second.wait())
                .await
                .is_ok(),
            "delivering the first call must release the second",
        );
    });
}

#[test]
fn calls_to_different_cells_do_not_wait_for_each_other() {
    let caller = IoContext::new();
    let _first = enter_call_order(caller.clone(), "one");
    let mut other = enter_call_order(caller, "two");
    assert!(
        settles(async move { other.wait().await }),
        "a call to another cell must not queue behind an undelivered one",
    );
}

#[test]
fn different_callers_do_not_wait_for_each_other() {
    let _theirs = enter_call_order(IoContext::new(), "cell");
    let mut mine = enter_call_order(IoContext::new(), "cell");
    assert!(
        settles(async move { mine.wait().await }),
        "one caller's straggler must not hold up another's call",
    );
}

/// The failure that motivates every line of the drop path: a call can die
/// anywhere between the op and the cell — no route, no isolate, the proxy
/// gone — and it must not take the calls behind it with it.
#[test]
fn a_call_that_dies_before_delivery_releases_the_one_behind_it() {
    let caller = IoContext::new();
    let first = enter_call_order(caller.clone(), "cell");
    let mut second = enter_call_order(caller, "cell");
    drop(first); // never delivered
    assert!(
        settles(async move { second.wait().await }),
        "a call that never reached a cell must not strand its successor",
    );
}

/// The same, for the whole chain at once: a caller torn down mid-flight.
#[test]
fn a_caller_that_goes_away_strands_nothing() {
    let caller = IoContext::new();
    let first = enter_call_order(caller.clone(), "cell");
    let second = enter_call_order(caller.clone(), "cell");
    let mut third = enter_call_order(caller.clone(), "cell");
    drop(first);
    drop(second);
    drop(caller);
    assert!(settles(async move { third.wait().await }));
}

/// A dead call hands on its place instead of releasing what is behind it.
///
/// Three calls, and the middle one dies before delivery while the first is
/// still in flight. Releasing the third at that moment would let it reach
/// the cell ahead of the first — an ordering violation produced by an
/// unrelated failure, and invisible, because all three calls still answer.
#[test]
fn a_dead_call_does_not_let_the_next_one_overtake_a_live_one() {
    let caller = IoContext::new();
    let first = enter_call_order(caller.clone(), "cell");
    let second = enter_call_order(caller.clone(), "cell");
    let mut third = enter_call_order(caller, "cell");
    drop(second); // died on the way, first is still undelivered
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("test runtime");
    runtime.block_on(async {
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), third.wait())
                .await
                .is_err(),
            "the third call must still wait for the first",
        );
        deliver(first);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(500), third.wait())
                .await
                .is_ok(),
            "delivering the first call must release the third",
        );
    });
}

/// Several deaths in a row collapse rather than nest: the handoff walks the
/// chain, so the survivor waits once for the one call still alive.
#[test]
fn a_run_of_dead_calls_collapses_onto_the_live_one() {
    let caller = IoContext::new();
    let first = enter_call_order(caller.clone(), "cell");
    let dead: Vec<CallOrder> = (0..8)
        .map(|_| enter_call_order(caller.clone(), "cell"))
        .collect();
    let mut last = enter_call_order(caller, "cell");
    drop(dead);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("test runtime");
    runtime.block_on(async {
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), last.wait())
                .await
                .is_err(),
            "eight dead calls must not add up to a released one",
        );
        deliver(first);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(500), last.wait())
                .await
                .is_ok(),
        );
    });
}

/// A chain that has emptied leaves nothing behind. A cell isolate's default
/// caller is process-lived, so a chain per cell it ever calls would be a
/// leak that only shows up on a long-running node.
#[test]
fn an_emptied_chain_is_forgotten() {
    let caller = IoContext::new();
    for round in 0..64 {
        let order = enter_call_order(caller.clone(), &format!("cell-{round}"));
        deliver(order);
    }
    assert_eq!(
        caller.call_chains.lock().unwrap().tails.len(),
        0,
        "a chain with nothing left in it must not be kept",
    );
    // A chain still in flight is kept, and only that one.
    let held = enter_call_order(caller.clone(), "busy");
    assert_eq!(caller.call_chains.lock().unwrap().tails.len(), 1);
    deliver(held);
    assert_eq!(caller.call_chains.lock().unwrap().tails.len(), 0);
}

/// Calls arriving from several threads at once neither deadlock nor lose
/// each other's tails. Ordering across callers is not promised, so what
/// this pins is that the shared map survives the concurrency.
#[test]
fn concurrent_callers_leave_no_chain_behind() {
    let caller = IoContext::new();
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let caller = caller.clone();
            scope.spawn(move || {
                for round in 0..64 {
                    let order =
                        enter_call_order(caller.clone(), &format!("cell-{}", round % 4));
                    // Half are delivered and half die on the way.
                    if (thread + round) % 2 == 0 {
                        deliver(order);
                    }
                }
            });
        }
    });
    assert_eq!(
        caller.call_chains.lock().unwrap().tails.len(),
        0,
        "every chain emptied, so none should be left",
    );
}
