// Executor schedules for the fleet ship path: the three review-race seams
// of a71a8279, the bundle tier's coverage rules, and the GC watermarks.
// The protocol sim (log_tier.rs) speaks the model's global offset space,
// where these races are structurally invisible: they live in the
// executor's translation to per-epoch sequence numbers, its non-atomic
// follower state, its capture-to-credit window, and the split between
// per-cell objects (which takeovers read) and bundle objects (which only
// recovery and the drain fold in).
//
// The DECISIONS under test are production code — `ShipLedger`,
// `bundle_credit_allowed`, `bundle_deletable`, `fragment_closed`,
// `may_reconfigure`, and `FollowerLog`, all `celld_logic::log_tier`, the
// same functions the engine calls. This module supplies only the
// environment (batches, deliveries, crashes, schedules), and each Bug
// variant models an executor that fails to CALL a decision or calls it on
// stale state — the wiring failures the review found, kept as teeth. The
// self half of the activation gate (`self_activation_gate`) has no home
// here: it is cell-layer, exercised by the engine and the fleet battery,
// and recorded in the spec README's delta ledger.
//
// The oracle after every step of every seeded schedule:
//
//   INV-ACKED-COVERED   every acked frame is in a per-cell object, in a
//     retained bundle, or held by EVERY member of the current record's
//     ensemble at the record's epoch;
//   INV-SEALED-COMPLETE a sealed record means every acked frame is in the
//     PER-CELL layout — a sealed record tells every future takeover the
//     bucket is complete, and takeovers read per-cell prefixes only.
//
// Teeth, one per pinned rule:
//
//   LedgerSurvivesSwap    the executor never calls observe_epoch, so the
//     covered watermark survives an epoch swap while sequences restart
//     and a stale truncate_to deletes fresh fsync'd frames (review P0 #1);
//   AppendSealTorn        append and seal interleave over one follower
//     state, so a staged append writes the pre-seal sealed_to back and
//     silently reopens the zombie fence (review P0 #2);
//   ReconfigDuringFlight  may_reconfigure is fed a blind in_flight, so the
//     epoch steps past a batch between capture and credit (review P0 #4);
//   RecoveryEpochFilter   recovery gathers only the record epoch's
//     bundles, so rows bundled before a live reconfiguration are sealed
//     out of the per-cell layout forever;
//   GcIgnoresWatermark    GC skips bundle_deletable and deletes a bundle
//     whose rows the per-cell layout does not yet cover;
//   ZombieBundleCredit    a flush skips bundle_credit_allowed, so a healed
//     zombie acks rows behind an already-sealed record;
//   FragmentGcCollectsOpen fragment GC skips fragment_closed and collects
//     the open current-epoch fragment — the durability witness itself;
//   GracefulSealBundleCredit the graceful shutdown feeds
//     graceful_seal_allowed credited coverage instead of the per-cell
//     layout, so a bundle-resident acked tail seals into orphanhood.

use celld_logic::log_tier::bundle_credit_allowed;
use celld_logic::log_tier::bundle_deletable;
use celld_logic::log_tier::fragment_closed;
use celld_logic::log_tier::graceful_seal_allowed;
use celld_logic::log_tier::maintain_step;
use celld_logic::log_tier::may_reconfigure;
use celld_logic::log_tier::FollowerLog;
use celld_logic::log_tier::LogRecord;
use celld_logic::log_tier::LogState;
use celld_logic::log_tier::MaintainStep;
use celld_logic::log_tier::ShipLedger;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

const PEERS: [&str; 3] = ["p1", "p2", "p3"];
const MAX_FRAMES: u64 = 24;
const STEPS: u32 = 160;
const SEEDS: u64 = 2048;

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
    LedgerSurvivesSwap,
    AppendSealTorn,
    ReconfigDuringFlight,
    RecoveryEpochFilter,
    GcIgnoresWatermark,
    ZombieBundleCredit,
    FragmentGcCollectsOpen,
    GracefulSealBundleCredit,
    /// The executor clears the in-flight flag when ship() returns, before
    /// the credits are applied — the barriers see "no batch" over frames
    /// that are about to ack (fidelity audit, DRIFTED #1).
    CreditGapInFlight,
    /// The graceful seal evaluates its per-cell fact, then seals later
    /// without quiescing the bundle sink — a flush credits between the
    /// scan and the CAS and the seal orphans it (fidelity audit,
    /// DRIFTED #2).
    SealScanStale,
}

/// One in-flight batch: the window between capture and credit, during
/// which its frames are visible to neither the shipped-tiered barrier nor
/// the record it will be credited under.
struct Batch {
    epoch: u64,
    first_seq: u64,
    frames: Vec<u64>,
    truncate_to: u64,
    /// The shipper's activation state at capture: an already-activated
    /// shipper credits its later batches without another record check —
    /// which is exactly why the reconfigure barrier must see this batch.
    activated: bool,
    /// Delivery outcome per member; None while the POST is outstanding.
    delivered: BTreeMap<&'static str, Option<bool>>,
}

