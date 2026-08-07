//! Unit tests for celld_logic::isolate — the pool of isolates celld runs JS
//! on. The decisions under test are where a request runs its first turn,
//! where a cell lives, and which isolate to retire.
//!
//! The property that matters throughout: an isolate is not bound to a thread,
//! but a request is bound to the isolate that ran its first turn, because its
//! promise lives in that heap. Turns measure CPU and end across an await;
//! affiliated requests measure memory and do not. The tests separate those
//! two deliberately, since conflating them is the easy mistake.

#[cfg(test)]
mod tests {
    use celld_logic::isolate::*;

    fn limits() -> PoolLimits {
        PoolLimits {
            grow_at: 8,
            shrink_under: 4,
            max_stateless: 4,
            max_requests: None,
            max_cell_isolates: 4,
            max_cells: 4,
        }
    }

    fn pool(isolates: &[IsolateLoad]) -> PoolLoad {
        PoolLoad {
            isolates: isolates.to_vec(),
            limits: limits(),
        }
    }

    /// An isolate carrying `turns` in flight.
    fn with(turns: usize, _unused: usize) -> IsolateLoad {
        IsolateLoad {
            turns,
            requests: turns,
            ..IsolateLoad::default()
        }
    }

    fn draining(turns: usize, cells: usize) -> IsolateLoad {
        IsolateLoad {
            retiring: true,
            ..with(turns, cells)
        }
    }

    fn stateless(turns: usize, requests: usize) -> IsolateLoad {
        IsolateLoad {
            turns,
            requests,
            ..IsolateLoad::default()
        }
    }

    /// An isolate hosting `cells` realms, otherwise idle.
    fn hosting(cells: usize) -> IsolateLoad {
        IsolateLoad {
            cells,
            ..IsolateLoad::default()
        }
    }

    // -- placing a request ---------------------------------------------------

    #[test]
    fn an_idle_node_holds_no_isolates_until_the_first_request() {
        assert_eq!(place(&pool(&[])), Placement::Grow);
    }

    #[test]
    fn an_unbusy_isolate_is_reused_rather_than_grown_past() {
        assert_eq!(place(&pool(&[with(0, 0)])), Placement::Existing(0));
        assert_eq!(place(&pool(&[with(7, 0)])), Placement::Existing(0));
    }

    #[test]
    fn the_least_busy_isolate_takes_the_request() {
        let load = pool(&[with(5, 0), with(2, 0), with(6, 0)]);
        assert_eq!(place(&load), Placement::Existing(1));
    }

    #[test]
    fn growth_waits_until_every_isolate_is_committed() {
        assert_eq!(
            place(&pool(&[with(8, 0), with(7, 0)])),
            Placement::Existing(1)
        );
        assert_eq!(place(&pool(&[with(8, 0), with(8, 0)])), Placement::Grow);
    }

    /// Past the ceiling the pool packs. Refusing work is admission's job, not
    /// placement's, so this must still name an isolate.
    #[test]
    fn the_ceiling_packs_rather_than_refusing() {
        let full = vec![with(20, 0), with(9, 0), with(30, 0), with(40, 0)];
        assert_eq!(place(&pool(&full)), Placement::Existing(1));
    }

    /// The whole point of retiring an isolate is that it stops taking work,
    /// so a draining isolate must not win on being the least loaded.
    #[test]
    fn a_retiring_isolate_is_never_chosen_however_idle() {
        let load = pool(&[with(6, 0), draining(0, 0)]);
        assert_eq!(place(&load), Placement::Existing(0));
    }

    #[test]
    fn a_pool_that_is_entirely_draining_grows() {
        assert_eq!(
            place(&pool(&[draining(1, 0), draining(0, 0)])),
            Placement::Grow
        );
    }

    /// The ceiling counts live isolates. A draining one is on its way out and
    /// must not block the replacement that lets it finish.
    #[test]
    fn draining_isolates_do_not_consume_the_ceiling() {
        let load = pool(&[with(8, 0), with(8, 0), with(8, 0), draining(8, 0)]);
        assert_eq!(place(&load), Placement::Grow);
    }

