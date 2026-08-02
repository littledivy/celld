// A discrete-event simulation over VIRTUAL time, for celld's timeliness
// properties. The untimed sims (`lib.rs`, `wake_liveness.rs`) prove safety:
// epoch monotonicity, one-writer-per-epoch, prefix fencing, no stranded
// alarm. None of those depend on how long a storage call took, which is a
// real fact about celld's design — safety rests on CAS and epoch prefixes,
// not on timing — and it is why those models can stay small and fast.
//
// Timeliness is the opposite. Every timing bug the lab found on 2026-08-01/02
// was structurally INEXPRESSIBLE in an untimed model:
//
//   - a node served 124 s past a 10 s TTL because its fence sat behind an
//     unbounded storage await inside the lease lock;
//   - due alarms waited 52 s at p99 because the wake batch was queued behind
//     entry maintenance in one serial 5 s cycle;
//   - cold start cost 46x the storage RTT because a restore issues that many
//     SEQUENTIAL round trips.
//
// All three were found by the lab, at minutes-to-hours and real money per
// experiment. This layer makes them assertions that run in milliseconds.
//
// What it models is the executor TOPOLOGY — which task waits on what, while
// holding which lock, for how long — not the decisions. The decisions are
// already covered. A task is a small state machine yielding `Step`s; the
// scheduler advances a clock to the next event, so a black-holed endpoint is
// simply an effect whose duration is unbounded.
//
//   INV-FENCE-TIMELY     once renewals stop succeeding, the node halts within
//                        its TTL (plus one tick of slack) for ANY effect
//                        duration, including unbounded.
//   INV-DISPATCH-TIMELY  a due alarm is dispatched within a bound of its due
//                        time, regardless of concurrent maintenance work.
//   INV-NO-UNBOUNDED-WAIT no deadline-bound decision is reachable only after
//                        an effect that may never complete.

#![allow(clippy::needless_range_loop)]

use std::collections::BinaryHeap;
use std::cmp::Reverse;

pub type Ms = i64;
/// An effect that never completes — a black-holed endpoint on a pooled
/// connection, which is exactly what the 2026-08-01 partition produced.
pub const UNBOUNDED: Ms = Ms::MAX;

const TTL_MS: Ms = 10_000;
/// The renewal loop's cadence, matching production's `ttl_ms / 5`.
const RENEW_EVERY_MS: Ms = TTL_MS / 5;
/// The eviction/maintenance cycle.
const MAINTENANCE_EVERY_MS: Ms = 5_000;
/// The dedicated tier-2 wake tick (split out of maintenance on 2026-08-01).
const WAKE_TICK_MS: Ms = 1_000;
const HORIZON_MS: Ms = 400_000;

/// One lock a task can hold ACROSS an effect. Holding a lock across an
/// awaited call is the mechanism behind the fence bug, so the model has to
/// represent it explicitly rather than assume tasks are independent.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lock {
    /// `NodeLeaseManager::lease` — held by the renewal loop across its PUT.
    Lease,
}

/// What a task does next.
pub enum Step {
    /// Idle until `at_ms`.
    SleepUntil(Ms),
    /// Perform storage work taking `dur_ms`, optionally holding a lock for
    /// its entire duration.
    Effect { dur_ms: Ms, holding: Option<Lock> },
    /// Halt the process (the self-fence).
    Fence,
}

/// Which celld executor a task represents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Renewal,
    Watchdog,
    Maintenance,
    WakeTick,
    /// One cell activation, serving a request. Its cost is dominated by
    /// SEQUENTIAL storage round trips, which is why it is latency-sensitive
    /// to RTT in a way throughput-shaped work is not.
    Activation,
}