impl Batch {
    fn last_seq(&self) -> u64 {
        self.first_seq + self.frames.len() as u64 - 1
    }
}

/// A follower's append mid read-modify-write: the state it loaded, and the
/// work it will write back. Only the AppendSealTorn bug ever stages one —
/// the per-leader mutex is exactly the claim that this window is empty.
struct Staged {
    snapshot: FollowerLog,
    entries: Vec<(u64, u64)>,
    truncate_to: u64,
}

#[derive(Default)]
struct Follower {
    log: Option<FollowerLog>,
    entries: BTreeMap<u64, u64>,
    staged: Option<Staged>,
}

/// The bucket record plus the executor-side `active` bit it carries.
struct Record {
    rec: LogRecord,
    active: bool,
}

struct Shipper {
    epoch: u64,
    seq: u64,
    members: BTreeSet<&'static str>,
    degraded: bool,
    /// The activation CAS already happened for this epoch.
    activated: bool,
}

/// One bundle object: `log/<node>/bundle/e<epoch>-<seq>.ltxb`. The PUT is
/// unconditional; whether it CREDITS durability (and therefore lets the
/// gate ack) is `bundle_credit_allowed`, checked against the record.
struct Bundle {
    epoch: u64,
    frames: BTreeSet<u64>,
    credited: bool,
}

#[derive(Clone, Copy, Default, Debug)]
struct Cover {
    fleet_acked: bool,
    tier_acked: bool,
    reconfigured: bool,
    truncated: bool,
    refused_reconfig_inflight: bool,
    seal_refused_append: bool,
    recovered: bool,
    /// An epoch swap happened while the old epoch's ledger held a nonzero
    /// covered watermark — the precondition of review P0 #1.
    swap_reset_ledger: bool,
    bundled: bool,
    /// A reconfiguration stepped the epoch while a prior-epoch bundle still
    /// held rows the per-cell layout does not — the RecoveryEpochFilter
    /// hole's precondition.
    swap_with_undrained_bundle: bool,
    drained: bool,
    gc_deleted: bool,
    /// A bundle PUT was refused credit because the record had moved — the
    /// ZombieBundleCredit fence firing.
    credit_refused: bool,
    /// An inactive epoch sealed with no witness — the activation fence's
    /// safe branch.
    sealed_without_witness: bool,
    /// A closed-epoch fragment was collected — the FragmentGcCollectsOpen
    /// rule exercised on its safe side.
    fragment_collected: bool,
    /// The graceful shutdown sealed the record — every frame per-cell.
    graceful_sealed: bool,
    /// The graceful seal refused: the guard's per-cell clause (or the
    /// record/epoch/in-flight clauses) said the record must stay Open.
    graceful_refused: bool,
    /// A rebooted incarnation reopened past a Sealed record — the spec's
    /// ReviveAndReopen, driven through maintain_step.
    reopened: bool,
}

impl Cover {
    fn merge(&mut self, other: Cover) {
        self.fleet_acked |= other.fleet_acked;
        self.tier_acked |= other.tier_acked;
        self.reconfigured |= other.reconfigured;
        self.truncated |= other.truncated;
        self.refused_reconfig_inflight |= other.refused_reconfig_inflight;
        self.seal_refused_append |= other.seal_refused_append;
        self.recovered |= other.recovered;
        self.swap_reset_ledger |= other.swap_reset_ledger;
        self.bundled |= other.bundled;
        self.swap_with_undrained_bundle |= other.swap_with_undrained_bundle;
        self.drained |= other.drained;
        self.gc_deleted |= other.gc_deleted;
        self.credit_refused |= other.credit_refused;
        self.sealed_without_witness |= other.sealed_without_witness;
        self.fragment_collected |= other.fragment_collected;
        self.graceful_sealed |= other.graceful_sealed;
        self.graceful_refused |= other.graceful_refused;
        self.reopened |= other.reopened;
    }

    fn complete(&self) -> bool {
        self.fleet_acked
            && self.tier_acked
            && self.reconfigured
            && self.truncated
            && self.refused_reconfig_inflight
            && self.seal_refused_append
            && self.recovered
            && self.swap_reset_ledger
            && self.bundled
            && self.swap_with_undrained_bundle
            && self.drained
            && self.gc_deleted
            && self.credit_refused
            && self.sealed_without_witness
            && self.fragment_collected
            && self.graceful_sealed
            && self.graceful_refused
            && self.reopened
    }
}

fn ensemble_of(members: &BTreeSet<&'static str>) -> BTreeSet<String> {
    members.iter().map(|member| member.to_string()).collect()
}