    // -- placing a cell ------------------------------------------------------

    /// The difference from `place`, and the reason this is its own function:
    /// a cell's realm is a permanent assignment, so it balances what stays
    /// (cells) rather than what passes through (turns).
    #[test]
    fn a_cell_goes_to_the_isolate_hosting_fewest_cells() {
        let load = pool(&[hosting(3), hosting(1), hosting(2)]);
        assert_eq!(place_cell(&load), Placement::Existing(1));
    }

    /// A busy isolate is still the right home for a cell if it holds fewest
    /// of them. Turns are a burst; the realm outlives it.
    #[test]
    fn cell_placement_ignores_how_busy_an_isolate_is() {
        let mut hot = hosting(0);
        hot.turns = 64;
        let load = pool(&[hot, hosting(2)]);
        assert_eq!(place_cell(&load), Placement::Existing(0));
    }

    #[test]
    fn an_idle_node_grows_for_its_first_cell() {
        assert_eq!(place_cell(&pool(&[])), Placement::Grow);
    }

    /// Per-isolate rather than node-wide: too many cells in one V8 heap is
    /// one OOM taking all of them, so the pool spreads them.
    #[test]
    fn a_full_isolate_grows_rather_than_adding_another_realm() {
        assert_eq!(place_cell(&pool(&[hosting(4)])), Placement::Grow);
    }

    /// At the pool ceiling there is nowhere left to grow, and the cell must
    /// still run: the node already took ownership of it, so refusing here
    /// would strand it.
    /// The ceiling cells grow against is their own, not the stateless one.
    /// Sharing it meant `max_cells` stopped bounding anything past a few
    /// hundred cells, because the pool hit a core-count ceiling and crammed
    /// every later cell into the emptiest isolate.
    #[test]
    fn cells_grow_past_the_stateless_ceiling() {
        let mut limits = limits();
        limits.max_stateless = 1;
        limits.max_cell_isolates = 8;
        let load = PoolLoad {
            isolates: vec![hosting(4)],
            limits,
        };
        assert_eq!(place_cell(&load), Placement::Grow);
    }

    #[test]
    fn at_the_pool_ceiling_a_full_isolate_takes_the_cell_anyway() {
        let load = pool(&[hosting(9), hosting(4), hosting(7), hosting(6)]);
        assert_eq!(place_cell(&load), Placement::Existing(1));
    }

    #[test]
    fn a_draining_isolate_never_receives_a_cell() {
        let load = pool(&[draining(0, 0), hosting(3)]);
        assert_eq!(place_cell(&load), Placement::Existing(1));
    }

    // -- retiring an isolate -------------------------------------------------

    #[test]
    fn a_loaded_pool_retires_nothing() {
        let load = pool(&[with(8, 0), with(8, 0)]);
        assert_eq!(retire(&load), None);
    }

    /// Two isolates running four turns between them fit in one at the shrink
    /// watermark, so one should go.
    #[test]
    fn an_over_provisioned_pool_gives_one_back() {
        let load = pool(&[with(3, 0), with(1, 0)]);
        assert_eq!(retire(&load), Some(1));
    }

    /// The gap between grow_at and shrink_under is what stops the pool
    /// oscillating. At five turns a single isolate would be over the shrink
    /// watermark, so retiring would only provoke a regrow.
    #[test]
    fn hysteresis_holds_the_pool_still_between_the_watermarks() {
        assert_eq!(retire(&pool(&[with(4, 0), with(0, 0)])), Some(1));
        assert_eq!(retire(&pool(&[with(5, 0), with(0, 0)])), None);
    }

    /// The cheapest isolate to empty wins: an affiliated request pins a
    /// promise in that heap until it finishes, so fewer of them means the
    /// isolate is given back sooner.
    #[test]
    fn the_cheapest_isolate_to_empty_is_the_victim() {
        let load = pool(&[stateless(0, 5), stateless(0, 1), stateless(0, 3)]);
        assert_eq!(retire(&load), Some(1));
    }