/// Knobs that let a test REVERT a real fix and prove the invariant catches
/// it. A model that cannot reproduce the bugs we already fixed is decorative.
#[derive(Clone, Copy)]
pub struct Topology {
    /// False reverts the 2026-08-01 fix: the fence decision runs only inside
    /// the renewal loop, after its storage call returns.
    pub fence_is_independent: bool,
    /// True reverts the other 2026-08-01 fix: the tier-2 wake batch runs at
    /// the tail of the maintenance cycle instead of its own tick.
    pub wake_inside_maintenance: bool,
    /// Duration of an ordinary storage call.
    pub effect_ms: Ms,
    /// When storage breaks at `fault_at_ms`, effects take this long. The
    /// partition case is `UNBOUNDED`.
    pub fault_effect_ms: Ms,
    pub fault_at_ms: Ms,
    /// Sequential storage effects one maintenance cycle performs before it
    /// would reach a queued wake batch.
    pub maintenance_effects: u32,
    /// Sequential storage round trips a COLD activation performs — ownership
    /// CAS, lease lookup, replica discovery, then the restore's own
    /// rediscovery. Measured at 46 on the fleet 2026-08-02 by sweeping the
    /// injected RTT and reading the slope.
    pub cold_activation_effects: u32,
    /// Sequential effects a SAME-NODE wake performs. The local hibernation
    /// cache makes the replica fetch a file rename, leaving only the
    /// ownership work: measured slope 3.7 after the fix, 45.9 before.
    pub warm_activation_effects: u32,
    /// False reverts the 2026-08-02 local-reuse fix: every wake re-downloads
    /// the replica it just deleted.
    pub local_reuse: bool,
}

impl Default for Topology {
    fn default() -> Self {
        Topology {
            fence_is_independent: true,
            wake_inside_maintenance: false,
            effect_ms: 200,
            fault_effect_ms: UNBOUNDED,
            fault_at_ms: 60_000,
            maintenance_effects: 16,
            cold_activation_effects: 46,
            warm_activation_effects: 4,
            local_reuse: true,
        }
    }
}

struct Task {
    role: Role,
    /// When this task first ran — activation measures its total from here.
    started_ms: Ms,
    /// When this task next runs.
    at_ms: Ms,
    /// Set while an effect is in flight; the task is blocked until then.
    busy_until: Ms,
    holding: Option<Lock>,
    /// Progress within the current cycle (maintenance walks N effects).
    step: u32,
}

pub struct Outcome {
    /// When the node halted, if it did.
    pub fenced_at_ms: Option<Ms>,
    /// The moment renewals began failing.
    pub fault_at_ms: Ms,
    /// Worst delay between an alarm becoming due and its dispatch, across a
    /// COHORT spread over the cycle. One alarm would measure only where its
    /// due time happened to fall relative to a cycle boundary — phase luck,
    /// not the queueing behaviour. Production arms cohorts with jitter for
    /// the same reason.
    pub max_dispatch_delay_ms: Ms,
    /// A deadline-bound decision was reachable only behind an unbounded
    /// effect — the structural form of the partition bug.
    pub deadline_behind_unbounded_effect: bool,
    pub dispatches: u32,
    /// Wall time one activation took, start to serving.
    pub activation_ms: Option<Ms>,
}

