// The in-fleet replicated log tier, ground against the model.
//
// The decisions under test are the shipping ones — celld_logic::log_tier —
// and the invariants are tests/specs/CelldLogTier.tla's four, checked after
// every step of every seeded schedule:
//
//   INV-ACKED-COVERED   every acked frame is in the bucket or on EVERY
//     member of the current ensemble's fragment (obligation #3's budget);
//   INV-SEALED-COMPLETE a sealed record means the bucket is complete
//     through the certified cut (obligation #1's endpoint);
//   INV-RECORD-GATE     no record proves no fleet-durable acks past the
//     bucket (the mixed-fleet rule);
//   INV-TAKEOVER        a takeover that proceeded found a complete bucket.
//
// Teeth mirror the spec's Broken* configs one to one: a follower ignoring
// its seal mark (the zombie ack), a reconfiguration CAS without the
// force-tier (the uncovered empty joiner), a takeover that skips the record
// check, acks on local fsync alone (the gate-off seal trap, E1), and
// certifying from an unsealed member.

use celld_logic::log_tier::{
    ack_fleet_allowed, certify, create_record, finish_recovery, plan_reconfigure, start_recovery,
    takeover_gate, FollowerLog, LeaderView, LogRecord, LogState, Offset, TakeoverGate,
};
use celld_logic::NodeId;
use std::collections::{BTreeMap, BTreeSet};

const PEERS: [&str; 3] = ["p1", "p2", "p3"];
const MAX_OFFSET: Offset = 6;
const STEPS: u32 = 48;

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bug {
    None,
    /// The follower applies an append its seal mark refuses.
    FollowerIgnoresSeal,
    /// The reconfiguration CAS lands without the force-tier.
    ReconfigSkipsFlush,
    /// The takeover proceeds without consulting the log record.
    TakeoverIgnoresRecord,
    /// Acks mean the leader's local fsync alone — CELLD_OUTPUT_GATE=0
    /// without the tier.
    AckLocalOnly,
    /// Recovery certifies from a member nobody sealed.
    CertifyUnsealed,
}

/// Which protocol paths a seed exercised, so the suite can prove its
/// schedules are not all trivial successes.
#[derive(Clone, Copy, Default, Debug)]
struct Cover {
    fleet_acked: bool,
    bucket_acked: bool,
    reconfigured: bool,
    recovered: bool,
    takeover_absent: bool,
    takeover_sealed: bool,
    /// A fenced leader's append was refused by a seal mark.
    zombie_refused: bool,
    /// At leader death the ensemble held different ends — the torn tail
    /// certification must survive.
    torn_tail: bool,
}

impl Cover {
    fn merge(&mut self, other: Cover) {
        self.fleet_acked |= other.fleet_acked;
        self.bucket_acked |= other.bucket_acked;
        self.reconfigured |= other.reconfigured;
        self.recovered |= other.recovered;
        self.takeover_absent |= other.takeover_absent;
        self.takeover_sealed |= other.takeover_sealed;
        self.zombie_refused |= other.zombie_refused;
        self.torn_tail |= other.torn_tail;
    }

    fn complete(&self) -> bool {
        self.fleet_acked
            && self.bucket_acked
            && self.reconfigured
            && self.recovered
            && self.takeover_absent
            && self.takeover_sealed
            && self.zombie_refused
            && self.torn_tail
    }
}

struct Sim {
    record: Option<LogRecord>,
    /// Highest contiguous offset durable in the bucket.
    bucket: Offset,
    leader_alive: bool,
    log_end: Offset,
    view: Option<LeaderView>,
    acked: Offset,
    followers: BTreeMap<NodeId, FollowerLog>,
    proceeded: bool,
    cover: Cover,
}

impl Sim {
    fn new() -> Self {
        Sim {
            record: None,
            bucket: 0,
            leader_alive: true,
            log_end: 0,
            view: None,
            acked: 0,
            followers: BTreeMap::new(),
            proceeded: false,
            cover: Cover::default(),
        }
    }

    fn ensemble(rng: &mut Rng) -> BTreeSet<NodeId> {
        let mut ensemble = BTreeSet::new();
        ensemble.insert(PEERS[rng.below(3) as usize].to_string());
        if rng.below(2) == 0 {
            ensemble.insert(PEERS[rng.below(3) as usize].to_string());
        }
        ensemble
    }

    /// The leader's per-member confirmed ends: a member counts only at the
    /// leader's fragment epoch.
    fn ends(&self) -> BTreeMap<NodeId, Offset> {
        let view = self.view.as_ref().unwrap();
        self.followers
            .iter()
            .filter(|(_, log)| log.fragment_epoch == view.epoch)
            .map(|(node, log)| (node.clone(), log.end))
            .collect()
    }