    /// A tie goes to the newest, so a pool that grew for a burst gives back
    /// what the burst added rather than an isolate that has been serving all
    /// along. Turns do not enter it: they are over in microseconds either way.
    #[test]
    fn the_newest_isolate_loses_a_tie_on_requests() {
        let load = pool(&[stateless(3, 2), stateless(1, 2)]);
        assert_eq!(retire(&load), Some(1));
    }

    /// The distinction the whole model rests on: a request awaiting I/O holds
    /// no turn, so an isolate full of suspended requests is idle and must
    /// still be chosen for new work.
    #[test]
    fn suspended_requests_do_not_make_an_isolate_look_busy() {
        let idle_but_resident = stateless(0, 500);
        let busy = stateless(6, 6);
        let load = PoolLoad {
            isolates: vec![busy, idle_but_resident],
            limits: limits(),
        };
        assert_eq!(place(&load), Placement::Existing(1));
    }

    /// A pool that grew for a burst should give back what the burst added,
    /// so the newest isolate loses an otherwise exact tie.
    #[test]
    fn the_newest_isolate_loses_a_tie() {
        let load = pool(&[with(1, 1), with(1, 1), with(1, 1)]);
        assert_eq!(retire(&load), Some(2));
    }

    /// The last isolate may go: an idle node should hold none. Growth brings
    /// one back on the next request.
    #[test]
    fn the_last_isolate_can_retire_leaving_an_idle_node_empty() {
        assert_eq!(retire(&pool(&[with(0, 0)])), Some(0));
    }

    #[test]
    fn an_empty_pool_retires_nothing() {
        assert_eq!(retire(&pool(&[])), None);
    }

    /// Already-draining isolates are not counted as capacity, so a pool that
    /// is shedding one does not immediately decide to shed another.
    #[test]
    fn a_pool_already_draining_does_not_retire_again_too_eagerly() {
        let load = pool(&[with(4, 0), draining(2, 0)]);
        assert_eq!(retire(&load), None);
    }

    // -- admission, which is placement's other half -------------------------

    fn bounded(max: usize) -> PoolLimits {
        PoolLimits {
            max_requests: Some(max),
            ..limits()
        }
    }

    #[test]
    fn an_idle_node_admits_and_says_where() {
        assert_eq!(admit(&pool(&[]), false), Ok(Placement::Grow));
        assert_eq!(
            admit(&pool(&[stateless(0, 0)]), false),
            Ok(Placement::Existing(0))
        );
    }

    /// A latched node must keep answering. Its stateless entry is also the
    /// ingress that routes a cell to whichever node owns it, so refusing it
    /// does not move load off the node — it removes the node's only way to
    /// move load anywhere, and wedges its clients instead.
    ///
    /// `tests/runtime/modes_capacity.ts` pins the same contract end to end:
    /// writes through a latched node's ingress succeed by landing every cell
    /// on the spare.
    #[test]
    fn a_shedding_node_still_serves_stateless_work() {
        assert_eq!(
            admit(&pool(&[stateless(0, 0)]), true),
            Ok(Placement::Existing(0))
        );
    }

    /// What pressure actually buys: the node serves on the heaps it has and
    /// does not build another. Without pressure this same load grows, because
    /// the isolate is at `grow_at`.
    #[test]
    fn a_shedding_node_serves_on_what_it_has_rather_than_growing() {
        let load = pool(&[stateless(8, 8)]);
        assert_eq!(admit(&load, false), Ok(Placement::Grow));
        assert_eq!(admit(&load, true), Ok(Placement::Existing(0)));
    }