struct Sim {
    bug: Bug,
    /// Frames are the leader's local WAL, 1..=log_end. `per_cell` is the
    /// per-cell layout — what takeovers and restores actually read;
    /// `bundles` are the node-scoped bundle objects, readable only through
    /// recovery's gather and the continuous drain.
    log_end: u64,
    per_cell: BTreeSet<u64>,
    bundles: Vec<Bundle>,
    acked: u64,
    record: Option<Record>,
    shipper: Option<Shipper>,
    in_flight: Option<Batch>,
    followers: BTreeMap<&'static str, Follower>,
    /// The PRODUCTION truncation ledger. The LedgerSurvivesSwap bug is an
    /// executor that never calls `observe_epoch`.
    ledger: ShipLedger<Vec<u64>>,
    /// The bug's stash: a batch whose flag was cleared but whose credits
    /// have not landed. Healthy executors never populate it.
    pending_credit: Option<Batch>,
    /// The shutdown latch (production's `closing`): set before the seal's
    /// fact is evaluated, refusing new bundle flushes.
    closing: bool,
    /// SealScanStale's stash: a seal whose guard passed on a fact that a
    /// later flush can invalidate.
    pending_seal: Option<u64>,
    last_observed_epoch: u64,
    /// The highest frame credited through the fleet — what
    /// all_shipped_tiered() compares against bucket coverage.
    fleet_shipped: BTreeSet<u64>,
    cover: Cover,
}

impl Sim {
    fn new(bug: Bug) -> Self {
        Sim {
            bug,
            log_end: 0,
            per_cell: BTreeSet::new(),
            bundles: Vec::new(),
            acked: 0,
            record: None,
            shipper: None,
            in_flight: None,
            followers: PEERS
                .iter()
                .map(|peer| (*peer, Follower::default()))
                .collect(),
            ledger: ShipLedger::default(),
            pending_credit: None,
            closing: false,
            pending_seal: None,
            last_observed_epoch: 0,
            fleet_shipped: BTreeSet::new(),
            cover: Cover::default(),
        }
    }

