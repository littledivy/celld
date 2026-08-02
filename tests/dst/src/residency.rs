// Residency eviction under a working set larger than capacity.
//
// The 2026-08-02 lab sweep found a knee where there should have been a slope.
// Ring traversals touch cells cyclically, and against a fleet ceiling of
// 10,000 resident cells:
//
//     1.00x  692 rps      1 failure
//     1.05x  565 rps    297 failures
//     1.10x  108 rps    336 failures
//     1.20x   12.8 rps  475 failures
//     2.00x   12.9 rps  419 failures
//
// Five percent over capacity costs five times the throughput, and 1.2x is
// already indistinguishable from 2x — the signature of a fixed-cost stall
// loop rather than of proportionally more work.
//
// Strict LRU explains it. Under a cyclic scan the least recently used cell is
// exactly the one about to be needed, so every eviction is precisely wrong and
// the hit rate falls off a cliff instead of tracking the overshoot. celld
// evicted that way: the sweep sorted by idle time descending (`lib.rs:5056`).
//
// This sim measures rather than assumes. It runs the shipping
// `celld_logic::evict::choose_victim` at several sample widths across a cyclic
// scan and a skewed workload, because the fix must not buy scan resistance by
// throwing away the recency preference that skewed workloads depend on.
//
// Invariants:
//   INV-SCAN-DOES-NOT-COLLAPSE  under a cyclic scan a few percent over
//     capacity, the miss rate stays far below the near-total miss that strict
//     LRU suffers. Note that no policy here *tracks* the overshoot — even
//     uniform random misses 16.5% at 1.05x — so the bound separates
//     "degrades" from "collapses", which is the distinction that matters;
//   INV-SKEW-KEEPS-RECENCY     under a skewed workload the policy still keeps
//     the hot set resident.
//
// Tooth: `sample = usize::MAX` is strict LRU, the shipped pre-fix behaviour,
// and it fails INV-SCAN-DOES-NOT-COLLAPSE.

use celld_logic::evict::choose_victim;
use std::collections::BTreeSet;

/// Sample width the engine uses, chosen by measuring rather than by taste.
/// Across a 1.05x scan and a skewed workload, miss rates run:
///
/// ```text
/// K=1  scan 0.165  skew 0.172      K=8   scan 0.413  skew 0.109
/// K=3  scan 0.246  skew 0.123      LRU   scan ~1.00  skew 0.106
/// ```
///
/// Three keeps skew within about two points of the achievable floor while
/// cutting scan misses roughly fourfold against strict LRU. One is the most
/// scan-resistant and the worst at recency; wide samples converge back onto
/// LRU and its cliff.
pub const SAMPLE: usize = 3;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Run `accesses` against a cache of `capacity` cells and return the miss rate.
/// `next_key` produces the access stream, so one harness serves both shapes.
fn miss_rate(
    capacity: usize,
    accesses: usize,
    sample: usize,
    seed: u64,
    mut next_key: impl FnMut(usize) -> usize,
) -> f64 {
    let mut rng = Rng(seed | 1);
    // Residency, and per-cell last-use tick. `idle` is derived so the policy
    // sees exactly what the engine's sweep would compute.
    let mut resident: BTreeSet<usize> = BTreeSet::new();
    let mut last_used: Vec<u64> = vec![0; 1 << 16];
    let mut misses = 0_u64;

    for tick in 0..accesses {
        let key = next_key(tick) % last_used.len();
        if resident.contains(&key) {
            last_used[key] = tick as u64;
            continue;
        }
        misses += 1;
        if resident.len() >= capacity {
            let candidates: Vec<usize> = resident.iter().copied().collect();
            let idle: Vec<u64> = (0..last_used.len())
                .map(|k| tick as u64 - last_used[k].min(tick as u64))
                .collect();
            if let Some(victim) =
                choose_victim(&idle, &candidates, sample, rng.next())
            {
                resident.remove(&victim);
            }
        }
        resident.insert(key);
        last_used[key] = tick as u64;
    }
    misses as f64 / accesses as f64
}

/// A cyclic scan over `working_set` cells — the ring workload's shape.
fn scan_miss_rate(capacity: usize, working_set: usize, sample: usize) -> f64 {
    miss_rate(capacity, working_set * 12, sample, 7, |tick| tick % working_set)
}

/// A skewed workload: most accesses land in a hot set that fits easily.
fn skew_miss_rate(capacity: usize, sample: usize) -> f64 {
    let hot = capacity / 2;
    let cold = capacity * 8;
    let mut rng = Rng(0xC0FF_EE12);
    miss_rate(capacity, 40_000, sample, 11, move |_| {
        if rng.next() % 100 < 90 {
            (rng.next() % hot as u64) as usize
        } else {
            hot + (rng.next() % cold as u64) as usize
        }
    })
}

#[cfg(test)]
mod tests {
    use super::SAMPLE;
    use super::scan_miss_rate;
    use super::skew_miss_rate;

    const CAPACITY: usize = 1_000;

    /// INV-SCAN-DOES-NOT-COLLAPSE. A small overshoot must cost a
    /// proportionate-ish miss rate rather than near-total misses. The bounds
    /// sit above the measured K=3 values with headroom, because this test
    /// exists to separate "degrades" from "collapses" and must not become a
    /// tripwire on scheduling noise.
    #[test]
    fn a_small_overshoot_costs_a_small_miss_rate() {
        for (working_set, bound) in
            [(1_050_usize, 0.32_f64), (1_100, 0.48), (1_200, 0.68)]
        {
            let miss = scan_miss_rate(CAPACITY, working_set, SAMPLE);
            assert!(
                miss < bound,
                "scan over {working_set} against {CAPACITY} missed {miss:.3}, \
                 expected under {bound}"
            );
        }
    }

    /// TOOTH. Strict LRU — sampling every candidate — is the pre-fix engine,
    /// and a cyclic scan defeats it completely.
    #[test]
    fn strict_lru_collapses_on_a_scan() {
        let miss = scan_miss_rate(CAPACITY, 1_050, usize::MAX);
        assert!(
            miss > 0.95,
            "strict LRU should miss nearly every scan access, got {miss:.3}"
        );
    }

    /// INV-SKEW-KEEPS-RECENCY. Scan resistance must not be bought by
    /// forgetting the hot set: 90% of accesses hit a half-capacity working
    /// set, so the miss rate must stay near the 10% cold tail.
    #[test]
    fn a_skewed_workload_keeps_its_hot_set() {
        let miss = skew_miss_rate(CAPACITY, SAMPLE);
        assert!(
            miss < 0.20,
            "skewed workload missed {miss:.3}, hot set is not being retained"
        );
    }

    /// Uniform random eviction survives the scan but gives up recency, which
    /// is why the engine samples instead of picking blindly.
    #[test]
    fn sampling_beats_random_on_skew() {
        assert!(skew_miss_rate(CAPACITY, SAMPLE) < skew_miss_rate(CAPACITY, 1));
    }
}