    /// Except when there is nothing to serve on. An isolate the node cannot
    /// build is a request it cannot answer at all, which is the wedge this
    /// rule exists to prevent.
    #[test]
    fn a_shedding_node_with_no_isolate_still_builds_one() {
        assert_eq!(admit(&pool(&[]), true), Ok(Placement::Grow));
        let draining = pool(&[draining(0, 0)]);
        assert_eq!(admit(&draining, true), Ok(Placement::Grow));
    }

    /// Pressure does not lift the ceiling. `max_requests` is the figure that
    /// measures stateless memory, and it still refuses.
    #[test]
    fn the_request_ceiling_holds_under_pressure() {
        let load = PoolLoad {
            isolates: vec![stateless(0, 4)],
            limits: bounded(4),
        };
        assert_eq!(admit(&load, true), Err(Refusal::NodePressured));
    }

    /// The ceiling counts affiliated requests across the whole node, not per
    /// isolate: the memory a suspended request pins is the node's, and
    /// spreading the same requests over more isolates does not make them
    /// cheaper.
    #[test]
    fn the_request_ceiling_is_node_wide() {
        let spread = [stateless(0, 3), stateless(0, 3)];
        let load = PoolLoad {
            isolates: spread.to_vec(),
            limits: bounded(6),
        };
        assert_eq!(admit(&load, false), Err(Refusal::NodeFull));

        let load = PoolLoad {
            isolates: spread.to_vec(),
            limits: bounded(7),
        };
        assert!(admit(&load, false).is_ok());
    }

    /// Pressure is the more actionable of the two: a full node drains on its
    /// own, a pressured one does not.
    #[test]
    fn pressure_is_reported_ahead_of_a_full_node() {
        let load = PoolLoad {
            isolates: vec![stateless(0, 9)],
            limits: bounded(1),
        };
        assert_eq!(admit(&load, true), Err(Refusal::NodePressured));
    }

    #[test]
    fn no_ceiling_admits_anything() {
        let load = PoolLoad {
            isolates: vec![stateless(0, 10_000)],
            limits: limits(),
        };
        assert!(admit(&load, false).is_ok());
    }

    // -- the loop the shell runs ---------------------------------------------

    /// Growth and retirement must not chase each other: a pool driven up by
    /// load and then left alone must settle, not oscillate.
    #[test]
    fn the_pool_settles_after_a_burst() {
        let mut isolates: Vec<IsolateLoad> = Vec::new();

        // Thirty sessions arrive.
        for _ in 0..30 {
            match place(&PoolLoad {
                isolates: isolates.clone(),
                limits: limits(),
            }) {
                Placement::Grow => isolates.push(with(1, 0)),
                Placement::Existing(id) => {
                    isolates[id].turns += 1;
                    isolates[id].requests += 1;
                }
            }
        }
        assert_eq!(isolates.len(), 4, "the burst should reach the ceiling");

        // They all finish.
        for load in isolates.iter_mut() {
            load.turns = 0;
            load.requests = 0;
        }

        // The pool gives everything back, one isolate at a time, and stops.
        let mut retirements = 0;
        while let Some(id) = retire(&PoolLoad {
            isolates: isolates.clone(),
            limits: limits(),
        }) {
            isolates.remove(id);
            retirements += 1;
            assert!(retirements <= 4, "retirement must terminate");
        }
        assert!(isolates.is_empty(), "an idle node should hold no isolates");
    }

    /// The leak retirement would otherwise cause. A retiring isolate is
    /// expected to empty itself, and requests do that by answering. A cell
    /// does not — it stays until evicted or handed to another node — so a
    /// chosen isolate hosting one would be marked retiring forever: refused
    /// new work, never drained, never freed.
    #[test]
    fn an_isolate_hosting_a_cell_is_never_retired() {
        let load = pool(&[hosting(1), stateless(0, 5)]);
        assert_eq!(retire(&load), Some(1));
    }

    #[test]
    fn a_pool_of_nothing_but_cell_hosts_retires_none_of_them() {
        let load = pool(&[hosting(1), hosting(2)]);
        assert_eq!(retire(&load), None);
    }
}
