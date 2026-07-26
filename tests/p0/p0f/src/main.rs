//! Deterministic simulation of the ownership + alarm-wake protocol.
//!
//! Addresses wiki/v1-failure-modes.md class 6: v1 found concurrency bugs by
//! watching CI fail intermittently. Here every run is seeded and reproducible,
//! and the schedule is chosen adversarially rather than by luck.
//!
//! 2026-07-24: extended per wiki/alarms.md. New machinery under test: alarm
//! truth in the cell's replicated storage (commit-lagged, crash-lossy inside
//! the lag = the declared RPO window), fail-closed hibernation behind a
//! durable wake entry, tier-2 heap self-wake (sticky owners), tier-3
//! uncoordinated wakers (every node wakes, no waker lease — the worst case),
//! crash / clean-shutdown / restart with boot scan, demand-gated activation.
//! New invariants: I4' (no rerun after durable success; no duplicate
//! (gen,attempt)), I5 (a handler never fires before its scheduled time by the
//! firing node's clock), I6 (liveness: at cooldown every durable armed alarm
//! has fired, been abandoned, or is a crash-window orphan), I7 (a hibernated
//! armed cell always has a wake entry unless orphaned by crash-before-flush).
mod core;
mod lazy;
use crate::core::*;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::collections::{BTreeMap, HashMap};

const TTL: Ms = 1000;
/// replication lag: a truth write is durable this long after commit intent.
/// Crash of the writer inside the window loses the write — the RPO window.
const REPL_LAG: Ms = 150;
/// The wake entry is NOT written atomically with the arm commit. In the
/// runtime it is written by the eviction sweep's reconcile pass, over
/// RESIDENT cells only, "within one sweep tick of the commit" (wake.rs).
/// Modelling that window as zero-width made fail-closed hibernation
/// decorative: the entry the gate guarantees already existed before any cell
/// could hibernate, so removing the gate cost nothing and the no_fail_closed
/// sabotage produced no violation at 20k seeds
/// (wiki/test-vacuity-2026-07-25.md).
const SWEEP_LAG: Ms = 400;
/// Variant B (wiki/designs/wake-index-per-node.md): discovery is a small
/// index database per node, sitting in the directory litestream already
/// replicates, read by a peer straight from the bucket only when the
/// publisher's node lease lapses. In this build the per-cell wake entries,
/// their deletion rules, the wake-prefix LIST and the O(all cells)
/// owner-death scan do not exist.
const PER_NODE_INDEX: bool = cfg!(feature = "per_node_index");
/// Within variant B: publish on the reconcile sweep rather than at the arm.
/// Arm-time publication is affordable only because the write is a LOCAL
/// sqlite transaction — today's wake entry is a bucket PUT and cannot be
/// paid per arm. This flag exists to measure what that difference buys.
const INDEX_AT_SWEEP: bool = cfg!(feature = "index_at_sweep");
/// How long after an arm commits the alarm may still be undiscoverable —
/// the window in which losing the writer orphans it. Today: the reconcile
/// sweep writes the entry a tick after the commit. Variant B publishing at
/// arm time: only the index database's own replication lag, which is the
/// window alarm truth already has. Variant B is deliberately NOT graded on
/// the wider curve; if it needed the same exemption it would have bought
/// nothing.
const PUBLISH_WINDOW: Ms = if PER_NODE_INDEX && !INDEX_AT_SWEEP {
    REPL_LAG
} else {
    SWEEP_LAG
};
/// How long a durable armed alarm may go uncovered before it counts as lost.
///
/// Deliberately generous, because recovery is not instant: the owner
/// self-fences on its monotonic clock, its bucket record stays valid until
/// the wall-clock expiry, and only then does a peer sweep it, take over and
/// restore. Measured worst case is ~15 s uncovered, so a tighter bound would
/// report slow recoveries as losses and bury the real property — alarms that
/// are never recovered at all.
const UNCOVERED_BOUND: Ms = 20 * TTL;
/// How late a durable armed alarm may still be at quiescence. Above the
/// measured recovery worst case (11.7 s) and below the cooldown, so a genuine
/// failure to recover is caught while a slow one is not miscounted as loss.
const I6_LATE_BOUND: Ms = 25_000;
/// how residency over an armed alarm most recently ended (I7 origin check)
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)] // Fence kept for trace clarity in End debug output
enum End { Crash, Clean, Hibernate, Fence }

#[derive(Clone, Debug)]
enum TruthWrite { Arm { gen: Gen, due: Ms }, Consume { gen: Gen } }

#[derive(Debug)]
struct PendingTruth { commit_at: Ms, node: usize, epoch: Epoch, write: TruthWrite }

/// A modelled object store with real conditional-write semantics.
struct Bucket {
    obj: Option<(Own, Etag)>,
    next_etag: Etag,
    /// every epoch ever written, to detect reuse
    epochs_written: Vec<(Epoch, u8)>,
    /// (gen, attempt) -> (epoch, node) that durably claimed it. A claim is a
    /// create-if-absent: the FIRST writer wins and everyone else is rejected.
    alarm_claims: BTreeMap<(Gen, u32), (Epoch, u8)>,
    /// DURABLE alarm truth (the cell's replicated alarm row)
    truth: Option<(Gen, Ms)>,
    /// durable success records: gen -> durable_at (sim time)
    done: BTreeMap<Gen, Ms>,
    /// the time-bucketed wake index, flattened: gen -> due
    wake_entries: BTreeMap<Gen, Ms>,
    /// Variant B: node -> that node's published index AS VISIBLE IN THE
    /// BUCKET. Rewritten wholesale by every publish, so there is no
    /// per-entry deletion protocol and nothing to orphan at alarm
    /// granularity. The whole object is still deletable — see the sweep.
    node_index: BTreeMap<usize, BTreeMap<Gen, Ms>>,
    /// Variant B: node -> (etag, claimed expiry). The node lease already
    /// exists in the runtime (`ownership::dead_nodes`); death detection
    /// LISTs it, which is why "steady-state read cost is zero" is not
    /// literally true — it is O(nodes) per tick and flat in cell count.
    node_leases: BTreeMap<usize, (Etag, Ms)>,
    /// epoch of the current storage lineage. A fenced node's late replication
    /// lands in its old epoch prefix, invisible to the new lineage — modelled
    /// by rejecting truth commits below this epoch.
    lineage_epoch: Epoch,
}

impl Bucket {
    fn new() -> Self {
        Bucket { obj: None, next_etag: 1, epochs_written: vec![],
                 alarm_claims: BTreeMap::new(), truth: None,
                 done: BTreeMap::new(), wake_entries: BTreeMap::new(),
                 node_index: BTreeMap::new(), node_leases: BTreeMap::new(),
                 lineage_epoch: 0 }
    }

    /// Variant B coverage: is this alarm listed in the published index of a
    /// node that will actually act on it? Mere presence in SOME node's
    /// publication is not coverage — a live node keeps stale rows for cells
    /// it has since lost, and nobody ever reads a live node's publication,
    /// so counting those would launder a genuinely uncovered alarm.
    ///
    /// It counts when the publisher is DOWN (a death-triggered read will
    /// find it) or when the publisher is up and still holds this alarm in
    /// its heap (the publication is the durable backing for that heap).
    fn indexed(&self, gen: Gen, acts: &dyn Fn(usize) -> bool) -> bool {
        self.node_index.iter()
            .any(|(d, ix)| ix.contains_key(&gen) && acts(*d))
    }

    /// create-if-absent on the (gen, attempt) claim record
    fn claim_alarm(&mut self, gen: Gen, attempt: u32, epoch: Epoch, node: u8) -> bool {
        if self.alarm_claims.contains_key(&(gen, attempt)) { return false; }
        self.alarm_claims.insert((gen, attempt), (epoch, node));
        true
    }

    fn get(&self) -> Option<(Own, Etag)> { self.obj }

    fn create(&mut self, own: Own) -> Option<Etag> {
        if self.obj.is_some() { return None; } // If-None-Match:* → 412
        let e = self.next_etag; self.next_etag += 1;
        self.obj = Some((own, e));
        self.epochs_written.push((own.epoch, own.node));
        Some(e)
    }

    fn cas(&mut self, expect: Etag, own: Own) -> Option<Etag> {
        match self.obj {
            Some((_, cur)) if cur == expect => {
                let e = self.next_etag; self.next_etag += 1;
                self.obj = Some((own, e));
                self.epochs_written.push((own.epoch, own.node));
                Some(e)
            }
            _ => None, // If-Match mismatch → 412
        }
    }
}

#[derive(Debug)]
struct Pending { at: u64, node: usize, ev: Event }

#[derive(Clone, Debug)]
struct PresenceHint {
    at: u64,
    node: usize,
    reported_serving: bool,
    reported_epoch: Epoch,
}

/// per-gen accounting for the RPO / orphan-origin invariants
#[derive(Clone, Debug, Default)]
struct GenLog {
    armed_at: Ms,
    durable: bool,
    entry_ever: bool,
    last_end: Option<End>,
    end_at: Ms,
    succeeded: bool,
    abandoned: bool,
}

