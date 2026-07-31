// A deterministic multi-node ownership simulation driving the REAL sans-IO
// decisions (`cell::acquire`, `lease::decide`) against a modeled epoch-prefix
// store — the first taste of DST over celld's shipping coordination code.
//
// It models the actual fencing mechanism (`replication.rs`): durable writes
// for epoch E land in an isolated prefix `e<E>/`, and a superseded owner's
// writes are harmless because a higher epoch supersedes them. The safety
// property checked is therefore precise, not a tautology:
//
//   INV-EPOCH-MONO    the ownership epoch never decreases.
//   INV-ONE-PER-EPOCH each epoch is won by at most one node (CAS serializes).
//   INV-FENCE         each epoch prefix `e<E>/` is written by at most one node —
//                     no two owners ever interleave into one durable lineage.
//   INV-DURABLE-MONO  the durable (replicated) write version never regresses —
//                     a replicated write is never lost across a handoff.
//   INV-ALARM-CONSUME-MONO  a durably-completed alarm stays completed — the
//                     surviving lineage consumes each generation exactly once.
//
// It also QUANTIFIES the RPO gap (`acked_but_unreplicated_writes_are_lost_on_handoff`):
// writes acked to clients but not yet replicated when ownership moves ARE lost.
// That tail — and only that tail — is what deferred in-process WAL capture
// closes; replicated writes are always carried forward.
//
// ALARMS are at-least-once, not exactly-once (matching Cloudflare DO):
// `every_alarm_fires_at_least_once` (a due alarm is never dropped by a handoff)
// holds, but so does `alarms_are_not_exactly_once` — celld runs no durable
// claim-then-run at epoch (`service_due_alarm` is cell-local), so a handoff that
// loses the completion in the RPO tail re-fires the handler. Alarm handlers must
// therefore be idempotent; the durable lineage still consumes each once.
//
// Faults injected across seeded schedules: per-node clock skew (bounded), and
// partition (a node that cannot reach the store, so its lease lapses and the
// monotonic self-fence fires). A `Buggify` switch breaks the epoch/CAS
// discipline to prove the invariants bite — without it, thousands of
// schedules stay clean; with it, the very first violation is caught.
//
// FINDING (what this sim taught us). It is tempting to also assert "at most
// one node believes it is serving." That invariant is FALSE for celld, and the
// sim demonstrates it (`serving_is_not_mutually_exclusive`): a node whose wall
// clock runs ahead can take over a briefly-partitioned peer by WALL-clock lease
// expiry before that peer's MONOTONIC self-fence fires, so two nodes transiently
// serve. celld does not prevent this — it makes it SAFE, by fencing durability
// at the epoch prefix (INV-FENCE) and claiming alarms at their epoch before
// running them (claim-then-run). Serve-exclusion is not the safety boundary;
// epoch-fenced durability is. (The remaining gap — a dual-serving owner's
// acknowledged writes at the superseded epoch being discarded — is exactly what
// the deferred in-process WAL capture addresses; wiki/designs/true-dst.md.)

#![allow(dead_code)] // a test-only crate: the harness is exercised via #[test]
use celld_coord::cell::{acquire, Acquire, Owner};
use celld_coord::lease::{decide, LeaseAction, LeaseTick};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

const TTL_MS: i64 = 3_000;
const NODES: usize = 3;
const CELLS: usize = 2;
/// Durable writes a serving owner acks to the client per tick, versus how many
/// its async replicator flushes to the bucket per tick. Acks outrun replication,
/// so an un-replicated tail accumulates — the RPO window (see `Obs`).
const WRITES_PER_TICK: u64 = 2;
const REPL_RATE: u64 = 1;
/// Each cell has one alarm due at this tick; a serving owner fires it once and
/// records the completion as a durable write. celld does no durable claim at
/// epoch before running (`service_due_alarm` is cell-local), so at-most-once
/// across a handoff rests on the same epoch-prefix replication — the completion
/// replicates with lag, so it can be lost in the RPO tail and re-fired.
const ALARM_DUE_MS: i64 = 5_000;
const CONSUME_REPL_LAG: i64 = 100;

