//! Unit tests for celld_logic::drain, kept private — celld/ ships verbatim.
//!
//! The fleet drain token is advisory, so these tests pin the policy's exact
//! boundaries: who may claim, what counts as a settled fleet, and the
//! liveness edge at `expires_ms == now_ms`. The engine's bounded waits,
//! events, and CAS mechanics are black-box coverage in `tests/runtime/`.

#[cfg(test)]
mod tests {
    use celld_logic::drain::*;

    fn token(node: &str, expires_ms: u64) -> DrainToken {
        DrainToken {
            node: node.to_string(),
            expires_ms,
        }
    }

    #[test]
    fn an_absent_token_is_claimable_and_settled() {
        assert!(may_claim(None, "n1", 1_000));
        assert!(fleet_settled(None, "n1", 1_000));
        assert!(!held_by_another(None, "n1", 1_000));
    }

    #[test]
    fn a_live_foreign_token_blocks_claim_and_settled() {
        let held = token("donor", 2_000);
        assert!(held_by_another(Some(&held), "n1", 1_000));
        assert!(!may_claim(Some(&held), "n1", 1_000));
        assert!(!fleet_settled(Some(&held), "n1", 1_000));
    }

    #[test]
    fn an_expired_foreign_token_is_claimable_and_settled() {
        let stale = token("donor", 1_000);
        assert!(may_claim(Some(&stale), "n1", 2_000));
        assert!(fleet_settled(Some(&stale), "n1", 2_000));
    }

    // Liveness matches the node-lease rule: live while `expires_ms > now_ms`,
    // so the exact boundary instant is already expired.
    #[test]
    fn a_token_expiring_exactly_now_is_expired() {
        let boundary = token("donor", 1_000);
        assert!(!held_by_another(Some(&boundary), "n1", 1_000));
        assert!(may_claim(Some(&boundary), "n1", 1_000));
        assert!(fleet_settled(Some(&boundary), "n1", 1_000));
    }

    // A restarted logical node resumes its own earlier claim, and its own
    // crash residue never holds its replacement's readiness.
    #[test]
    fn a_nodes_own_token_never_blocks_it() {
        let own = token("n1", u64::MAX);
        assert!(may_claim(Some(&own), "n1", 1_000));
        assert!(fleet_settled(Some(&own), "n1", 1_000));
        assert!(!held_by_another(Some(&own), "n1", 1_000));
    }

    #[test]
    fn a_released_token_is_written_expired_not_deleted() {
        // The release writes `expires_ms: 0`, which every reader must treat
        // as absent. This pins that convention.
        let released = token("donor", 0);
        assert!(may_claim(Some(&released), "n1", 0));
        assert!(fleet_settled(Some(&released), "n1", 0));
    }
}
