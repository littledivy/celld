//! The lazy-lease-shadow oracle, migrated verbatim from `tests/p0/p0f/src/
//! lazy.rs` — but driving the REAL decision (`celld_logic::lease`) instead of a
//! model copy. This is the golden decision table the live rollout validates
//! against: `celld`'s `LeaseLifecycleShadow` emits these snapshots over its
//! presence socket, and the record shape matches this corpus one-for-one
//! (wiki/lazy-lease-shadow-triage.md). Deleting p0f must not lose it, so it
//! moves here and now guards `lease::decide`, not a hand-copied reference.
//!
//! Shadow mode is a safe-rollout scaffold: it proposes an idle release without
//! acting, so CMCP can compare it against the still-authoritative continuous
//! lease before lazy mode becomes the default. That proposal (`shadow_release`)
//! and the lifecycle bookkeeping (`Machine`) are the only parts on top of the
//! authority decision, which is now `celld_logic::lease::decide` verbatim.

use celld_logic::lease::decide as lease_decide;
use celld_logic::lease::on_renew_rejected;
use celld_logic::lease::LeaseAction;
use celld_logic::lease::LeaseTick;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Continuous,
    Shadow,
    Lazy,
}

/// The exact model input `celld` records for one lifecycle tick — the shape the
/// runtime's shadow decisions serialize into.
#[derive(Clone, Copy, Debug)]
struct Snapshot {
    mode: Mode,
    active_cells: usize,
    serving_cells: usize,
    idle_ms: u64,
    linger_ms: u64,
    lease_active: bool,
    elapsed_since_ok_ms: u64,
    elapsed_since_renew_ms: u64,
    ttl_ms: u64,
    shadow_release_reported: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outcome {
    shadow_release: bool,
    action: LeaseAction,
}

/// The whole point: the authority decision is `lease::decide` (real code), the
/// shadow-release proposal is the only thing layered on top. Input validation
/// is kept as a guard on the randomized exploration below.
fn decide(s: Snapshot) -> Result<Outcome, String> {
    if s.ttl_ms == 0 {
        return Err("TTL must be positive".into());
    }
    if s.serving_cells > s.active_cells {
        return Err("serving cells exceed active lifecycle references".into());
    }
    if s.serving_cells > 0 && !s.lease_active {
        return Err("a serving cell has no node lease".into());
    }
    let idle_long_enough = s.active_cells == 0 && s.idle_ms >= s.linger_ms;
    let shadow_release =
        s.mode == Mode::Shadow && idle_long_enough && !s.shadow_release_reported;
    let action = lease_decide(&LeaseTick {
        lease_held: s.lease_active,
        active_cells: s.active_cells,
        idle_long_enough,
        elapsed_since_ok_ms: s.elapsed_since_ok_ms,
        elapsed_since_renew_ms: s.elapsed_since_renew_ms,
        ttl_ms: s.ttl_ms,
        lazy: s.mode == Mode::Lazy,
    });
    let outcome = Outcome { shadow_release, action };
    validate(s, outcome)?;
    Ok(outcome)
}

/// The shadow scaffold's own invariants: a proposal is well-formed, shadow mode
/// never changes authority, and a serving lifecycle never silently loses it.
fn validate(s: Snapshot, o: Outcome) -> Result<(), String> {
    if o.shadow_release
        && (s.mode != Mode::Shadow
            || s.active_cells != 0
            || s.idle_ms < s.linger_ms
            || s.shadow_release_reported)
    {
        return Err("invalid shadow release proposal".into());
    }
    if s.mode == Mode::Shadow && o.action == LeaseAction::Release {
        return Err("shadow mode changed authority".into());
    }
    if o.action == LeaseAction::Release && s.active_cells != 0 {
        return Err("released a lease with active cells".into());
    }
    if o.action == LeaseAction::NoLease && s.lease_active {
        return Err("ignored an active lease".into());
    }
    if s.serving_cells > 0
        && matches!(o.action, LeaseAction::NoLease | LeaseAction::Release)
    {
        return Err("serving lifecycle lost authority without fencing".into());
    }
    Ok(())
}

/// One golden case: a snapshot celld observed (or could) and the decision the
/// rollout requires. Verbatim from the committed p0f corpus.
struct Case {
    name: &'static str,
    snap: Snapshot,
    want: Outcome,
}

const HOLD: LeaseAction = LeaseAction::Hold;
const RENEW: LeaseAction = LeaseAction::Renew;
const RELEASE: LeaseAction = LeaseAction::Release;
const FENCE: LeaseAction = LeaseAction::Fence;
const NO_LEASE: LeaseAction = LeaseAction::NoLease;

fn snap(
    mode: Mode,
    (active, serving): (usize, usize),
    (idle, linger): (u64, u64),
    lease_active: bool,
    (ok, renew): (u64, u64),
    ttl: u64,
    reported: bool,
) -> Snapshot {
    Snapshot {
        mode,
        active_cells: active,
        serving_cells: serving,
        idle_ms: idle,
        linger_ms: linger,
        lease_active,
        elapsed_since_ok_ms: ok,
        elapsed_since_renew_ms: renew,
        ttl_ms: ttl,
        shadow_release_reported: reported,
    }
}

fn want(shadow_release: bool, action: LeaseAction) -> Outcome {
    Outcome { shadow_release, action }
}

fn corpus() -> Vec<Case> {
    use Mode::Continuous;
    use Mode::Lazy;
    use Mode::Shadow;
    vec![
        Case {
            name: "first idle shadow observation proposes but does not release",
            snap: snap(Shadow, (0, 0), (0, 0), true, (0, 0), 1000, false),
            want: want(true, HOLD),
        },
        Case {
            name: "duplicate idle shadow ticks are deduplicated",
            snap: snap(Shadow, (0, 0), (400, 0), true, (400, 400), 1000, true),
            want: want(false, RENEW),
        },
        Case {
            name: "activation clears a prior shadow release proposal",
            snap: snap(Shadow, (1, 1), (0, 0), true, (100, 100), 1000, false),
            want: want(false, HOLD),
        },
        Case {
            name: "lazy idle lifecycle releases before an expired lease fences",
            snap: snap(Lazy, (0, 0), (1200, 0), true, (1200, 1200), 1000, false),
            want: want(false, RELEASE),
        },
        Case {
            name: "linger holds an otherwise idle lazy lease",
            snap: snap(Lazy, (0, 0), (500, 1000), true, (500, 500), 3000, false),
            want: want(false, HOLD),
        },
        Case {
            name: "active owner renews",
            snap: snap(Lazy, (2, 1), (0, 0), true, (400, 400), 1000, false),
            want: want(false, RENEW),
        },
        Case {
            name: "active owner self-fences after renewal deadline",
            snap: snap(Lazy, (1, 1), (0, 0), true, (1001, 1001), 1000, false),
            want: want(false, FENCE),
        },
        Case {
            name: "expired inactive lazy lease drops during linger",
            snap: snap(Lazy, (0, 0), (500, 1000), true, (1001, 1001), 1000, false),
            want: want(false, RELEASE),
        },
        Case {
            name: "activation may wait before the first lease exists",
            snap: snap(Lazy, (1, 0), (0, 0), false, (0, 0), 1000, false),
            want: want(false, NO_LEASE),
        },
        Case {
            name: "continuous idle owner still self-fences",
            snap: snap(Continuous, (0, 0), (2000, 0), true, (1001, 1001), 1000, false),
            want: want(false, FENCE),
        },
    ]
}

/// A renewal CAS outcome the executor feeds back.
#[derive(Clone, Copy)]
enum Renew {
    Success,
    Taken,
    Error,
}

/// The lifecycle-bookkeeping state the shadow rollout drives the decision from —
/// activation/serving reference counts, monotonic timestamps, and the fence
/// latch. Ported from p0f; the decision it calls each tick is now real code.
struct Machine {
    mode: Mode,
    active: usize,
    serving: usize,
    pending: usize,
    now_ms: u64,
    last_inactive_ms: u64,
    last_ok_ms: u64,
    last_renew_ms: u64,
    ttl_ms: u64,
    linger_ms: u64,
    lease: bool,
    reported: bool,
    exited: bool,
    releases: u64,
    fences: u64,
}

impl Machine {
    fn new(mode: Mode, ttl_ms: u64, linger_ms: u64) -> Self {
        Self {
            mode,
            active: 0,
            serving: 0,
            pending: 0,
            now_ms: 0,
            last_inactive_ms: 0,
            last_ok_ms: 0,
            last_renew_ms: 0,
            ttl_ms,
            linger_ms,
            lease: mode != Mode::Lazy,
            reported: false,
            exited: false,
            releases: 0,
            fences: 0,
        }
    }

