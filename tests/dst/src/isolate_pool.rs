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
    /// a cell's realm is a permanent assignment, so it reads what stays
    /// (cells) rather than what passes through (turns).
    ///
    /// It packs rather than spreads, and that is what makes a heap
    /// reclaimable. The walk down evicts from the isolate closest to empty,
    /// because only the cut that takes an isolate's last cell returns its
    /// heap. Placing new cells there instead would refill the heap that
    /// eviction is draining, so the node would pay an eviction and a cold
    /// start for every cell and get no memory back.
    #[test]
    fn a_cell_goes_to_the_fullest_isolate_with_room() {
        let load = pool(&[hosting(3), hosting(1), hosting(2)]);
        assert_eq!(place_cell(&load), Placement::Existing(0));
    }

    /// The emptiest isolate is the one the walk down is trying to empty, so
    /// it is the last place a new cell should go.
    #[test]
    fn a_cell_avoids_the_isolate_a_walk_down_is_draining() {
        let load = pool(&[hosting(1), hosting(3)]);
        assert_eq!(place_cell(&load), Placement::Existing(1));
    }

    /// A busy isolate is still the right home for a cell if it has room.
    /// Turns are a burst; the realm outlives it.
    #[test]
    fn cell_placement_ignores_how_busy_an_isolate_is() {
        let mut hot = hosting(2);
        hot.turns = 64;
        let load = pool(&[hot, hosting(1)]);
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

    /// The cell pool grows independently of the stateless CPU ceiling.
    /// Cell count and RSS admission bound node memory instead.
    #[test]
    fn cells_grow_past_the_stateless_ceiling() {
        let mut limits = limits();
        limits.max_stateless = 1;
        let load = PoolLoad {
            isolates: vec![hosting(4)],
            limits,
        };
        assert_eq!(place_cell(&load), Placement::Grow);
    }

    #[test]
    fn full_cell_isolates_always_grow() {
        let load = pool(&[hosting(9), hosting(4), hosting(7), hosting(6)]);
        assert_eq!(place_cell(&load), Placement::Grow);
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

    /// Placement must not aim at the isolate the walk down is draining.
    ///
    /// Only the cut that takes an isolate's last cell returns its heap, so the
    /// walk down evicts from the isolate closest to empty. Placement used to
    /// choose that same isolate, so a node that admitted anything during a
    /// walk down refilled the heap it was draining and paid an eviction plus a
    /// cold start for no memory back. Measured on the lab fleet: 18 resident
    /// cells holding 690 MB against a 640 MB resume line, in-use flat for four
    /// minutes while the reaper ran.
    ///
    /// Packing is what separates the two. Whenever any other isolate has room,
    /// the new cell goes there and the drained one is left to reach zero.
    ///
    /// When every other isolate is full the only isolate with room is the
    /// drained one, and placement has nowhere else to go. Nothing here can fix
    /// that, and nothing needs to: `has_capacity` refuses admission while the
    /// latch holds, so a walk down is not competing with new cells.
    #[test]
    fn placement_leaves_the_isolate_the_walk_down_is_draining() {
        let max = limits().max_cells;
        for occupancy in [
            vec![1, max, max - 1],
            vec![max, 1, 2],
            vec![2, 3, 1],
            vec![1, 2],
        ] {
            let isolates: Vec<IsolateLoad> = occupancy.iter().map(|c| hosting(*c)).collect();
            let load = pool(&isolates);
            let draining = load
                .isolates
                .iter()
                .enumerate()
                .filter(|(_, l)| l.cells > 0)
                .min_by_key(|(_, l)| l.cells)
                .map(|(id, _)| id)
                .expect("a cell to evict");
            let elsewhere = occupancy
                .iter()
                .enumerate()
                .any(|(id, cells)| id != draining && *cells < max);
            if !elsewhere {
                continue;
            }
            assert_ne!(
                place_cell(&load),
                Placement::Existing(draining),
                "occupancy {occupancy:?}: the walk down is emptying isolate \
                 {draining}, and another isolate has room, so a new cell must \
                 not land in the one being drained",
            );
        }
    }
}

/// The slot lifecycle under seeded schedules: dispatch, suspension,
/// residency drop, retirement, freeing, and resumption — the interleaving
/// space where denoland/celld#147 lived. The decisions driven are
/// production's (`place_cell`, `retire`, `may_free`); this module supplies
/// only the environment, and the one Bug variant models the executor that
/// dispatched an event without taking its affiliation.
///
/// The oracle: a resumed event NEVER enters a freed worker. In production
/// that entry is `Slot::turn`'s panic and, under panic=abort, the death of
/// the whole process with every streaming response on it.
#[cfg(test)]
mod lifecycle {
    use celld_logic::isolate::*;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Bug {
        None,
        /// The executor clones the slot for the driver but never takes an
        /// affiliation — a suspended event holds no counter at all.
        DispatchWithoutAffiliation,
    }

    #[derive(Default)]
    struct SimSlot {
        turns: usize,
        requests: usize,
        cells: usize,
        retiring: bool,
        freed: bool,
    }

    impl SimSlot {
        fn load(&self) -> IsolateLoad {
            IsolateLoad {
                turns: self.turns,
                requests: self.requests,
                cells: self.cells,
                retiring: self.retiring,
            }
        }
    }

    /// One dispatched cell event, suspended between turns awaiting host
    /// I/O. `affiliated` mirrors whether dispatch took the claim.
    struct Event {
        slot: usize,
        affiliated: bool,
        turns_left: u8,
    }

    struct Sim {
        bug: Bug,
        slots: Vec<SimSlot>,
        events: Vec<Event>,
        limits: PoolLimits,
    }

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            (z ^ (z >> 31)) % n
        }
    }

    impl Sim {
        fn new(bug: Bug) -> Self {
            Sim {
                bug,
                slots: Vec::new(),
                events: Vec::new(),
                limits: PoolLimits {
                    grow_at: 8,
                    shrink_under: 4,
                    max_stateless: 4,
                    max_requests: None,
                    max_cells: 4,
                },
            }
        }

        fn pool(&self) -> PoolLoad {
            PoolLoad {
                isolates: self.slots.iter().map(SimSlot::load).collect(),
                limits: self.limits,
            }
        }

        /// place_cell + house: the cell's residency pins the slot.
        fn place_cell(&mut self) {
            match place_cell(&self.pool()) {
                Placement::Existing(id) => self.slots[id].cells += 1,
                Placement::Grow => {
                    // Reuse a freed slot index exactly as the pool does.
                    if let Some(id) = self
                        .slots
                        .iter()
                        .position(|slot| slot.freed && slot.cells == 0)
                    {
                        self.slots[id] = SimSlot {
                            cells: 1,
                            ..SimSlot::default()
                        };
                    } else {
                        self.slots.push(SimSlot {
                            cells: 1,
                            ..SimSlot::default()
                        });
                    }
                }
            }
        }

        /// Dispatch one event against a housed cell: production takes the
        /// affiliation under the registry lock; the bug takes nothing.
        fn dispatch(&mut self, rng: &mut Rng) {
            let housed: Vec<usize> = self
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.cells > 0 && !slot.freed)
                .map(|(id, _)| id)
                .collect();
            if housed.is_empty() {
                return;
            }
            let slot = housed[rng.below(housed.len() as u64) as usize];
            let affiliated = self.bug != Bug::DispatchWithoutAffiliation;
            if affiliated {
                self.slots[slot].requests += 1;
            }
            self.events.push(Event {
                slot,
                affiliated,
                turns_left: 1 + (rng.below(3) as u8),
            });
        }

        /// A suspended event's host I/O completes and it takes its next
        /// turn — the entry that must never find a freed worker.
        fn resume(&mut self, rng: &mut Rng) -> Result<(), String> {
            if self.events.is_empty() {
                return Ok(());
            }
            let index = rng.below(self.events.len() as u64) as usize;
            let slot = self.events[index].slot;
            if self.slots[slot].freed {
                return Err(format!(
                    "entered isolate {slot} after it was freed (affiliated={})",
                    self.events[index].affiliated
                ));
            }
            self.events[index].turns_left -= 1;
            if self.events[index].turns_left == 0 {
                let done = self.events.swap_remove(index);
                if done.affiliated {
                    self.slots[done.slot].requests -= 1;
                }
            }
            Ok(())
        }

        /// stop_cell: the residency drops while events may be suspended.
        fn stop_cell(&mut self, rng: &mut Rng) {
            let housed: Vec<usize> = self
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.cells > 0)
                .map(|(id, _)| id)
                .collect();
            if housed.is_empty() {
                return;
            }
            let slot = housed[rng.below(housed.len() as u64) as usize];
            self.slots[slot].cells -= 1;
        }

        /// reap_empty: retire everything retirable, then free the drained.
        fn reap(&mut self) {
            while let Some(id) = retire(&self.pool()) {
                if self.slots[id].retiring {
                    break;
                }
                self.slots[id].retiring = true;
            }
            for slot in &mut self.slots {
                if may_free(&slot.load()) {
                    slot.freed = true;
                }
            }
        }
    }

    fn run(seed: u64, bug: Bug) -> Result<(), String> {
        let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
        let mut sim = Sim::new(bug);
        for step in 0..200 {
            match rng.below(10) {
                0 | 1 => sim.place_cell(),
                2..=4 => sim.dispatch(&mut rng),
                5 | 6 => sim
                    .resume(&mut rng)
                    .map_err(|e| format!("step {step}: {e}"))?,
                7 => sim.stop_cell(&mut rng),
                _ => sim.reap(),
            }
        }
        Ok(())
    }

    #[test]
    fn seeded_schedules_never_enter_a_freed_isolate() {
        for seed in 0..4096 {
            run(seed, Bug::None).unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        }
    }

    /// The issue's interleaving, generalized: without the dispatch-time
    /// affiliation, some schedule suspends an event, drops the residency,
    /// reaps, and resumes into a freed worker — the production panic.
    #[test]
    fn dispatch_must_take_the_affiliation() {
        let caught = (0..4096).any(|seed| run(seed, Bug::DispatchWithoutAffiliation).is_err());
        assert!(caught, "the freed-entry tooth fell out");
    }

    /// The deterministic five-step reproduction from denoland/celld#147.
    #[test]
    fn the_reported_interleaving_step_by_step() {
        let mut sim = Sim::new(Bug::DispatchWithoutAffiliation);
        let mut rng = Rng(1);
        sim.place_cell(); // 1. a cell is housed
        sim.dispatch(&mut rng); // 2. an event starts and suspends
        sim.stop_cell(&mut rng); // 3. stop_cell drops the residency
        sim.reap(); // 4. reap_empty retires and frees the slot
        let entered_freed = sim.resume(&mut rng).is_err(); // 5. I/O completes
        assert!(
            entered_freed,
            "the reported repro must reach the freed entry"
        );
        // And the fix, on the same steps:
        let mut sim = Sim::new(Bug::None);
        sim.place_cell();
        sim.dispatch(&mut rng);
        sim.stop_cell(&mut rng);
        sim.reap(); // the affiliation keeps may_free false
        assert!(
            sim.resume(&mut rng).is_ok(),
            "an affiliated event resumes safely"
        );
    }
}
