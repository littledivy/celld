//! Unit tests for celld_logic::cron, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::cron::*;

    /// Minutes since the epoch, in ms — the resolution cron works at.
    fn at(year: i64, month: u32, day: u32, hour: i64, minute: i64) -> i64 {
        // Days from civil, Howard Hinnant's algorithm, so the fixtures below
        // can be written as dates instead of magic numbers.
        let y = year - i64::from(month <= 2);
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = i64::from(if month > 2 { month - 3 } else { month + 9 });
        let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
        let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
        (days * 1440 + hour * 60 + minute) * 60_000
    }

    fn next(expression: &str, from: i64) -> Option<i64> {
        next_after(&parse(expression).unwrap(), from)
    }

    #[test]
    fn every_minute_advances_one_minute() {
        assert_eq!(
            next("* * * * *", at(2026, 8, 15, 12, 30)),
            Some(at(2026, 8, 15, 12, 31))
        );
    }

    // Strictly after is what stops a re-arm from inside the handler spinning:
    // an occurrence that returned itself would arm an alarm already due.
    #[test]
    fn an_occurrence_never_returns_itself() {
        let noon = at(2026, 8, 15, 12, 0);
        assert_eq!(next("0 12 * * *", noon), Some(at(2026, 8, 16, 12, 0)));
    }

    // A timestamp inside a minute still advances past that whole minute.
    #[test]
    fn a_mid_minute_start_advances_past_its_own_minute() {
        let mid = at(2026, 8, 15, 12, 0) + 30_000;
        assert_eq!(next("0 12 * * *", mid), Some(at(2026, 8, 16, 12, 0)));
    }

    #[test]
    fn a_step_walks_the_hour_and_wraps_to_the_next() {
        let from = at(2026, 8, 15, 12, 46);
        assert_eq!(next("*/15 * * * *", from), Some(at(2026, 8, 15, 13, 0)));
    }

    // `30/15` starts at 30 and runs to the field maximum, so it is not `*/15`.
    #[test]
    fn a_step_from_a_value_starts_at_that_value() {
        let from = at(2026, 8, 15, 12, 0);
        assert_eq!(next("30/15 * * * *", from), Some(at(2026, 8, 15, 12, 30)));
        assert_eq!(
            next("30/15 * * * *", at(2026, 8, 15, 12, 45)),
            Some(at(2026, 8, 15, 13, 30))
        );
    }

    #[test]
    fn lists_and_ranges_combine_within_a_field() {
        let from = at(2026, 8, 15, 0, 0);
        assert_eq!(next("0 9-11,17 * * *", from), Some(at(2026, 8, 15, 9, 0)));
        assert_eq!(
            next("0 9-11,17 * * *", at(2026, 8, 15, 11, 0)),
            Some(at(2026, 8, 15, 17, 0))
        );
    }

    #[test]
    fn month_and_weekday_names_parse_case_insensitively() {
        // Monday is 2 in Cloudflare's numbering, which is what makes the name
        // worth writing.
        let by_name = parse("0 0 * JAN mon").unwrap();
        let by_number = parse("0 0 * 1 2").unwrap();
        let from = at(2026, 8, 15, 0, 0);
        assert_eq!(
            next_after(&by_name, from),
            next_after(&by_number, from),
            "names and numbers must name the same schedule"
        );
    }

    // Cloudflare numbers the weekdays 1 to 7 from Sunday and rejects 0, so the
    // same expression names a different day than it does in Vixie cron. This is
    // the divergence that fires a handler on the wrong day in silence, because
    // both platforms accept the expression.
    #[test]
    fn a_weekday_number_is_cloudflares_one_to_seven_from_sunday() {
        let from = at(2026, 8, 15, 0, 0); // a Saturday
        assert_eq!(next("0 0 * * 1", from), Some(at(2026, 8, 16, 0, 0))); // Sunday
        assert_eq!(next("0 0 * * 2", from), Some(at(2026, 8, 17, 0, 0))); // Monday
        assert_eq!(next("0 0 * * 7", from), Some(at(2026, 8, 22, 0, 0))); // Saturday
        assert_eq!(next("0 0 * * SUN", from), next("0 0 * * 1", from));
        assert!(parse("0 0 * * 0").is_err(), "0 is out of range, not Sunday");
    }

    // Vixie cron's day rule: with both day fields restricted a day matches when
    // either does. This is the rule most re-implementations get wrong.
    #[test]
    fn two_restricted_day_fields_are_a_union_not_an_intersection() {
        // The 1st of September 2026 is a Tuesday; the first Monday is the 7th.
        let from = at(2026, 8, 20, 0, 0);
        assert_eq!(next("0 0 1 9 mon", from), Some(at(2026, 9, 1, 0, 0)));
        assert_eq!(
            next("0 0 1 9 mon", at(2026, 9, 1, 0, 0)),
            Some(at(2026, 9, 7, 0, 0))
        );
        // With only day-of-week restricted, the 1st does not match.
        assert_eq!(next("0 0 * 9 mon", from), Some(at(2026, 9, 7, 0, 0)));
    }

    // The lookahead has to clear the longest wait a satisfiable expression can
    // ask for. Four years is the usual answer, but a century that skips its
    // leap year stretches it to eight, and a lookahead that stops short of
    // 2921 days does not fire late — it retires the schedule for good.
    #[test]
    fn a_leap_day_schedule_waits_four_years_and_eight_across_a_skipped_century() {
        let from = at(2026, 8, 15, 0, 0);
        assert_eq!(next("0 0 29 2 *", from), Some(at(2028, 2, 29, 0, 0)));
        assert_eq!(
            next("0 0 29 2 *", at(2096, 3, 1, 0, 0)),
            Some(at(2104, 2, 29, 0, 0))
        );
    }

    // A date that never occurs must terminate rather than walk forever.
    #[test]
    fn an_unsatisfiable_date_gives_up() {
        assert_eq!(next("0 0 30 2 *", at(2026, 8, 15, 0, 0)), None);
    }

    #[test]
    fn a_month_boundary_resets_the_time_of_day() {
        assert_eq!(
            next("0 0 1 * *", at(2026, 8, 15, 23, 59)),
            Some(at(2026, 9, 1, 0, 0))
        );
    }

    #[test]
    fn matches_agrees_with_next_after() {
        let cron = parse("*/10 * * * *").unwrap();
        let found = next_after(&cron, at(2026, 8, 15, 12, 1)).unwrap();
        assert_eq!(found, at(2026, 8, 15, 12, 10));
        assert!(matches(&cron, found));
        // Any offset inside the minute still matches; the second after does not.
        assert!(matches(&cron, found + 59_999));
        assert!(!matches(&cron, found + 60_000));
    }

    // One alarm row holds one deadline, so several expressions collapse to the
    // earliest of them.
    #[test]
    fn next_across_takes_the_earliest_expression() {
        let crons = [
            parse("0 12 * * *").unwrap(),
            parse("*/5 * * * *").unwrap(),
            parse("0 0 1 1 *").unwrap(),
        ];
        let from = at(2026, 8, 15, 11, 58);
        assert_eq!(
            next_across(&crons, from),
            Some(at(2026, 8, 15, 12, 0)),
            "the five-minute cron is due before noon"
        );
    }

    #[test]
    fn next_across_ignores_expressions_that_never_match_again() {
        let crons = [parse("0 0 30 2 *").unwrap(), parse("0 12 * * *").unwrap()];
        assert_eq!(
            next_across(&crons, at(2026, 8, 15, 0, 0)),
            Some(at(2026, 8, 15, 12, 0))
        );
        assert_eq!(next_across(&[], at(2026, 8, 15, 0, 0)), None);
    }

    // A deadline can belong to more than one expression, and each one is a
    // separate `scheduled` invocation with its own controller.cron.
    #[test]
    fn matching_reports_every_expression_on_a_shared_minute() {
        let crons = [
            parse("0 12 * * *").unwrap(),
            parse("*/5 * * * *").unwrap(),
            parse("0 13 * * *").unwrap(),
        ];
        assert_eq!(matching(&crons, at(2026, 8, 15, 12, 0)), vec![0, 1]);
        assert_eq!(matching(&crons, at(2026, 8, 15, 12, 5)), vec![1]);
        assert!(matching(&crons, at(2026, 8, 15, 12, 6)).is_empty());
    }

    #[test]
    fn the_text_survives_parsing_verbatim_for_the_controller() {
        assert_eq!(parse("  */5 * * * *  ").unwrap().text(), "*/5 * * * *");
    }

    // The retry cap: a failing cron backs off, but the next occurrence wins
    // whenever it is sooner, so retries never delay or skip a scheduled run.
    #[test]
    fn a_retry_never_outlasts_the_next_occurrence() {
        assert_eq!(cron_rearm(Some(1_000), Some(5_000)), Some(1_000));
        assert_eq!(cron_rearm(Some(9_000), Some(5_000)), Some(5_000));
    }

    #[test]
    fn a_missing_side_of_the_cap_leaves_the_other() {
        // The retry ceiling was reached; the schedule carries on.
        assert_eq!(cron_rearm(Some(1_000), None), Some(1_000));
        // No expression matches again; the retry is still owed.
        assert_eq!(cron_rearm(None, Some(5_000)), Some(5_000));
        // Nothing left to arm — the cell retires.
        assert_eq!(cron_rearm(None, None), None);
    }

    #[test]
    fn a_wrong_field_count_is_refused() {
        assert!(parse("* * * *").is_err());
        assert!(parse("* * * * * *").is_err());
        assert!(parse("").is_err());
    }

    // `?` is refused because Cloudflare refuses it: its parser has no case for
    // the character. An `L` or `W` form stands alone there as well, so a list
    // that mixes one with an ordinary day is refused on both platforms.
    #[test]
    fn what_cloudflare_refuses_is_refused_here() {
        for expression in [
            "0 0 ? * *",
            "0 0 * * ?",
            "0 0 1W,15 * *",
            "0 0 * * 3,L",
            "0 0 * * MON#6",
            "0 0 L-31 * *",
        ] {
            assert!(parse(expression).is_err(), "{expression:?} must be refused");
        }
    }

    // `L` is the last day of the month, `L-<n>` counts back from it, and `W`
    // moves off a weekend onto the nearest weekday without leaving the month.
    #[test]
    fn the_l_and_w_forms_name_a_day_the_month_decides() {
        // August 2026 ends on Monday the 31st; February 2027 has 28 days.
        assert_eq!(
            next("0 0 L * *", at(2026, 8, 15, 0, 0)),
            Some(at(2026, 8, 31, 0, 0))
        );
        assert_eq!(
            next("0 0 L-3 * *", at(2026, 8, 15, 0, 0)),
            Some(at(2026, 8, 28, 0, 0))
        );
        assert_eq!(
            next("0 0 L * *", at(2027, 2, 1, 0, 0)),
            Some(at(2027, 2, 28, 0, 0))
        );
        // October 2026 ends on Saturday the 31st, so its last weekday is Friday
        // the 30th.
        assert_eq!(
            next("0 0 LW * *", at(2026, 10, 1, 0, 0)),
            Some(at(2026, 10, 30, 0, 0))
        );
        // The 15th of November 2026 is a Sunday, so `15W` is Monday the 16th.
        assert_eq!(
            next("0 0 15W * *", at(2026, 11, 1, 0, 0)),
            Some(at(2026, 11, 16, 0, 0))
        );
        // The 1st of August 2026 is a Saturday and the 2nd a Sunday, so `1W`
        // cannot move back into July: it is Monday the 3rd.
        assert_eq!(
            next("0 0 1W * *", at(2026, 7, 20, 0, 0)),
            Some(at(2026, 8, 3, 0, 0))
        );
        // `L-3W` is the weekday nearest the 3rd-to-last day. August 2026 ends
        // on Monday the 31st, so that day is Friday the 28th. This form has no
        // entry in `cron_oracle.rs` because a debug build of saffron panics on
        // it; the fixture stands in for the comparison.
        assert_eq!(
            next("0 0 L-3W * *", at(2026, 8, 1, 0, 0)),
            Some(at(2026, 8, 28, 0, 0))
        );
    }

    // `<dow>L` is the last such weekday of the month and `<dow>#<n>` the nth.
    // A bare `L` in this field is Saturday, because Cloudflare reads it as day
    // 7 and 7 is Saturday under its numbering.
    #[test]
    fn the_weekday_l_and_hash_forms_count_within_the_month() {
        // September 2026: Mondays are the 7th, 14th, 21st and 28th.
        assert_eq!(
            next("0 0 * * MONL", at(2026, 9, 1, 0, 0)),
            Some(at(2026, 9, 28, 0, 0))
        );
        assert_eq!(
            next("0 0 * * MON#2", at(2026, 9, 1, 0, 0)),
            Some(at(2026, 9, 14, 0, 0))
        );
        // A fifth Monday does not exist in September 2026, so the walk goes on
        // to the next month that has one.
        assert_eq!(
            next("0 0 * * MON#5", at(2026, 9, 1, 0, 0)),
            Some(at(2026, 11, 30, 0, 0))
        );
        assert_eq!(
            next("0 0 * * L", at(2026, 8, 16, 0, 0)),
            Some(at(2026, 8, 22, 0, 0))
        );
    }

    #[test]
    fn out_of_range_and_malformed_values_are_refused() {
        for expression in [
            "60 * * * *",
            "* 24 * * *",
            "* * 32 * *",
            "* * * 13 *",
            "* * * * 8",
            "* * * * mno",
            "*/0 * * * *",
            "30-10 * * * *",
            "* * * 0 *",
        ] {
            assert!(parse(expression).is_err(), "{expression:?} must be refused");
        }
    }

    // The error names the field so a deploy can say which cron is wrong.
    #[test]
    fn the_error_names_the_field_and_the_expression() {
        let error = parse("0 0 * 13 *").unwrap_err();
        assert_eq!(error.expression, "0 0 * 13 *");
        assert!(error.message.contains("month"), "{}", error.message);
        assert!(error.to_string().contains("0 0 * 13 *"));
    }
}
