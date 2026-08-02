//! `PressureConfig::state` reified sans-IO: load shedding is a pure classifier
//! of a resource sample plus prior shedding state (the hysteresis latch). No
//! I/O, no clock — the env read that builds the config stays at the edge
//! (`main.rs`). This is the degenerate case of the pattern: a pure decision
//! with no ports and no effects, included to prove the seam is uniform. It is
//! the extraction target for `main.rs`'s private `PressureConfig`.

/// Watermarks and ceilings. Built once from the environment by the caller;
/// the core never reads the environment itself.
#[derive(Clone, Copy)]
pub struct PressureConfig {
    pub resident_high: Option<usize>,
    pub resident_low: usize,
    pub rss_high_bytes: Option<u64>,
    pub cpu_high_x100: Option<u64>,
}

/// A resource sample — the only input the classifier reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    pub resident_cells: usize,
    pub rss_bytes: u64,
    pub cpu_percent_x100: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PressureState {
    pub admission_blocked: bool,
    pub shedding: bool,
    pub trigger: Option<&'static str>,
}

impl PressureConfig {
    /// The first ceiling the sample crosses, or `None`.
    pub fn trigger(self, s: Load) -> Option<&'static str> {
        if self.resident_high.is_some_and(|h| s.resident_cells >= h) {
            return Some("resident_cells");
        }
        if self.rss_high_bytes.is_some_and(|h| s.rss_bytes >= h) {
            return Some("rss");
        }
        if self.cpu_high_x100.is_some_and(|h| s.cpu_percent_x100 >= h) {
            return Some("cpu");
        }
        None
    }

    /// Back under every low watermark (80% of each high) — the latch release.
    pub fn relieved(self, s: Load) -> bool {
        let resident_ok =
            self.resident_high.is_none_or(|_| s.resident_cells <= self.resident_low);
        let rss_ok = self
            .rss_high_bytes
            .is_none_or(|h| s.rss_bytes <= h.saturating_mul(4) / 5);
        let cpu_ok = self
            .cpu_high_x100
            .is_none_or(|h| s.cpu_percent_x100 <= h.saturating_mul(4) / 5);
        resident_ok && rss_ok && cpu_ok
    }

    /// How far to shed down to for a given trigger.
    pub fn release_target(self, resident_cells: usize, reason: &str) -> usize {
        if reason == "resident_cells" {
            self.resident_low
        } else {
            resident_cells.saturating_sub((resident_cells / 10).max(1))
        }
    }

    /// The resource whose low watermark still holds the shedding latch. An
    /// instantaneous trigger wins; inside a hysteresis band, preserve the
    /// resource-specific reason until every configured low watermark clears.
    pub fn shedding_trigger(
        self,
        s: Load,
        was_shedding: bool,
    ) -> Option<&'static str> {
        if let Some(trigger) = self.trigger(s) {
            return Some(trigger);
        }
        if !was_shedding || self.relieved(s) {
            return None;
        }
        if self.resident_high.is_some() && s.resident_cells > self.resident_low {
            return Some("resident_cells");
        }
        if self
            .rss_high_bytes
            .is_some_and(|h| s.rss_bytes > h.saturating_mul(4) / 5)
        {
            return Some("rss");
        }
        if self
            .cpu_high_x100
            .is_some_and(|h| s.cpu_percent_x100 > h.saturating_mul(4) / 5)
        {
            return Some("cpu");
        }
        None
    }

    /// The transition: `was_shedding` is the only carried state — the latch
    /// that keeps shedding between the high crossing and the low release.
    pub fn state(self, s: Load, was_shedding: bool) -> PressureState {
        let trigger = self.trigger(s);
        let admission_blocked = trigger.is_some();
        let shedding = self.shedding_trigger(s, was_shedding).is_some();
        PressureState { admission_blocked, shedding, trigger }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> PressureConfig {
        PressureConfig {
            resident_high: Some(100),
            resident_low: 80,
            rss_high_bytes: None,
            cpu_high_x100: None,
        }
    }

    fn load(resident: usize) -> Load {
        Load { resident_cells: resident, rss_bytes: 0, cpu_percent_x100: 0 }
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
        assert!(r < 80, "the floorless percentage cut overshoots the watermark");
    }
}