    fn begin(&mut self, acquires: bool) {
        if self.exited {
            return;
        }
        self.active += 1;
        self.pending += 1;
        self.reported = false;
        if !self.lease {
            if acquires {
                self.lease = true;
                self.last_ok_ms = self.now_ms;
            } else {
                self.abort();
            }
        }
    }

    fn commit(&mut self) {
        if self.exited || self.pending == 0 || !self.lease {
            return;
        }
        self.pending -= 1;
        self.serving += 1;
    }

    fn abort(&mut self) {
        if self.exited || self.pending == 0 {
            return;
        }
        self.pending -= 1;
        self.deref();
    }

    fn hibernate(&mut self) {
        if self.exited || self.serving == 0 {
            return;
        }
        self.serving -= 1;
        self.deref();
    }

    fn deref(&mut self) {
        self.active -= 1;
        if self.active == 0 {
            self.last_inactive_ms = self.now_ms;
        }
    }

    fn fence(&mut self) {
        self.exited = true;
        self.lease = false;
        self.active = 0;
        self.serving = 0;
        self.pending = 0;
        self.fences += 1;
    }

    fn tick(&mut self, renew: Renew) -> Result<(), String> {
        if self.exited {
            return Ok(());
        }
        let s = Snapshot {
            mode: self.mode,
            active_cells: self.active,
            serving_cells: self.serving,
            idle_ms: self.now_ms.saturating_sub(self.last_inactive_ms),
            linger_ms: self.linger_ms,
            lease_active: self.lease,
            elapsed_since_ok_ms: self.now_ms.saturating_sub(self.last_ok_ms),
            elapsed_since_renew_ms: self.now_ms.saturating_sub(self.last_renew_ms),
            ttl_ms: self.ttl_ms,
            shadow_release_reported: self.reported,
        };
        let o = decide(s)?;
        if o.shadow_release {
            self.reported = true;
        }
        match o.action {
            LeaseAction::NoLease | LeaseAction::Hold => {}
            LeaseAction::Release => {
                self.lease = false;
                self.releases += 1;
            }
            LeaseAction::Fence => self.fence(),
            LeaseAction::Renew => {
                self.last_renew_ms = self.now_ms;
                match renew {
                    Renew::Success => self.last_ok_ms = self.now_ms,
                    // The rejection choice is real code too.
                    Renew::Taken => {
                        match on_renew_rejected(self.active, self.mode == Mode::Lazy) {
                            LeaseAction::Fence => self.fence(),
                            LeaseAction::Release => {
                                self.lease = false;
                                self.releases += 1;
                            }
                            _ => unreachable!("rejection is fence or release"),
                        }
                    }
                    Renew::Error => {}
                }
            }
        }
        self.check()
    }

