//! Unit tests for celld_logic::evict, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::evict::*;
    use celld_logic::Ms;

    const NOW: Ms = 100_000;
    const RESIDENT: Ms = 30_000;

    #[test]
    fn no_alarm_never_pins() {
        assert_eq!(alarm_pin(-1, NOW, RESIDENT, false), AlarmPin::Lift);
    }

    #[test]
    fn an_imminent_alarm_holds_even_when_covered() {
        // due in 10s, under the 30s break-even — evicting would just re-wake it.
        let due = NOW + 10_000;
        assert_eq!(alarm_pin(due, NOW, RESIDENT, true), AlarmPin::Hold);
    }

    // The load-bearing case: a far alarm with NO durable wake entry must hold.
    // Lifting here would strand the alarm — the fail-closed boundary.
    #[test]
    fn a_far_alarm_without_coverage_fails_closed() {
        let due = NOW + 60_000;
        assert_eq!(alarm_pin(due, NOW, RESIDENT, false), AlarmPin::Hold);
    }

    #[test]
    fn a_far_covered_alarm_may_hibernate() {
        let due = NOW + 60_000;
        assert_eq!(alarm_pin(due, NOW, RESIDENT, true), AlarmPin::Lift);
    }

    // The break-even is strict: an alarm exactly at the window still holds, so
    // the eviction only pays off when it strictly beats the re-wake cost.
    #[test]
    fn the_break_even_boundary_holds() {
        let due = NOW + RESIDENT;
        assert_eq!(alarm_pin(due, NOW, RESIDENT, true), AlarmPin::Hold);
    }

    #[test]
    fn a_recently_touched_cell_is_kept() {
        assert_eq!(idle(false, 10, 60), Verdict::Keep);
    }

    #[test]
    fn an_idle_cell_past_the_threshold_is_evicted() {
        assert_eq!(idle(false, 60, 60), Verdict::Evict); // boundary is inclusive
        assert_eq!(idle(false, 120, 60), Verdict::Evict);
    }

    // Pressure ignores recency: a just-touched cell is still shed.
    #[test]
    fn pressure_evicts_regardless_of_recency() {
        assert_eq!(idle(true, 0, 60), Verdict::Evict);
    }

    #[test]
    fn a_replicated_current_epoch_is_hibernatable() {
        assert_eq!(replica_gate(5, 5, true), ReplicaGate::Durable);
    }

    #[test]
    fn an_unreplicated_epoch_holds() {
        assert_eq!(replica_gate(5, 5, false), ReplicaGate::Unreplicated);
    }

    // A moved epoch is stale regardless of the (now irrelevant) replica bit —
    // the check described a different lineage.
    #[test]
    fn a_moved_epoch_is_stale_first() {
        assert_eq!(replica_gate(6, 5, true), ReplicaGate::StaleCheck);
        assert_eq!(replica_gate(6, 5, false), ReplicaGate::StaleCheck);
    }

    #[test]
    fn budget_nominates_a_reserve_beyond_the_real_cut() {
        let mut b = PressureBudget::new(100, 80, 3); // cut 20, reserve 3
        let mut nominated = 0;
        while b.may_nominate() {
            b.nominate();
            nominated += 1;
        }
        assert_eq!(nominated, 23);
        let mut evicted = 0;
        while b.may_evict() {
            b.commit();
            evicted += 1;
        }
        assert_eq!(evicted, 20);
    }

    // A nominated candidate that turns out unevictable spends the reserve but
    // NOT the real cut, so the full cut still reaches the target.
    #[test]
    fn only_committed_evictions_spend_the_real_cut() {
        let mut b = PressureBudget::new(10, 7, 2); // cut 3
        b.nominate();
        b.nominate(); // two candidates considered, both (say) pinned: no commit
        let mut committed = 0;
        while b.may_evict() {
            b.commit();
            committed += 1;
        }
        assert_eq!(committed, 3, "the cut still reaches the target");
    }

    #[test]
    fn post_close_aborts_on_a_reactivated_or_raced_alarm() {
        // pressure eviction ignores recency; ordinary eviction needs idle.
        assert_eq!(decide_post_close(0, 60, true, true), PostClose::Evict);
        assert_eq!(decide_post_close(100, 60, false, true), PostClose::Evict);
        // became active during the I/O window → abort (ordinary only).
        assert_eq!(decide_post_close(5, 60, false, true), PostClose::Abort);
        // alarm changed since the coverage check → abort even if idle/pressured.
        assert_eq!(decide_post_close(100, 60, true, false), PostClose::Abort);
    }

    /// A cell holding hibernatable sockets may be evicted, because hibernation
    /// keeps the transport — but only while ownership stays on this node. A
    /// lazy lease or a release-policy pressure handoff moves ownership, and a
    /// live host transport cannot move with it: the socket would be left
    /// attached to a node that no longer owns the cell, and every message on
    /// it is then a message the owner never sees.
    ///
    /// This is the guard that makes `run_ws_message`'s non-owner branch
    /// unreachable, and nothing covered it — every other case here sets
    /// `websocket_count: 0`.
    #[test]
    fn a_hibernatable_socket_blocks_only_a_handoff() {
        let cell = |sockets| CellState {
            scope: "socketed".into(),
            idle_s: 100,
            has_regular_websocket: false,
            websocket_count: sockets,
            epoch: 1,
        };
        let nominated = |sockets, lazy_leases, pressure_release| {
            let mut budget = Some(PressureBudget::new(10, 0, 4));
            let plan = plan_candidates(
                &[cell(sockets)],
                60,
                lazy_leases,
                pressure_release,
                &mut budget,
            );
            plan.pressure_candidates.contains("socketed")
        };

        // Sticky pressure keeps ownership here, so hibernating is safe.
        assert!(nominated(2, false, false));
        // A release-policy handoff would move ownership out from under the
        // socket. Skip it.
        assert!(!nominated(2, false, true));
        // A lazy lease migrates ownership the same way.
        assert!(!nominated(2, true, false));
        // Both gates are about the sockets: with none attached, either policy
        // may evict. Without this the assertions above would also hold for a
        // planner that simply never nominates under handoff.
        assert!(nominated(0, false, true));
        assert!(nominated(0, true, false));
    }

    #[test]
    fn plan_candidates_respects_idle_pressure_and_websocket_gates() {
        let cell = |scope: &str, idle_s, ws| CellState {
            scope: scope.into(),
            idle_s,
            has_regular_websocket: ws,
            websocket_count: 0,
            epoch: 1,
        };
        let cells = [
            cell("old", 100, false),
            cell("young", 1, false),
            cell("ws", 100, true),
        ];
        // No pressure: only the idle-past-threshold, non-websocket cell.
        let mut off = None;
        let plan = plan_candidates(&cells, 60, false, false, &mut off);
        assert!(plan.pressure_candidates.is_empty());
        let scopes: Vec<&str> = plan
            .replica_candidates
            .iter()
            .map(|(s, _)| s.as_str())
            .collect();
        assert_eq!(scopes, ["old"]);
        // Under pressure the idle-young cell joins, up to the reserve; a regular
        // websocket still pins.
        let mut budget = Some(PressureBudget::new(3, 1, 0)); // cut 2, no reserve
        let plan = plan_candidates(&cells, 60, false, false, &mut budget);
        assert_eq!(plan.pressure_candidates.len(), 2);
        assert!(!plan.pressure_candidates.contains("ws"));
    }

    // The convergence property, over the REAL Phase-1 `plan_candidates` +
    // `PressureBudget`: a fleet under pressure with a pinned (unevictable) oldest
    // cell sheds to EXACTLY the low watermark and never dips below it. The
    // pre-fix accounting settled one below the floor ("honor low watermark").
    #[test]
    fn the_controller_converges_to_the_low_watermark_never_below() {
        use celld_logic::pressure::Load;
        use celld_logic::pressure::PressureConfig;
        use std::collections::HashSet;
        let cfg = PressureConfig {
            resident_high: Some(30),
            resident_low: 27,
            rss_high_bytes: None,
            cpu_high_x100: None,
        };
        // (scope, idle, pinned) — the oldest cell is alarm-pinned.
        let mut alive: Vec<(String, u64, bool)> = (0..30u64)
            .map(|i| (i.to_string(), 30 - i, i == 0))
            .collect();
        let mut shedding = false;
        for _ in 0..10 {
            let resident = alive.len();
            let load = Load {
                resident_cells: resident,
                rss_bytes: 0,
                cpu_percent_x100: 0,
            };
            let Some(reason) = cfg.shedding_trigger(load, shedding) else {
                break; // relieved — stable
            };
            shedding = true;
            let target = cfg.release_target(resident, reason);
            let mut budget = Some(PressureBudget::new(resident, target, 1));
            alive.sort_by_key(|c| std::cmp::Reverse(c.1)); // oldest first
            let cells: Vec<CellState> = alive
                .iter()
                .map(|(scope, idle, _)| CellState {
                    scope: scope.clone(),
                    idle_s: *idle,
                    has_regular_websocket: false,
                    websocket_count: 0,
                    epoch: 1,
                })
                .collect();
            // Real Phase 1.
            let plan = plan_candidates(&cells, 0, false, false, &mut budget);
            let mut budget = budget.unwrap();
            let pinned: HashSet<&str> =
                alive.iter().filter(|c| c.2).map(|c| c.0.as_str()).collect();
            // Executor: evict nominated, non-pinned cells while the real cut lasts.
            let mut evicted: HashSet<String> = HashSet::new();
            for (scope, _) in &plan.replica_candidates {
                if plan.pressure_candidates.contains(scope)
                    && !pinned.contains(scope.as_str())
                    && budget.may_evict()
                {
                    budget.commit();
                    evicted.insert(scope.clone());
                }
            }
            alive.retain(|c| !evicted.contains(&c.0));
            assert!(alive.len() >= cfg.resident_low, "overshot the floor");
        }
        assert_eq!(alive.len(), 27, "converged to exactly the low watermark");
    }
}

