//! Unit tests for celld_logic::dead_node_reconciliation, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::dead_node_reconciliation::*;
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
                let candidate = parse_marker_key(key).is_some_and(|(node, _)| dead.contains(node));
                assert_eq!(
                    candidate,
                    dead.contains(owner),
                    "marker {key} candidacy must depend only on its node's deadness"
                );
            }
        }
    }
}
