//! Unit tests for celld_logic::pressure, ported verbatim from the celld
//! suite: the classifier is the same pure code, so its proof carries over.

#[cfg(test)]
mod tests {
    use celld_logic::pressure::*;

    fn cfg() -> PressureConfig {
        PressureConfig {
            resident_high: Some(100),
            resident_low: 80,
            rss_high_bytes: None,
            cpu_high_x100: None,
        }
    }

    fn load(resident: usize) -> Load {
        Load {
            resident_cells: resident,
            rss_bytes: 0,
            cpu_percent_x100: 0,
        }
    }

    // The latch: shedding starts at the high watermark, persists through the
    // hysteresis band, and releases only at the low watermark — never chatters
    // at the boundary.
    #[test]
    fn shedding_latches_across_the_hysteresis_band() {
        let c = cfg();

        // below high, never shed: admission open, latch off
        let s = c.state(load(90), false);
        assert!(!s.admission_blocked && !s.shedding);

        // cross high: block admission and shed
        let s = c.state(load(100), false);
        assert!(s.admission_blocked && s.shedding);
        assert_eq!(s.trigger, Some("resident_cells"));

        // drift back into the band while shedding: still shedding, but
        // admission reopens (below the ceiling)
        let s = c.state(load(90), true);
        assert!(!s.admission_blocked && s.shedding);

        // reach the low watermark: latch releases
        let s = c.state(load(80), true);
        assert!(!s.admission_blocked && !s.shedding);

        // the same sample with the latch already off stays off — no chatter
        let s = c.state(load(90), false);
        assert!(!s.shedding);
    }

    // A monotone climb then descent visits shed-on exactly once and shed-off
    // exactly once, across a seeded sweep of the band.
    #[test]
    fn latch_is_monotone_over_a_sweep() {
        let c = cfg();
        let mut shedding = false;
        let mut on_edges = 0;
        let mut off_edges = 0;
        let ramp = (70..=110).chain((70..110).rev());
        for r in ramp {
            let next = c.state(load(r), shedding).shedding;
            if next && !shedding {
                on_edges += 1;
            }
            if !next && shedding {
                off_edges += 1;
            }
            shedding = next;
        }
        assert_eq!(on_edges, 1, "shed engaged more than once");
        assert_eq!(off_edges, 1, "shed released more than once");
    }

    // Shedding INSIDE the hysteresis band must still target the low watermark,
    // not a generic percentage. A latched controller that forgot the resource
    // trigger in the band applied a repeated 10% cut with no floor and overshot
    // below the configured low watermark (the "honor pressure low watermark"
    // regression). The reason must persist so `release_target` sheds to `low`.
    #[test]
    fn shedding_in_the_band_targets_the_low_watermark() {
        let c = cfg(); // high 100, low 80
        let s = load(90); // in the band: below high, above low
                          // No instantaneous trigger, but the latch is held by resident_cells...
        assert_eq!(c.trigger(s), None);
        assert_eq!(c.shedding_trigger(s, true), Some("resident_cells"));
        // ...so the shed target is the LOW watermark — reached in one cut.
        assert_eq!(c.release_target(90, "resident_cells"), 80);
        // The lost-trigger path took a 10% cut (→ 81) and, re-applied every
        // tick from the shrinking count, sheds past 80 with no floor.
        assert_eq!(c.release_target(90, "hysteresis"), 81);
        let mut r = 90;
        for _ in 0..8 {
            r = c.release_target(r, "hysteresis");
        }
        assert!(
            r < 80,
            "the floorless percentage cut overshoots the watermark"
        );
    }
}

// Capacity-admission order lives in `State::capacity_waiters` and is pinned
// by `capacity_waiters_are_admitted_in_arrival_order_not_id_order` and
// `capacity_admission_never_reorders_arrivals` in lib.rs — against the real
// queue, not a model of it.

#[cfg(test)]
mod admit_tests {
    use celld_logic::pressure::may_admit;

    #[test]
    fn headroom_admits_and_the_ceiling_refuses() {
        assert!(may_admit(8, 1, Some(10), false));
        assert!(!may_admit(9, 1, Some(10), false));
        assert!(may_admit(usize::MAX, 1, None, false));
    }

    /// Sampled pressure refuses regardless of headroom — that is the whole
    /// point of the latch, and removing it would defeat shedding.
    #[test]
    fn sampled_pressure_refuses_even_with_headroom() {
        assert!(!may_admit(0, 0, Some(10), true));
    }
}