/// Anti-vacuity teeth: breaks the one rule that IS load-bearing for durability.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Buggify {
    None,
    /// Reuse the current epoch instead of advancing it, and skip the CAS guard
    /// — v1's "no fencing." Two nodes can then write the same prefix.
    NoEpochAdvance,
}

/// The shared bucket: per-cell CAS ownership records, per-node leases, and the
/// set of epoch prefixes each cell's durable writes landed in (with who wrote).
struct Store {
    own: [Option<(usize, u64, u64)>; CELLS], // per cell: (node, epoch, etag)
    next_etag: u64,
    lease_expires: [i64; NODES], // wall ms; 0 = none
    /// per cell: epoch -> nodes that wrote its prefix (for INV-FENCE)
    prefix_writers: Vec<BTreeMap<u64, BTreeSet<usize>>>,
    /// per cell: the write version durably in the bucket — what a new owner
    /// restores. Only the current record owner advances it (its writes land in
    /// the winning epoch prefix); a superseded owner's writes are isolated.
    durable: [u64; CELLS],
    /// per cell: is the alarm's completion durably replicated? A taker restores
    /// this; if false because the completion is still in the RPO tail, the taker
    /// re-fires (the at-least-once window).
    durable_consumed: [bool; CELLS],
}

impl Store {
    fn new() -> Self {
        Store {
            own: [None; CELLS],
            next_etag: 1,
            lease_expires: [0; NODES],
            prefix_writers: (0..CELLS).map(|_| BTreeMap::new()).collect(),
            durable: [0; CELLS],
            durable_consumed: [false; CELLS],
        }
    }

    fn owner(&self, cell: usize) -> Option<(Owner, u64)> {
        self.own[cell]
            .as_ref()
            .map(|(n, e, tag)| (Owner { node: n.to_string(), epoch: *e }, *tag))
    }

    fn bump(&mut self) -> u64 {
        let e = self.next_etag;
        self.next_etag += 1;
        e
    }

    /// Create the epoch-one record iff absent (if-none-match).
    fn create(&mut self, cell: usize, node: usize) -> Option<u64> {
        if self.own[cell].is_some() {
            return None;
        }
        let tag = self.bump();
        self.own[cell] = Some((node, 1, tag));
        Some(1)
    }

    /// Advance ownership via if-match. `guard` false models a broken CAS.
    fn cas(&mut self, cell: usize, if_tag: u64, node: usize, epoch: u64, guard: bool) -> Option<u64> {
        if guard && self.own[cell].as_ref().map(|o| o.2) != Some(if_tag) {
            return None; // 412
        }
        let tag = self.bump();
        self.own[cell] = Some((node, epoch, tag));
        Some(epoch)
    }

    fn write_prefix(&mut self, cell: usize, epoch: u64, node: usize) {
        self.prefix_writers[cell].entry(epoch).or_default().insert(node);
    }
}

struct Node {
    lease_held: bool,
    last_ok_mono: i64,
    since_renew_mono: i64,
    owns: [Option<u64>; CELLS], // epoch owned per cell
    /// write version this node has acked to clients while owning each cell —
    /// runs ahead of `Store::durable` by the un-replicated tail.
    acked: [u64; CELLS],
    /// per cell: has this node (in its current activation) already fired the
    /// alarm? Restored from `Store::durable_consumed` on takeover.
    consumed: [bool; CELLS],
    /// per cell: tick this node fired the alarm, until the completion replicates.
    fired_at: [Option<i64>; CELLS],
    down_until: i64,
    skew: i64, // wall-clock offset vs. global time
    /// reachable + lease-held + owns any cell after its latest step: it would
    /// process requests. Two at once is split-brain serving (the finding).
    serving: bool,
}

impl Node {
    fn new(skew: i64) -> Self {
        Node {
            lease_held: false,
            last_ok_mono: -TTL_MS, // due to renew immediately
            since_renew_mono: -TTL_MS,
            owns: [None; CELLS],
            acked: [0; CELLS],
            consumed: [false; CELLS],
            fired_at: [None; CELLS],
            down_until: 0,
            skew,
            serving: false,
        }
    }
}