#[cfg(test)]
mod outbound_pin_tests {
    use celld_logic::evict::may_pin_outbound;
    use celld_logic::evict::MAX_OUTBOUND_PIN_PERCENT;
    use celld_logic::evict::{plan_candidates, CellState, PressureBudget};

    #[test]
    fn pinning_stops_at_the_share_of_the_ceiling() {
        assert!(may_pin_outbound(0, Some(100)));
        assert!(may_pin_outbound(49, Some(100)));
        assert!(!may_pin_outbound(50, Some(100)));
        assert!(!may_pin_outbound(5_000, Some(100)));
    }

    /// No residency ceiling means no eviction pressure to protect.
    #[test]
    fn an_uncapped_node_never_refuses() {
        assert!(may_pin_outbound(1_000_000, None));
    }

    /// The reason the budget exists: once every resident cell is pinned, a
    /// pressure sweep that wants to evict finds nothing it may nominate, so
    /// residency can never fall on its own.
    #[test]
    fn a_fully_pinned_node_can_evict_nothing() {
        let cells: Vec<CellState> = (0..8)
            .map(|index| CellState {
                scope: format!("pinned-{index}"),
                idle_s: 10_000,
                has_regular_websocket: true,
                websocket_count: 0,
                epoch: 1,
            })
            .collect();
        let mut budget = Some(PressureBudget::new(8, 4, 4));
        let plan = plan_candidates(&cells, 60, false, false, &mut budget);
        assert!(
            plan.pressure_candidates.is_empty(),
            "a pinned cell must never be nominated"
        );
        assert!(
            budget.as_ref().is_some_and(|b| b.may_evict()),
            "the budget still wants evictions it can never get"
        );
        // Which is exactly the state `may_pin_outbound` exists to keep the
        // node out of: at the ceiling, further pinning is refused.
        assert!(!may_pin_outbound(
            8,
            Some(8 * 100 / MAX_OUTBOUND_PIN_PERCENT)
        ));
    }
}
