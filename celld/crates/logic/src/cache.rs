//! Local hibernation-cache eviction, sans-IO.
//!
//! Idle hibernation preserves each cell's SQLite file so a same-node wake is
//! a rename instead of a remote restore — measured 2026-08-02 at 46 serial
//! storage round trips saved per wake. The cost is that a node accumulates
//! one file per cell it has ever hosted, which is unbounded while the
//! durable population is unbounded.
//!
//! The bound can be crude because the cache is PURE OPTIMIZATION: every
//! entry is a copy of state the bucket already holds, so deleting any entry
//! is always correct and costs only a future restore. That makes
//! least-recently-used the whole policy — no fencing, no durability, no
//! ordering constraint to respect.

/// One cached file, as the executor observed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheEntry {
    /// Monotonic-ish recency; larger is more recently used. The executor
    /// supplies mtime, which a rename-in refreshes.
    pub last_used_ms: i64,
    pub bytes: u64,
}

/// Which entries to delete so the cache fits `max_bytes`, oldest first.
/// Returns indices into `entries`. An empty result means the cache already
/// fits — the common case, and it must never do I/O-worthy work then.
pub fn plan_eviction(entries: &[CacheEntry], max_bytes: u64) -> Vec<usize> {
    let total: u64 = entries.iter().map(|entry| entry.bytes).sum();
    if total <= max_bytes {
        return Vec::new();
    }
    // Most recently used first; evict from the tail until it fits.
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((entries[i].last_used_ms, i)));
    let mut kept = 0_u64;
    let mut evict = Vec::new();
    for i in order {
        let next = kept.saturating_add(entries[i].bytes);
        if next <= max_bytes {
            kept = next;
        } else {
            evict.push(i);
        }
    }
    evict.sort_unstable();
    evict
}

#[cfg(test)]
mod tests {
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

    fn total(entries: &[CacheEntry], evicted: &[usize]) -> u64 {
        entries
            .iter()
            .enumerate()
            .filter(|(i, _)| !evicted.contains(i))
            .map(|(_, entry)| entry.bytes)
            .sum()
    }

    #[test]
    fn a_cache_that_fits_is_left_alone() {
        let entries = [
            CacheEntry { last_used_ms: 1, bytes: 10 },
            CacheEntry { last_used_ms: 2, bytes: 20 },
        ];
        assert!(plan_eviction(&entries, 30).is_empty());
        assert!(plan_eviction(&entries, u64::MAX).is_empty());
        assert!(plan_eviction(&[], 0).is_empty());
    }

    #[test]
    fn eviction_takes_the_least_recently_used_first() {
        let entries = [
            CacheEntry { last_used_ms: 10, bytes: 100 }, // oldest
            CacheEntry { last_used_ms: 30, bytes: 100 },
            CacheEntry { last_used_ms: 20, bytes: 100 },
        ];
        // room for two: the oldest (index 0) goes.
        assert_eq!(plan_eviction(&entries, 200), vec![0]);
        // room for one: only the newest (index 1) survives.
        assert_eq!(plan_eviction(&entries, 100), vec![0, 2]);
    }

    // The properties that matter, over seeded random caches: the plan always
    // brings the cache within budget, never evicts when it already fits, and
    // never keeps an older entry while evicting a newer one.
    #[test]
    fn eviction_is_sufficient_minimal_and_ordered() {
        let mut rng = Lcg(0xca6e_0001_5eed_beef);
        for _ in 0..512 {
            let n = (rng.next() % 24) as usize;
            let entries: Vec<CacheEntry> = (0..n)
                .map(|_| CacheEntry {
                    last_used_ms: (rng.next() % 1_000) as i64,
                    bytes: 1 + rng.next() % 500,
                })
                .collect();
            let sum: u64 = entries.iter().map(|e| e.bytes).sum();
            let budget = rng.next() % (sum + 10);
            let evicted = plan_eviction(&entries, budget);

            // Sufficient: what remains fits.
            assert!(
                total(&entries, &evicted) <= budget,
                "eviction left {} bytes over a {budget} budget",
                total(&entries, &evicted)
            );
            // Never gratuitous: a cache that already fits is untouched.
            if sum <= budget {
                assert!(evicted.is_empty());
            }
            // Ordered: nothing evicted is newer than something kept, except
            // where a large newer entry could not fit at all.
            for &e in &evicted {
                for kept in (0..entries.len()).filter(|i| !evicted.contains(i)) {
                    if entries[e].last_used_ms > entries[kept].last_used_ms {
                        assert!(
                            entries[e].bytes > budget
                                || entries[e].bytes > entries[kept].bytes,
                            "evicted a newer, smaller entry while keeping an older one"
                        );
                    }
                }
            }
        }
    }

    // A single entry larger than the whole budget is evicted rather than
    // pinning the cache permanently over its limit.
    #[test]
    fn an_oversized_entry_does_not_pin_the_cache() {
        let entries = [CacheEntry { last_used_ms: 99, bytes: 5_000 }];
        assert_eq!(plan_eviction(&entries, 100), vec![0]);
    }
}
