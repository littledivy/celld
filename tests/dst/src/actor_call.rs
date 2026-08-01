//! Seeded schedules for the cell-isolate / Worker-pool boundary.
//!
//! A cell isolate runs one event at a time. A top-level Worker fetch takes the
//! resident-isolate fast path, but must never run nested: if it reaches an
//! isolate already pumping an actor event, it is rescheduled to the stateless
//! Worker pool carrying the same request identity (`js.rs:1016` — the fix the
//! 256-ring warm lab forced). The correct routing comes straight from the
//! shipping decision `celld_coord::schedule::route_worker_fetch`, which the
//! engine's collision site also asserts against, so a regression there surfaces
//! here and in the corpus. See
//! [`designs/dst-actor-call.md`](../../../wiki/designs/dst-actor-call.md).
//!
//! Invariants: WORKER-NEVER-NESTED, RESCHEDULE-IDENTITY, PROGRESS (every request
//! answers exactly once), and a strong BOUNDED-STARVATION step bound — a fast
//! request completes within a fixed bound regardless of how many stuck requests
//! sit behind it. Teeth: reject-on-collision, dropped identity, nested worker,
//! and an unfair (LIFO) pool.

use std::collections::VecDeque;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bug {
    None,
    /// The historical failure: a Worker fetch on a busy isolate escapes as
    /// "reentrant worker-fetch unsupported" instead of rescheduling.
    RejectOnCollision,
    /// The reschedule loses the reply channel, so the request never answers.
    DropIdentity,
    /// The Worker event is run nested on the active isolate.
    RunNested,
    /// The pool promotes its newest waiter (LIFO), so an early waiter starves.
    UnfairPool,
}

/// The routing outcome the sim applies. The correct outcomes come straight from
/// the shipping decision `celld_coord::schedule::route_worker_fetch`; the teeth
/// are deviations *from* it, so a regression in the coord function surfaces here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Route {
    RunOnIsolate,
    RescheduleToPool,
    Reject,
    RunNested,
}

fn route(isolate_active: bool, bug: Bug) -> Route {
    match bug {
        Bug::RejectOnCollision if isolate_active => Route::Reject,
        Bug::RunNested if isolate_active => Route::RunNested,
        _ => match celld_coord::schedule::route_worker_fetch(isolate_active) {
            celld_coord::schedule::Route::OnIsolate => Route::RunOnIsolate,
            celld_coord::schedule::Route::RescheduleToPool => Route::RescheduleToPool,
        },
    }
}

type Req = u32;

/// A bounded stateless Worker pool. `admit` runs a request in a free slot or
/// queues it; `complete` frees a slot and promotes the next waiter — FIFO is
/// fair, the `UnfairPool` tooth promotes the newest.
struct Pool {
    slots: usize,
    running: Vec<Req>,
    waiting: VecDeque<Req>,
    bug: Bug,
}

impl Pool {
    fn new(slots: usize, bug: Bug) -> Self {
        Pool {
            slots,
            running: Vec::new(),
            waiting: VecDeque::new(),
            bug,
        }
    }

    fn admit(&mut self, req: Req) {
        if self.running.len() < self.slots {
            self.running.push(req);
        } else {
            self.waiting.push_back(req);
        }
    }

    /// Complete a running request; promote a waiter. Returns whether `req` was
    /// running (and thus just finished).
    fn complete(&mut self, req: Req) -> bool {
        let Some(pos) = self.running.iter().position(|&r| r == req) else {
            return false;
        };
        self.running.remove(pos);
        let next = if self.bug == Bug::UnfairPool {
            self.waiting.pop_back()
        } else {
            self.waiting.pop_front()
        };
        if let Some(next) = next {
            self.running.push(next);
        }
        true
    }

    fn is_running(&self, req: Req) -> bool {
        self.running.contains(&req)
    }

