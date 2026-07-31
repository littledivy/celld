//! Alarm retry policy, reified sans-IO. After a handler fails, `celld` persists
//! a backoff in SQLite (`storage.rs`) and abandons the alarm once a bounded
//! number of limit-counting failures accrue. That schedule is a pure function
//! of the row's retry counters; storage is its executor.
//!
//! NOTE: `lifecycle::on_event` models a SEPARATE in-memory attempt backoff for
//! the sim. The two converge when `on_event` is wired into production (the
//! `ensure_cell → on_event` slice, wiki/designs/dst.md bucket B).

use crate::Ms;

/// Failures that count toward the ceiling before the alarm is abandoned.
const RETRY_CEILING: i64 = 6;
/// Backoff base; the nth retry waits `BACKOFF_BASE_MS << min(retry, MAX_SHIFT)`.
const BACKOFF_BASE_MS: Ms = 2_000;
const MAX_BACKOFF_SHIFT: i64 = 6;

/// What to do with an alarm whose handler just failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlarmRetry {
    /// The ceiling is reached; abandon the alarm.
    GiveUp,
    /// Reschedule for `at_ms`; the executor also bumps the retry counters.
    Retry { at_ms: Ms },
}

/// `retry` is the total failure count (drives the exponential backoff);
/// `counted_retry` is how many counted against the limit. `counts_against_limit`
/// is false for failures the caller excuses (e.g. a shed under pressure) — those
/// back off but never reach the ceiling.
pub fn alarm_retry(
    now_ms: Ms,
    retry: i64,
    counted_retry: i64,
    counts_against_limit: bool,
) -> AlarmRetry {
    if counts_against_limit && counted_retry >= RETRY_CEILING {
        AlarmRetry::GiveUp
    } else {
        let shift = retry.clamp(0, MAX_BACKOFF_SHIFT) as u32;
        let at_ms = now_ms.saturating_add(BACKOFF_BASE_MS * (1_i64 << shift));
        AlarmRetry::Retry { at_ms }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_failure_waits_the_base_backoff() {
        // retry=0 → 2000 << 0 = 2000ms from now.
        assert_eq!(alarm_retry(1_000, 0, 0, true), AlarmRetry::Retry { at_ms: 3_000 });
    }

    #[test]
    fn backoff_doubles_then_saturates_at_the_shift_ceiling() {
        // retry=3 → 2000 * 8 = 16_000.
        assert_eq!(alarm_retry(0, 3, 0, true), AlarmRetry::Retry { at_ms: 16_000 });
        // retry past MAX_SHIFT clamps: retry=9 → shift 6 → 2000 * 64 = 128_000.
        assert_eq!(alarm_retry(0, 9, 0, true), AlarmRetry::Retry { at_ms: 128_000 });
    }

    #[test]
    fn the_ceiling_abandons_a_counted_alarm() {
        assert_eq!(alarm_retry(0, 6, 6, true), AlarmRetry::GiveUp);
    }

    // An excused failure never counts toward the ceiling, so it keeps retrying
    // however high the counted total already stands.
    #[test]
    fn an_uncounted_failure_never_gives_up() {
        assert!(matches!(alarm_retry(0, 20, 99, false), AlarmRetry::Retry { .. }));
    }
}
