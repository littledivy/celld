use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Continuous,
    Shadow,
    Lazy,
}

#[derive(Clone, Copy, Debug, Deserialize)]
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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum AuthorityAction {
    NoLease,
    Hold,
    Renew,
    Release,
    Fence,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
struct Outcome {
    shadow_release: bool,
    authority_action: AuthorityAction,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    invariant: String,
    snapshot: Snapshot,
    expected: Outcome,
}

#[derive(Debug, Deserialize)]
struct Corpus {
    version: u64,
    cases: Vec<Case>,
}

#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub corpus_cases: usize,
    pub random_snapshots: u64,
    pub random_transitions: u64,
    pub shadow_releases: u64,
    pub lifecycle_releases: u64,
    pub lifecycle_fences: u64,
}

#[derive(Clone, Copy, Debug)]
enum RenewResult {
    Success,
    Taken,
    Error,
}

#[derive(Debug)]
struct Machine {
    mode: Mode,
    active_cells: usize,
    serving_cells: usize,
    pending_activations: usize,
    now_ms: u64,
    last_inactive_ms: u64,
    last_ok_ms: u64,
    last_renew_attempt_ms: u64,
    ttl_ms: u64,
    linger_ms: u64,
    lease_active: bool,
    shadow_release_reported: bool,
    exited: bool,
    class_a_writes: u64,
    release_count: u64,
    fence_count: u64,
    shadow_release_count: u64,
}

impl Machine {
    fn new(mode: Mode, ttl_ms: u64, linger_ms: u64) -> Self {
        let lease_active = mode != Mode::Lazy;
        Self {
            mode,
            active_cells: 0,
            serving_cells: 0,
            pending_activations: 0,
            now_ms: 0,
            last_inactive_ms: 0,
            last_ok_ms: 0,
            last_renew_attempt_ms: 0,
            ttl_ms,
            linger_ms,
            lease_active,
            shadow_release_reported: false,
            exited: false,
            class_a_writes: u64::from(lease_active),
            release_count: 0,
            fence_count: 0,
            shadow_release_count: 0,
        }
    }

    fn begin_activation(&mut self, acquire_succeeds: bool) {
        if self.exited {
            return;
        }
        self.active_cells += 1;
        self.pending_activations += 1;
        self.shadow_release_reported = false;
        if !self.lease_active {
            self.class_a_writes += 1;
            if acquire_succeeds {
                self.lease_active = true;
                self.last_ok_ms = self.now_ms;
            } else {
                self.abort_activation();
            }
        }
    }

    fn commit_activation(&mut self) {
        if self.exited || self.pending_activations == 0 || !self.lease_active {
            return;
        }
        self.pending_activations -= 1;
        self.serving_cells += 1;
    }

    fn abort_activation(&mut self) {
        if self.exited || self.pending_activations == 0 {
            return;
        }
        self.pending_activations -= 1;
        self.release_reference();
    }

    fn hibernate(&mut self) {
        if self.exited || self.serving_cells == 0 {
            return;
        }
        self.serving_cells -= 1;
        self.release_reference();
    }

    fn release_reference(&mut self) {
        self.active_cells -= 1;
        if self.active_cells == 0 {
            self.last_inactive_ms = self.now_ms;
        }
    }

    fn tick(&mut self, renew_result: RenewResult) -> Result<(), String> {
        if self.exited {
            return Ok(());
        }
        let snapshot = Snapshot {
            mode: self.mode,
            active_cells: self.active_cells,
            serving_cells: self.serving_cells,
            idle_ms: self.now_ms.saturating_sub(self.last_inactive_ms),
            linger_ms: self.linger_ms,
            lease_active: self.lease_active,
            elapsed_since_ok_ms: self.now_ms.saturating_sub(self.last_ok_ms),
            elapsed_since_renew_ms: self.now_ms.saturating_sub(self.last_renew_attempt_ms),
            ttl_ms: self.ttl_ms,
            shadow_release_reported: self.shadow_release_reported,
        };
        let outcome = decide(snapshot)?;
        if outcome.shadow_release {
            self.shadow_release_reported = true;
            self.shadow_release_count += 1;
        }
        match outcome.authority_action {
            AuthorityAction::NoLease | AuthorityAction::Hold => {}
            AuthorityAction::Release => {
                self.lease_active = false;
                self.release_count += 1;
            }
            AuthorityAction::Fence => self.fence(),
            AuthorityAction::Renew => {
                self.last_renew_attempt_ms = self.now_ms;
                self.class_a_writes += 1;
                match renew_result {
                    RenewResult::Success => self.last_ok_ms = self.now_ms,
                    RenewResult::Taken if self.active_cells > 0 || self.mode != Mode::Lazy => {
                        self.fence()
                    }
                    RenewResult::Taken => {
                        self.lease_active = false;
                        self.release_count += 1;
                    }
                    RenewResult::Error => {}
                }
            }
        }
        self.validate()
    }