    fn check(&self) -> Result<(), String> {
        for k in 1..=self.acked {
            let covered = k <= self.bucket
                || self.record.as_ref().is_some_and(|record| {
                    !record.ensemble.is_empty()
                        && record.ensemble.iter().all(|member| {
                            self.followers.get(member).is_some_and(|log| {
                                log.fragment_epoch == record.epoch && log.base < k && log.end >= k
                            })
                        })
                });
            if !covered {
                return Err(format!("INV-ACKED-COVERED: frame {k} is nowhere"));
            }
        }
        if let Some(record) = &self.record {
            if record.state == LogState::Sealed && self.acked > record.tiered {
                return Err(format!(
                    "INV-SEALED-COMPLETE: acked {} past cut {}",
                    self.acked, record.tiered
                ));
            }
        } else if self.acked > self.bucket {
            return Err(format!(
                "INV-RECORD-GATE: acked {} past bucket {} with no record",
                self.acked, self.bucket
            ));
        }
        if self.proceeded && self.acked > self.bucket {
            return Err(format!(
                "INV-TAKEOVER: proceeded with acked {} past bucket {}",
                self.acked, self.bucket
            ));
        }
        Ok(())
    }

    fn step(&mut self, rng: &mut Rng, bug: Bug) {
        match rng.below(12) {
            // Append: one frame fsync'd on the leader.
            0 => {
                if self.leader_alive && self.log_end < MAX_OFFSET {
                    self.log_end += 1;
                }
            }
            // Replicate one frame to one member.
            1 | 2 => {
                let Some(view) = &self.view else { return };
                if !self.leader_alive || view.ensemble.is_empty() {
                    return;
                }
                let pick = rng.below(view.ensemble.len() as u64) as usize;
                let member = view.ensemble.iter().nth(pick).unwrap().clone();
                let epoch = view.epoch;
                let log = self.followers.get_mut(&member).unwrap();
                let offset = log.end + 1;
                if offset > self.log_end {
                    return;
                }
                if !log.accept_append(epoch, offset)
                    && log.fragment_epoch == epoch
                    && epoch <= log.sealed_to
                {
                    self.cover.zombie_refused = true;
                    if bug == Bug::FollowerIgnoresSeal {
                        log.end = offset;
                    }
                }
            }
            // Ack: fleet (write-all, ack-all) or bucket, whichever the
            // posture allows.
            3 | 4 => {
                if !self.leader_alive || self.acked >= self.log_end {
                    return;
                }
                let next = self.acked + 1;
                if bug == Bug::AckLocalOnly {
                    self.acked = next;
                } else if next <= self.bucket {
                    self.acked = next;
                    self.cover.bucket_acked = true;
                } else if self.record.is_some() {
                    let view = self.view.as_ref().unwrap().clone();
                    if ack_fleet_allowed(&view, &self.ends(), next) {
                        self.acked = next;
                        self.cover.fleet_acked = true;
                    }
                }
            }
            // Create the record: before any fleet-durable ack, fragment
            // beginning at the bucket's end.
            5 => {
                if !self.leader_alive || self.record.is_some() {
                    return;
                }
                let Some(record) = create_record(Sim::ensemble(rng), self.bucket) else {
                    return;
                };
                for member in &record.ensemble {
                    self.followers.insert(
                        member.clone(),
                        FollowerLog::join(record.epoch, record.tiered),
                    );
                }
                self.view = Some(LeaderView {
                    epoch: record.epoch,
                    ensemble: record.ensemble.clone(),
                });
                self.record = Some(record);
            }
            // Tier: the open-fragment flush (a CAS), or the pre-record
            // per-cell sync path.
            6 => {
                if !self.leader_alive {
                    return;
                }
                match &mut self.record {
                    None => {
                        if self.bucket < self.log_end {
                            self.bucket += 1;
                        }
                    }
                    Some(record) => {
                        // The CAS conditional: a fenced leader's flush loses.
                        let view = self.view.as_ref().unwrap();
                        if record.state == LogState::Open
                            && record.epoch == view.epoch
                            && record.tiered < self.log_end
                        {
                            record.tiered += 1;
                            self.bucket = self.bucket.max(record.tiered);
                        }
                    }
                }
            }
            // Reconfigure: force-tier through X, CAS, empty joiners.
            7 => {
                let Some(record) = &self.record else { return };
                let view = self.view.as_ref().unwrap();
                if !self.leader_alive || record.epoch != view.epoch {
                    return;
                }
                let Some(plan) = plan_reconfigure(record, self.log_end, Sim::ensemble(rng)) else {
                    return;
                };
                if bug != Bug::ReconfigSkipsFlush {
                    self.bucket = self.bucket.max(plan.tier_through);
                }
                for member in &plan.record.ensemble {
                    self.followers.insert(
                        member.clone(),
                        FollowerLog::join(plan.record.epoch, plan.tier_through),
                    );
                }
                self.view = Some(LeaderView {
                    epoch: plan.record.epoch,
                    ensemble: plan.record.ensemble.clone(),
                });
                self.record = Some(plan.record);
                self.cover.reconfigured = true;
            }
            // Truncate one member behind the tiered-through offset.
            8 => {
                let Some(record) = &self.record else { return };
                let pick = rng.below(3) as usize;
                if let Some(log) = self.followers.get_mut(PEERS[pick]) {
                    if log.fragment_epoch == record.epoch {
                        log.truncate(record.tiered);
                    }
                }
            }
            // Crash the leader without warning.
            9 => {
                if self.leader_alive {
                    self.leader_alive = false;
                    let ends: BTreeSet<Offset> = self
                        .view
                        .iter()
                        .flat_map(|view| view.ensemble.iter())
                        .filter_map(|member| self.followers.get(member))
                        .map(|log| log.end)
                        .collect();
                    self.cover.torn_tail |= ends.len() > 1;
                }
            }
            // Recovery: fence, seal a member, certify from a sealed one.
            // Deliberately allowed against a live leader — that race is the
            // point.
            10 => {
                let Some(record) = &self.record else { return };
                match record.state {
                    LogState::Open => self.record = start_recovery(record),
                    LogState::Recovering => {
                        let pick = rng.below(record.ensemble.len() as u64) as usize;
                        let member = record.ensemble.iter().nth(pick).unwrap().clone();
                        let epoch = record.epoch;
                        let tiered = record.tiered;
                        let log = self.followers.get_mut(&member).unwrap();
                        if log.fragment_epoch != epoch {
                            return;
                        }
                        if rng.below(2) == 0 && bug != Bug::CertifyUnsealed {
                            log.seal(epoch);
                        } else if bug == Bug::CertifyUnsealed || log.sealed_to >= epoch {
                            let cut = certify(tiered, log.end);
                            self.bucket = self.bucket.max(cut);
                            self.record = finish_recovery(self.record.as_ref().unwrap(), cut);
                            self.cover.recovered = true;
                        }
                    }
                    LogState::Sealed => {}
                }
            }
            // The per-cell takeover's one decision.
            _ => {
                if self.proceeded {
                    return;
                }
                let sealed = self
                    .record
                    .as_ref()
                    .is_some_and(|record| record.state == LogState::Sealed);
                if !(!self.leader_alive || sealed) {
                    return;
                }
                let allowed = bug == Bug::TakeoverIgnoresRecord
                    || takeover_gate(self.record.as_ref()) == TakeoverGate::BucketComplete;
                if allowed {
                    self.proceeded = true;
                    self.cover.takeover_absent |= self.record.is_none();
                    self.cover.takeover_sealed |= sealed;
                }
            }
        }
    }
}