struct Sim {
    rng: ChaCha8Rng,
    presence_rng: ChaCha8Rng,
    presence_enabled: bool,
    bucket: Bucket,
    cells: Vec<Cell>,
    /// per-node wall-clock offset — models NTP skew, including backward steps
    skew: Vec<i64>,
    /// per-node monotonic clock (never skewed, may pause if the node stalls)
    mono: Vec<u64>,
    queue: Vec<Pending>,
    now: u64,
    partitioned: Vec<bool>,
    down_until: Vec<Option<Ms>>,
    pending_truth: Vec<PendingTruth>,
    /// entry writes owed by the reconcile sweep: (attempt_at, gen, due)
    pending_entries: Vec<(Ms, Gen, Ms)>,
    /// Variant B: index snapshots written locally and replicating to the
    /// bucket — (visible_at, node, snapshot). A hard kill of the writer
    /// loses these exactly as it loses pending truth, which is the claim
    /// the design makes and this is where it is actually tested.
    pending_index: Vec<(Ms, usize, BTreeMap<Gen, Ms>)>,
    /// Variant B: what each node has written to its LOCAL index database.
    /// Survives a process restart (it is a file), which is what makes the
    /// boot path possible without reading the bucket.
    local_index: Vec<BTreeMap<Gen, Ms>>,
    /// Sim time until which this node's REPLICATION is stalled — a
    /// litestream backlog or a bucket brownout. It applies to alarm truth
    /// and to the index alike, because under variant B they are two
    /// databases in one watched directory carried by one litestream
    /// process: a backlog cannot stall one without the other. Stalling only
    /// the index would manufacture a failure that cannot happen, and it is
    /// the whole structural claim of the design that these two now fail
    /// together instead of separately.
    repl_stall: Vec<Ms>,
    /// Nodes that are never coming back: host terminated, scale-down. Their
    /// published index is the ONLY remaining record of what they owned,
    /// which is what makes the death-triggered read load-bearing rather
    /// than merely redundant with each node's own boot restore.
    permanent: Vec<bool>,
    /// Variant B: per-observer node-lease memory, for decision 4's
    /// observed-renewal rule — an etag unmoved for a TTL means dead, no
    /// matter what the (skewable) expiry claims.
    node_seen: Vec<HashMap<usize, (Etag, Ms)>>,
    /// I7 duration bound: when the armed alarm first went uncovered
    uncovered_since: Option<Ms>,
    /// generations already counted as declared crash-window orphans, so the
    /// reported figure is distinct alarms and not per-step observations
    orphans_counted: std::collections::BTreeSet<Gen>,
    /// waker-side lease observation memory per node: (etag, first seen)
    waker_seen: Vec<Option<(Etag, Ms)>>,
    next_gen: Gen,
    gens: BTreeMap<Gen, GenLog>,
    demand_enabled: bool,
    calm: bool,
    serving_epoch: HashMap<usize, Epoch>,
    /// I4': every RunAlarmHandler ever emitted, keyed (gen, attempt)
    #[allow(clippy::type_complexity)]
    alarm_runs: BTreeMap<(Gen, u32), Vec<(usize, Epoch, Ms)>>,
    pub alarms_run: u64,
    pub rpo_lost: u64,
    pub rpo_refires: u64,
    pub abandons: u64,
    pub crash_orphans: u64,
    /// longest continuous stretch with a durable armed alarm and no coverage
    pub max_uncovered: Ms,
    pub spurious_wakes: u64,
    pub max_fire_late: Ms,
    pub max_true_early: Ms,
    pub max_abs_skew: u64,
    /// the duplicate-side-effect window: how far past TTL a node ever served.
    pub max_overshoot: Ms,
    /// how often two nodes served simultaneously at DIFFERENT epochs (allowed,
    /// but it is the window in which side effects can duplicate)
    pub concurrent_serving: u64,
    presence_queue: Vec<PresenceHint>,
    presence_latest: HashMap<usize, (bool, Epoch)>,
    pub presence_delivered: u64,
    pub presence_dropped: u64,
    pub presence_disagreements: u64,
}

impl Sim {
    fn new(seed: u64, nodes: usize, presence_enabled: bool) -> Self {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let skew: Vec<i64> = (0..nodes)
            .map(|_| if rng.gen_bool(0.3) { rng.gen_range(-5000..5000) } else { 0 })
            .collect();
        let sticky = seed % 2 == 1; // even seeds: lazy linger=0; odd: sticky
        Sim {
            rng,
            presence_rng: ChaCha8Rng::seed_from_u64(seed ^ 0xc311_c311_c311_c311),
            presence_enabled,
            bucket: Bucket::new(),
            cells: (0..nodes).map(|i| Cell::new(i as u8, TTL, 0, sticky)).collect(),
            skew,
            mono: vec![0; nodes],
            queue: vec![],
            now: 0,
            partitioned: vec![false; nodes],
            down_until: vec![None; nodes],
            pending_truth: vec![],
            pending_entries: vec![],
            pending_index: vec![],
            local_index: vec![BTreeMap::new(); nodes],
            repl_stall: vec![0; nodes],
            permanent: vec![false; nodes],
            node_seen: vec![HashMap::new(); nodes],
            uncovered_since: None,
            orphans_counted: std::collections::BTreeSet::new(),
            waker_seen: vec![None; nodes],
            next_gen: 1,
            gens: BTreeMap::new(),
            demand_enabled: !seed.is_multiple_of(3), // third of schedules: alarms only
            calm: false,
            serving_epoch: HashMap::new(),
            alarm_runs: BTreeMap::new(),
            alarms_run: 0,
            rpo_lost: 0,
            rpo_refires: 0,
            abandons: 0,
            crash_orphans: 0,
            max_uncovered: 0,
            spurious_wakes: 0,
            max_fire_late: 0,
            max_true_early: 0,
            max_abs_skew: 0,
            max_overshoot: 0,
            concurrent_serving: 0,
            presence_queue: vec![],
            presence_latest: HashMap::new(),
            presence_delivered: 0,
            presence_dropped: 0,
            presence_disagreements: 0,
        }
    }

    fn advance_presence(&mut self) {
        if !self.presence_enabled {
            return;
        }
        // An independent RNG is crucial: advisory traffic must not even alter
        // which authoritative failure schedule gets sampled.
        if self.presence_rng.gen_bool(0.12) {
            let node = self.presence_rng.gen_range(0..self.cells.len());
            let true_epoch = self.serving_epoch.get(&node).copied().unwrap_or(0);
            let reported_serving = if self.presence_rng.gen_bool(0.45) {
                !self.serving_epoch.contains_key(&node)
            } else {
                self.serving_epoch.contains_key(&node)
            };
            let reported_epoch = if self.presence_rng.gen_bool(0.35) {
                true_epoch.saturating_add(self.presence_rng.gen_range(1..5))
            } else {
                true_epoch
            };
            if self.presence_rng.gen_bool(0.2) {
                self.presence_dropped += 1;
            } else {
                let hint = PresenceHint {
                    at: self.now + self.presence_rng.gen_range(0..TTL * 2),
                    node,
                    reported_serving,
                    reported_epoch,
                };
                self.presence_queue.push(hint.clone());
                if self.presence_rng.gen_bool(0.3) {
                    self.presence_queue.push(hint);
                }
            }
        }

        let mut due = Vec::new();
        self.presence_queue.retain(|hint| {
            if hint.at <= self.now {
                due.push(hint.clone());
                false
            } else {
                true
            }
        });
        for i in (1..due.len()).rev() {
            let j = self.presence_rng.gen_range(0..=i);
            due.swap(i, j);
        }
        for hint in due {
            self.presence_delivered += 1;
            let authoritative = self.serving_epoch.get(&hint.node).copied();
            if authoritative != hint.reported_serving.then_some(hint.reported_epoch) {
                self.presence_disagreements += 1;
            }
            self.presence_latest.insert(
                hint.node,
                (hint.reported_serving, hint.reported_epoch),
            );
        }
    }

    fn authority_fingerprint(&self) -> String {
        let mut serving = self
            .serving_epoch
            .iter()
            .map(|(node, epoch)| (*node, *epoch))
            .collect::<Vec<_>>();
        serving.sort_unstable();
        let cells = self
            .cells
            .iter()
            .map(|cell| format!(
                "{}|{:?}|{}|{}|{}|{}|{:?}|{}|{}|{:?}|{:?}|{:?}|{}",
                cell.node, cell.state, cell.serving, cell.last_ok_mono,
                cell.inflight, cell.resident, cell.alarm, cell.hibernating,
                cell.restore_inflight, cell.claim_inflight, cell.running,
                cell.seen_lease, cell.wake_pending,
            ))
            .collect::<Vec<_>>();
        let mut queue = self
            .queue
            .iter()
            .map(|pending| {
                (
                    pending.at,
                    pending.node,
                    format!("{:?}", pending.ev),
                )
            })
            .collect::<Vec<_>>();
        queue.sort_unstable();
        format!(
            "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{}|{}|{}|{}|{}",
            self.bucket.obj,
            self.bucket.epochs_written,
            self.bucket.alarm_claims,
            self.bucket.truth,
            self.bucket.done,
            self.bucket.wake_entries,
            self.bucket.lineage_epoch,
            serving,
            self.alarm_runs,
            cells,
            queue,
            self.partitioned,
            self.down_until,
            self.now,
            self.max_overshoot,
            self.concurrent_serving,
            self.alarms_run,
            self.rpo_lost,
            self.rpo_refires,
            self.abandons,
        )
    }

    fn wall(&self, n: usize) -> Ms { (self.now as i64 + self.skew[n]).max(0) as u64 }

    fn up(&self, n: usize) -> bool { self.down_until[n].is_none() }

    /// does any node currently hold the armed alarm's fate? (resident, mid-
    /// restore, mid-hibernate-flush, or a heap entry on a live owner)
    /// Is this exact alarm held in a live owner's memory — the residency pin?
    ///
    /// Coverage from this source is volatile: it dies with the process. It
    /// counts only while the owner is actually resident AND holds THIS
    /// generation. The older form accepted `c.resident || c.restore_inflight
    /// || c.hibernating` regardless of which alarm the cell held, so any
    /// live owner covered every alarm — which let a cell hibernate with no
    /// durable entry and still satisfy I7. That is precisely the state
    /// fail-closed hibernation exists to prevent, and it is why the
    /// no_fail_closed sabotage produced no violation at 20k seeds.
    fn alarm_held(&self, gen: Gen) -> bool {
        self.cells.iter().enumerate().any(|(i, c)| {
            self.up(i)
                && matches!(c.state, State::Owned { .. })
                && c.resident
                && c.alarm.map(|a| a.gen == gen).unwrap_or(false)
        })
    }