    fn fence(&mut self) {
        self.exited = true;
        self.lease_active = false;
        self.active_cells = 0;
        self.serving_cells = 0;
        self.pending_activations = 0;
        self.fence_count += 1;
    }

    fn validate(&self) -> Result<(), String> {
        if self.active_cells != self.serving_cells + self.pending_activations {
            return Err("active references do not match serving and pending cells".into());
        }
        if self.serving_cells > 0 && (!self.lease_active || self.exited) {
            return Err("a serving lifecycle survived without authority".into());
        }
        if self.mode == Mode::Shadow && self.release_count > 0 {
            return Err("shadow mode released authoritative state".into());
        }
        if self.exited
            && (self.active_cells > 0 || self.serving_cells > 0 || self.pending_activations > 0)
        {
            return Err("a fenced process retained lifecycle references".into());
        }
        Ok(())
    }
}

fn decide(snapshot: Snapshot) -> Result<Outcome, String> {
    if snapshot.ttl_ms == 0 {
        return Err("TTL must be positive".into());
    }
    if snapshot.serving_cells > snapshot.active_cells {
        return Err("serving cells exceed active lifecycle references".into());
    }
    if snapshot.serving_cells > 0 && !snapshot.lease_active {
        return Err("a serving cell has no node lease".into());
    }

    let idle_long_enough = snapshot.active_cells == 0 && snapshot.idle_ms >= snapshot.linger_ms;
    let shadow_release =
        snapshot.mode == Mode::Shadow && idle_long_enough && !snapshot.shadow_release_reported;
    let authority_action = if !snapshot.lease_active {
        AuthorityAction::NoLease
    } else if snapshot.mode == Mode::Lazy && idle_long_enough {
        AuthorityAction::Release
    } else if snapshot.elapsed_since_ok_ms > snapshot.ttl_ms {
        if snapshot.active_cells > 0 || snapshot.mode != Mode::Lazy {
            AuthorityAction::Fence
        } else {
            AuthorityAction::Release
        }
    } else if snapshot.elapsed_since_renew_ms >= snapshot.ttl_ms / 3 {
        AuthorityAction::Renew
    } else {
        AuthorityAction::Hold
    };
    let outcome = Outcome {
        shadow_release,
        authority_action,
    };
    validate(snapshot, outcome)?;
    Ok(outcome)
}

fn validate(snapshot: Snapshot, outcome: Outcome) -> Result<(), String> {
    if outcome.shadow_release
        && (snapshot.mode != Mode::Shadow
            || snapshot.active_cells != 0
            || snapshot.idle_ms < snapshot.linger_ms
            || snapshot.shadow_release_reported)
    {
        return Err("invalid shadow release proposal".into());
    }
    if snapshot.mode == Mode::Shadow && outcome.authority_action == AuthorityAction::Release {
        return Err("shadow mode changed authority".into());
    }
    if outcome.authority_action == AuthorityAction::Release && snapshot.active_cells != 0 {
        return Err("released a lease with active cells".into());
    }
    if outcome.authority_action == AuthorityAction::NoLease && snapshot.lease_active {
        return Err("ignored an active lease".into());
    }
    if snapshot.serving_cells > 0
        && matches!(
            outcome.authority_action,
            AuthorityAction::NoLease | AuthorityAction::Release
        )
    {
        return Err("serving lifecycle lost authority without fencing".into());
    }
    Ok(())
}