/// Run one topology to the horizon.
pub fn run(topology: Topology) -> Outcome {
    let mut tasks = vec![
        Task { role: Role::Renewal, started_ms: 0, at_ms: 0, busy_until: -1, holding: None, step: 0 },
        Task { role: Role::Maintenance, started_ms: 0, at_ms: 0, busy_until: -1, holding: None, step: 0 },
    ];
    if topology.fence_is_independent {
        tasks.push(Task {
            role: Role::Watchdog,
            started_ms: 0,
            at_ms: 0,
            busy_until: -1,
            holding: None,
            step: 0,
        });
    }
    if !topology.wake_inside_maintenance {
        tasks.push(Task {
            role: Role::WakeTick,
            started_ms: 0,
            at_ms: 0,
            busy_until: -1,
            holding: None,
            step: 0,
        });
    }
    // One activation, started well before any fault so it measures the
    // healthy path's RTT sensitivity rather than fault behaviour.
    let activation_start_ms: Ms = topology.fault_at_ms / 8;
    tasks.push(Task {
        role: Role::Activation,
        started_ms: activation_start_ms,
        at_ms: activation_start_ms,
        busy_until: -1,
        holding: None,
        step: 0,
    });

    let mut now: Ms = 0;
    let mut lease_held_by: Option<usize> = None;
    // Monotonic time of the last SUCCESSFUL renewal — what the fence reads.
    let mut last_ok_ms: Ms = 0;
    let mut out = Outcome {
        fenced_at_ms: None,
        fault_at_ms: topology.fault_at_ms,
        max_dispatch_delay_ms: 0,
        deadline_behind_unbounded_effect: false,
        dispatches: 0,
        activation_ms: None,
    };
    // A cohort of alarms due at evenly spread offsets, so the worst case is
    // measured at every phase of the maintenance cycle rather than one.
    let cohort_start: Ms = topology.fault_at_ms / 4;
    let mut cohort: Vec<(Ms, bool)> = (0..24)
        .map(|i| (cohort_start + i * (MAINTENANCE_EVERY_MS / 4), false))
        .collect();

    let mut queue: BinaryHeap<Reverse<(Ms, usize)>> = BinaryHeap::new();
    for (index, task) in tasks.iter().enumerate() {
        queue.push(Reverse((task.at_ms, index)));
    }

    while let Some(Reverse((at, index))) = queue.pop() {
        if at > HORIZON_MS {
            break;
        }
        now = now.max(at);
        if out.fenced_at_ms.is_some() {
            break; // the process halted
        }
        let step = {
            let task = &mut tasks[index];
            // Finish an in-flight effect first.
            if task.busy_until > now {
                queue.push(Reverse((task.busy_until, index)));
                continue;
            }
            if task.busy_until >= 0 {
                // The effect just completed: release any lock and record it.
                if let Some(lock) = task.holding.take() {
                    debug_assert_eq!(lock, Lock::Lease);
                    lease_held_by = None;
                }
                task.busy_until = -1;
                if task.role == Role::Renewal {
                    // A renewal that ran while storage was healthy succeeded.
                    if now < topology.fault_at_ms {
                        last_ok_ms = now;
                    }
                }
            }
            next_step(task, now, &topology, last_ok_ms, &mut cohort, &mut out)
        };

        match step {
            Step::SleepUntil(at_ms) => {
                tasks[index].at_ms = at_ms;
                queue.push(Reverse((at_ms, index)));
            }
            Step::Effect { dur_ms, holding } => {
                if let Some(lock) = holding {
                    if lease_held_by.is_some_and(|holder| holder != index) {
                        // Contended: retry shortly. A model where locks never
                        // contend would hide exactly the coupling we care about.
                        queue.push(Reverse((now + 1, index)));
                        continue;
                    }
                    debug_assert_eq!(lock, Lock::Lease);
                    lease_held_by = Some(index);
                    tasks[index].holding = Some(lock);
                }
                // A deadline-bound decision sitting behind an unbounded effect
                // is the partition bug's structure, independent of any clock.
                if dur_ms == UNBOUNDED
                    && tasks[index].role == Role::Renewal
                    && !topology.fence_is_independent
                {
                    out.deadline_behind_unbounded_effect = true;
                }
                let until = if dur_ms == UNBOUNDED { Ms::MAX } else { now + dur_ms };
                tasks[index].busy_until = until;
                if until < HORIZON_MS {
                    queue.push(Reverse((until, index)));
                }
                // An unbounded effect never re-queues: that task is gone.
            }
            Step::Fence => {
                out.fenced_at_ms = Some(now);
                break;
            }
        }
    }
    let _ = now;
    out
}

fn next_step(
    task: &mut Task,
    now: Ms,
    topology: &Topology,
    last_ok_ms: Ms,
    cohort: &mut [(Ms, bool)],
    out: &mut Outcome,
) -> Step {
    let effect_ms = if now >= topology.fault_at_ms {
        topology.fault_effect_ms
    } else {
        topology.effect_ms
    };
    match task.role {
        Role::Renewal => {
            // Production drives `lease::decide` here. The timing-relevant
            // shape: renew on a cadence, holding the lease lock across the
            // storage call. When the fence is COUPLED it can only run after
            // that call returns — which is the bug.
            if !topology.fence_is_independent && now.saturating_sub(last_ok_ms) > TTL_MS {
                return Step::Fence;
            }
            Step::Effect { dur_ms: effect_ms, holding: Some(Lock::Lease) }
        }
        Role::Watchdog => {
            // Reads atomics only: no lock, no I/O, so nothing can delay it.
            if now.saturating_sub(last_ok_ms) > TTL_MS {
                return Step::Fence;
            }
            Step::SleepUntil(now + RENEW_EVERY_MS)
        }
        Role::Maintenance => {
            // A cycle walks N sequential storage effects. With the wake batch
            // folded in (the pre-2026-08-01 shape) a due alarm waits behind
            // all of them.
            if task.step < topology.maintenance_effects {
                task.step += 1;
                return Step::Effect { dur_ms: effect_ms, holding: None };
            }
            task.step = 0;
            if topology.wake_inside_maintenance {
                dispatch(now, cohort, out);
            }
            Step::SleepUntil(now + MAINTENANCE_EVERY_MS)
        }
        Role::WakeTick => {
            dispatch(now, cohort, out);
            Step::SleepUntil(now + WAKE_TICK_MS)
        }
        Role::Activation => {
            // A cold activation pays every round trip; a same-node wake with
            // the local cache renames the file and pays only the ownership
            // work. Reverting local reuse makes every wake cold again.
            let depth = if topology.local_reuse {
                topology.warm_activation_effects
            } else {
                topology.cold_activation_effects
            };
            if task.step < depth {
                task.step += 1;
                return Step::Effect { dur_ms: effect_ms, holding: None };
            }
            if out.activation_ms.is_none() {
                out.activation_ms = Some(now - task.started_ms);
            }
            Step::SleepUntil(HORIZON_MS + 1)
        }
    }
}

