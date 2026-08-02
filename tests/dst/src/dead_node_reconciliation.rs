//! Dead-node reconciliation retry policy over the real sans-IO decision.

use celld_logic::dead_node_reconciliation::retry_delay_ms;

#[test]
fn incomplete_reconciliation_backs_off_and_saturates() {
    let tick_ms = 1_000;
    assert_eq!(retry_delay_ms(tick_ms, 1), 1_000);
    assert_eq!(retry_delay_ms(tick_ms, 2), 2_000);
    assert_eq!(retry_delay_ms(tick_ms, 3), 4_000);
    assert_eq!(retry_delay_ms(tick_ms, 7), 64_000);
    assert_eq!(retry_delay_ms(tick_ms, 100), 64_000);
    assert_eq!(retry_delay_ms(u64::MAX, 100), u64::MAX);
}

#[test]
fn permanent_failure_cannot_consume_every_waker_tick() {
    let tick_ms = 100;
    let horizon_ms = 10_000;
    let mut now_ms = 0;
    let mut retry_at_ms = 0;
    let mut failures = 0;
    let mut attempts = 0;

    while now_ms <= horizon_ms {
        if now_ms >= retry_at_ms {
            attempts += 1;
            failures += 1;
            retry_at_ms = now_ms + retry_delay_ms(tick_ms, failures);
        }
        now_ms += tick_ms;
    }

    assert_eq!(
        attempts, 7,
        "the schedule reaches the saturated 64-tick delay"
    );
    assert!(
        attempts * 10 < horizon_ms / tick_ms,
        "backoff must rule out one reconciliation attempt per ordinary waker tick",
    );
}