    fn idle(&self) -> bool {
        self.running.is_empty() && self.waiting.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Pending,
    Done,
    Rejected,
}

struct Fetch {
    id: Req,
    cell: usize,
    stage: Stage,
    replies: u32,
    identity_kept: bool,
}

fn pick(rng: &mut Rng, options: &[usize]) -> Option<usize> {
    if options.is_empty() {
        None
    } else {
        Some(options[rng.below(options.len() as u64) as usize])
    }
}

/// One seeded schedule of arriving Worker fetches interleaved with isolate
/// activity and pool completions. `Ok((saw_reschedule, saw_isolate_run))`
/// records coverage; `Err` reports an invariant violation.
fn run(seed: u64, bug: Bug) -> Result<(bool, bool), String> {
    let mut rng = Rng(seed);
    let cells = (rng.below(3) + 2) as usize; // 2..=4
    let count = (rng.below(6) + 4) as usize; // 4..=9
    let slots = (rng.below(2) + 1) as usize; // 1..=2

    let mut active = vec![false; cells];
    let mut pool = Pool::new(slots, bug);
    let mut fetches: Vec<Fetch> = (0..count as u32)
        .map(|id| Fetch {
            id,
            cell: rng.below(cells as u64) as usize,
            stage: Stage::Pending,
            replies: 0,
            identity_kept: false,
        })
        .collect();
    let mut arrived = vec![false; count];
    let mut saw_reschedule = false;
    let mut saw_isolate_run = false;

    // Phase 1: interleave arrivals, isolate toggles, and pool completions.
    let mut steps = 0u64;
    while arrived.iter().any(|a| !a) {
        steps += 1;
        if steps > 1_000_000 {
            return Err(format!("seed {seed}: schedule did not drain arrivals"));
        }
        match rng.below(3) {
            0 => {
                let cell = rng.below(cells as u64) as usize;
                active[cell] = !active[cell];
            }
            1 => {
                let unarrived: Vec<usize> = (0..count).filter(|&i| !arrived[i]).collect();
                if let Some(i) = pick(&mut rng, &unarrived) {
                    arrived[i] = true;
                    let cell = fetches[i].cell;
                    match route(active[cell], bug) {
                        Route::RunOnIsolate => {
                            if active[cell] {
                                return Err(format!(
                                    "seed {seed}: routed a worker onto an active isolate"
                                ));
                            }
                            saw_isolate_run = true;
                            fetches[i].replies += 1;
                            fetches[i].stage = Stage::Done;
                        }
                        Route::RunNested => {
                            return Err(format!(
                                "seed {seed}: worker ran nested on an active isolate \
                                 (WORKER-NEVER-NESTED)"
                            ));
                        }
                        Route::Reject => fetches[i].stage = Stage::Rejected,
                        Route::RescheduleToPool => {
                            saw_reschedule = true;
                            fetches[i].identity_kept = bug != Bug::DropIdentity;
                            pool.admit(fetches[i].id);
                        }
                    }
                }
            }
            _ => {
                if !pool.running.is_empty() {
                    let id = pool.running[rng.below(pool.running.len() as u64) as usize];
                    pool.complete(id);
                    if let Some(f) = fetches.iter_mut().find(|f| f.id == id) {
                        if f.identity_kept {
                            f.replies += 1;
                        }
                        f.stage = Stage::Done;
                    }
                }
            }
        }
    }

    // Phase 2: drain the pool to quiescence.
    while !pool.idle() {
        let id = pool.running[0];
        pool.complete(id);
        if let Some(f) = fetches.iter_mut().find(|f| f.id == id) {
            if f.identity_kept {
                f.replies += 1;
            }
            f.stage = Stage::Done;
        }
    }

    // PROGRESS: every request answered exactly once.
    for f in &fetches {
        match f.stage {
            Stage::Done if f.replies == 1 => {}
            Stage::Done => {
                return Err(format!(
                    "seed {seed}: fetch {} answered {} times (PROGRESS)",
                    f.id, f.replies
                ));
            }
            Stage::Rejected => {
                return Err(format!(
                    "seed {seed}: fetch {} was rejected (PROGRESS)",
                    f.id
                ));
            }
            Stage::Pending => {
                return Err(format!("seed {seed}: fetch {} never completed", f.id));
            }
        }
    }
    Ok((saw_reschedule, saw_isolate_run))
}

/// Completions the pool serves before the fast request (queued first) starts,
/// with `blockers` stuck requests queued behind it. FIFO is independent of
/// `blockers`; LIFO grows with it.
fn fast_request_wait(blockers: usize, bug: Bug) -> usize {
    const FAST: Req = 0;
    let mut pool = Pool::new(1, bug);
    pool.admit(Req::MAX); // the slot is occupied by an in-flight request
    pool.admit(FAST); // fast request queues first
    for blocker in 1..=blockers as u32 {
        pool.admit(blocker);
    }
    let mut completions = 0;
    while !pool.is_running(FAST) {
        let current = pool.running[0];
        pool.complete(current);
        completions += 1;
        if completions > blockers + 2 {
            break; // starved: served only after every blocker
        }
    }
    completions
}

/// A fast request must complete within a fixed bound no matter how many stuck
/// requests sit behind it.
const STARVATION_BOUND: usize = 1;

#[test]
fn worker_pool_boundary_upholds_progress_and_never_nests() {
    let mut saw = (false, false);
    for seed in 0..5_000 {
        let cover = run(seed, Bug::None).unwrap_or_else(|error| panic!("{error}"));
        saw.0 |= cover.0;
        saw.1 |= cover.1;
    }
    assert_eq!(
        saw,
        (true, true),
        "the schedule must exercise both isolate fast-path and pool reschedule"
    );
}

#[test]
fn reject_on_collision_tooth_is_caught() {
    assert!(
        (0..5_000).any(|seed| run(seed, Bug::RejectOnCollision).is_err()),
        "rejecting a colliding worker instead of rescheduling must be caught"
    );
}

#[test]
fn run_nested_tooth_is_caught() {
    assert!(
        (0..5_000).any(|seed| run(seed, Bug::RunNested).is_err()),
        "running a worker nested on an active isolate must be caught"
    );
}

#[test]
fn drop_identity_tooth_is_caught() {
    assert!(
        (0..5_000).any(|seed| run(seed, Bug::DropIdentity).is_err()),
        "a reschedule that drops the reply identity must be caught"
    );
}

#[test]
fn fast_request_never_starves_behind_stuck_ones() {
    for blockers in 0..200 {
        assert!(
            fast_request_wait(blockers, Bug::None) <= STARVATION_BOUND,
            "a fast request must complete within {STARVATION_BOUND} once a slot frees, \
             independent of {blockers} stuck requests"
        );
    }
}

#[test]
fn unfair_pool_tooth_is_caught() {
    let blockers = 100;
    assert!(
        fast_request_wait(blockers, Bug::UnfairPool) > STARVATION_BOUND,
        "an unfair (LIFO) pool must let a fast request starve behind the stuck ones"
    );
}
