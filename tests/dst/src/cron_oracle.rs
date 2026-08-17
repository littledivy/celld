//! Differential oracle: `celld_logic::cron` against `saffron`, the parser that
//! runs behind Cloudflare's Cron Triggers.
//!
//! celld reimplements this dialect rather than depending on saffron, because
//! `celld-logic` is the zero-dependency decision core. A reimplementation is
//! only worth having if it answers the way the original does, and reading the
//! original is not enough: the day-of-week numbers, the union rule, and every
//! `W` arm were all read from saffron's source and one of them still would have
//! been wrong without this. So each expression below is run against both
//! implementations for every sampled minute of twelve years.
//!
//! Test-only. `saffron` and `chrono` are dev-dependencies of this private crate
//! and nothing in `celld/` links either.

#[cfg(test)]
mod tests {
    use celld_logic::cron;
    use chrono::{NaiveDate, TimeZone, Utc};

    /// Days from 1970-01-01, the unit `celld_logic::cron` walks in.
    fn day_of(year: i32, month: u32, day: u32) -> i64 {
        NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .signed_duration_since(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
            .num_days()
    }

    /// Every expression both parsers accept has to match the same minutes.
    /// Twelve years covers leap years, every month length, and every weekday
    /// the first of a month can fall on.
    fn agrees(expression: &str) {
        let ours = cron::parse(expression)
            .unwrap_or_else(|error| panic!("celld rejected {expression:?}: {error}"));
        let theirs = expression
            .parse::<saffron::Cron>()
            .unwrap_or_else(|error| panic!("saffron rejected {expression:?}: {error}"));
        let start = day_of(2020, 1, 1);
        for day in start..start + 366 * 12 {
            for minute in [0_i64, 1, 15, 30, 45, 59, 195, 723, 1439] {
                let ms = (day * 1440 + minute) * 60_000;
                let at = Utc.timestamp_opt(ms / 1_000, 0).unwrap();
                assert_eq!(
                    cron::matches(&ours, ms),
                    theirs.contains(at),
                    "{expression:?} disagrees at {at}"
                );
            }
        }
    }

    #[test]
    fn plain_fields_agree_with_cloudflares_parser() {
        for expression in [
            "* * * * *",
            "0 0 * * *",
            "*/5 * * * *",
            "30/15 * * * *",
            "5,10,15 0 * * *",
            "0 0 1 * *",
            "0 0 31 * *",
            "0 0 29 2 *",
            "15 3 1-10/3 JAN-MAR *",
            "0 0 * JAN,JUL 1",
            "0 12 * * *",
            "0-30/7 */3 * * *",
        ] {
            agrees(expression);
        }
    }

    // The divergence most likely to go unnoticed, because both platforms accept
    // the expression and simply fire on different days. Cloudflare numbers the
    // weekdays 1 to 7 from Sunday, so `1-5` is Sunday to Thursday and not the
    // working week it looks like.
    #[test]
    fn a_weekday_number_names_cloudflares_day_and_not_vixies() {
        for expression in [
            "0 0 * * 1",
            "0 0 * * 2",
            "0 0 * * 7",
            "0 0 * * 1-5",
            "0 0 * * 2-6",
            "0 0 * * SUN",
            "0 0 * * MON",
            "0 0 * * SAT",
            "0 0 * * MON-FRI",
            "0 0 * * */2",
        ] {
            agrees(expression);
        }
        // Stated as a fixture too, so a failure names the day rather than a
        // timestamp: 1 is Sunday, and Vixie's 0 is out of range.
        let sunday = cron::parse("0 0 * * 1").unwrap();
        assert!(cron::matches(&sunday, day_of(2026, 8, 16) * 86_400_000));
        assert!(!cron::matches(&sunday, day_of(2026, 8, 17) * 86_400_000));
        assert!(cron::parse("0 0 * * 0").is_err());
    }

    // Both day fields restricted is a union, and `*/2` counts as restricted
    // because the field is not literally `*`. Vixie reads the first character
    // instead and would call `*/2` unrestricted, which turns the union into an
    // intersection-free "Mondays only".
    #[test]
    fn two_restricted_day_fields_are_a_union_on_cloudflare_too() {
        for expression in [
            "0 0 1 9 MON",
            "0 0 */2 * MON",
            "0 0 1,15 * FRI",
            "0 0 L * MON",
            "0 0 15W * 6#3",
        ] {
            agrees(expression);
        }
    }

    #[test]
    fn the_l_w_and_hash_forms_agree_with_cloudflares_parser() {
        for expression in [
            "0 0 L * *",
            "0 0 L-3 * *",
            "0 0 L-30 * *",
            "0 0 LW * *",
            // `L-<n>W` is missing on purpose. saffron computes
            // `day + offset - days_in_month` without a guard, so a debug build
            // of it panics on any day before the offset day and there is no
            // oracle to compare against. A release build wraps instead, which
            // makes that arm of the match unreachable, and that is the answer
            // celld reproduces with an explicit bound. Checked with a release
            // build of saffron over the same twelve years: the two agree.
            "0 0 1W * *",
            "0 0 15W * *",
            "0 0 31W * *",
            "0 0 * * L",
            "0 0 * * 6L",
            "0 0 * * MONL",
            "0 0 * * MON#1",
            "0 0 * * 6#3",
            "0 0 * * FRI#5",
        ] {
            agrees(expression);
        }
    }

    // Refusing has to be the same answer too, or an expression deploys on one
    // platform and not the other.
    #[test]
    fn both_parsers_refuse_the_same_malformed_expressions() {
        for expression in [
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "0 0 32 * *",
            "0 0 0 * *",
            "0 0 * 13 *",
            "0 0 * * 8",
            "0 0 * * 0",
            "0 0 * * ?",
            "0 0 ? * *",
            "*/0 * * * *",
            "0 0 1W,15 * *",
            "0 0 * * MON#6",
            "0 0 * * 3,L",
            "not a cron",
            // A step is bounded by the width of its field, so `*/60` is not a
            // spelling of "every hour".
            "*/60 * * * *",
            "*/100 * * * *",
            "* */24 * * *",
            "0 0 */31 * *",
            "0 0 * */12 *",
            "0 0 * * */7",
            "5/60 * * * *",
            // A `*` inside a list, on either side of the comma.
            "*,5 * * * *",
            "0 0 *,5 * *",
            "0 0 * * *,5",
            // `L-0` is out of range rather than a spelling of `L`.
            "0 0 L-0 * *",
            "0 0 L-0W * *",
            "0 0 L-31 * *",
            // A leading `+` is not a digit.
            "0 0 * * +2",
            "*/+5 * * * *",
            "0 0 * * MON#+3",
            "0 0 L-+3 * *",
        ] {
            assert!(
                cron::parse(expression).is_err(),
                "celld accepted {expression:?}"
            );
            assert!(
                expression.parse::<saffron::Cron>().is_err(),
                "saffron accepted {expression:?}"
            );
        }
    }

    // The one place celld deliberately answers differently. Cloudflare wraps a
    // descending range and takes one value too many doing it — `SAT-SUN`
    // matches Friday there, against the worked example in saffron's own
    // comment. celld refuses the expression rather than ship that or silently
    // correct it, so this test exists to fail the day Cloudflare fixes theirs.
    #[test]
    fn a_descending_range_is_refused_here_and_wrongly_widened_there() {
        for expression in ["0 0 * * SAT-SUN", "0 0 20-5 * *", "0 0 * NOV-FEB *"] {
            assert!(
                cron::parse(expression).is_err(),
                "celld accepted the descending range {expression:?}"
            );
        }
        let theirs = "0 0 * * SAT-SUN".parse::<saffron::Cron>().unwrap();
        let friday = Utc.timestamp_opt(day_of(2020, 1, 3) * 86_400, 0).unwrap();
        assert!(
            theirs.contains(friday),
            "saffron stopped widening a descending range; celld can now wrap one correctly"
        );
    }
}
