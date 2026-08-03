//! Unit tests for celld_logic::alarm, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::alarm::*;

    #[test]
    fn first_failure_waits_the_base_backoff() {
        // retry=0 → 2000 << 0 = 2000ms from now.
        assert_eq!(
            alarm_retry(1_000, 0, 0, true),
            AlarmRetry::Retry { at_ms: 3_000 }
        );
    }

    #[test]
    fn backoff_doubles_then_saturates_at_the_shift_ceiling() {
        // retry=3 → 2000 * 8 = 16_000.
        assert_eq!(
            alarm_retry(0, 3, 0, true),
            AlarmRetry::Retry { at_ms: 16_000 }
        );
        // retry past MAX_SHIFT clamps: retry=9 → shift 6 → 2000 * 64 = 128_000.
        assert_eq!(
            alarm_retry(0, 9, 0, true),
            AlarmRetry::Retry { at_ms: 128_000 }
        );
    }

    #[test]
    fn the_ceiling_abandons_a_counted_alarm() {
        assert_eq!(alarm_retry(0, 6, 6, true), AlarmRetry::GiveUp);
    }

    // An excused failure never counts toward the ceiling, so it keeps retrying
    // however high the counted total already stands.
    #[test]
    fn an_uncounted_failure_never_gives_up() {
        assert!(matches!(
            alarm_retry(0, 20, 99, false),
            AlarmRetry::Retry { .. }
        ));
    }
}