    fn record_end(&mut self, gen: Gen, end: End) {
        let at = self.now;
        let g = self.gens.entry(gen).or_default();
        g.last_end = Some(end);
        g.end_at = at;
    }

    fn apply(&mut self, n: usize, actions: Vec<Action>) -> Result<(), String> {
        for a in actions {
            // network delay, drops and reordering all come from the seed
            let delay = self.rng.gen_range(1..60);
            let drop = self.partitioned[n] || self.rng.gen_bool(0.06);
            let at = self.now + delay;
            let ev = match a {
                Action::Get => {
                    if drop { Event::GetFailed } else {
                        match self.bucket.get() {
                            Some((own, etag)) => Event::GetOk { own, etag },
                            None => Event::GetNotFound,
                        }
                    }
                }
                Action::CasCreate { epoch, expires_wall_ms } => {
                    if drop { Event::CasFailed } else {
                        let own = Own { node: n as u8, epoch, expires_wall_ms };
                        match self.bucket.create(own) {
                            Some(e) => Event::CasOk { epoch, etag: e },
                            None => Event::CasRejected,
                        }
                    }
                }
                Action::CasTakeover { etag, epoch, expires_wall_ms }
                | Action::CasRenew { etag, epoch, expires_wall_ms } => {
                    if drop { Event::CasFailed } else {
                        let own = Own { node: n as u8, epoch, expires_wall_ms };
                        match self.bucket.cas(etag, own) {
                            Some(e) => Event::CasOk { epoch, etag: e },
                            None => Event::CasRejected,
                        }
                    }
                }
                Action::StartServing { epoch } => { self.serving_epoch.insert(n, epoch); continue; }
                Action::StopServing => { self.serving_epoch.remove(&n); continue; }
                Action::ArmDurable { gen, due_wall_ms } => {
                    let g = self.gens.entry(gen).or_default();
                    g.armed_at = self.now;
                    let epoch = match self.cells[n].state {
                        State::Owned { epoch, .. } => epoch, _ => 0 };
                    let at = self.truth_commit_at(n);
                    self.pending_truth.push(PendingTruth {
                        commit_at: at, node: n, epoch,
                        write: TruthWrite::Arm { gen, due: due_wall_ms } });
                    // the index row, written alongside the arm
                    self.index_write(n, |ix| { ix.insert(gen, due_wall_ms); });
                    continue;
                }
                Action::ConsumeAlarm { gen } => {
                    let epoch = match self.cells[n].state {
                        State::Owned { epoch, .. } => epoch, _ => 0 };
                    let at = self.truth_commit_at(n);
                    self.pending_truth.push(PendingTruth {
                        commit_at: at, node: n, epoch,
                        write: TruthWrite::Consume { gen } });
                    // The row is dropped when the consume COMMITS, not here
                    // — see commit_pending_truth. Dropping it on intent
                    // loses the alarm whenever the consume itself is lost to
                    // the RPO window: truth still says armed, the node
                    // believes it finished, and the index was the only
                    // remaining way to find it (seed 893).
                    continue;
                }
                Action::PutWakeEntry { gen, due_wall_ms } => {
                    // The hibernate sync wait, kept by BOTH designs: this
                    // node's replication reaches the bucket before the cell
                    // is released, so a pending consume cannot be lost.
                    let sync_truth = |s: &mut Self| {
                        let flush: Vec<usize> = s.pending_truth.iter()
                            .enumerate()
                            .filter(|(_, pt)| pt.node == n)
                            .map(|(i, _)| i).rev().collect();
                        for i in flush {
                            let mut pt = s.pending_truth.remove(i);
                            pt.commit_at = s.now;
                            s.pending_truth.push(pt);
                        }
                        s.commit_pending_truth();
                    };
                    if PER_NODE_INDEX {
                        // Variant B's fail-closed gate. There is no PUT to
                        // make: the row was written locally when the alarm
                        // was armed. The gate asks whether it has REPLICATED
                        // — the same replica-txid check hibernation already
                        // performs for cell state, against one more database
                        // in the same watched directory.
                        let published = self.bucket.node_index.get(&n)
                            .map(|ix| ix.contains_key(&gen)).unwrap_or(false);
                        if published { self.gens.entry(gen).or_default().entry_ever = true; }
                        if published || cfg!(feature = "no_index_publish_gate") {
                            sync_truth(self);
                            Event::WakeEntryOk
                        } else {
                            // not replicated yet: stay resident and retry.
                            Event::WakeEntryFailed
                        }
                    } else if drop { Event::WakeEntryFailed } else {
                        self.bucket.wake_entries.insert(gen, due_wall_ms);
                        self.gens.entry(gen).or_default().entry_ever = true;
                        sync_truth(self);
                        Event::WakeEntryOk
                    }
                }
                Action::DeleteWakeEntries { upto_gen } => {
                    // Variant B has NO per-alarm deletion. A publication is
                    // rewritten wholesale by its owner, so a superseded row
                    // simply stops being republished. This branch doing
                    // nothing is the mechanism being absent, not skipped.
                    if !PER_NODE_INDEX && !drop {
                        self.bucket.wake_entries.retain(|g, _| *g > upto_gen);
                    } // a dropped delete = a stale entry = one spurious wake
                    continue;
                }
                Action::RestoreTruth => {
                    if let State::Owned { epoch, .. } = self.cells[n].state {
                        if epoch > self.bucket.lineage_epoch {
                            self.bucket.lineage_epoch = epoch;
                        }
                    }
                    if drop {
                        // restore failed; the cell is not resident. Clear the
                        // latch so a later hint can retry.
                        self.cells[n].restore_inflight = false;
                        continue;
                    }
                    if std::env::var("P0F_TRACE").is_ok() {
                        eprintln!("t={} n{} RESTORE truth={:?} lineage={}",
                            self.now, n, self.bucket.truth, self.bucket.lineage_epoch);
                    }
                    // A generation whose success is already durable is not
                    // armed, whatever the truth row still says. In the runtime
                    // these are the same object — the alarm row IS the truth,
                    // and completing the handler updates it — so a restore
                    // cannot hand back an alarm that has durably completed.
                    // Modelling `done` and `truth` as separate records left a
                    // window where it could, and any activation landing in it
                    // reran a finished alarm (I4').
                    let alarm = self.bucket.truth
                        .filter(|(gen, _)| !self.bucket.done.contains_key(gen))
                        .map(|(gen, due)| {
                            // resume at the attempt after the last claimed one
                            let attempt = self.bucket.alarm_claims.keys().rev()
                                .find(|(g, _)| *g == gen).map(|(_, a)| a + 1).unwrap_or(0);
                            AlarmLocal { gen, due_wall_ms: due, attempt }
                        });
                    if alarm.is_none() { self.spurious_wakes += 1; }
                    Event::RestoreOk { alarm }
                }
                Action::ClaimAlarm { gen, attempt, epoch } => {
                    if std::env::var("P0F_TRACE").is_ok() {
                        eprintln!("t={} n{} CLAIM gen={} att={} wall={} alarm={:?}",
                            self.now, n, gen, attempt, self.wall(n),
                            self.cells[n].alarm);
                    }
                    if let Some(a) = self.cells[n].alarm {
                        if a.gen == gen && self.wall(n) < a.due_wall_ms {
                            return Err(format!(
                                "I5 VIOLATED: alarm {} claimed at wall {} before due {}",
                                gen, self.wall(n), a.due_wall_ms));
                        }
                    }
                    if drop { Event::AlarmCommitFailed { gen, attempt } } else {
                        // the claim is only valid if we still hold the epoch
                        let holds = matches!(self.bucket.obj,
                            Some((o, _)) if o.epoch == epoch && o.node == n as u8);
                        if holds && self.bucket.claim_alarm(gen, attempt, epoch, n as u8) {
                            Event::AlarmCommitted { gen, attempt, epoch }
                        } else {
                            Event::AlarmCommitFailed { gen, attempt }
                        }
                    }
                }
                Action::RunAlarmHandler { gen, attempt, epoch } => {
                    if std::env::var("P0F_TRACE").is_ok() {
                        eprintln!("t={} n{} RUN gen={} att={} ep={} done={:?} truth={:?}",
                            self.now, n, gen, attempt, epoch,
                            self.bucket.done.get(&gen), self.bucket.truth);
                    }
                    // THE side effect. Record every occurrence and check the
                    // timing invariants at the moment of firing.
                    let due = self.bucket.truth
                        .filter(|(g, _)| *g == gen).map(|(_, d)| d)
                        .or_else(|| self.cells[n].alarm
                            .filter(|a| a.gen == gen).map(|a| a.due_wall_ms));
                    if let Some(due) = due {
                        if self.now < due {
                            let early = due - self.now;
                            if early > self.max_true_early { self.max_true_early = early; }
                        } else {
                            let late = self.now - due;
                            if late > self.max_fire_late { self.max_fire_late = late; }
                        }
                    }
                    if let Some(done_at) = self.bucket.done.get(&gen) {
                        return Err(format!(
                            "I4' VIOLATED: alarm {} reran after durable success at {}",
                            gen, done_at));
                    }
                    if self.gens.get(&gen).map(|g| g.succeeded).unwrap_or(false) {
                        self.rpo_refires += 1; // success existed, not yet durable
                    }
                    let runs = self.alarm_runs.entry((gen, attempt)).or_default();
                    runs.push((n, epoch, self.now));
                    self.alarms_run += 1;
                    if runs.len() > 1 {
                        return Err(format!(
                            "I4' VIOLATED: alarm ({},{}) ran {} times: {:?}",
                            gen, attempt, runs.len(), runs));
                    }
                    // sample the handler outcome; failures retry with backoff
                    let ok = self.rng.gen_bool(0.75);
                    if ok { self.gens.entry(gen).or_default().succeeded = true; }
                    self.queue.push(Pending {
                        at: self.now + self.rng.gen_range(1..40), node: n,
                        ev: Event::AlarmOutcome { gen, ok } });
                    continue;
                }
            };
            self.queue.push(Pending { at, node: n, ev });
        }
        Ok(())
    }