fn dispatch(now: Ms, cohort: &mut [(Ms, bool)], out: &mut Outcome) {
    for (due_ms, done) in cohort.iter_mut() {
        if !*done && now >= *due_ms {
            *done = true;
            out.dispatches += 1;
            out.max_dispatch_delay_ms = out.max_dispatch_delay_ms.max(now - *due_ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped topology: independent watchdog, wake on its own tick.
    fn shipped() -> Topology {
        Topology::default()
    }

    // INV-FENCE-TIMELY. Once renewals stop succeeding, the node halts within
    // its TTL plus a tick of slack — for ANY effect duration, including the
    // unbounded one a black-holed endpoint produces.
    #[test]
    fn fence_is_timely_under_every_effect_duration() {
        for fault_effect_ms in [200, 5_000, 60_000, UNBOUNDED] {
            let out = run(Topology { fault_effect_ms, ..shipped() });
            let fenced = out.fenced_at_ms.unwrap_or_else(|| {
                panic!("never fenced with fault_effect_ms={fault_effect_ms}")
            });
            let late = fenced - out.fault_at_ms;
            assert!(
                late <= TTL_MS + RENEW_EVERY_MS,
                "fenced {late} ms after the fault with fault_effect_ms={fault_effect_ms}; \
                 the TTL is {TTL_MS}"
            );
        }
    }

    // THE REVERT TEST. Reverting the 2026-08-01 watchdog — putting the fence
    // back behind the renewal's own storage call — must break the invariant.
    // The lab needed a real partition and ~40 minutes of fleet time to find
    // this; here it is a millisecond.
    #[test]
    fn reverting_the_watchdog_breaks_fence_timeliness() {
        let out = run(Topology {
            fence_is_independent: false,
            fault_effect_ms: UNBOUNDED,
            ..shipped()
        });
        assert!(
            out.fenced_at_ms.is_none(),
            "a fence behind an unbounded await must never fire — it did at {:?}",
            out.fenced_at_ms
        );
        assert!(
            out.deadline_behind_unbounded_effect,
            "the structural violation (a deadline reachable only behind an \
             unbounded effect) must be detected"
        );
    }

    // A coupled fence is not automatically wrong — it is wrong when the call
    // it waits on can outlive the TTL. Bounded calls inside the TTL are fine,
    // which is what `lease::fence_is_timely` asserts statically.
    #[test]
    fn a_coupled_fence_survives_only_bounded_effects() {
        let bounded = run(Topology {
            fence_is_independent: false,
            fault_effect_ms: 1_000,
            ..shipped()
        });
        assert!(bounded.fenced_at_ms.is_some(), "a bounded call still reaches the fence");

        let over_ttl = run(Topology {
            fence_is_independent: false,
            fault_effect_ms: TTL_MS * 6,
            ..shipped()
        });
        let late = over_ttl.fenced_at_ms.map(|at| at - over_ttl.fault_at_ms);
        assert!(
            late.is_none_or(|late| late > TTL_MS + RENEW_EVERY_MS),
            "a call longer than the TTL cannot fence in time, but it did in {late:?} ms"
        );
    }

    // INV-DISPATCH-TIMELY. A due alarm dispatches promptly on the dedicated
    // wake tick, whatever maintenance is doing.
    #[test]
    fn dispatch_is_timely_on_its_own_tick() {
        for maintenance_effects in [4, 16, 64] {
            let out = run(Topology { maintenance_effects, ..shipped() });
            assert_eq!(out.dispatches, 24, "every alarm in the cohort must dispatch");
            assert!(
                out.max_dispatch_delay_ms <= WAKE_TICK_MS,
                "dispatch was {} ms late with {maintenance_effects} maintenance effects",
                out.max_dispatch_delay_ms
            );
        }
    }

    /// Activation latency at a given per-effect RTT.
    fn activation_at(effect_ms: Ms, topology: Topology) -> Ms {
        run(Topology { effect_ms, ..topology })
            .activation_ms
            .expect("the activation must complete")
    }

    /// Serial round trips, derived the way the lab derived 46: sweep the
    /// injected RTT and read the slope. Latency that is linear in RTT with
    /// slope N means N SEQUENTIAL round trips — concurrent ones do not move
    /// it, which is exactly why the slope is the useful number.
    fn measured_slope(topology: Topology) -> Ms {
        let (lo, hi) = (100, 900);
        (activation_at(hi, topology) - activation_at(lo, topology)) / (hi - lo)
    }

    // The shipped path: a same-node wake renames its local replica, so only
    // the ownership work remains and activation barely notices storage RTT.
    #[test]
    fn same_node_wake_is_insensitive_to_storage_rtt() {
        let slope = measured_slope(shipped());
        assert_eq!(
            slope, shipped().warm_activation_effects as Ms,
            "a warm wake must cost exactly its ownership round trips"
        );
        // The fleet measured 3.7 after the fix; anything near the cold depth
        // would mean the replica fetch crept back in.
        assert!(slope < 10, "a same-node wake must not be RTT-dominated (slope {slope})");
    }

    // THE THIRD REVERT TEST. Undoing the 2026-08-02 local-reuse fix — every
    // wake re-downloading the replica it just deleted — restores the 46x RTT
    // amplification the brownout experiment measured. This guards the
    // optimization against silent regression: reintroduce a remote fetch on
    // the warm path and the slope moves.
    #[test]
    fn reverting_local_reuse_restores_the_rtt_amplification() {
        let warm = measured_slope(shipped());
        let cold = measured_slope(Topology { local_reuse: false, ..shipped() });
        assert_eq!(
            cold, shipped().cold_activation_effects as Ms,
            "a cold restore must cost its full serial depth"
        );
        assert!(
            cold > warm * 10,
            "losing local reuse must restore an order-of-magnitude RTT              sensitivity (cold slope {cold} vs warm {warm})"
        );
        // And the consequence in wall time at a cross-region RTT, which is
        // the number that decides multi-region viability.
        let cross_region = 70;
        let warm_ms = activation_at(cross_region, shipped());
        let cold_ms = activation_at(cross_region, Topology { local_reuse: false, ..shipped() });
        assert!(
            cold_ms - warm_ms > 2_000,
            "at a {cross_region} ms hop the difference must be seconds, not noise              (cold {cold_ms} ms vs warm {warm_ms} ms)"
        );
    }

    // THE SECOND REVERT TEST. Folding the wake batch back into the
    // maintenance cycle — the pre-2026-08-01 shape — must break dispatch
    // timeliness, and worse as the cycle does more work. This is the 52 s
    // wake p99 the lab measured, reproduced deterministically.
    #[test]
    fn reverting_the_dedicated_wake_tick_breaks_dispatch_timeliness() {
        let out = run(Topology {
            wake_inside_maintenance: true,
            maintenance_effects: 64,
            ..shipped()
        });
        assert!(
            out.max_dispatch_delay_ms > WAKE_TICK_MS,
            "a wake batch queued behind maintenance must be late; it was {} ms",
            out.max_dispatch_delay_ms
        );
        // And the lateness must GROW with the maintenance work in front of
        // it — the queueing signature, not a fixed offset.
        let light = run(Topology {
            wake_inside_maintenance: true,
            maintenance_effects: 4,
            ..shipped()
        });
        assert!(
            out.max_dispatch_delay_ms > light.max_dispatch_delay_ms,
            "dispatch lateness must scale with the work queued ahead of it"
        );
    }
}