/// A tiny deterministic PRNG (SplitMix64) — reproducible schedules.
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

/// What a trial observed (as opposed to what it must never violate).
#[derive(Default)]
struct Obs {
    /// Most nodes that simultaneously believed they were serving. >1 is the
    /// tolerated split-brain window (serve-exclusion is not a celld invariant).
    max_serving: usize,
    /// Most client-acked writes lost in a single ownership handoff — the tail
    /// that was acked but not yet replicated. This is the RPO gap that deferred
    /// in-process WAL capture closes; replicated writes are never in it.
    max_rpo_loss: u64,
    /// per cell: how many times the alarm handler fired (external effect). >=1
    /// always (at-least-once); >1 when a completion was lost in the RPO tail and
    /// a taker re-fired — celld's alarms are at-least-once, like Cloudflare DO.
    alarm_fires: [u32; CELLS],
    /// Anti-vacuity: did the schedule actually seize a dead owner (real
    /// takeover) and trip the monotonic self-fence? If a refactor stops
    /// exercising these, the findings pass vacuously.
    saw_takeover: bool,
    saw_fence: bool,
}

/// One trial. `Err(msg)` on a durability-invariant violation (seed in the
/// message so it reproduces); `Ok(Obs)` otherwise.
fn run(seed: u64, bug: Buggify, skew_max: i64) -> Result<Obs, String> {
    let mut rng = Rng(seed);
    let mut store = Store::new();
    let mut nodes: Vec<Node> = (0..NODES)
        .map(|_| {
            let s = (rng.below((2 * skew_max + 1) as u64) as i64) - skew_max;
            Node::new(s)
        })
        .collect();
    // every (cell, epoch) ever claimed -> the node that won it (INV-ONE-PER-EPOCH)
    let mut claimed: BTreeMap<(usize, u64), usize> = BTreeMap::new();
    let mut prev_epoch = [0u64; CELLS];
    let mut prev_durable = [0u64; CELLS];
    let mut prev_consumed = [false; CELLS];
    let mut obs = Obs::default();

    for t in (0..600i64).map(|s| s * 50) {
        let order: Vec<usize> = {
            let mut v: Vec<usize> = (0..NODES).collect();
            for i in (1..NODES).rev() {
                v.swap(i, rng.below((i + 1) as u64) as usize);
            }
            v
        };
        for id in order {
            // fault: occasionally partition a node for a spell
            if rng.below(100) < 3 {
                nodes[id].down_until = t + 50 * (2 + rng.below(6) as i64);
            }
            let reachable = t >= nodes[id].down_until;
            let mono = t; // monotonic clock is local and trustworthy
            let wall = t + nodes[id].skew;

            // ---- lease lifecycle: this loop is the executor for lease::decide
            let n = &mut nodes[id];
            let tick = LeaseTick {
                lease_held: n.lease_held,
                active_cells: n.owns.iter().filter(|o| o.is_some()).count(),
                idle_long_enough: false,
                elapsed_since_ok_ms: (mono - n.last_ok_mono).max(0) as u64,
                elapsed_since_renew_ms: (mono - n.since_renew_mono).max(0) as u64,
                ttl_ms: TTL_MS as u64,
                lazy: false,
            };
            let action = decide(&tick);
            if action == LeaseAction::Fence {
                obs.saw_fence = true;
            }
            match action {
                LeaseAction::Renew if reachable => {
                    store.lease_expires[id] = wall + TTL_MS;
                    n.last_ok_mono = mono;
                    n.since_renew_mono = mono;
                }
                LeaseAction::Renew => n.since_renew_mono = mono, // attempt failed
                LeaseAction::Fence | LeaseAction::Release => {
                    n.lease_held = false;
                    n.owns = [None; CELLS];
                }
                LeaseAction::NoLease if reachable => {
                    // (re)establish the node lease — a fresh process
                    n.lease_held = true;
                    n.last_ok_mono = mono;
                    n.since_renew_mono = mono;
                    store.lease_expires[id] = wall + TTL_MS;
                }
                LeaseAction::NoLease | LeaseAction::Hold => {}
            }

            // ---- acquire each cell: executor for cell::acquire
            for cell in 0..CELLS {
                if !(reachable && nodes[id].lease_held && nodes[id].owns[cell].is_none()) {
                    continue;
                }
                let node_s = id.to_string();
                let prev_owner = store.own[cell].map(|o| o.0);
                let got = match store.owner(cell) {
                    None => store.create(cell, id).map(|e| (e, false)),
                    Some((owner, tag)) => {
                        let live = |o: &Owner| {
                            let owner_id: usize = o.node.parse().unwrap();
                            store.lease_expires[owner_id] > wall
                        };
                        let mut d = acquire(Some(&owner), &node_s, None);
                        if let Acquire::NeedLiveness = d {
                            d = acquire(Some(&owner), &node_s, Some(live(&owner)));
                        }
                        match d {
                            Acquire::Take { epoch, .. } if bug == Buggify::NoEpochAdvance => {
                                // teeth: reuse epoch, skip the CAS guard
                                store.cas(cell, tag, id, epoch - 1, false).map(|e| (e, true))
                            }
                            Acquire::Take { epoch, takeover } => {
                                store.cas(cell, tag, id, epoch, true).map(|e| (e, takeover))
                            }
                            _ => None,
                        }
                    }
                };
                if let Some((epoch, takeover)) = got {
                    if let Some(prev) = claimed.insert((cell, epoch), id) {
                        if prev != id {
                            return Err(format!(
                                "seed {seed}: INV-ONE-PER-EPOCH: nodes {prev} and {id} both won cell {cell} epoch {epoch}"
                            ));
                        }
                    }
                    // A takeover restores the bucket state: the previous owner's
                    // acked-but-unreplicated tail is lost (the RPO gap). Advancing
                    // one's own epoch (or a fresh create) keeps local writes.
                    if takeover {
                        if let Some(prev) = prev_owner {
                            obs.saw_takeover = true;
                            let lost = nodes[prev].acked[cell].saturating_sub(store.durable[cell]);
                            obs.max_rpo_loss = obs.max_rpo_loss.max(lost);
                        }
                        nodes[id].acked[cell] = store.durable[cell];
                        // Restore the alarm's durable completion state. If it was
                        // not yet replicated, this taker will re-fire (at-least-once).
                        nodes[id].consumed[cell] = store.durable_consumed[cell];
                        nodes[id].fired_at[cell] = None;
                    }
                    nodes[id].owns[cell] = Some(epoch);
                    nodes[id].last_ok_mono = mono; // fresh authority
                }
            }

            // ---- durable writes to each owned cell's epoch prefix, plus lagged
            // replication. Acks outrun replication; only the record owner's
            // writes advance the bucket (a superseded owner's are isolated).
            if reachable {
                for cell in 0..CELLS {
                    if let Some(epoch) = nodes[id].owns[cell] {
                        store.write_prefix(cell, epoch, id);
                        nodes[id].acked[cell] += WRITES_PER_TICK;
                        let record_owner = store.own[cell].map(|o| o.0) == Some(id);
                        if record_owner {
                            let flushed = (store.durable[cell] + REPL_RATE).min(nodes[id].acked[cell]);
                            store.durable[cell] = flushed;
                        }
                        // Alarm: a serving owner fires once when due; the handler
                        // is an external effect (may repeat). The completion is a
                        // durable write, replicated with lag.
                        if t >= ALARM_DUE_MS && !nodes[id].consumed[cell] {
                            obs.alarm_fires[cell] += 1;
                            nodes[id].consumed[cell] = true;
                            nodes[id].fired_at[cell] = Some(t);
                        }
                        if record_owner {
                            if let Some(f) = nodes[id].fired_at[cell] {
                                if t >= f + CONSUME_REPL_LAG {
                                    store.durable_consumed[cell] = true;
                                    nodes[id].fired_at[cell] = None;
                                }
                            }
                        }
                    }
                }
            }

            nodes[id].serving =
                reachable && nodes[id].lease_held && nodes[id].owns.iter().any(|o| o.is_some());
        }

        // ---- invariants, at the tick boundary (consistent cross-node state)
        for (cell, prev) in prev_epoch.iter_mut().enumerate() {
            if let Some((_, epoch, _)) = store.own[cell] {
                if epoch < *prev {
                    return Err(format!(
                        "seed {seed}: INV-EPOCH-MONO: cell {cell} {epoch} < {prev}"
                    ));
                }
                *prev = epoch;
            }
            // Replicated (durable) writes are never lost: the restore point only
            // advances. A regression would mean a superseded lineage became the
            // restore target — the fencing failure the epoch prefix prevents.
            if store.durable[cell] < prev_durable[cell] {
                return Err(format!(
                    "seed {seed}: INV-DURABLE-MONO: cell {cell} durable {} < {}",
                    store.durable[cell], prev_durable[cell]
                ));
            }
            prev_durable[cell] = store.durable[cell];
            // A durably-completed alarm stays completed: the surviving lineage
            // consumes each generation exactly once. Re-fires happen only before
            // the completion is durable, never after (else it would fire forever).
            if prev_consumed[cell] && !store.durable_consumed[cell] {
                return Err(format!(
                    "seed {seed}: INV-ALARM-CONSUME-MONO: cell {cell} un-consumed durably"
                ));
            }
            prev_consumed[cell] = store.durable_consumed[cell];
            for (epoch, writers) in &store.prefix_writers[cell] {
                if writers.len() > 1 {
                    return Err(format!(
                        "seed {seed}: INV-FENCE: cell {cell} epoch {epoch} prefix written by {} nodes {writers:?}",
                        writers.len()
                    ));
                }
            }
        }
        let serving = (0..NODES).filter(|&j| nodes[j].serving).count();
        obs.max_serving = obs.max_serving.max(serving);
    }
    Ok(obs)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The real decisions uphold epoch-fenced durability across many seeded
    // schedules with bounded clock skew and partitions.
    #[test]
    fn real_decisions_uphold_durability_fencing() {
        for seed in 0..5_000u64 {
            if let Err(msg) = run(seed, Buggify::None, TTL_MS / 4) {
                panic!("{msg}");
            }
        }
    }

    // Teeth: breaking the epoch/CAS discipline lets two nodes write one prefix.
    // If this ever stops finding a violation, INV-FENCE has gone vacuous.
    #[test]
    fn buggify_no_epoch_advance_breaks_fencing() {
        let caught =
            (0..2_000u64).any(|seed| run(seed, Buggify::NoEpochAdvance, TTL_MS / 4).is_err());
        assert!(caught, "INV-FENCE failed to catch the no-fencing sabotage");
    }

    // The documented finding: serve-exclusion is NOT a celld invariant. Under
    // bounded skew and partitions, some schedule has two nodes believing they
    // serve at once — safe only because durability is epoch-fenced. If this ever
    // stops reproducing, the sim has lost the skew/partition interleaving that
    // makes the durability fencing load-bearing.
    #[test]
    fn serving_is_not_mutually_exclusive() {
        let peak = (0..5_000u64)
            .map(|seed| run(seed, Buggify::None, TTL_MS / 4).unwrap().max_serving)
            .max()
            .unwrap();
        assert!(peak >= 2, "expected a transient split-brain-serve window, saw {peak}");
    }

    // The RPO gap made concrete: writes acked to clients but not yet replicated
    // when ownership moves are lost. This quantifies exactly what deferred
    // in-process WAL capture closes. INV-DURABLE-MONO (inside `run`) simultaneously
    // holds — replicated writes are never in the lost tail.
    #[test]
    fn acked_but_unreplicated_writes_are_lost_on_handoff() {
        let worst = (0..5_000u64)
            .map(|seed| run(seed, Buggify::None, TTL_MS / 4).unwrap().max_rpo_loss)
            .max()
            .unwrap();
        assert!(worst > 0, "expected a non-empty RPO window under async replication");
    }

    // Alarms fire AT LEAST once: across every seeded schedule, every cell's
    // alarm handler runs. Combined with INV-ALARM-CONSUME-MONO (inside `run`,
    // the surviving lineage consumes each generation exactly once), this is
    // celld's alarm liveness — a due alarm is never dropped by a handoff.
    #[test]
    fn every_alarm_fires_at_least_once() {
        for seed in 0..5_000u64 {
            let fires = run(seed, Buggify::None, TTL_MS / 4).unwrap().alarm_fires;
            assert!(
                fires.iter().all(|&n| n >= 1),
                "seed {seed}: an alarm was never fired: {fires:?}"
            );
        }
    }

    // ...but NOT at most once: celld does no durable claim-then-run at epoch, so
    // a handoff that loses the completion in the RPO tail re-fires the handler.
    // This matches Cloudflare Durable Object alarms (at-least-once, not exactly-
    // once) and is why alarm handlers must be idempotent. If this stops
    // reproducing, the sim no longer exercises the completion-loss window.
    #[test]
    fn alarms_are_not_exactly_once() {
        let repeated = (0..5_000u64).any(|seed| {
            run(seed, Buggify::None, TTL_MS / 4).unwrap().alarm_fires.iter().any(|&n| n >= 2)
        });
        assert!(repeated, "expected a handoff to re-fire an alarm (at-least-once semantics)");
    }

    // Anti-vacuity: the seeded schedules genuinely drive the paths the findings
    // depend on — real dead-owner takeovers and real monotonic self-fences. If a
    // change stops exercising these, every finding above would pass for the wrong
    // reason; this fails first.
    #[test]
    fn schedules_exercise_takeover_and_fence() {
        let (mut takeover, mut fence) = (false, false);
        for seed in 0..2_000u64 {
            let o = run(seed, Buggify::None, TTL_MS / 4).unwrap();
            takeover |= o.saw_takeover;
            fence |= o.saw_fence;
            if takeover && fence {
                return;
            }
        }
        panic!("sim never exercised takeover ({takeover}) and/or fence ({fence})");
    }

    // ---- Exhaustive model-checking of the pure decisions ----
    // Simulation samples schedules; this enumerates the whole (small) input
    // domain of each decision and asserts its table and global properties hold
    // EVERYWHERE — the model-checking leg the design pairs with the deep sim,
    // hand-rolled so no dependency lands in celld's public manifest.

    #[test]
    fn lease_decide_table_is_exhaustively_sound() {
        let ttl = 3_000u64;
        for lease_held in [false, true] {
            for active in 0..=3usize {
                for idle in [false, true] {
                    for eok in [0, ttl / 3, ttl, ttl + 1, 10 * ttl] {
                        for eren in [0, ttl / 3 - 1, ttl / 3, ttl] {
                            for lazy in [false, true] {
                                let t = LeaseTick {
                                    lease_held,
                                    active_cells: active,
                                    idle_long_enough: idle,
                                    elapsed_since_ok_ms: eok,
                                    elapsed_since_renew_ms: eren,
                                    ttl_ms: ttl,
                                    lazy,
                                };
                                let expect = if !lease_held {
                                    LeaseAction::NoLease
                                } else if lazy && idle {
                                    LeaseAction::Release
                                } else if eok > ttl {
                                    if active > 0 || !lazy {
                                        LeaseAction::Fence
                                    } else {
                                        LeaseAction::Release
                                    }
                                } else if eren >= ttl / 3 {
                                    LeaseAction::Renew
                                } else {
                                    LeaseAction::Hold
                                };
                                assert_eq!(decide(&t), expect, "lease table mismatch at {t:?}");
                                // A fence always has something depending on it.
                                if decide(&t) == LeaseAction::Fence {
                                    assert!(active > 0 || !lazy);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Once the monotonic self-fence trips (past TTL with a dependent), more
    // elapsed time never returns to Hold/Renew — the property a wall clock would
    // violate on a backward step, which is why the fence reads only the mono delta.
    #[test]
    fn lease_fence_is_monotone_in_elapsed_since_ok() {
        let ttl = 3_000u64;
        for active in 0..=2usize {
            for lazy in [false, true] {
                let mut latched = false;
                for eok in (0..=6 * ttl).step_by((ttl / 6) as usize) {
                    let d = decide(&LeaseTick {
                        lease_held: true,
                        active_cells: active,
                        idle_long_enough: false,
                        elapsed_since_ok_ms: eok,
                        elapsed_since_renew_ms: 0,
                        ttl_ms: ttl,
                        lazy,
                    });
                    if matches!(d, LeaseAction::Fence | LeaseAction::Release) {
                        latched = true;
                    }
                    if latched {
                        assert!(
                            matches!(d, LeaseAction::Fence | LeaseAction::Release),
                            "fence un-latched at eok={eok} (active={active}, lazy={lazy})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cell_acquire_table_is_exhaustively_sound() {
        let owners = [
            None,
            Some(("me", 1u64)),
            Some(("me", 5)),
            Some(("other", 1)),
            Some(("other", 9)),
        ];
        for owner in owners {
            for live in [None, Some(true), Some(false)] {
                let ow = owner.map(|(n, e)| Owner { node: n.to_string(), epoch: e });
                let d = acquire(ow.as_ref(), "me", live);
                let expect = match &ow {
                    None => Acquire::GiveUp,
                    Some(o) if o.node == "me" => {
                        Acquire::Take { epoch: o.epoch + 1, takeover: false }
                    }
                    Some(o) => match live {
                        None => Acquire::NeedLiveness,
                        Some(true) => Acquire::Defer,
                        Some(false) => Acquire::Take { epoch: o.epoch + 1, takeover: true },
                    },
                };
                assert_eq!(d, expect, "acquire table mismatch owner={ow:?} live={live:?}");
                // Every acquisition strictly advances the fencing epoch.
                if let Acquire::Take { epoch, .. } = d {
                    assert!(epoch > ow.as_ref().unwrap().epoch);
                }
            }
        }
    }
}

/// An effect-executor over the REAL `celld_coord::lifecycle::on_event`: it
/// performs each Effect against a modeled bucket and feeds the result back as
/// an Event, pumping to quiescence. This is how `tests/dst` drives the shipping
/// state machine (not a model) — the seed of the p0f-replacement driver.
#[cfg(test)]
mod executor {
    use celld_coord::cell::Owner;
    use celld_coord::lifecycle::{AlarmLocal, Cell, Effect, Event, Gen};

    /// The single-owner bucket the executor performs effects against.
    struct Bucket {
        own: Option<(String, u64, u64)>, // (node, epoch, etag)
        next_etag: u64,
        owner_lease_fresh: bool,
        alarm: Option<AlarmLocal>, // the cell's durable alarm truth
    }

    impl Bucket {
        fn new() -> Self {
            Bucket { own: None, next_etag: 0, owner_lease_fresh: false, alarm: None }
        }

        /// Perform one effect; return the event it produces, if any. `RunAlarm`
        /// yields no event — the handler outcome arrives separately, as in prod.
        fn perform(&mut self, node: &str, eff: Effect, runs: &mut Vec<Gen>) -> Option<Event> {
            match eff {
                Effect::Get => Some(match &self.own {
                    None => Event::GetMissing,
                    Some((n, e, tag)) => Event::GetOwner {
                        owner: Owner { node: n.clone(), epoch: *e },
                        etag: tag.to_string(),
                    },
                }),
                Effect::GetOwnerLease { .. } => {
                    Some(Event::OwnerLive { live: self.owner_lease_fresh })
                }
                Effect::CasCreate { epoch } => {
                    if self.own.is_some() {
                        return Some(Event::CasRejected);
                    }
                    self.next_etag += 1;
                    self.own = Some((node.to_string(), epoch, self.next_etag));
                    Some(Event::CasOk { epoch, etag: self.next_etag.to_string() })
                }
                Effect::CasWrite { etag, epoch, .. } => {
                    let matches = self.own.as_ref().is_some_and(|(_, _, t)| t.to_string() == etag);
                    if !matches {
                        return Some(Event::CasRejected);
                    }
                    self.next_etag += 1;
                    self.own = Some((node.to_string(), epoch, self.next_etag));
                    Some(Event::CasOk { epoch, etag: self.next_etag.to_string() })
                }
                Effect::RestoreTruth { .. } => Some(Event::RestoreOk { alarm: self.alarm }),
                Effect::ArmDurable { gen, due_wall_ms } => {
                    self.alarm = Some(AlarmLocal { gen, due_wall_ms, attempt: 0 });
                    None
                }
                Effect::ConsumeAlarm { .. } => {
                    self.alarm = None;
                    None
                }
                Effect::RunAlarm { gen, .. } => {
                    runs.push(gen);
                    None
                }
                Effect::IndexCellMarker { .. }
                | Effect::StartServing { .. }
                | Effect::StopServing => None,
            }
        }
    }

    /// Feed one event and process every follow-up effect to quiescence.
    /// Returns the alarm gens whose handler was run during this pump.
    fn pump(cell: &mut Cell, bucket: &mut Bucket, node: &str, mono: u64, wall: u64, ev: Event) -> Vec<Gen> {
        let mut runs = Vec::new();
        let mut queue = std::collections::VecDeque::from([ev]);
        while let Some(ev) = queue.pop_front() {
            for eff in cell.on_event(mono, wall, ev) {
                if let Some(next) = bucket.perform(node, eff, &mut runs) {
                    queue.push_back(next);
                }
            }
        }
        runs
    }

    // The executor drives the real state machine through the whole lifecycle:
    // demand -> acquire -> resident, then arm -> run-first fire (only when due,
    // I5) -> success consumes durably. No re-fire after the durable consume.
    #[test]
    fn executor_drives_acquire_and_alarm_end_to_end() {
        let mut cell = Cell::new("a");
        let mut bucket = Bucket::new();

        pump(&mut cell, &mut bucket, "a", 0, 0, Event::Activate);
        assert!(cell.ready(), "acquired and restored");
        assert!(bucket.own.is_some());

        pump(&mut cell, &mut bucket, "a", 0, 0, Event::ArmAlarm { gen: 7, due_wall_ms: 500 });
        assert!(bucket.alarm.is_some(), "alarm is durable");

        // I5: not due -> no run.
        assert!(pump(&mut cell, &mut bucket, "a", 0, 400, Event::Tick).is_empty());
        // due -> run-first.
        assert_eq!(pump(&mut cell, &mut bucket, "a", 0, 500, Event::Tick), vec![7]);
        // still running -> no double fire.
        assert!(pump(&mut cell, &mut bucket, "a", 0, 600, Event::Tick).is_empty());
        // success consumes durably.
        pump(&mut cell, &mut bucket, "a", 0, 600, Event::AlarmOutcome { gen: 7, ok: true });
        assert!(bucket.alarm.is_none() && cell.alarm.is_none());
        // no re-fire after the durable consume.
        assert!(pump(&mut cell, &mut bucket, "a", 0, 999, Event::Tick).is_empty());
    }

    // A restart re-activates from the bucket: the durable alarm is restored and
    // fires — at-least-once liveness across a re-activation.
    #[test]
    fn executor_restores_a_durable_alarm_on_reactivation() {
        let mut cell = Cell::new("a");
        let mut bucket = Bucket::new();
        pump(&mut cell, &mut bucket, "a", 0, 0, Event::Activate);
        pump(&mut cell, &mut bucket, "a", 0, 0, Event::ArmAlarm { gen: 3, due_wall_ms: 200 });

        // The node "restarts": a fresh Cell re-activates the same bucket (its
        // own record shows node "a", so it advances the epoch and restores).
        let mut restarted = Cell::new("a");
        pump(&mut restarted, &mut bucket, "a", 0, 0, Event::Activate);
        assert!(restarted.ready());
        assert!(restarted.alarm.is_some(), "durable alarm restored");
        // and it fires when due.
        assert_eq!(pump(&mut restarted, &mut bucket, "a", 0, 200, Event::Tick), vec![3]);
    }
}