    /// The reconcile sweep. Mirrors the runtime: it runs over cells that are
    /// RESIDENT on this node, and a dropped write is retried on the next
    /// tick rather than abandoned. A cell that hibernates before its entry
    /// lands is exactly the case fail-closed hibernation exists to refuse.
    fn run_entry_sweep(&mut self) {
        let now = self.now;
        let mut due: Vec<(Ms, Gen, Ms)> = vec![];
        self.pending_entries.retain(|e| {
            if e.0 <= now { due.push(*e); false } else { true }
        });
        for (_, gen, entry_due) in due {
            // only the resident owner reconciles, and only while the alarm is
            // still the committed truth
            let holder = self.cells.iter().enumerate().position(|(i, c)| {
                self.up(i) && matches!(c.state, State::Owned { .. }) && c.resident
                    && c.alarm.map(|a| a.gen == gen).unwrap_or(false)
            });
            let still_truth = self.bucket.truth.map(|(g, _)| g == gen).unwrap_or(false);
            if !still_truth { continue; }
            let Some(n) = holder else { continue };
            if self.partitioned[n] || self.rng.gen_bool(0.06) {
                self.pending_entries.push((now + SWEEP_LAG, gen, entry_due)); // retry
                continue;
            }
            self.bucket.wake_entries.insert(gen, entry_due);
            self.gens.entry(gen).or_default().entry_ever = true;
        }
    }

    /// When this node's next truth write becomes durable. Writes to ONE
    /// database commit in order — litestream applies LTX frames by txid —
    /// so a replication stall that delays an arm must delay everything
    /// behind it. Letting a consume overtake its own arm re-armed an alarm
    /// that had already completed, and left it armed forever (seed 1506).
    fn truth_commit_at(&self, n: usize) -> Ms {
        let mut at = (self.now + REPL_LAG).max(self.repl_stall[n]);
        if let Some(last) = self.pending_truth.iter()
            .filter(|p| p.node == n).map(|p| p.commit_at).max() {
            at = at.max(last + 1);
        }
        at
    }

    /// A write to this node's own index database: an ordinary local sqlite
    /// transaction, which litestream then carries to the bucket on the same
    /// cadence as cell state.
    ///
    /// This is the whole difference from the current design. A wake entry is
    /// a bucket PUT and cannot be paid per arm (~$2,160/mo at 10k cells
    /// arming once a minute), which is why today's entry is deferred to the
    /// reconcile sweep and why an owner dying in that window orphans the
    /// alarm. A local write costs nothing to do eagerly, so it happens AT
    /// THE ARM and the orphan window collapses to replication lag — the
    /// window alarm truth already has. `index_at_sweep` re-imposes the old
    /// timing to measure exactly what that buys.
    ///
    /// The index is NOT a projection of live memory. A node that restarts
    /// has forgotten which cells it owns, and republishing a projection
    /// would erase its own record of still-armed alarms — found at seed 11,
    /// and the reason the "wholesale rewrite, so no deletion protocol"
    /// framing in the design document does not survive contact.
    fn index_write(&mut self, n: usize, f: impl FnOnce(&mut BTreeMap<Gen, Ms>)) {
        if !PER_NODE_INDEX { return; }
        let mut ix = self.local_index[n].clone();
        f(&mut ix);
        if ix == self.local_index[n] { return; }
        if std::env::var("P0F_TRACE").is_ok() {
            eprintln!("t={} n{} IXWRITE {:?} -> {:?}", self.now, n,
                self.local_index[n], ix);
        }
        self.local_index[n] = ix.clone();
        // The index is a SEPARATE database from the cell's, so even sharing
        // one litestream process the two syncs are not atomic with each
        // other. The jitter is that residual gap — the dual write the design
        // document admits it still has — and it is what the fail-closed
        // hibernation gate has to stand in front of.
        let jitter = self.rng.gen_range(0..REPL_LAG);
        let delay = if INDEX_AT_SWEEP { SWEEP_LAG + REPL_LAG } else { REPL_LAG };
        let mut at = (self.now + delay + jitter).max(self.repl_stall[n]);
        // Replication of one database is ORDERED: litestream applies LTX
        // frames in txid order, so a later snapshot can never land before an
        // earlier one. Letting per-write jitter reorder them resurrected
        // deleted rows and produced failures that cannot happen.
        if let Some(last) = self.pending_index.iter()
            .filter(|p| p.1 == n).map(|p| p.0).max() {
            at = at.max(last + 1);
        }
        self.pending_index.push((at, n, ix));
    }

    /// Replication of the index databases, on the same cadence and with the
    /// same loss window as alarm truth. This is the design's central claim
    /// — both are lost the same way — and modelling them with one lag is
    /// how the claim gets tested rather than asserted.
    fn commit_pending_index(&mut self) {
        let now = self.now;
        let mut i = 0;
        while i < self.pending_index.len() {
            if self.pending_index[i].0 <= now {
                let (_, n, snap) = self.pending_index.remove(i);
                for gen in snap.keys() {
                    self.gens.entry(*gen).or_default().entry_ever = true;
                }
                self.bucket.node_index.insert(n, snap);
            } else { i += 1; }
        }
    }

    /// Variant B's index maintenance, on the node's existing reconcile tick.
    /// Three rules, and each one is here because the model produced a lost
    /// alarm without it:
    ///
    /// - ADD what I own. Writing the row only when user code calls setAlarm
    ///   is not enough: discovery is keyed on the OWNER's publication and
    ///   ownership moves, so a node that inherits an armed alarm through
    ///   activation and then dies publishes nothing (seed 62).
    /// - PRUNE only on positive evidence that a live OTHER node owns the
    ///   cell. Never prune by forgetting — a restarted node has forgotten
    ///   everything, and republishing its ignorance erases its own record of
    ///   still-armed alarms (seed 11).
    /// - DRIVE due rows, repeatedly. The index is a durable work list, not a
    ///   one-shot timer: a node that probes once and finds a live owner —
    ///   including its OWN pre-restart ownership record, which has not yet
    ///   expired — must come back, or the alarm is stranded (seed 77).
    fn run_index_maintenance(&mut self) {
        if !PER_NODE_INDEX { return; }
        for n in 0..self.cells.len() {
            if !self.up(n) { continue; }
            let owned = matches!(self.cells[n].state, State::Owned { .. });
            if let Some(a) = self.cells[n].alarm.filter(|_| owned) {
                self.index_write(n, |ix| { ix.insert(a.gen, a.due_wall_ms); });
            }
            let wall = self.wall(n);
            // The cell's current live owner, if it is somebody else. Pruning
            // must be judged against THAT node's publication specifically,
            // never against "some other node" — two nodes each seeing the
            // other's row would both prune and the alarm would vanish from
            // every index at once (seed 3026). Anchoring on the owner makes
            // the rule asymmetric: the owner never prunes what it holds, so
            // there is always exactly one index that must not drop the row.
            let owner = match self.bucket.get() {
                Some((o, _)) if o.node != n as u8 && o.expires_wall_ms > wall =>
                    Some(o.node as usize),
                _ => None,
            };
            // ACTIVATION DEBT, rediscovered from the bucket. A cell whose
            // ownership record names me while I am not running it is debt —
            // `Ctx::owed_activations` in the runtime — and after a restart
            // the node has no memory of owing it. The index cannot supply
            // this: on a fresh host with an unreplicated row both copies are
            // gone while alarm truth is durable, and a node that restarts
            // faster than its own lease lapses is never swept by a peer
            // either. So the node asks the bucket what it owns, O(my cells),
            // and keeps asking until the cell is running (seed 161). This is
            // the SECOND scan this design does not delete.
            let owns_idle = matches!(self.bucket.get(), Some((o, _))
                if o.node == n as u8) && !owned;
            if owns_idle && self.rng.gen_bool(0.15) {
                self.queue.push(Pending {
                    at: self.now + 1, node: n, ev: Event::WakeHint });
            }
            let held = self.cells[n].alarm.map(|a| a.gen);
            let rows: Vec<(Gen, Ms)> = self.local_index[n].iter()
                .map(|(g, d)| (*g, *d)).collect();
            for (gen, due) in rows {
                // Prune only once the alarm is DURABLY published by someone
                // else. "Another node appears to own the cell" is not
                // enough: that node may not have replicated its own row yet,
                // and dropping ours in that window loses the alarm when it
                // crashes (seed 280). This is the same rule that governs
                // deleting a dead node's publication, and stating it once is
                // the point — a row may leave an index only when the alarm
                // it names is durably held by another index or durably
                // consumed.
                let owner_has = owner.map(|o| self.bucket.node_index.get(&o)
                    .map(|ix| ix.contains_key(&gen)).unwrap_or(false))
                    .unwrap_or(false);
                if owner_has && held != Some(gen) {
                    self.index_write(n, |ix| { ix.remove(&gen); });
                    continue;
                }
                if due <= wall && !owned && self.rng.gen_bool(0.3) {
                    self.queue.push(Pending {
                        at: self.now + 1, node: n, ev: Event::WakeHint });
                }
            }
        }
    }

