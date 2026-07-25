//! Deterministic simulation of the ownership protocol.
//!
//! Addresses wiki/v1-failure-modes.md class 6: v1 found concurrency bugs by
//! watching CI fail intermittently. Here every run is seeded and reproducible,
//! and the schedule is chosen adversarially rather than by luck.
mod core;
mod lazy;
use crate::core::*;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::collections::HashMap;

/// A modelled object store with real conditional-write semantics.
struct Bucket {
    obj: Option<(Own, Etag)>,
    next_etag: Etag,
    /// every epoch ever written, to detect reuse
    epochs_written: Vec<(Epoch, u8)>,
    /// alarm id -> (epoch, node) that durably claimed it. A claim is a
    /// create-if-absent: the FIRST writer wins and everyone else is rejected.
    alarm_claims: HashMap<u64, (Epoch, u8)>,
}

impl Bucket {
    fn new() -> Self {
        Bucket { obj: None, next_etag: 1, epochs_written: vec![], alarm_claims: HashMap::new() }
    }

    /// create-if-absent on the alarm's completion record
    fn claim_alarm(&mut self, id: u64, epoch: Epoch, node: u8) -> bool {
        if self.alarm_claims.contains_key(&id) { return false; }
        self.alarm_claims.insert(id, (epoch, node));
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
    serving_epoch: HashMap<usize, Epoch>,
    /// I4: every RunAlarmHandler ever emitted. The headline claim is that an
    /// alarm's externally visible handler runs AT MOST ONCE across the fleet,
    /// even while ownership is moving — this is where v1 died.
    alarm_runs: HashMap<u64, Vec<(usize, Epoch)>>,
    pub alarm_double_fires: u64,
    pub alarms_run: u64,
    /// the duplicate-side-effect window: how far past TTL a node ever served.
    /// The fence can only fire on an event, so this is bounded by the tick gap
    /// rather than zero — measuring it IS the deliverable (p0/P0D-PROTOCOL §4).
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

const TTL: Ms = 1000;

impl Sim {
    fn new(seed: u64, nodes: usize, presence_enabled: bool) -> Self {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let skew: Vec<i64> = (0..nodes)
            .map(|_| if rng.gen_bool(0.3) { rng.gen_range(-5000..5000) } else { 0 })
            .collect();
        Sim {
            rng,
            presence_rng: ChaCha8Rng::seed_from_u64(seed ^ 0xc311_c311_c311_c311),
            presence_enabled,
            bucket: Bucket::new(),
            cells: (0..nodes).map(|i| Cell::new(i as u8, TTL, 0)).collect(),
            skew,
            mono: vec![0; nodes],
            queue: vec![],
            now: 0,
            partitioned: vec![false; nodes],
            serving_epoch: HashMap::new(),
            max_overshoot: 0,
            concurrent_serving: 0,
            alarm_runs: HashMap::new(),
            alarm_double_fires: 0,
            alarms_run: 0,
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
        let mut alarm_claims = self
            .bucket
            .alarm_claims
            .iter()
            .map(|(id, value)| (*id, *value))
            .collect::<Vec<_>>();
        alarm_claims.sort_unstable();
        let mut serving = self
            .serving_epoch
            .iter()
            .map(|(node, epoch)| (*node, *epoch))
            .collect::<Vec<_>>();
        serving.sort_unstable();
        let mut alarm_runs = self
            .alarm_runs
            .iter()
            .map(|(id, runs)| {
                let mut runs = runs.clone();
                runs.sort_unstable();
                (*id, runs)
            })
            .collect::<Vec<_>>();
        alarm_runs.sort_unstable_by_key(|(id, _)| *id);
        let cells = self
            .cells
            .iter()
            .map(|cell| {
                (
                    cell.node,
                    cell.state,
                    cell.serving,
                    cell.last_ok_mono,
                    cell.inflight,
                    cell.claiming.clone(),
                )
            })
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
            "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{}|{}|{}",
            self.bucket.obj,
            self.bucket.epochs_written,
            alarm_claims,
            serving,
            alarm_runs,
            cells,
            queue,
            self.partitioned,
            self.now,
            self.max_overshoot,
            self.concurrent_serving,
            self.alarm_double_fires,
            self.alarms_run,
        )
    }

    fn wall(&self, n: usize) -> Ms { (self.now as i64 + self.skew[n]).max(0) as u64 }

    fn apply(&mut self, n: usize, actions: Vec<Action>) {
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
                Action::ClaimAlarm { id, epoch } => {
                    if drop { Event::AlarmCommitFailed { id } } else {
                        // the claim is only valid if we still hold the epoch of record
                        let holds = matches!(self.bucket.obj, Some((o, _)) if o.epoch == epoch && o.node == n as u8);
                        if holds && self.bucket.claim_alarm(id, epoch, n as u8) {
                            Event::AlarmCommitted { id, epoch }
                        } else {
                            Event::AlarmCommitFailed { id }
                        }
                    }
                }
                Action::RunAlarmHandler { id, epoch } => {
                    // THE side effect. Record every occurrence.
                    let e = self.alarm_runs.entry(id).or_default();
                    e.push((n, epoch));
                    self.alarms_run += 1;
                    if e.len() > 1 { self.alarm_double_fires += 1; }
                    continue;
                }
            };
            self.queue.push(Pending { at, node: n, ev });
        }
    }