fn run(seed: u64, bug: Bug) -> Result<Cover, String> {
    let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let mut sim = Sim::new();
    for step in 0..STEPS {
        sim.step(&mut rng, bug);
        sim.check()
            .map_err(|error| format!("step {step}: {error}"))?;
    }
    Ok(sim.cover)
}

#[test]
fn seeded_schedules_hold_the_model_invariants() {
    let mut cover = Cover::default();
    for seed in 0..512 {
        let seed_cover =
            run(seed, Bug::None).unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        cover.merge(seed_cover);
    }
    assert!(cover.complete(), "vacuous schedules: {cover:?}");
}

fn tooth(bug: Bug) {
    let caught = (0..512).any(|seed| run(seed, bug).is_err());
    assert!(caught, "{bug:?} survived every schedule — a tooth fell out");
}

#[test]
fn follower_seal_marks_are_load_bearing() {
    tooth(Bug::FollowerIgnoresSeal);
}

#[test]
fn reconfiguration_requires_the_force_tier() {
    tooth(Bug::ReconfigSkipsFlush);
}

#[test]
fn takeover_must_consult_the_log_record() {
    tooth(Bug::TakeoverIgnoresRecord);
}

#[test]
fn local_only_acks_are_the_seal_trap() {
    tooth(Bug::AckLocalOnly);
}

#[test]
fn certification_requires_a_sealed_member() {
    tooth(Bug::CertifyUnsealed);
}