    /// Variant B discovery. Every live node renews a lease; a lapsed lease
    /// is the only trigger that makes anyone read anyone else's index. In a
    /// healthy fleet nothing is read at all — the cost is the O(nodes)
    /// lease scan, not an O(cells) or O(due) index scan.
    fn run_index_discovery(&mut self) {
        if !PER_NODE_INDEX { return; }
        // A self-fenced node has HALTED. It must therefore STOP RENEWING its
        // node lease, and that is a load-bearing design rule rather than a
        // detail: variant B's discovery is death-triggered, so a node that
        // is halted but still advertising itself as alive is invisible to
        // every recovery path, and the alarms named only in its publication
        // are stranded (seed 94). The current design is insensitive to this
        // because its wake entries sit in a shared prefix that every waker
        // lists regardless of who owns what. Under variant B, "halt" and
        // "stop renewing the node lease" have to be the same act.
        for n in 0..self.cells.len() {
            let halted = matches!(self.cells[n].state, State::Fenced);
            if self.up(n) && !self.partitioned[n] && !halted {
                let etag = self.bucket.next_etag;
                self.bucket.next_etag += 1;
                let exp = self.wall(n) + TTL;
                self.bucket.node_leases.insert(n, (etag, exp));
            }
        }
        if cfg!(feature = "no_index_death_read") { return; }
        for obs in 0..self.cells.len() {
            if !self.up(obs) || !self.rng.gen_bool(0.15) { continue; }
            let wall = self.wall(obs);
            let leases: Vec<(usize, Etag, Ms)> = self.bucket.node_leases.iter()
                .map(|(d, (e, x))| (*d, *e, *x)).collect();
            for (dead, etag, expires) in leases {
                if dead == obs { continue; }
                // decision 4: judge by observed renewal, not claimed expiry,
                // so a fast-clocked node's far-future expiry cannot defer
                // takeover by its skew.
                let stale = match self.node_seen[obs].get(&dead) {
                    Some((e, first)) if *e == etag =>
                        self.mono[obs].saturating_sub(*first) > TTL,
                    _ => {
                        self.node_seen[obs].insert(dead, (etag, self.mono[obs]));
                        false
                    }
                };
                if expires > wall && !stale { continue; }
                let listed: Vec<(Gen, Ms)> = self.bucket.node_index
                    .get(&dead).map(|ix| ix.iter().map(|(g, d)| (*g, *d)).collect())
                    .unwrap_or_default();
                // THE BACKSTOP, and the reason this design does not delete
                // the owner-death sweep. A node can die having committed
                // alarm truth but not yet replicated its index row — the two
                // are separate databases and their syncs are not atomic with
                // each other, so a backlog between them leaves an alarm that
                // is durable and unlisted. Nothing in the publication can
                // reveal that, because the publication is what is missing.
                // The only way to learn it is to restore the cell's truth,
                // which is exactly what the existing sweep does.
                //
                // What the index buys is not the sweep's deletion but its
                // PRECISION: in the overwhelmingly common case the reader
                // already knows which cells to wake and the scan is a
                // formality. The scan stays as the correctness path.
                if !cfg!(feature = "no_index_death_scan") {
                    self.queue.push(Pending {
                        at: self.now + 1, node: obs, ev: Event::WakeHint });
                }
                if listed.is_empty() { continue; }
                // One read of one small database names exactly the cells to
                // wake. No LIST of a wake prefix, and no scan of every cell
                // the dead node owned.
                //
                // Every listed cell is activated, due or not. Adopting the
                // not-yet-due ones into the reader's own heap instead would
                // preserve hibernation, but only by making the reader
                // durably responsible for another node's alarms — which is
                // entry adoption, the mechanism this design exists to
                // delete. Activating is simpler and self-correcting: the new
                // owner publishes the row in its OWN index and the cell
                // re-hibernates. The cost is a transient loss of hibernation
                // for one dead node's armed cells.
                self.queue.push(Pending {
                    at: self.now + 1, node: obs, ev: Event::WakeHint });
                // Deleting a dead node's publication is the ONE deletion
                // this design keeps, and it obeys the same rule the per-cell
                // entries did: only once the work it describes is covered
                // elsewhere. Deleting on read is eager_entry_delete's bug in
                // per-node clothing.
                //
                // "Covered elsewhere" must mean DURABLY — published, not
                // merely held in some node's RAM (seed 13) — and it must be
                // published by THE CELL'S CURRENT OWNER, not by any node
                // that happens to still list it. A node that has pruned its
                // row locally still shows the old row in the bucket until
                // the removal replicates, and honouring that phantom lets it
                // authorise deleting the one real publication (seed 1506).
                // One cell, one authoritative publisher.
                let owner = self.bucket.get()
                    .filter(|(o, _)| o.expires_wall_ms > wall)
                    .map(|(o, _)| o.node as usize);
                let covered = owner.map(|o| o != dead && listed.iter().all(|(g, _)|
                    self.bucket.node_index.get(&o)
                        .map(|ix| ix.contains_key(g)).unwrap_or(false)))
                    .unwrap_or(false);
                if covered || cfg!(feature = "eager_index_delete") {
                    self.bucket.node_index.remove(&dead);
                    self.bucket.node_leases.remove(&dead);
                    self.node_seen[obs].remove(&dead);
                }
            }
        }
    }

    fn commit_pending_truth(&mut self) {
        let now = self.now;
        let mut i = 0;
        while i < self.pending_truth.len() {
            if self.pending_truth[i].commit_at <= now {
                let p = self.pending_truth.remove(i);
                if std::env::var("P0F_TRACE").is_ok() {
                    eprintln!("t={} COMMIT n{} ep={} lineage={} {:?}",
                        self.now, p.node, p.epoch, self.bucket.lineage_epoch, p.write);
                }
                if p.epoch < self.bucket.lineage_epoch { continue; }
                if p.epoch > self.bucket.lineage_epoch {
                    self.bucket.lineage_epoch = p.epoch;
                }
                match p.write {
                    TruthWrite::Arm { gen, due } => {
                        self.bucket.truth = Some((gen, due));
                        if !cfg!(feature = "no_entry_with_truth") && !PER_NODE_INDEX {
                            // The owner's next reconcile sweep writes it, over
                            // resident cells only — the entry does NOT appear
                            // atomically with the arm. This model wrote it
                            // atomically until 2026-07-26, which made the
                            // fail-closed hibernation gate decorative: the
                            // entry it guarantees already existed before any
                            // cell could hibernate.
                            self.pending_entries.push((now + SWEEP_LAG, gen, due));
                        }
                        self.gens.entry(gen).or_default().durable = true;
                    }
                    TruthWrite::Consume { gen } => {
                        if self.bucket.truth.map(|(g, _)| g == gen).unwrap_or(false) {
                            self.bucket.truth = None;
                        }
                        self.bucket.done.insert(gen, now);
                        self.bucket.wake_entries.remove(&gen);
                        // Now — and only now — the index row may go.
                        self.index_write(p.node, |ix| { ix.remove(&gen); });
                        let g = self.gens.entry(gen).or_default();
                        if !g.succeeded { g.abandoned = true; self.abandons += 1; }
                    }
                }
            } else { i += 1; }
        }
    }

    fn crash_node(&mut self, n: usize, clean: bool) {
        if std::env::var("P0F_TRACE").is_ok() {
            eprintln!("t={} n{} {} resident={} alarm={:?}", self.now, n,
                if clean { "CLEAN" } else { "CRASH" },
                self.cells[n].resident, self.cells[n].alarm);
        }
        if clean {
            // drain: pending truth flushes, and an armed resident cell gets
            // its wake entry written (retried until success — the deploy path)
            let flush: Vec<PendingTruth> = {
                let mut kept = vec![];
                let mut fl = vec![];
                for p in self.pending_truth.drain(..) {
                    if p.node == n { fl.push(p) } else { kept.push(p) }
                }
                self.pending_truth = kept;
                fl
            };
            for p in flush {
                if p.epoch < self.bucket.lineage_epoch { continue; }
                match p.write {
                    TruthWrite::Arm { gen, due } => {
                        self.bucket.truth = Some((gen, due));
                        if !cfg!(feature = "no_entry_with_truth") {
                            self.bucket.wake_entries.insert(gen, due);
                            self.gens.entry(gen).or_default().entry_ever = true;
                        }
                        self.gens.entry(gen).or_default().durable = true;
                    }
                    TruthWrite::Consume { gen } => {
                        if self.bucket.truth.map(|(g, _)| g == gen).unwrap_or(false) {
                            self.bucket.truth = None;
                        }
                        self.bucket.done.insert(gen, self.now);
                        self.bucket.wake_entries.remove(&gen);
                    }
                }
            }
            if self.cells[n].resident && !PER_NODE_INDEX {
                if let Some(a) = self.cells[n].alarm {
                    self.bucket.wake_entries.insert(a.gen, a.due_wall_ms);
                    self.gens.entry(a.gen).or_default().entry_ever = true;
                }
            }
            // Variant B's drain is litestream's own shutdown flush, not a
            // wake-entry sweep: the index database is flushed like every
            // other database in the watched directory.
            let flush_ix: Vec<(Ms, usize, BTreeMap<Gen, Ms>)> = {
                let mut kept = vec![];
                let mut fl = vec![];
                for p in self.pending_index.drain(..) {
                    if p.1 == n { fl.push(p) } else { kept.push(p) }
                }
                self.pending_index = kept;
                fl
            };
            for (_, node, snap) in flush_ix {
                for gen in snap.keys() {
                    self.gens.entry(*gen).or_default().entry_ever = true;
                }
                self.bucket.node_index.insert(node, snap);
            }
        } else {
            // hard kill: in-flight truth writes from this node are lost
            let before = self.pending_truth.len();
            self.pending_truth.retain(|p| p.node != n);
            let lost = before - self.pending_truth.len();
            for _ in 0..lost { self.rpo_lost += 1; }
            // ...and so are in-flight index writes. The design's claim is
            // that discoverability is now lost in the SAME window and the
            // SAME way as truth, rather than in a separate sweep-shaped
            // window. Dropping both here is what puts that under test.
            self.pending_index.retain(|p| p.1 != n);
            // Host replacement, or simply a container with a fresh volume:
            // the local index FILE does not survive. Without this the model
            // let every node recover from its own disk, so the published
            // copy was never load-bearing and three of the four variant-B
            // sabotages produced no violation at 1,500 seeds. A design whose
            // safety rests on a local file surviving is not a distributed
            // design.
            if self.rng.gen_bool(0.5) { self.local_index[n].clear(); }
        }
        if let Some((gen, _)) = self.bucket.truth {
            let held_here = self.cells[n].resident
                || self.cells[n].alarm.map(|a| a.gen == gen).unwrap_or(false);
            if held_here {
                self.record_end(gen, if clean { End::Clean } else { End::Crash });
            }
        }
        let sticky = self.cells[n].sticky;
        self.cells[n] = Cell::new(n as u8, TTL, self.mono[n], sticky);
        self.serving_epoch.remove(&n);
        self.queue.retain(|p| p.node != n);
        // Most outages are short (a restart); some are long enough that the
        // node cannot recover its own alarms and a PEER has to. Without the
        // long tail every node came back inside a few seconds and the
        // death-triggered read was never the path that mattered.
        // Some hosts never come back. Kept rare, and never applied to the
        // second-to-last survivor, so schedules still have a fleet to
        // recover with. A permanently lost node's published index is the
        // only surviving record of the cells it owned.
        let survivors = (0..self.cells.len())
            .filter(|i| *i != n && self.up(*i) && !self.permanent[*i]).count();
        if !clean && survivors >= 2 && self.rng.gen_bool(0.08) {
            self.permanent[n] = true;
            self.down_until[n] = Some(Ms::MAX);
            return;
        }
        let outage = if self.rng.gen_bool(0.15) {
            self.rng.gen_range(3_000..30_000)
        } else {
            self.rng.gen_range(200..3_000)
        };
        self.down_until[n] = Some(self.now + outage);
    }