    /// I1: no two nodes serve the SAME epoch (that would be two writers to one
    ///     LTX prefix — the silent-corruption case measured in P0C finding 2)
    /// I2: epochs never decrease, and any CHANGE OF OWNER strictly increments
    ///     (a renewal legitimately rewrites the same epoch)
    /// I3: the fence bounds overshoot. A node may serve slightly past TTL
    ///     (the fence fires on the next event, not continuously), but never by
    ///     more than a whole TTL — that would mean the fence is not working.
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
        // I4: an alarm handler must never run twice
        for (id, runs) in &self.alarm_runs {
            if runs.len() > 1 {
                return Err(format!("I4 VIOLATED: alarm {} ran {} times: {:?}", id, runs.len(), runs));
            }
        }
        Ok(())
    }

    fn run(&mut self, steps: usize) -> Result<(), String> {
        for _ in 0..steps {
            self.now += self.rng.gen_range(1..40);
            for i in 0..self.cells.len() { self.mono[i] = self.now; }
            self.advance_presence();

            // adversary: partitions come and go
            if self.rng.gen_bool(0.02) {
                let n = self.rng.gen_range(0..self.cells.len());
                self.partitioned[n] = !self.partitioned[n];
            }
            // adversary: wall clocks step (NTP correction, VM migration)
            if self.rng.gen_bool(0.01) {
                let n = self.rng.gen_range(0..self.cells.len());
                self.skew[n] += self.rng.gen_range(-8000..8000);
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
                let (now_mono, wall) = (self.mono[p.node], self.wall(p.node));
                let acts = self.cells[p.node].on_event(now_mono, wall, p.ev);
                self.apply(p.node, acts);
                self.check()?;
            }
            // alarms come due at random, delivered to every node that might serve
            if self.rng.gen_bool(0.05) {
                let id = self.rng.gen_range(0..8u64);
                for n in 0..self.cells.len() {
                    let (now_mono, wall) = (self.mono[n], self.wall(n));
                    let acts = self.cells[n].on_event(now_mono, wall, Event::AlarmDue { id });
                    self.apply(n, acts);
                    self.check()?;
                }
            }
            // ticks
            for n in 0..self.cells.len() {
                let (now_mono, wall) = (self.mono[n], self.wall(n));
                let acts = self.cells[n].on_event(now_mono, wall, Event::Tick);
                self.apply(n, acts);
                self.check()?;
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

    let mut failures = 0u64;
    let mut worst_overshoot = 0u64;
    let mut dual_serving = 0u64;
    let mut total_alarms = 0u64;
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
    for seed in 0..runs {
        let mut sim = Sim::new(seed, nodes, true);
        let r = sim.run(steps);
        let mut baseline = Sim::new(seed, nodes, false);
        let baseline_result = baseline.run(steps);
        if sim.max_overshoot > worst_overshoot { worst_overshoot = sim.max_overshoot; }
        dual_serving += sim.concurrent_serving;
        total_alarms += sim.alarms_run;
        total_presence += sim.presence_delivered;
        presence_disagreements += sim.presence_disagreements;
        let parity = sim.authority_fingerprint() == baseline.authority_fingerprint();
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
         \"presence_hints\":{},\"presence_disagreements\":{},\
         \"lazy_corpus_cases\":{},\"lazy_random_snapshots\":{},\
         \"lazy_random_transitions\":{},\"lazy_shadow_releases\":{},\
         \"lazy_lifecycle_releases\":{},\"lazy_lifecycle_fences\":{},\
         \"elapsed_s\":{:.1},\"steps_per_s\":{:.0}}}",
        runs, nodes, steps, runs * steps as u64, failures,
        worst_overshoot, TTL, dual_serving, total_alarms,
        total_presence, presence_disagreements, lazy.corpus_cases,
        lazy.random_snapshots, lazy.random_transitions,
        lazy.shadow_releases, lazy.lifecycle_releases,
        lazy.lifecycle_fences, el,
        (runs * steps as u64) as f64 / el
    );
}