    fn check(&self) -> Result<(), String> {
        if self.active != self.serving + self.pending {
            return Err("active refs != serving + pending".into());
        }
        if self.serving > 0 && (!self.lease || self.exited) {
            return Err("a serving lifecycle survived without authority".into());
        }
        if self.mode == Mode::Shadow && self.releases > 0 {
            return Err("shadow mode released authoritative state".into());
        }
        if self.exited && (self.active > 0 || self.serving > 0 || self.pending > 0) {
            return Err("a fenced process retained lifecycle references".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rng;

    // The golden table the live rollout validates against, now checked against
    // the real `lease::decide` — a copy drift between celld's shipped decision
    // and this oracle fails here.
    #[test]
    fn corpus_matches_the_real_lease_decision() {
        for c in corpus() {
            let got = decide(c.snap).unwrap_or_else(|e| panic!("{}: {e}", c.name));
            assert_eq!(got, c.want, "{}", c.name);
        }
    }

    // Every reachable snapshot decides without tripping an input or proposal
    // invariant — the exploration p0f ran, driving real code.
    #[test]
    fn randomized_snapshots_never_violate_an_invariant() {
        let mut rng = Rng(0x1a2e_1ea5_e5ca_d0ff);
        for _ in 0..200_000 {
            let mode = match rng.below(3) {
                0 => Mode::Continuous,
                1 => Mode::Shadow,
                _ => Mode::Lazy,
            };
            let active = rng.below(5) as usize;
            let serving = rng.below(active as u64 + 1) as usize;
            let lease = serving > 0 || rng.below(4) != 0;
            let s = Snapshot {
                mode,
                active_cells: active,
                serving_cells: serving,
                idle_ms: rng.below(20_000),
                linger_ms: rng.below(10_000),
                lease_active: lease,
                elapsed_since_ok_ms: rng.below(20_000),
                elapsed_since_renew_ms: rng.below(20_000),
                ttl_ms: rng.below(9_999) + 1,
                shadow_release_reported: rng.below(2) == 0,
            };
            decide(s).unwrap_or_else(|e| panic!("{s:?}: {e}"));
        }
    }

    // The lifecycle machine holds its bookkeeping invariants across long random
    // schedules of activation / serving / hibernation / renewal outcomes.
    #[test]
    fn lifecycle_schedules_hold_their_invariants() {
        for seed in 0..2_000u64 {
            let mode = match seed % 3 {
                0 => Mode::Continuous,
                1 => Mode::Shadow,
                _ => Mode::Lazy,
            };
            let mut m = Machine::new(mode, 1_000, seed % 1_500);
            let mut rng = Rng(seed ^ 0x1a2e_c1fc_1e00_0001);
            for _ in 0..300 {
                m.now_ms += rng.below(79) + 1;
                match rng.below(100) {
                    0..=24 => m.begin(rng.below(100) < 85),
                    25..=39 => m.commit(),
                    40..=49 => m.abort(),
                    50..=69 => m.hibernate(),
                    _ => {}
                }
                let renew = match rng.below(10) {
                    0 => Renew::Taken,
                    1..=3 => Renew::Error,
                    _ => Renew::Success,
                };
                m.tick(renew).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
                if m.exited {
                    m = Machine::new(mode, 1_000, seed % 1_500);
                }
            }
        }
    }

    // A lazy node idle from birth performs no authoritative write and quietly
    // releases — the idle-economics guarantee, end to end.
    #[test]
    fn idle_lazy_process_releases_without_fencing() {
        let mut m = Machine::new(Mode::Lazy, 1_000, 0);
        for _ in 0..20 {
            m.now_ms += 250;
            m.tick(Renew::Success).unwrap();
        }
        assert!(!m.lease);
        assert!(!m.exited);
    }

    // A serving snapshot with no lease is rejected before it can reach the
    // decision — the guard p0f relied on.
    #[test]
    fn serving_without_a_lease_is_rejected() {
        let s = snap(Mode::Lazy, (1, 1), (0, 0), false, (0, 0), 1000, false);
        assert_eq!(decide(s).unwrap_err(), "a serving cell has no node lease");
    }
}