    fn restart_node(&mut self, n: usize) {
        self.down_until[n] = None;
        let wall = self.wall(n);
        if PER_NODE_INDEX {
            // Variant B's boot path. The insight that makes it cheap: the
            // index database IS the tier-2 timer heap, made durable. A
            // restarting node reads its own index — the local file, which
            // survived — and re-arms one timer per row. No LIST, no
            // fleet-wide scan, and no dependence on a peer having noticed:
            // a node that restarts faster than its own lease TTL is
            // invisible to every peer, so without this nothing covers it.
            //
            // It RESTORES from its own replica rather than trusting the
            // local file, because on a fresh host there is no local file —
            // and litestream restore is already how every other database in
            // this system comes back, so the index is not a special case.
            // The union of the two matters in both directions: the replica
            // holds what a wiped disk lost, and the local file holds writes
            // that had not replicated when the process died.
            //
            // Driving the rows is `run_index_maintenance`'s job, not a
            // one-shot timer set here — see seed 77.
            if cfg!(feature = "no_index_boot_scan") {
                self.local_index[n] = BTreeMap::new();
                return;
            }
            let restored = self.bucket.node_index.get(&n).cloned()
                .unwrap_or_default();
            for (g, d) in restored {
                self.local_index[n].entry(g).or_insert(d);
            }
            // The boot OWNERSHIP scan is not set up here as a one-shot: it
            // is standing activation debt, driven by run_index_maintenance
            // until the cell is actually running. A single probe is not
            // enough, because a node that restarts inside its own lease
            // finds an ownership record naming itself, still unexpired, and
            // backs off from its own ghost (seeds 77, 161).
            if !self.local_index[n].is_empty() {
                let snap = self.local_index[n].clone();
                self.pending_index.push((self.now + REPL_LAG, n, snap));
            }
            return;
        }
        // boot scan: one LIST of the due wake buckets (wiki/alarms.md
        // decision 8 companion — closes the deploy/restart gap at tier-2)
        if self.bucket.wake_entries.values().any(|due| *due <= wall) {
            self.queue.push(Pending { at: self.now + 1, node: n, ev: Event::WakeHint });
        }
    }

    /// I1: no two nodes serve the SAME epoch (that would be two writers to one
    ///     LTX prefix — the silent-corruption case measured in P0C finding 2)
    /// I2: epochs never decrease, and any CHANGE OF OWNER strictly increments
    /// I3: the fence bounds overshoot past TTL
    /// I7: a durable armed alarm is held by a live node, covered by a wake
    ///     entry, or is a crash-window orphan — never silently uncovered
    fn check(&mut self) -> Result<(), String> {
        let mut seen: HashMap<Epoch, usize> = HashMap::new();
        for (n, ep) in &self.serving_epoch {
            if let Some(other) = seen.insert(*ep, *n) {
                return Err(format!("I1 VIOLATED: nodes {} and {} both serving epoch {}", other, n, ep));
            }
        }
        let mut last_ep = 0;
        let mut last_node: Option<u8> = None;
        for (ep, node) in &self.bucket.epochs_written {
            if *ep < last_ep {
                return Err(format!("I2 VIOLATED: epoch went backwards {} -> {}", last_ep, ep));
            }
            if *ep == last_ep {
                if let Some(prev) = last_node {
                    if prev != *node {
                        return Err(format!(
                            "I2 VIOLATED: node {} took epoch {} from node {} WITHOUT incrementing",
                            node, ep, prev));
                    }
                }
            }
            last_ep = *ep; last_node = Some(*node);
        }
        if self.serving_epoch.len() > 1 { self.concurrent_serving += 1; }
        let mut worst = 0;
        for n in self.serving_epoch.keys() {
            let c = &self.cells[*n];
            let elapsed = self.mono[*n].saturating_sub(c.last_ok_mono);
            if elapsed > TTL {
                let over = elapsed - TTL;
                if over > worst { worst = over; }
                if over > TTL {
                    return Err(format!(
                        "I3 VIOLATED: node {} served {}ms past TTL — fence not working",
                        n, over));
                }
            }
        }
        if worst > self.max_overshoot { self.max_overshoot = worst; }
        // I7, as a duration bound. A momentary gap is legitimate: the sweep
        // writes the entry a tick after the arm commits, and a fenced owner's
        // successor is uncovered until it restores. The design property is
        // that no gap OUTLIVES RECOVERY. Asserting the instantaneous form
        // required a crash exemption broad enough to launder real losses, and
        // was only satisfiable at all because the entry used to appear
        // atomically with the arm (wiki/test-vacuity-2026-07-25.md).
        match self.bucket.truth {
            Some((gen, _)) => {
                let covered = self.alarm_held(gen) || if PER_NODE_INDEX {
                    // Covered when a node's PUBLISHED index lists the alarm
                    // AND that node will still act on it: either it is down,
                    // so a death-triggered read finds the row, or its own
                    // durable local index still holds it, so it has a timer
                    // for it and its publication outlives it. A published row
                    // the publisher has since dropped locally is stale and
                    // covers nothing — counting those would let a live node's
                    // leftovers launder a genuinely uncovered alarm.
                    let acts = |d: usize|
                        !self.up(d) || self.local_index[d].contains_key(&gen);
                    self.bucket.indexed(gen, &acts)
                } else {
                    self.bucket.wake_entries.contains_key(&gen)
                };
                if covered {
                    self.uncovered_since = None;
                } else {
                    let since = *self.uncovered_since.get_or_insert(self.now);
                    let held = self.now.saturating_sub(since);
                    if held > self.max_uncovered { self.max_uncovered = held; }
                    // The one declared window: the owner died before its first
                    // reconcile sweep could write the entry, so the arm never
                    // had a chance to become discoverable. Narrow on purpose —
                    // it asks WHEN the owner died relative to the arm, which
                    // the old exemption did not, and so it cannot excuse a
                    // cell that lived for sweeps with a durable arm and no
                    // entry. That is the state fail-closed hibernation exists
                    // to refuse, and it is what gives no_fail_closed teeth.
                    let g = self.gens.get(&gen).cloned().unwrap_or_default();
                    let died_before_first_sweep = !g.entry_ever
                        && g.last_end.is_some()
                        && g.end_at.saturating_sub(g.armed_at)
                            <= PUBLISH_WINDOW + REPL_LAG;
                    if died_before_first_sweep {
                        if self.orphans_counted.insert(gen) {
                            self.crash_orphans += 1;
                        }
                        self.uncovered_since = None;
                    } else if held > UNCOVERED_BOUND {
                        let ix = if PER_NODE_INDEX {
                            format!(" pub={:?} local={:?} up={:?}",
                                self.bucket.node_index, self.local_index,
                                (0..self.cells.len()).map(|i| self.up(i))
                                    .collect::<Vec<_>>())
                        } else { String::new() };
                        let g = self.gens.entry(gen).or_default();
                        return Err(format!(
                            "I7 VIOLATED: armed alarm {} uncovered for {}ms \
                             (entry_ever={}, end={:?}){}",
                            gen, self.now - since, g.entry_ever, g.last_end, ix));
                    }
                }
            }
            None => self.uncovered_since = None,
        }
        Ok(())
    }

