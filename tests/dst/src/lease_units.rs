//! Unit tests for celld_logic::lease, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::lease::*;

    fn tick() -> LeaseTick {
        LeaseTick {
            lease_held: true,
            active_cells: 1,
            idle_long_enough: false,
            elapsed_since_ok_ms: 0,
            elapsed_since_renew_ms: 0,
            ttl_ms: 3_000,
            lazy: false,
        }
    }

    #[test]
    fn no_lease_is_inert() {
        let t = LeaseTick {
            lease_held: false,
            ..tick()
        };
        assert_eq!(decide(&t), LeaseAction::NoLease);
    }

    #[test]
    fn holds_until_a_third_of_ttl_then_renews() {
        let mut t = tick();
        t.elapsed_since_renew_ms = 999; // < ttl/3 = 1000
        assert_eq!(decide(&t), LeaseAction::Hold);
        t.elapsed_since_renew_ms = 1_000;
        assert_eq!(decide(&t), LeaseAction::Renew);
    }

    #[test]
    fn fences_past_ttl_when_cells_depend_on_it() {
        let mut t = tick();
        t.elapsed_since_ok_ms = 3_001;
        assert_eq!(decide(&t), LeaseAction::Fence); // active_cells > 0
        t.active_cells = 0;
        assert_eq!(decide(&t), LeaseAction::Fence); // still non-lazy
        t.lazy = true;
        assert_eq!(decide(&t), LeaseAction::Release); // lazy + nothing to protect
    }

    #[test]
    fn lazy_idle_node_releases_before_any_renew() {
        let t = LeaseTick {
            lazy: true,
            active_cells: 0,
            idle_long_enough: true,
            elapsed_since_renew_ms: 10_000, // would renew, but release wins
            ..tick()
        };
        assert_eq!(decide(&t), LeaseAction::Release);
    }

    // The fence is monotonic by construction: it reads only elapsed_since_ok_ms,
    // so no wall-clock value can appear here to suppress it.
    #[test]
    fn renew_rejection_mirrors_the_fence_choice() {
        assert_eq!(on_renew_rejected(1, true), LeaseAction::Fence);
        assert_eq!(on_renew_rejected(0, false), LeaseAction::Fence);
        assert_eq!(on_renew_rejected(0, true), LeaseAction::Release);
    }

    fn rec(expires_ms: u64, node: &str) -> NodeRecord<'_> {
        NodeRecord {
            expires_ms,
            node,
            ownership_index_generation: "g7",
        }
    }

    #[test]
    fn a_future_lease_is_live() {
        assert!(lease_live(1_001, 1_000));
        assert!(!lease_live(1_000, 1_000)); // strict: expiry is not the future
        assert_eq!(
            node_liveness(Some(rec(1_001, "n1")), "n1", 1_000),
            NodeLiveness::Live
        );
    }

    #[test]
    fn a_lapsed_node_is_dead_with_its_own_generation() {
        assert_eq!(
            node_liveness(Some(rec(500, "n1")), "n1", 1_000),
            NodeLiveness::Dead {
                ownership_index_generation: "g7".into()
            },
        );
    }

    // A record whose node id differs from the key (a reused session) does not
    // lend its generation — the dead cells must be re-indexed fresh.
    #[test]
    fn a_reused_session_yields_no_generation() {
        assert_eq!(
            node_liveness(Some(rec(500, "other")), "n1", 1_000),
            NodeLiveness::Dead {
                ownership_index_generation: String::new()
            },
        );
    }

    #[test]
    fn an_absent_record_is_dead() {
        assert_eq!(
            node_liveness(None, "n1", 1_000),
            NodeLiveness::Dead {
                ownership_index_generation: String::new()
            },
        );
    }
}

#[cfg(test)]
mod fence_budget_tests {
    use celld_logic::lease::*;

    fn celld_production() -> FenceBudget {
        // Mirrors `s3()` in celld and CELLD_TTL_MS's lab value.
        FenceBudget {
            attempt_timeout_ms: 15_000,
            operation_timeout_ms: 30_000,
            ttl_ms: 10_000,
            fence_is_independent: true,
        }
    }

    // celld's shipped configuration fences in time — but ONLY because the
    // watchdog is independent. Its timeouts alone are longer than the TTL,
    // which is exactly the trap the lab fell into.
    #[test]
    fn shipped_configuration_fences_in_time_via_independence() {
        let production = celld_production();
        assert!(fence_is_timely(&production));
        let coupled = FenceBudget {
            fence_is_independent: false,
            ..production
        };
        assert!(
            !fence_is_timely(&coupled),
            "celld's timeouts exceed its TTL, so a coupled fence would be late \
             — this is the 2026-08-01 partition, and the watchdog is what \
             makes the configuration sound"
        );
    }

    // The pre-2026-08-01 world: no timeouts at all (an unbounded call) and a
    // fence that waits for the call. Unboundedly late.
    #[test]
    fn unbounded_storage_with_a_coupled_fence_is_never_timely() {
        assert!(!fence_is_timely(&FenceBudget {
            attempt_timeout_ms: u64::MAX,
            operation_timeout_ms: u64::MAX,
            ttl_ms: 10_000,
            fence_is_independent: false,
        }));
    }

    // A coupled fence is only sound when every storage call finishes inside
    // the TTL with room to spare.
    #[test]
    fn coupled_fences_need_timeouts_inside_the_ttl() {
        let tight = FenceBudget {
            attempt_timeout_ms: 1_000,
            operation_timeout_ms: 3_000,
            ttl_ms: 10_000,
            fence_is_independent: false,
        };
        assert!(fence_is_timely(&tight));
        assert!(!fence_is_timely(&FenceBudget {
            operation_timeout_ms: 10_000,
            ..tight
        }));
    }
}
