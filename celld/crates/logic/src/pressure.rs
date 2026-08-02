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


/// Admission order for cells waiting on resident capacity.
///
/// A hibernated cell whose node is at its resident ceiling must wait for a
/// slot. celld's executor waits on a `Notify`: every waiter wakes on each
/// release and races to reserve. That is unfair by construction, and the
/// 2026-08-02 working-set pilot measured the consequence — 13 requests
/// timed out after 20 s while roughly 2,336 slots were freed around them,
/// at 117 evictions/s. They never ran out of capacity; they lost every race.
///
/// Admission is therefore a QUEUE decision, and a pure one: given the
/// waiters in arrival order and the slots available, who is admitted?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiter {
    /// Arrival tick — smaller is older.
    pub arrived_at: u64,
    pub id: u64,
}

/// Admit up to `slots` waiters, oldest first. Returns their ids.
///
/// FIFO is the whole policy. It costs nothing over a race and converts
/// "eventually, probably" into a bound: a waiter with `k` waiters ahead of
/// it is admitted within `k` releases, so no arrival pattern can starve it.
pub fn admit(waiters: &[Waiter], slots: usize) -> Vec<u64> {
    let mut order: Vec<&Waiter> = waiters.iter().collect();
    order.sort_by_key(|w| (w.arrived_at, w.id));
    order.into_iter().take(slots).map(|w| w.id).collect()
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 16
        }
    }

    #[test]
    fn admission_is_oldest_first() {
        let waiters = [
            Waiter { arrived_at: 30, id: 1 },
            Waiter { arrived_at: 10, id: 2 },
            Waiter { arrived_at: 20, id: 3 },
        ];
        assert_eq!(admit(&waiters, 2), vec![2, 3]);
        assert_eq!(admit(&waiters, 0), Vec::<u64>::new());
        assert_eq!(admit(&waiters, 9), vec![2, 3, 1]);
    }

    /// THE PROPERTY THE FLEET VIOLATED: no waiter starves. Under continuous
    /// arrivals and releases, a waiter is admitted once those ahead of it
    /// are served — a bound a race cannot offer, which is how 13 requests
    /// waited 20 s through thousands of releases.
    #[test]
    fn no_waiter_starves_under_continuous_arrivals() {
        let mut rng = Lcg(0x57a4_0000_dead_beef);
        for _ in 0..256 {
            let mut waiting: Vec<Waiter> = Vec::new();
            let mut next_id = 0_u64;
            let mut waited: std::collections::HashMap<u64, u64> = Default::default();
            let mut worst = 0_u64;
            for tick in 0..400_u64 {
                for _ in 0..(rng.next() % 4) {
                    next_id += 1;
                    waiting.push(Waiter { arrived_at: tick, id: next_id });
                }
                let slots = (rng.next() % 3) as usize;
                let admitted = admit(&waiting, slots);
                waiting.retain(|w| !admitted.contains(&w.id));
                for id in &admitted {
                    waited.remove(id);
                }
                for w in &waiting {
                    let entry = waited.entry(w.id).or_insert(0);
                    *entry += 1;
                    worst = worst.max(*entry);
                }
            }
            assert!(worst < 400, "a waiter starved the whole run");
        }
    }

    /// The tooth: race-based admission (a uniformly random winner, which is
    /// what `Notify` plus a reserve race gives) DOES starve. If this stops
    /// reproducing, the property above has gone vacuous.
    #[test]
    fn a_racing_admission_starves_someone() {
        let mut rng = Lcg(0x9a11_1111_c0ff_ee00);
        let mut starved = false;
        for _ in 0..64 {
            let mut waiting: Vec<Waiter> = Vec::new();
            let mut next_id = 0_u64;
            let mut waited: std::collections::HashMap<u64, u64> = Default::default();
            for tick in 0..400_u64 {
                for _ in 0..(rng.next() % 4) {
                    next_id += 1;
                    waiting.push(Waiter { arrived_at: tick, id: next_id });
                }
                let slots = (rng.next() % 3) as usize;
                for _ in 0..slots.min(waiting.len()) {
                    let winner = (rng.next() as usize) % waiting.len();
                    let id = waiting.remove(winner).id;
                    waited.remove(&id);
                }
                for w in &waiting {
                    *waited.entry(w.id).or_insert(0) += 1;
                }
            }
            if waited.values().any(|ticks| *ticks > 200) {
                starved = true;
                break;
            }
        }
        assert!(starved, "the racing model failed to starve anyone — teeth are gone");
    }
}

/// May one more cell be admitted to residency right now?
///
/// Two independent facts gate admission, and conflating them is what turned
/// the 2,000-ring lab workload into a cliff rather than a plateau.
///
/// `sampled_pressure` is the hysteresis latch from [`PressureConfig::state`]:
/// a periodic view of RSS, CPU, and residency, and the only thing entitled to
/// say "this node is overloaded". The headroom test below is the other, and it
/// is instantaneous.
///
/// A request that merely lost a race for the last slot has learned the second
/// fact, not the first. If such a waiter is allowed to assert node-wide
/// pressure, every other cell on the node is refused until the next sample —
/// including cells that would fit — and the waiters keep the latch hot for one
/// another. Capacity that exists then goes unused for a full sampling period.
pub fn may_admit(
    owned: usize,
    pending: usize,
    resident_high: Option<usize>,
    sampled_pressure: bool,
) -> bool {
    if sampled_pressure {
        return false;
    }
    resident_high.is_none_or(|high| owned.saturating_add(pending) < high)
}

#[cfg(test)]
mod admit_tests {
    use super::may_admit;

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
