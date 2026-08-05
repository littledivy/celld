//! Unit tests for celld_logic::pressure. The classifier now answers only the
//! resource question (RSS/CPU); residency is a hard cap enforced at admission,
//! not a pressure watermark, so it is not exercised here.

#[cfg(test)]
mod tests {
    use celld_logic::pressure::*;

    /// An RSS ceiling of 100 bytes (low watermark is 80% = 80).
    fn cfg() -> PressureConfig {
        PressureConfig {
            rss_high_bytes: Some(100),
            cpu_high_x100: None,
        }
    }

    fn load(rss: u64) -> Load {
        Load {
            resident_cells: 0,
            rss_bytes: rss,
            cpu_percent_x100: 0,
        }
    }

    // The latch: shedding starts at the high watermark, persists through the
    // hysteresis band, and releases only at the low watermark — never chatters
    // at the boundary.
    #[test]
    fn shedding_latches_across_the_hysteresis_band() {
        let c = cfg();

        // below high, never shed
        assert!(!c.state(load(90), false).shedding);

        // cross high: shed
        let s = c.state(load(100), false);
        assert!(s.shedding);
        assert_eq!(s.trigger, Some("rss"));

        // drift back into the band while shedding: still latched
        assert!(c.state(load(90), true).shedding);

        // reach the low watermark (80% of 100): latch releases
        assert!(!c.state(load(80), true).shedding);

        // the same in-band sample with the latch already off stays off
        assert!(!c.state(load(90), false).shedding);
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

    // A resource trigger sizes its walk down as a proportion of what is
    // resident now — the effect on RSS is not visible until the next sample, so
    // it takes a fixed cut and re-measures rather than aiming at a cell count
    // that means nothing to memory pressure.
    #[test]
    fn release_target_is_a_proportional_cut_with_a_floor() {
        let c = cfg();
        assert_eq!(c.release_target(100), 90);
        assert_eq!(c.release_target(90), 81);
        // The floor keeps a small node making progress rather than stalling.
        assert_eq!(c.release_target(5), 4);
        assert_eq!(c.release_target(1), 0);
    }
}