    fn pick_members(rng: &mut Rng) -> BTreeSet<&'static str> {
        let skip = rng.below(3) as usize;
        PEERS
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != skip)
            .map(|(_, peer)| *peer)
            .collect()
    }

    /// Bucket coverage as the gate's durable_txid sees it: a per-cell
    /// object or a CREDITED bundle row. Uncredited bundles hold bytes a
    /// gather may still fold in, but they prove nothing to the ack path.
    fn credited_covered(&self, frame: u64) -> bool {
        self.per_cell.contains(&frame)
            || self
                .bundles
                .iter()
                .any(|bundle| bundle.credited && bundle.frames.contains(&frame))
    }

    /// Coverage as recovery's gather sees it: any retained bundle counts.
    fn gatherable_covered(&self, frame: u64) -> bool {
        self.per_cell.contains(&frame)
            || self
                .bundles
                .iter()
                .any(|bundle| bundle.frames.contains(&frame))
    }

    /// The executor's append handler: adopt against the record when the
    /// fragment epoch trails, drive the core FollowerLog per entry, then
    /// apply the piggybacked truncation. Atomic under the per-leader guard;
    /// the AppendSealTorn bug is exactly its absence.
    fn deliver(&mut self, member: &'static str) {
        let Some(batch) = &self.in_flight else { return };
        if batch.delivered.get(member) != Some(&None) {
            return;
        }
        let epoch = batch.epoch;
        let first_seq = batch.first_seq;
        let entries: Vec<(u64, u64)> = batch
            .frames
            .iter()
            .enumerate()
            .map(|(index, frame)| (first_seq + index as u64, *frame))
            .collect();
        let truncate_to = batch.truncate_to;
        let follower = self.followers.get_mut(member).unwrap();
        let mut log = match &follower.log {
            Some(log) if log.fragment_epoch == epoch => log.clone(),
            maybe => {
                // Adoption is verified against the record, never the
                // stream: epoch, Open, membership, and the seal mark.
                let sealed_to = maybe.as_ref().map_or(0, |log| log.sealed_to);
                let adoptable = self.record.as_ref().is_some_and(|record| {
                    record.rec.epoch == epoch
                        && record.rec.state == LogState::Open
                        && record.rec.ensemble.contains(member)
                }) && sealed_to < epoch;
                if !adoptable {
                    self.in_flight
                        .as_mut()
                        .unwrap()
                        .delivered
                        .insert(member, Some(false));
                    return;
                }
                follower.entries.clear();
                FollowerLog {
                    fragment_epoch: epoch,
                    base: first_seq.saturating_sub(1),
                    end: first_seq.saturating_sub(1),
                    sealed_to,
                }
            }
        };
        if self.bug == Bug::AppendSealTorn && follower.staged.is_none() {
            // The torn window: state loaded, nothing written yet. A seal
            // that lands now will be overwritten by the commit below.
            follower.staged = Some(Staged {
                snapshot: log,
                entries,
                truncate_to,
            });
            return;
        }
        let mut ok = true;
        for (seq, frame) in &entries {
            if !log.accept_append(epoch, *seq) {
                if log.fragment_epoch == epoch && epoch <= log.sealed_to {
                    self.cover.seal_refused_append = true;
                }
                ok = false;
                break;
            }
            follower.entries.insert(*seq, *frame);
        }
        if truncate_to > 0 {
            let cut = truncate_to.min(log.end);
            log.truncate(cut);
            let base = log.base;
            follower.entries.retain(|seq, _| *seq > base);
            self.cover.truncated = true;
        }
        follower.log = Some(log);
        self.in_flight
            .as_mut()
            .unwrap()
            .delivered
            .insert(member, Some(ok));
    }

    /// The torn append's write-back: the work computed from the pre-seal
    /// snapshot lands, stale sealed_to included. Bug-only by construction.
    fn commit_staged(&mut self, member: &'static str) {
        let follower = self.followers.get_mut(member).unwrap();
        let Some(staged) = follower.staged.take() else {
            return;
        };
        let mut log = staged.snapshot;
        let mut ok = true;
        for (seq, frame) in &staged.entries {
            if !log.accept_append(log.fragment_epoch, *seq) {
                ok = false;
                break;
            }
            follower.entries.insert(*seq, *frame);
        }
        if staged.truncate_to > 0 {
            let cut = staged.truncate_to.min(log.end);
            log.truncate(cut);
            let base = log.base;
            follower.entries.retain(|seq, _| *seq > base);
        }
        // The stale store-back: whatever sealed_to the interleaved seal
        // persisted is gone.
        follower.log = Some(log);
        if let Some(batch) = &mut self.in_flight {
            if batch.delivered.get(member) == Some(&None) {
                batch.delivered.insert(member, Some(ok));
            }
        }
    }

    /// ship_loop's capture: observe the epoch (the production ledger
    /// resets itself), advance the covered watermark, capture the
    /// unshipped tail, and put one batch in flight with truncate_to
    /// riding along.
    fn capture(&mut self) {
        let Some(shipper) = &self.shipper else { return };
        if shipper.degraded || self.in_flight.is_some() {
            return;
        }
        let epoch = shipper.epoch;
        if epoch != self.last_observed_epoch {
            self.last_observed_epoch = epoch;
            if self.ledger.covered_seq() > 0 {
                self.cover.swap_reset_ledger = true;
            }
            if self.bug != Bug::LedgerSurvivesSwap {
                // The executor's one obligation to the ledger; the bug is
                // an executor that forgets it.
                self.ledger.observe_epoch(epoch);
            }
        }
        let (ledger, per_cell, bundles) = (&mut self.ledger, &self.per_cell, &self.bundles);
        ledger.advance(|frames| {
            frames.iter().all(|frame| {
                per_cell.contains(frame)
                    || bundles
                        .iter()
                        .any(|bundle| bundle.credited && bundle.frames.contains(frame))
            })
        });
        let covered_seq = ledger.covered_seq();
        let from = self.fleet_shipped.iter().next_back().copied().unwrap_or(0);
        let unshipped: Vec<u64> = (from + 1..=self.log_end).collect();
        if unshipped.is_empty() {
            return;
        }
        let shipper = self.shipper.as_mut().unwrap();
        let first_seq = shipper.seq + 1;
        let activated = shipper.activated;
        let members = shipper.members.clone();
        shipper.seq += unshipped.len() as u64;
        self.in_flight = Some(Batch {
            epoch,
            first_seq,
            frames: unshipped,
            truncate_to: covered_seq,
            activated,
            delivered: members.iter().map(|member| (*member, None)).collect(),
        });
    }

    /// FleetShipper's join_all completing: every member ok credits the ack
    /// (write-all, ack-all); any failure degrades the shipper and the gate
    /// rides the bucket.
    fn credit(&mut self) {
        let Some(batch) = &self.in_flight else {
            // The bug's second half: the stashed batch credits later,
            // after the barriers already saw "no batch in flight".
            if let Some(batch) = self.pending_credit.take() {
                self.apply_credit(batch);
            }
            return;
        };
        if batch.delivered.values().any(Option::is_none) {
            return;
        }
        if self.bug == Bug::CreditGapInFlight {
            let batch = self.in_flight.take().unwrap();
            self.pending_credit = Some(batch);
            return;
        }
        let batch = self.in_flight.take().unwrap();
        self.apply_credit(batch);
    }

    fn apply_credit(&mut self, batch: Batch) {
        let all_ok = batch.delivered.values().all(|ok| *ok == Some(true));
        let last_seq = batch.last_seq();
        let batch_epoch = batch.epoch;
        let batch_activated = batch.activated;
        let frames = batch.frames.clone();
        if all_ok {
            // The activation fence: before an epoch's FIRST fleet ack is
            // credited, the record must say `active` — a CAS, so a record
            // that moved underneath loses it and the ack never lands. A
            // later batch of an already-activated shipper credits without
            // another record check, exactly as the engine does.
            if !batch_activated {
                let record_here = self.record.as_ref().is_some_and(|record| {
                    record.rec.epoch == batch_epoch && record.rec.state == LogState::Open
                });
                if !record_here {
                    if let Some(shipper) = &mut self.shipper {
                        shipper.degraded = true;
                    }
                    return;
                }
                if let Some(shipper) = &mut self.shipper {
                    if shipper.epoch == batch_epoch {
                        shipper.activated = true;
                    }
                }
                self.record.as_mut().unwrap().active = true;
            }
            self.ledger.shipped(last_seq, frames.clone());
            for frame in &frames {
                self.fleet_shipped.insert(*frame);
            }
            self.acked = self.acked.max(*frames.iter().max().unwrap());
            self.cover.fleet_acked = true;
        } else if let Some(shipper) = &mut self.shipper {
            shipper.degraded = true;
        }
    }

    /// bundle_loop's flush: one unconditional PUT carrying every frame the
    /// gate has not yet proven, then `bundle_credit_allowed` — the
    /// ZombieBundleCredit bug is an executor that never calls it.
    fn bundle_flush(&mut self) {
        // A DEGRADED shipper still flushes: degrade stops fleet proofs,
        // not tiering — bundle_credit_allowed is the safety gate. The one
        // refusal is the shutdown latch: production quiesces the sink
        // before the graceful seal evaluates its fact.
        if self.closing {
            return;
        }
        let Some(shipper) = &self.shipper else { return };
        let epoch = shipper.epoch;
        let frames: BTreeSet<u64> = (1..=self.log_end)
            .filter(|frame| !self.credited_covered(*frame))
            .collect();
        if frames.is_empty() {
            return;
        }
        let credited = self.bug == Bug::ZombieBundleCredit
            || bundle_credit_allowed(self.record.as_ref().map(|record| &record.rec), epoch);
        if !credited {
            self.cover.credit_refused = true;
        }
        self.bundles.push(Bundle {
            epoch,
            frames,
            credited,
        });
        self.cover.bundled = true;
    }

    /// The tier ack: the gate's bucket-proof path, riding durable_txid —
    /// a per-cell object or a credited bundle row.
    fn tier_ack(&mut self) {
        if self.acked < self.log_end && self.credited_covered(self.acked + 1) {
            self.acked += 1;
            self.cover.tier_acked = true;
        }
    }

    /// The continuous drain: the compactor's overlay client folds one
    /// bundle's rows into ordinary per-cell layout.
    fn drain(&mut self) {
        let Some(bundle) = self.bundles.iter().find(|bundle| {
            !bundle
                .frames
                .iter()
                .all(|frame| self.per_cell.contains(frame))
        }) else {
            return;
        };
        let frames: Vec<u64> = bundle.frames.iter().copied().collect();
        for frame in frames {
            self.per_cell.insert(frame);
        }
        self.cover.drained = true;
    }

    /// The eviction/manual sync path: one frame becomes a per-cell object
    /// directly.
    fn sync_per_cell(&mut self) {
        if let Some(frame) = (1..=self.log_end).find(|frame| !self.per_cell.contains(frame)) {
            self.per_cell.insert(frame);
        }
    }

    /// Bundle GC: `bundle_deletable` over (row, per-cell watermark) pairs
    /// — the GcIgnoresWatermark bug is an executor that never calls it.
    fn gc(&mut self) {
        let index = if self.bug == Bug::GcIgnoresWatermark {
            (!self.bundles.is_empty()).then_some(0)
        } else {
            self.bundles.iter().position(|bundle| {
                bundle_deletable(bundle.frames.iter().map(|frame| {
                    let watermark = if self.per_cell.contains(frame) {
                        *frame
                    } else {
                        0
                    };
                    (*frame, watermark)
                }))
            })
        };
        if let Some(index) = index {
            self.bundles.remove(index);
            self.cover.gc_deleted = true;
        }
    }

    /// Follower fragment GC: `fragment_closed` under the per-leader guard
    /// — the FragmentGcCollectsOpen bug is an executor that never calls it
    /// and collects the durability witness itself.
    fn gc_fragment(&mut self, member: &'static str) {
        let Some(record) = &self.record else { return };
        let closed = |log: &FollowerLog| fragment_closed(&record.rec, log.fragment_epoch);
        let bug = self.bug;
        let follower = self.followers.get_mut(member).unwrap();
        if follower.staged.is_some() {
            return;
        }
        let Some(log) = &mut follower.log else { return };
        if log.fragment_epoch == 0 {
            return;
        }
        if bug != Bug::FragmentGcCollectsOpen && !closed(log) {
            return;
        }
        follower.entries.clear();
        log.sealed_to = log.sealed_to.max(log.fragment_epoch);
        log.base = log.end;
        self.cover.fragment_collected = true;
    }

    /// maintain()'s reconfigure: `may_reconfigure` guards the step — the
    /// ReconfigDuringFlight bug feeds it a blind in_flight. Then the epoch
    /// steps and a fresh shipper installs with sequences restarting.
    fn reconfigure(&mut self, rng: &mut Rng) {
        let Some(record) = &self.record else { return };
        if record.rec.state == LogState::Recovering {
            return;
        }
        let in_flight_visible = if self.bug == Bug::ReconfigDuringFlight {
            false
        } else {
            self.in_flight.is_some()
        };
        let all_shipped_covered = self
            .fleet_shipped
            .iter()
            .all(|frame| self.credited_covered(*frame));
        if !may_reconfigure(in_flight_visible, all_shipped_covered) {
            if self.in_flight.is_some() {
                self.cover.refused_reconfig_inflight = true;
            }
            return;
        }
        let undrained = self.bundles.iter().any(|bundle| {
            !bundle
                .frames
                .iter()
                .all(|frame| self.per_cell.contains(frame))
        });
        let members = Sim::pick_members(rng);
        let epoch = record.rec.epoch + 1;
        self.record = Some(Record {
            rec: LogRecord {
                epoch,
                ensemble: ensemble_of(&members),
                tiered: 0,
                state: LogState::Open,
            },
            active: false,
        });
        self.shipper = Some(Shipper {
            epoch,
            seq: 0,
            members,
            degraded: false,
            activated: false,
        });
        self.cover.reconfigured = true;
        self.cover.swap_with_undrained_bundle |= undrained;
    }

    /// Node-log recovery, one phase per call: fence, seal a member, then
    /// certify from a sealed true witness — gather its disk AND every
    /// retained bundle into the per-cell layout — and seal the record.
    /// With no witness anywhere, an INACTIVE epoch may still seal (the
    /// activation fence proves no fleet ack ever credited at it) and the
    /// gather is the bundles alone. The RecoveryEpochFilter bug gathers
    /// only the record epoch's bundles.
    fn recover(&mut self, rng: &mut Rng) {
        let Some(record) = &self.record else { return };
        match record.rec.state {
            LogState::Open => {
                self.record.as_mut().unwrap().rec.state = LogState::Recovering;
            }
            LogState::Recovering => {
                let ensemble: Vec<&'static str> = PEERS
                    .iter()
                    .filter(|peer| record.rec.ensemble.contains(**peer))
                    .copied()
                    .collect();
                let epoch = record.rec.epoch;
                let member = ensemble[rng.below(ensemble.len() as u64) as usize];
                let follower = self.followers.get_mut(member).unwrap();
                if rng.below(2) == 0 {
                    // Seal: persisted before the response leaves. Under the
                    // torn bug a staged append will overwrite this — that
                    // is the tooth.
                    if let Some(log) = &mut follower.log {
                        log.seal(epoch);
                    } else {
                        follower.log = Some(FollowerLog {
                            fragment_epoch: 0,
                            base: 0,
                            end: 0,
                            sealed_to: epoch,
                        });
                    }
                } else {
                    let witness = follower
                        .log
                        .as_ref()
                        .is_some_and(|log| log.sealed_to >= epoch && log.fragment_epoch == epoch);
                    let mut gathered: Vec<u64> = if witness {
                        follower.entries.values().copied().collect()
                    } else {
                        let any_witness = self.followers.values().any(|other| {
                            other.log.as_ref().is_some_and(|log| {
                                log.sealed_to >= epoch && log.fragment_epoch == epoch
                            })
                        });
                        let active = self.record.as_ref().unwrap().active;
                        if any_witness || active {
                            return;
                        }
                        self.cover.sealed_without_witness = true;
                        Vec::new()
                    };
                    for bundle in &self.bundles {
                        if self.bug == Bug::RecoveryEpochFilter && bundle.epoch != epoch {
                            continue;
                        }
                        gathered.extend(bundle.frames.iter().copied());
                    }
                    for frame in gathered {
                        self.per_cell.insert(frame);
                    }
                    self.record.as_mut().unwrap().rec.state = LogState::Sealed;
                    self.cover.recovered = true;
                }
            }
            LogState::Sealed => {}
        }
    }

    fn check(&self) -> Result<(), String> {
        for frame in 1..=self.acked {
            let covered = self.gatherable_covered(frame)
                || self.record.as_ref().is_some_and(|record| {
                    !record.rec.ensemble.is_empty()
                        && record.rec.ensemble.iter().all(|member| {
                            let follower = &self.followers[member.as_str()];
                            follower
                                .log
                                .as_ref()
                                .is_some_and(|log| log.fragment_epoch == record.rec.epoch)
                                && follower.entries.values().any(|held| *held == frame)
                        })
                });
            if !covered {
                return Err(format!("INV-ACKED-COVERED: frame {frame} is nowhere"));
            }
        }
        if let Some(record) = &self.record {
            if record.rec.state == LogState::Sealed {
                for frame in 1..=self.acked {
                    if !self.per_cell.contains(&frame) {
                        return Err(format!(
                            "INV-SEALED-COMPLETE: acked frame {frame} missing from \
                             the per-cell layout under a sealed record"
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// Production's close_gracefully: graceful_seal_allowed decides on
    /// the record, the shipper's epoch, the in-flight window, and per-cell
    /// completeness — and the seal IS the shutdown, so the shipper goes
    /// with it. The bug is an executor content with credited coverage.
    fn graceful_seal(&mut self) {
        // SealScanStale's second half: a stashed seal lands on its stale
        // verdict — the record check still runs (the CAS), but the
        // per-cell fact does not.
        if let Some(epoch) = self.pending_seal.take() {
            if let Some(record) = &mut self.record {
                if record.rec.state == LogState::Open && record.rec.epoch == epoch {
                    record.rec.state = LogState::Sealed;
                    self.shipper = None;
                    self.cover.graceful_sealed = true;
                }
            }
            return;
        }
        let (Some(shipper), Some(record)) = (&self.shipper, &self.record) else {
            return;
        };
        let per_cell_complete = if self.bug == Bug::GracefulSealBundleCredit {
            (1..=self.log_end).all(|frame| self.credited_covered(frame))
        } else {
            (1..=self.log_end).all(|frame| self.per_cell.contains(&frame))
        };
        if !graceful_seal_allowed(
            &record.rec,
            shipper.epoch,
            self.in_flight.is_some(),
            per_cell_complete,
        ) {
            self.cover.graceful_refused = true;
            return;
        }
        if self.bug == Bug::SealScanStale {
            // Fact evaluated, sink NOT quiesced, seal deferred: the gap
            // a concurrent flush can credit into.
            self.pending_seal = Some(shipper.epoch);
            return;
        }
        self.closing = true;
        self.record.as_mut().unwrap().rec.state = LogState::Sealed;
        self.shipper = None;
        self.cover.graceful_sealed = true;
    }

    /// The maintenance loop's opening half on a node with no shipper
    /// installed. Under per-session log identity
    /// (wiki/designs/spec-driven-simplification.md, finding 1) the only
    /// record this decision ever sees is the session's own: absent on
    /// first open, present for a within-session reconfiguration. A
    /// predecessor's record lives under another key and is recovered by
    /// the sweep or the interlock, which this sim drives as ordinary
    /// dead-session recovery. A fresh epoch always opens INACTIVE; the
    /// activation CAS happens at the first fleet credit.
    fn maintain(&mut self, rng: &mut Rng) {
        if self.shipper.is_some() {
            return;
        }
        match maintain_step(self.record.as_ref().map(|record| &record.rec)) {
            // A rival is fencing this session: hold the tick.
            MaintainStep::Wait => {}
            MaintainStep::CreateFresh => {
                let members = Sim::pick_members(rng);
                self.record = Some(Record {
                    rec: LogRecord {
                        epoch: 1,
                        ensemble: ensemble_of(&members),
                        tiered: 0,
                        state: LogState::Open,
                    },
                    active: false,
                });
                self.shipper = Some(Shipper {
                    epoch: 1,
                    seq: 0,
                    members,
                    degraded: false,
                    activated: false,
                });
            }
            MaintainStep::Reopen(epoch) => {
                let members = Sim::pick_members(rng);
                let record = self.record.as_mut().unwrap();
                record.rec = LogRecord {
                    epoch,
                    ensemble: ensemble_of(&members),
                    tiered: 0,
                    state: LogState::Open,
                };
                record.active = false;
                self.shipper = Some(Shipper {
                    epoch,
                    seq: 0,
                    members,
                    degraded: false,
                    activated: false,
                });
                self.cover.reopened = true;
            }
        }
    }

    fn step(&mut self, rng: &mut Rng) {
        match rng.below(22) {
            0 | 1 => {
                if self.log_end < MAX_FRAMES {
                    self.log_end += 1;
                }
            }
            2 => self.sync_per_cell(),
            3 | 4 => self.bundle_flush(),
            5 => self.tier_ack(),
            6 => self.drain(),
            7 => self.gc(),
            8 => {
                let member = PEERS[rng.below(3) as usize];
                self.gc_fragment(member);
            }
            9 => self.maintain(rng),
            10 | 11 => self.capture(),
            // The pump: the engine POSTs to every member concurrently and
            // credits when join_all returns, so driving the whole pipeline
            // is one action. The single-member steps below exist only to
            // let a seal, a fence, or a swap land inside the window.
            12..=14 => {
                for member in PEERS {
                    if self.followers[member].staged.is_some() {
                        self.commit_staged(member);
                    } else {
                        self.deliver(member);
                    }
                }
                self.credit();
            }
            15 => {
                let member = PEERS[rng.below(3) as usize];
                self.deliver(member);
            }
            16 => {
                let member = PEERS[rng.below(3) as usize];
                self.commit_staged(member);
            }
            17 => self.credit(),
            18 => self.reconfigure(rng),
            19 => self.graceful_seal(),
            _ => self.recover(rng),
        }
    }
}

fn run(seed: u64, bug: Bug) -> Result<Cover, String> {
    let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let mut sim = Sim::new(bug);
    for step in 0..STEPS {
        sim.step(&mut rng);
        sim.check()
            .map_err(|error| format!("step {step}: {error}"))?;
    }
    Ok(sim.cover)
}

#[test]
fn seeded_schedules_hold_the_executor_invariants() {
    let mut cover = Cover::default();
    for seed in 0..SEEDS {
        let seed_cover =
            run(seed, Bug::None).unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        cover.merge(seed_cover);
    }
    assert!(cover.complete(), "vacuous schedules: {cover:?}");
}

fn tooth(bug: Bug) {
    let caught = (0..SEEDS).any(|seed| run(seed, bug).is_err());
    assert!(caught, "{bug:?} survived every schedule — a tooth fell out");
}

#[test]
fn the_truncation_ledger_must_observe_the_epoch() {
    tooth(Bug::LedgerSurvivesSwap);
}

#[test]
fn follower_append_and_seal_must_be_atomic() {
    tooth(Bug::AppendSealTorn);
}

#[test]
fn the_reconfigure_barrier_must_see_the_in_flight_batch() {
    tooth(Bug::ReconfigDuringFlight);
}

#[test]
fn recovery_must_gather_every_retained_bundle() {
    tooth(Bug::RecoveryEpochFilter);
}

#[test]
fn gc_must_call_bundle_deletable() {
    tooth(Bug::GcIgnoresWatermark);
}

#[test]
fn bundle_credits_require_bundle_credit_allowed() {
    tooth(Bug::ZombieBundleCredit);
}

#[test]
fn fragment_gc_must_call_fragment_closed() {
    tooth(Bug::FragmentGcCollectsOpen);
}

#[test]
fn the_graceful_seal_must_demand_the_per_cell_layout() {
    tooth(Bug::GracefulSealBundleCredit);
}

#[test]
fn the_in_flight_flag_must_survive_until_the_credit_lands() {
    tooth(Bug::CreditGapInFlight);
}

#[test]
fn the_seal_must_quiesce_the_bundle_sink_before_its_scan() {
    tooth(Bug::SealScanStale);
}

/// The sweep-vs-revive race the lab caught is deleted structurally, not
/// guarded: log records are keyed per (node, generation) session, so a
/// revived process opens a NEW key and no recovery of a dead session can
/// ever fence a live leader's ensemble. maintain_step consequently has
/// no recover-own arm to mis-take — this pin is what remains of the old
/// recovery_still_justified epoch pin, and it fails if the recover-own
/// shape ever returns.
#[test]
fn a_session_never_recovers_or_reopens_past_its_own_key() {
    use celld_logic::log_tier::maintain_step;
    assert_eq!(maintain_step(None), MaintainStep::CreateFresh);
    let record = LogRecord {
        epoch: 7,
        ensemble: ensemble_of(&Sim::pick_members(&mut Rng(7))),
        tiered: 0,
        state: LogState::Open,
    };
    assert_eq!(maintain_step(Some(&record)), MaintainStep::Reopen(8));
}

/// A rival mid-recovery of OUR record means our lease looks expired from
/// where it stands: reopening would race its seal CAS for nothing. The
/// maintain decision holds the tick instead — the next pass finds Sealed
/// and reopens, or our own lease loss fences us first.
#[test]
fn maintain_waits_out_a_rival_recovery_of_our_own_record() {
    use celld_logic::log_tier::maintain_step;
    let record = LogRecord {
        epoch: 4,
        ensemble: ensemble_of(&Sim::pick_members(&mut Rng(11))),
        tiered: 0,
        state: LogState::Recovering,
    };
    assert_eq!(maintain_step(Some(&record)), MaintainStep::Wait);
}