    fn step(&mut self) -> Result<(), String> {
        self.now += self.rng.gen_range(1..40);
        for i in 0..self.cells.len() { self.mono[i] = self.now; }
        for i in 0..self.cells.len() {
            let s = self.skew[i].unsigned_abs();
            if s > self.max_abs_skew { self.max_abs_skew = s; }
        }
        self.commit_pending_truth();
        self.commit_pending_index();
        self.run_entry_sweep();
        self.advance_presence();

        if !self.calm {
            // adversary: partitions come and go
            if self.rng.gen_bool(0.02) {
                let n = self.rng.gen_range(0..self.cells.len());
                self.partitioned[n] = !self.partitioned[n];
            }
            // adversary: wall clocks step (NTP correction, VM migration)
            if self.rng.gen_bool(0.01) {
                let n = self.rng.gen_range(0..self.cells.len());
                self.skew[n] += self.rng.gen_range(-8000..8000);
                // Record it HERE, not only at the top of the next step.
                // Events later in this same step already read the new skew
                // through wall(), so a skew step applied on the last step
                // before cooldown — which zeroes skew — was used to fire an
                // alarm and then never counted. The per-seed early-fire
                // check compares against this maximum, so the omission
                // reported a legitimate skewed fire as a spec violation.
                let s = self.skew[n].unsigned_abs();
                if s > self.max_abs_skew { self.max_abs_skew = s; }
            }
            // A self-fenced node has HALTED (design-principles: on renewal
            // failure, halt and refuse requests without waiting to be told).
            // Its supervisor restarts it and it rejoins as a fresh process.
            // Without this the model treats Fenced as terminal, so a schedule
            // that fences every node leaves a fleet that is dead forever and
            // no alarm can ever fire — a liveness "failure" that says nothing
            // about the design. This was invisible until I6 was given a bound
            // it could actually reach (2026-07-26).

            // adversary: this node's replication stalls (litestream backlog,
            // bucket brownout). It holds back alarm truth and the index
            // together — one process, one directory, one bucket.
            if self.rng.gen_bool(0.01) {
                let n = self.rng.gen_range(0..self.cells.len());
                let until = self.now + self.rng.gen_range(500..4000);
                self.repl_stall[n] = until;
                for p in self.pending_index.iter_mut().filter(|p| p.1 == n) {
                    p.0 = p.0.max(until);
                }
                for p in self.pending_truth.iter_mut().filter(|p| p.node == n) {
                    p.commit_at = p.commit_at.max(until);
                }
            }
            // adversary: hard kill / clean shutdown (deploys are the common
            // case — wiki/alarms.md)
            if self.rng.gen_bool(0.012) {
                let n = self.rng.gen_range(0..self.cells.len());
                if self.up(n) { self.crash_node(n, false); }
            }
            if self.rng.gen_bool(0.008) {
                let n = self.rng.gen_range(0..self.cells.len());
                if self.up(n) { self.crash_node(n, true); }
            }
            // adversary: the eviction sweep hibernates a resident owner
            if self.rng.gen_bool(0.04) {
                let n = self.rng.gen_range(0..self.cells.len());
                if self.up(n) {
                    self.queue.push(Pending {
                        at: self.now + 1, node: n, ev: Event::BeginHibernate });
                }
            }
            // user code arms an alarm on a resident serving owner
            if self.bucket.truth.is_none()
                && !self.pending_truth.iter().any(|p| matches!(p.write, TruthWrite::Arm { .. }))
                && self.rng.gen_bool(0.06) {
                let candidates: Vec<usize> = self.cells.iter().enumerate()
                    .filter(|(i, c)| self.up(*i) && c.resident && c.serving
                        && c.alarm.is_none())
                    .map(|(i, _)| i).collect();
                if !candidates.is_empty() {
                    let n = candidates[self.rng.gen_range(0..candidates.len())];
                    let gen = self.next_gen; self.next_gen += 1;
                    let due = self.wall(n) + self.rng.gen_range(100..2500);
                    self.queue.push(Pending {
                        at: self.now + 1, node: n,
                        ev: Event::ArmAlarm { gen, due_wall_ms: due } });
                }
            }
            // background demand (off in a third of schedules and in cooldown:
            // liveness must come from the wake machinery alone)
            if self.demand_enabled && self.rng.gen_bool(0.03) {
                let n = self.rng.gen_range(0..self.cells.len());
                if self.up(n) {
                    self.queue.push(Pending {
                        at: self.now + 1, node: n, ev: Event::WakeHint });
                }
            }
        }

        // A self-fenced node has HALTED (design-principles: on renewal
        // failure, halt and refuse requests without waiting to be told).
        // Its supervisor restarts it and it rejoins as a fresh process.
        // This runs in cooldown too: supervisors do not stop working when
        // the network heals, and leaving halted nodes halted at quiescence
        // made I6 report a stuck process as a lost alarm.
        for n in 0..self.cells.len() {
            if self.up(n)
                && matches!(self.cells[n].state, State::Fenced)
                && self.rng.gen_bool(0.08)
            {
                self.crash_node(n, false);
            }
        }

        self.run_index_maintenance();

        // TIER 2: the owning node's own in-memory timer heap. A hibernated
        // cell whose alarm comes due wakes on its owner's timer, with no
        // bucket read by anyone — this is why a healthy fleet pays nothing
        // for discovery under either design.
        //
        // The model reached this path only through a tier-3 waker hint
        // until 2026-07-26, because the core's tier-2 branch is gated on
        // `!inflight` and a sticky owner has a lease renewal outstanding
        // almost every tick. The baseline masked it: its waker hints
        // constantly, so the cell woke anyway and the starvation was
        // invisible. Variant B deletes the waker and the alarm simply never
        // fired (seed 7). The runtime's tier-2 is a real sleeping timer,
        // so this is the faithful shape; it applies to BOTH designs, and
        // adding it to only one would have rigged the comparison.
        // The heap is derived from what this node actually FLUSHED, not from
        // whatever alarm it happens to hold in memory. In the runtime it is
        // `WakeFlusher::due_cells`, which iterates `self.flushed` — the
        // entries whose writes landed — and the fail-closed gate
        // (`covered`) reads that same map. So a cell that hibernated
        // without a durable entry has NO heap entry and does not self-wake.
        //
        // Modelling the heap from the in-memory alarm instead made the
        // no_fail_closed sabotage produce no violation at 20,000 seeds: the
        // owner woke the cell anyway and the gate it removes stopped
        // mattering. That is model-vs-code divergence, failure class 7, and
        // it disarmed a gate the 2026-07-26 work existed to arm.
        for n in 0..self.cells.len() {
            if !self.up(n) || !self.rng.gen_bool(0.3) { continue; }
            let c = &self.cells[n];
            if !matches!(c.state, State::Owned { .. }) || c.resident { continue; }
            let Some(a) = c.alarm else { continue };
            if self.wall(n) < a.due_wall_ms { continue; }
            let flushed = if PER_NODE_INDEX {
                self.local_index[n].contains_key(&a.gen)
            } else {
                self.bucket.wake_entries.contains_key(&a.gen)
            };
            if flushed {
                self.queue.push(Pending {
                    at: self.now + 1, node: n, ev: Event::WakeHint });
            }
        }

        // Variant B replaces BOTH loops below — the wake-prefix waker and
        // the owner-death cell scan — with one lease scan plus a read of
        // the dead node's own publication.
        self.run_index_discovery();

        // the waker: EVERY up node, uncoordinated (no waker lease — decision 4
        // says the lease is advisory, so the safety case is all-at-once)
        for n in 0..self.cells.len() {
            if !PER_NODE_INDEX && self.up(n) && self.rng.gen_bool(0.15) {
                let wall = self.wall(n);
                let due_entry = self.bucket.wake_entries.iter()
                    .find(|(_, due)| **due <= wall).map(|(g, _)| *g);
                if let Some(gen) = due_entry {
                    let owner_live = match self.bucket.get() {
                        Some((o, etag)) => {
                            let stale = match self.waker_seen[n] {
                                Some((e, first)) if e == etag =>
                                    self.mono[n].saturating_sub(first) > TTL,
                                _ => {
                                    self.waker_seen[n] = Some((etag, self.mono[n]));
                                    false
                                }
                            };
                            o.expires_wall_ms > wall && !stale
                        }
                        None => false,
                    };
                    let mine = matches!(self.cells[n].state, State::Owned { .. });
                    if !owner_live || mine {
                        self.queue.push(Pending {
                            at: self.now + 1, node: n, ev: Event::WakeHint });
                    }
                    if cfg!(feature = "eager_entry_delete") {
                        // teeth: delete on hint, before the wake completed
                        self.bucket.wake_entries.remove(&gen);
                    }
                }
            }
        }

        // Option 4 (wiki/alarms.md): the owner-death sweep. An expired node
        // lease is the signal that some of that node's cells may hold armed
        // alarms with NO wake entry — the entry is written by the owner's own
        // reconcile pass, so an owner that died between arming and its next
        // sweep left nothing for any entry-driven path to find. Activating
        // its cells restores their truth, which is the only way to learn
        // whether an alarm is armed. Cost is paid per death (one LIST plus a
        // GET per cell) rather than per arm, which is the right basis: arms
        // are frequent and deaths are rare.
        if !cfg!(feature = "no_death_sweep") && !PER_NODE_INDEX {
            for n in 0..self.cells.len() {
                if !self.up(n) || !self.rng.gen_bool(0.15) { continue; }
                let wall = self.wall(n);
                let owner_expired = match self.bucket.get() {
                    Some((o, _)) => o.expires_wall_ms <= wall,
                    None => false,
                };
                if owner_expired {
                    self.queue.push(Pending {
                        at: self.now + 1, node: n, ev: Event::WakeHint });
                }
            }
        }

        // node restarts
        for n in 0..self.cells.len() {
            if let Some(t) = self.down_until[n] {
                if t <= self.now { self.restart_node(n); }
            }
        }

        // deliver everything due, in a randomised order
        let mut due: Vec<Pending> = vec![];
        let mut keep: Vec<Pending> = vec![];
        for p in self.queue.drain(..) {
            if p.at <= self.now { due.push(p) } else { keep.push(p) }
        }
        self.queue = keep;
        for i in (1..due.len()).rev() {
            let j = self.rng.gen_range(0..=i);
            due.swap(i, j);
        }
        for p in due {
            if !self.up(p.node) { continue; } // its channel died with it
            if std::env::var("P0F_TRACE").is_ok() {
                match &p.ev {
                    Event::Tick | Event::GetFailed => {}
                    ev => eprintln!("t={} n{} EV {:?} (res={} st={:?} alarm={:?})",
                        self.now, p.node, ev, self.cells[p.node].resident,
                        self.cells[p.node].state, self.cells[p.node].alarm),
                }
            }
            let (now_mono, wall) = (self.mono[p.node], self.wall(p.node));
            let acts = self.cells[p.node].on_event(now_mono, wall, p.ev);
            self.apply(p.node, acts)?;
            self.check()?;
        }
        // hibernation completions surface through End bookkeeping
        if let Some((gen, _)) = self.bucket.truth {
            if self.cells.iter().enumerate().any(|(i, c)| self.up(i)
                && matches!(c.state, State::Owned { .. }) && !c.resident
                && c.alarm.map(|a| a.gen == gen).unwrap_or(false)) {
                self.record_end(gen, End::Hibernate);
            }
        }
        // ticks
        for n in 0..self.cells.len() {
            if !self.up(n) { continue; }
            let (now_mono, wall) = (self.mono[n], self.wall(n));
            let acts = self.cells[n].on_event(now_mono, wall, Event::Tick);
            self.apply(n, acts)?;
            self.check()?;
        }
        Ok(())
    }