pub fn run(runs: u64, steps: usize) -> Result<Stats, String> {
    let corpus: Corpus = serde_json::from_str(include_str!("../corpus/lazy-lease-shadow.json"))
        .map_err(|error| format!("decode lazy shadow corpus: {error}"))?;
    if corpus.version != 1 {
        return Err(format!(
            "unsupported lazy shadow corpus version {}",
            corpus.version
        ));
    }
    let mut shadow_releases = 0;
    for case in &corpus.cases {
        let actual = decide(case.snapshot)
            .map_err(|error| format!("case {:?} ({}): {error}", case.name, case.invariant))?;
        if actual != case.expected {
            return Err(format!(
                "case {:?} ({}): expected {:?}, got {:?}",
                case.name, case.invariant, case.expected, actual,
            ));
        }
        shadow_releases += if actual.shadow_release { 1 } else { 0 };
    }

    let mut random_snapshots = 0;
    let mut random_transitions = 0;
    let mut lifecycle_releases = 0;
    let mut lifecycle_fences = 0;
    for seed in 0..runs {
        let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0x1a2e_1ea5_e5ca_d0ff);
        for _ in 0..steps {
            let mode = match rng.gen_range(0..3) {
                0 => Mode::Continuous,
                1 => Mode::Shadow,
                _ => Mode::Lazy,
            };
            let active_cells = rng.gen_range(0..5);
            let serving_cells = rng.gen_range(0..=active_cells);
            let lease_active = serving_cells > 0 || rng.gen_bool(0.75);
            let ttl_ms = rng.gen_range(1..10_000);
            let snapshot = Snapshot {
                mode,
                active_cells,
                serving_cells,
                idle_ms: rng.gen_range(0..20_000),
                linger_ms: rng.gen_range(0..10_000),
                lease_active,
                elapsed_since_ok_ms: rng.gen_range(0..20_000),
                elapsed_since_renew_ms: rng.gen_range(0..20_000),
                ttl_ms,
                shadow_release_reported: rng.gen_bool(0.5),
            };
            let outcome = decide(snapshot)
                .map_err(|error| format!("seed {seed} snapshot {snapshot:?}: {error}"))?;
            shadow_releases += if outcome.shadow_release { 1 } else { 0 };
            random_snapshots += 1;
        }

        let mode = match seed % 3 {
            0 => Mode::Continuous,
            1 => Mode::Shadow,
            _ => Mode::Lazy,
        };
        let mut machine = Machine::new(mode, 1_000, seed % 1_500);
        let mut lifecycle_rng = ChaCha8Rng::seed_from_u64(seed ^ 0x1a2e_c1fc_1e00_0001);
        for _ in 0..steps {
            machine.now_ms += lifecycle_rng.gen_range(1..80);
            match lifecycle_rng.gen_range(0..100) {
                0..=24 => machine.begin_activation(lifecycle_rng.gen_bool(0.85)),
                25..=39 => machine.commit_activation(),
                40..=49 => machine.abort_activation(),
                50..=69 => machine.hibernate(),
                _ => {}
            }
            let renew_result = match lifecycle_rng.gen_range(0..10) {
                0 => RenewResult::Taken,
                1..=3 => RenewResult::Error,
                _ => RenewResult::Success,
            };
            let prior_shadow_releases = machine.shadow_release_count;
            let prior_releases = machine.release_count;
            let prior_fences = machine.fence_count;
            machine
                .tick(renew_result)
                .map_err(|error| format!("lifecycle seed {seed}: {error}; {machine:?}"))?;
            shadow_releases += machine.shadow_release_count - prior_shadow_releases;
            lifecycle_releases += machine.release_count - prior_releases;
            lifecycle_fences += machine.fence_count - prior_fences;
            random_transitions += 1;
            if machine.exited {
                machine = Machine::new(mode, 1_000, seed % 1_500);
            }
        }
    }
    Ok(Stats {
        corpus_cases: corpus.cases.len(),
        random_snapshots,
        random_transitions,
        shadow_releases,
        lifecycle_releases,
        lifecycle_fences,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committed_corpus_matches_model() {
        let stats = run(0, 0).unwrap();
        assert_eq!(stats.corpus_cases, 10);
        assert_eq!(stats.random_snapshots, 0);
        assert_eq!(stats.random_transitions, 0);
    }

    #[test]
    fn idle_lazy_process_has_no_authoritative_writes() {
        let mut machine = Machine::new(Mode::Lazy, 1_000, 0);
        for _ in 0..20 {
            machine.now_ms += 250;
            machine.tick(RenewResult::Success).unwrap();
        }
        assert_eq!(machine.class_a_writes, 0);
        assert!(!machine.lease_active);
        assert!(!machine.exited);
    }

    #[test]
    fn activation_acquires_before_serving() {
        let mut machine = Machine::new(Mode::Lazy, 1_000, 0);
        machine.begin_activation(true);
        assert!(machine.lease_active);
        assert_eq!(machine.class_a_writes, 1);
        assert_eq!(machine.serving_cells, 0);
        machine.commit_activation();
        assert_eq!(machine.serving_cells, 1);
        machine.validate().unwrap();
    }

    #[test]
    fn invalid_serving_snapshot_is_rejected() {
        let snapshot = Snapshot {
            mode: Mode::Lazy,
            active_cells: 1,
            serving_cells: 1,
            idle_ms: 0,
            linger_ms: 0,
            lease_active: false,
            elapsed_since_ok_ms: 0,
            elapsed_since_renew_ms: 0,
            ttl_ms: 1000,
            shadow_release_reported: false,
        };
        assert_eq!(
            decide(snapshot).unwrap_err(),
            "a serving cell has no node lease"
        );
    }
}
