//! Seeded activation-transaction schedules over the shipping lifecycle core.
//!
//! Ownership is necessary but not sufficient for residency. A cold activation
//! commits in this order:
//!
//!   ownership -> restore -> runtime startup -> registry publication -> resident
//!
//! Restore, runtime startup, and publication may each fail. Such a failure must
//! leave retryable activation debt, release the attempt's admission reservation,
//! and publish neither a route nor resident accounting. This is the lifecycle
//! invariant behind the release-lab regression where a failed actor-name restore
//! left a dead sender in the registry.

use celld_coord::lifecycle::{Cell, Effect, Event, Phase};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bug {
    None,
    PublishAfterOwnership,
    PublishAfterRestore,
}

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
        self.next() % n
    }
}

struct Faults {
    restore: u64,
    runtime: u64,
    publish: u64,
}

struct Executor {
    cell: Cell,
    faults: Faults,
    registry_published: bool,
    resident_accounted: bool,
    reservation_held: bool,
    saw_restore_failure: bool,
    saw_runtime_failure: bool,
    saw_publish_failure: bool,
    bug: Bug,
}

impl Executor {
    fn new(seed: u64, bug: Bug) -> Self {
        let mut rng = Rng(seed);
        Self {
            cell: Cell::new("node-a"),
            faults: Faults {
                restore: rng.below(4),
                runtime: rng.below(4),
                publish: rng.below(4),
            },
            registry_published: false,
            resident_accounted: false,
            reservation_held: false,
            saw_restore_failure: false,
            saw_runtime_failure: false,
            saw_publish_failure: false,
            bug,
        }
    }

    fn invariant(&self, seed: u64, point: &str) -> Result<(), String> {
        if self.cell.resident != self.registry_published
            || self.cell.serving != self.registry_published
            || self.resident_accounted != self.registry_published
        {
            return Err(format!(
                "seed {seed} at {point}: resident={} serving={} registry={} accounted={}",
                self.cell.resident,
                self.cell.serving,
                self.registry_published,
                self.resident_accounted,
            ));
        }
        if self.registry_published && !matches!(self.cell.phase, Phase::Owned { .. }) {
            return Err(format!(
                "seed {seed} at {point}: a non-owner published a resident"
            ));
        }
        Ok(())
    }

    fn fail_attempt(&mut self) {
        // Mirrors the production RAII reservation: every error path drops it.
        self.reservation_held = false;
    }

    fn perform(&mut self, effect: Effect, seed: u64) -> Result<Option<Event>, String> {
        let next = match effect {
            Effect::Get => Some(Event::GetMissing),
            Effect::IndexCellMarker { .. } => None,
            Effect::CasCreate { epoch } => Some(Event::CasOk {
                epoch,
                etag: "etag-1".into(),
            }),
            Effect::RestoreTruth { .. } => {
                if self.bug == Bug::PublishAfterOwnership {
                    self.registry_published = true;
                    self.resident_accounted = true;
                }
                if self.faults.restore > 0 {
                    self.faults.restore -= 1;
                    self.saw_restore_failure = true;
                    self.fail_attempt();
                    Some(Event::RestoreFailed)
                } else {
                    Some(Event::RestoreOk { alarm: None })
                }
            }
            Effect::StartRuntime { .. } => {
                if self.bug == Bug::PublishAfterRestore {
                    self.registry_published = true;
                    self.resident_accounted = true;
                }
                if self.faults.runtime > 0 {
                    self.faults.runtime -= 1;
                    self.saw_runtime_failure = true;
                    self.fail_attempt();
                    Some(Event::RuntimeFailed)
                } else {
                    Some(Event::RuntimeReady)
                }
            }
            Effect::PublishResident { .. } => {
                if self.faults.publish > 0 {
                    self.faults.publish -= 1;
                    self.saw_publish_failure = true;
                    self.fail_attempt();
                    Some(Event::PublishFailed)
                } else {
                    Some(Event::PublishOk)
                }
            }
            Effect::StartServing { .. } => {
                if !self.registry_published {
                    return Err(format!(
                        "seed {seed}: serving started before registry publication"
                    ));
                }
                None
            }
            Effect::DeleteWakeEntries => None,
            unexpected => {
                return Err(format!(
                    "seed {seed}: unexpected activation effect {unexpected:?}"
                ));
            }
        };
        self.invariant(seed, "after effect")?;
        Ok(next)
    }

    fn pump(&mut self, seed: u64, first: Event) -> Result<(), String> {
        let mut queue = VecDeque::from([first]);
        while let Some(event) = queue.pop_front() {
            let publish_ok = event == Event::PublishOk;
            if publish_ok {
                // Publication + accounting are the activation commit. The
                // core observes their atomic success as PublishOk.
                self.registry_published = true;
                self.resident_accounted = true;
                self.reservation_held = false;
            }
            let effects = self.cell.on_event(0, 0, event);
            if publish_ok && !self.cell.ready() {
                return Err(format!("seed {seed}: PublishOk did not commit residency"));
            }
            self.invariant(seed, "after event")?;
            for effect in effects {
                if let Some(next) = self.perform(effect, seed)? {
                    queue.push_back(next);
                }
            }
        }
        Ok(())
    }
}

fn run(seed: u64, bug: Bug) -> Result<(bool, bool, bool), String> {
    let mut executor = Executor::new(seed, bug);
    executor.reservation_held = true;
    executor.pump(seed, Event::Activate)?;

    for attempt in 1..=32 {
        if executor.cell.ready() {
            if executor.reservation_held {
                return Err(format!(
                    "seed {seed}: committed attempt retained its reservation"
                ));
            }
            return Ok((
                executor.saw_restore_failure,
                executor.saw_runtime_failure,
                executor.saw_publish_failure,
            ));
        }
        if executor.reservation_held {
            return Err(format!(
                "seed {seed} attempt {attempt}: failed activation retained its reservation"
            ));
        }
        if executor.registry_published || executor.resident_accounted {
            return Err(format!(
                "seed {seed} attempt {attempt}: failed activation leaked a resident"
            ));
        }

        // A later request/tick retries activation debt. Admission grants a new
        // reservation for this attempt; a failure must release it again.
        executor.reservation_held = true;
        executor.pump(seed, Event::Tick)?;
    }
    Err(format!("seed {seed}: activation debt did not converge"))
}

#[test]
fn activation_failures_never_publish_and_retry_to_residency() {
    let mut saw = (false, false, false);
    for seed in 0..5_000 {
        let failures = run(seed, Bug::None).unwrap_or_else(|error| panic!("{error}"));
        saw.0 |= failures.0;
        saw.1 |= failures.1;
        saw.2 |= failures.2;
    }
    assert_eq!(
        saw,
        (true, true, true),
        "all activation boundaries must be faulted"
    );
}

#[test]
fn publishing_after_ownership_tooth_is_caught() {
    assert!(run(0, Bug::PublishAfterOwnership).is_err());
}

#[test]
fn publishing_after_restore_tooth_is_caught() {
    assert!(run(0, Bug::PublishAfterRestore).is_err());
}
