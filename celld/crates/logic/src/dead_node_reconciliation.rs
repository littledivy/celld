//! Retry policy for incomplete dead-node reconciliation passes.
//!
//! Reconciliation may fail because storage is transiently unavailable or
//! because a historical cell is incompatible with the current deployment.
//! Neither case may turn the elected waker into a tight restore loop. The
//! async executor owns timers and deployment-change wakeups; this module owns
//! only the pure, saturating backoff decision.

const MAX_BACKOFF_SHIFT: u32 = 6;

/// Delay after `failure_count` consecutive incomplete reconciliation passes.
///
/// Counts start at one: the first failure waits one ordinary waker tick, then
/// delays double through 64 ticks. A successful pass removes the caller's
/// retry state.
pub fn retry_delay_ms(tick_ms: u64, failure_count: u32) -> u64 {
    let shift = failure_count.saturating_sub(1).min(MAX_BACKOFF_SHIFT);
    tick_ms.saturating_mul(1_u64 << shift)
}

/// Parse one `node-cells/<node>/<generation>/<cell>` marker key into its GC
/// identity: the owning node and the indexed cell. The generation component
/// is deliberately discarded — ANY generation under a dead node's prefix is
/// debris. Matching only the node record's current generation permanently
/// strands every superseded generation's markers: a same-ID restart rolls
/// the record, and the old markers become unreachable garbage while the
/// record itself is retired.
pub fn parse_marker_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("node-cells/")?;
    let mut parts = rest.splitn(3, '/');
    let (node, generation, cell) = (parts.next()?, parts.next()?, parts.next()?);
    if node.is_empty() || generation.is_empty() || cell.is_empty() {
        return None;
    }
    Some((node, cell))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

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
    fn marker_keys_parse_to_node_and_cell() {
        assert_eq!(
            parse_marker_key("node-cells/node_a/gen-1/Agent:cell/with/slashes"),
            Some(("node_a", "Agent:cell/with/slashes"))
        );
        assert_eq!(parse_marker_key("node-cells/node_a/gen-1/"), None);
        assert_eq!(parse_marker_key("node-cells/node_a/gen-1"), None);
        assert_eq!(parse_marker_key("cells/x/own.json"), None);
    }

    // The stranded-generation property: for ANY marker corpus written across
    // any history of process generations, every marker under a dead node's
    // prefix is a GC candidate — the record's current generation is
    // irrelevant. The pre-fix matcher (candidacy conditioned on one
    // generation per node) leaks every superseded generation's markers.
    #[test]
    fn every_dead_nodes_marker_is_a_gc_candidate_across_generations() {
        let mut rng = Lcg(0xdead_0000_6c0a_75ee);
        for _ in 0..256 {
            let node_count = 2 + (rng.next() % 4) as usize;
            let dead: BTreeSet<String> = (0..node_count)
                .filter(|_| rng.next().is_multiple_of(2))
                .map(|n| format!("node-{n}"))
                .collect();
            let mut keys = Vec::new();
            for n in 0..node_count {
                // several generations per node — restart history
                for g in 0..1 + (rng.next() % 5) {
                    for c in 0..1 + (rng.next() % 4) {
                        keys.push((
                            format!("node-cells/node-{n}/gen-{g}/Cell:{c}"),
                            format!("node-{n}"),
                        ));
                    }
                }
            }
            for (key, owner) in &keys {
                let candidate = parse_marker_key(key)
                    .is_some_and(|(node, _)| dead.contains(node));
                assert_eq!(
                    candidate,
                    dead.contains(owner),
                    "marker {key} candidacy must depend only on its node's deadness"
                );
            }
        }
    }
}