    fn run(&mut self, steps: usize) -> Result<(), String> {
        for _ in 0..steps {
            self.step()?;
        }
        // cooldown: heal everything, keep the wake machinery running, and
        // demand OFF — liveness must come from alarms alone (I6)
        self.calm = true;
        self.demand_enabled = false;
        for n in 0..self.cells.len() { self.partitioned[n] = false; }
        for n in 0..self.cells.len() { self.skew[n] = 0; } // NTP converges
        for n in 0..self.cells.len() {
            if !self.up(n) && !self.permanent[n] { self.restart_node(n); }
        }
        // Long enough that recovery COMPLETES, so I6 measures liveness and
        // not speed. Under the faithful entry timing an alarm whose owner
        // died is recovered by the death sweep after its lease lapses:
        // measured worst case 11.7 s to fire, 15.4 s uncovered. A ~11 s
        // cooldown (the old steps/2 + 400) was shorter than that, so the
        // check reported slow recoveries as lost alarms.
        let cooldown = steps / 2 + 1600;
        for _ in 0..cooldown {
            self.step()?;
        }
        // I6: every durable armed alarm has fired-and-consumed, been
        // abandoned, or is a declared crash-window orphan
        if let Some((gen, due)) = self.bucket.truth {
            let g = self.gens.entry(gen).or_default();
            // The declared gap is narrow: a node that died before its entry
            // could reach the bucket, inside the replication window. A cell
            // that lived well past that window with a durable arm and no
            // entry is not an accepted orphan — it is uncovered, which is
            // what fail-closed hibernation exists to prevent. Bounding this
            // the same way the RPO check below does is what gives the
            // no_fail_closed sabotage teeth.
            let died_young = g.end_at.saturating_sub(g.armed_at) <= REPL_LAG + 80;
            let orphan = matches!(g.last_end, Some(End::Crash)) && !g.entry_ever
                && !self.alarm_held(gen) && died_young;
            if orphan {
                self.crash_orphans += 1;
            } else if (due as i64) < self.now as i64 - I6_LATE_BOUND as i64 {
                return Err(format!(
                    "I6 VIOLATED: durable alarm {} still armed {}ms past due at quiescence",
                    gen, self.now - due));
            }
        }
        // RPO accounting: every lost arm must have died young
        for (gen, g) in &self.gens {
            if !g.durable && g.armed_at > 0 && !self.pending_truth.iter().any(
                |p| matches!(p.write, TruthWrite::Arm { gen: pg, .. } if pg == *gen)) {
                let age_ok = g.end_at.saturating_sub(g.armed_at) <= REPL_LAG + 80;
                if g.last_end == Some(End::Crash) && !age_ok {
                    return Err(format!(
                        "RPO VIOLATED: alarm {} lost {}ms after arming (window {}ms)",
                        gen, g.end_at.saturating_sub(g.armed_at), REPL_LAG));
                }
            }
        }
        Ok(())
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let runs: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(100_000);
    let nodes: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
    let steps: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(300);
    let start: u64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);

    let mut failures = 0u64;
    let mut worst_overshoot = 0u64;
    let mut dual_serving = 0u64;
    let mut total_alarms = 0u64;
    let mut total_rpo_lost = 0u64;
    let mut total_rpo_refires = 0u64;
    let mut total_abandons = 0u64;
    let mut total_orphans = 0u64;
    let mut total_spurious = 0u64;
    let mut worst_late = 0u64;
    let mut worst_uncovered = 0u64;
    let mut worst_true_early = 0u64;
    let mut worst_skew = 0u64;
    let mut total_presence = 0u64;
    let mut presence_disagreements = 0u64;
    let lazy = match lazy::run(runs, steps) {
        Ok(stats) => stats,
        Err(error) => {
            println!("{{\"VIOLATION\":\"lazy lease shadow: {}\"}}", error);
            std::process::exit(1);
        }
    };
    let t0 = std::time::Instant::now();
    for seed in start..start + runs {
        let mut sim = Sim::new(seed, nodes, true);
        let r = sim.run(steps);
        let mut baseline = Sim::new(seed, nodes, false);
        let baseline_result = baseline.run(steps);
        if sim.max_overshoot > worst_overshoot { worst_overshoot = sim.max_overshoot; }
        dual_serving += sim.concurrent_serving;
        total_alarms += sim.alarms_run;
        total_rpo_lost += sim.rpo_lost;
        total_rpo_refires += sim.rpo_refires;
        total_abandons += sim.abandons;
        total_orphans += sim.crash_orphans;
        total_spurious += sim.spurious_wakes;
        if sim.max_fire_late > worst_late { worst_late = sim.max_fire_late; }
        if sim.max_uncovered > worst_uncovered { worst_uncovered = sim.max_uncovered; }
        if sim.max_true_early > worst_true_early { worst_true_early = sim.max_true_early; }
        if sim.max_abs_skew > worst_skew { worst_skew = sim.max_abs_skew; }
        total_presence += sim.presence_delivered;
        presence_disagreements += sim.presence_disagreements;
        let parity = sim.authority_fingerprint() == baseline.authority_fingerprint();
        // I5 companion, per seed: this schedule's earliest firing is bounded by
        // this schedule's own skew. Comparing maxima across seeds would let a
        // high-skew seed excuse a genuinely early fire in a skew-free one.
        //
        // Two clocks contribute: the arming node's, which set the due time,
        // and the firing node's, which decided the time had come. Each can be
        // off by max_abs_skew in the opposite direction, so the true-time
        // bound is their sum. A single max_abs_skew here is not conservative,
        // it is wrong, and it reported four false violations at 100k seeds.
        // The tighter form — |skew[arming]| + |skew[firing]| recorded at the
        // moment of the fire — is the real check; see
        // wiki/test-vacuity-2026-07-25.md.
        if sim.max_true_early > 2 * sim.max_abs_skew {
            failures += 1;
            println!(
                "{{\"seed\":{},\"VIOLATION\":\"early fire {}ms exceeds twice seed skew {}ms\"}}",
                seed, sim.max_true_early, sim.max_abs_skew,
            );
        }
        if let Err(e) = r {
            failures += 1;
            println!("{{\"seed\":{},\"VIOLATION\":\"{}\"}}", seed, e);
            if failures > 5 { break; }
        } else if let Err(e) = baseline_result {
            failures += 1;
            println!("{{\"seed\":{},\"VIOLATION\":\"baseline: {}\"}}", seed, e);
            if failures > 5 { break; }
        } else if !parity {
            failures += 1;
            println!(
                "{{\"seed\":{},\"VIOLATION\":\"advisory presence changed authority\"}}",
                seed,
            );
            if failures > 5 { break; }
        }
    }
    let el = t0.elapsed().as_secs_f64();
    println!(
        "{{\"runs\":{},\"nodes\":{},\"steps_per_run\":{},\"schedules\":{},\
         \"violations\":{},\"max_fence_overshoot_ms\":{},\"ttl_ms\":{},\
         \"dual_serving_observations\":{},\"alarm_handlers_run\":{},\
         \"rpo_lost_arms\":{},\"rpo_refires\":{},\"abandons\":{},\
         \"crash_window_orphans\":{},\"spurious_wakes\":{},\
         \"max_uncovered_ms\":{},\"max_fire_late_ms\":{},\"max_true_early_ms\":{},\"max_skew_ms\":{},\
         \"presence_hints\":{},\"presence_disagreements\":{},\
         \"lazy_corpus_cases\":{},\"lazy_random_snapshots\":{},\
         \"lazy_random_transitions\":{},\"lazy_shadow_releases\":{},\
         \"lazy_lifecycle_releases\":{},\"lazy_lifecycle_fences\":{},\
         \"elapsed_s\":{:.1},\"steps_per_s\":{:.0}}}",
        runs, nodes, steps, runs * steps as u64, failures,
        worst_overshoot, TTL, dual_serving, total_alarms,
        total_rpo_lost, total_rpo_refires, total_abandons,
        total_orphans, total_spurious, worst_uncovered, worst_late, worst_true_early,
        worst_skew, total_presence, presence_disagreements,
        lazy.corpus_cases, lazy.random_snapshots, lazy.random_transitions,
        lazy.shadow_releases, lazy.lifecycle_releases,
        lazy.lifecycle_fences, el,
        (runs * steps as u64) as f64 / el
    );
    // The summary above is for humans; this is what gates the release. Without
    // it a violating run printed VIOLATION lines and still exited 0, so every
    // invariant in this simulator was advisory.
    if failures > 0 {
        std::process::exit(1);
    }
}
