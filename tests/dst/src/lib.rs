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
// at the epoch prefix (INV-FENCE); alarms are run-first + idempotent, so a
// superseded owner can re-run one (see mnexec). Serve-exclusion is not the safety boundary;
// epoch-fenced durability is. (The remaining gap — a dual-serving owner's
// acknowledged writes at the superseded epoch being discarded — is exactly what
// the deferred in-process WAL capture addresses; wiki/designs/dst.md.)

#![allow(dead_code)] // a test-only crate: the harness is exercised via #[test]

// The lazy-lease-shadow oracle, migrated out of the retired p0f driver — it
// guards the live rollout's golden decision table against `lease::decide`.
mod activation_transaction;
mod actor_call;
mod admission;
mod alarm_units;
mod cache_units;
mod cell_units;
#[cfg(test)]
mod dead_node_reconciliation;
mod dead_node_reconciliation_units;
mod evict_units;
mod lazy_shadow;
mod lease_units;
mod lifecycle_units;
#[cfg(test)]
mod logic_predicates;
mod pressure_floor;
mod pressure_units;
mod routing;
mod routing_units;
mod timed;
mod wake_liveness;
mod wake_units;
mod websocket_registration;

use celld_logic::cell::{acquire, Acquire, Owner};
use celld_logic::lease::{decide, LeaseAction, LeaseTick};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

const TTL_MS: i64 = 3_000;
const NODES: usize = 3;
const CELLS: usize = 2;
/// Durable writes a serving owner acks to the client per tick, versus how many
/// its async replicator flushes to the bucket per tick. Acks outrun replication,
/// so an un-replicated tail accumulates — the RPO window (see `Obs`).
const WRITES_PER_TICK: u64 = 2;
/// Writes at risk in the replication lag window — the RPO bound. A keeping-up
/// replicator keeps durable within this many writes of acked, so the loss on a
/// handoff is bounded by it (p0f's "lost arm died young").
const RPO_WINDOW: u64 = 6;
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

/// How often a storage mutation APPLIES but reports failure — the ambiguous
/// completion a timeout produces. Before storage timeouts existed (added
/// 2026-08-01) an operation could simply hang forever; with them, the client
/// learns "failed" about work the server may well have done. Both the
/// ownership CAS and the lease renewal have this shape, and each has a
/// distinct hazard:
///   - a CAS that landed while we believe we lost it: the record names us
///     owner, but we do not serve — activation debt, a liveness cost, and
///     it must never let a SECOND node believe it owns the same epoch;
///   - a renewal that landed while we believe it failed: we self-fence
///     while the bucket still shows us live, so the cell is un-takeable for
///     up to one TTL — again liveness, never safety.
const AMBIGUOUS_ONE_IN: u64 = 7;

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
        self.own[cell].as_ref().map(|(n, e, tag)| {
            (
                Owner {
                    node: n.to_string(),
                    epoch: *e,
                },
                *tag,
            )
        })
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
    fn cas(
        &mut self,
        cell: usize,
        if_tag: u64,
        node: usize,
        epoch: u64,
        guard: bool,
    ) -> Option<u64> {
        if guard && self.own[cell].as_ref().map(|o| o.2) != Some(if_tag) {
            return None; // 412
        }
        let tag = self.bump();
        self.own[cell] = Some((node, epoch, tag));
        Some(epoch)
    }

    fn write_prefix(&mut self, cell: usize, epoch: u64, node: usize) {
        self.prefix_writers[cell]
            .entry(epoch)
            .or_default()
            .insert(node);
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
    /// Anti-vacuity for the ambiguous-completion schedules.
    saw_ambiguous_cas: bool,
    saw_ambiguous_renew: bool,
}

/// One trial. `Err(msg)` on a durability-invariant violation (seed in the
/// message so it reproduces); `Ok(Obs)` otherwise.
fn run(seed: u64, bug: Buggify, skew_max: i64) -> Result<Obs, String> {
    run_with_ambiguity(seed, bug, skew_max, false)
}

/// `ambiguous`: storage mutations sometimes apply and then report failure.
fn run_with_ambiguity(
    seed: u64,
    bug: Buggify,
    skew_max: i64,
    ambiguous: bool,
) -> Result<Obs, String> {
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
                    // An ambiguous renewal: the record IS extended, but the
                    // node is told it failed, so it does not refresh its own
                    // monotonic clock and will fence while the bucket still
                    // shows it live.
                    let ambiguous_now = ambiguous && rng.below(AMBIGUOUS_ONE_IN) == 0;
                    store.lease_expires[id] = wall + TTL_MS;
                    if ambiguous_now {
                        obs.saw_ambiguous_renew = true;
                        n.since_renew_mono = mono;
                    } else {
                        n.last_ok_mono = mono;
                        n.since_renew_mono = mono;
                    }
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
                                store
                                    .cas(cell, tag, id, epoch - 1, false)
                                    .map(|e| (e, true))
                            }
                            Acquire::Take { epoch, takeover } => {
                                store.cas(cell, tag, id, epoch, true).map(|e| (e, takeover))
                            }
                            _ => None,
                        }
                    }
                };
                // An ambiguous CAS: the record names us, but we are told we
                // lost. We must not serve the cell (we believe we have no
                // epoch), and no other node may win that same epoch.
                let got = match got {
                    Some((epoch, takeover)) if ambiguous && rng.below(AMBIGUOUS_ONE_IN) == 0 => {
                        obs.saw_ambiguous_cas = true;
                        if let Some(prev) = claimed.insert((cell, epoch), id) {
                            if prev != id {
                                return Err(format!(
                                    "seed {seed}: INV-ONE-PER-EPOCH: nodes {prev} and {id} both won cell {cell} epoch {epoch}"
                                ));
                            }
                        }
                        let _ = takeover;
                        None
                    }
                    other => other,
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
                            // A keeping-up replicator: durable stays within a
                            // fixed lag window of acked, so the un-replicated tail
                            // (and any RPO loss on handoff) is BOUNDED by that
                            // window — the "lost arm died young" bound.
                            let lagged = nodes[id].acked[cell].saturating_sub(RPO_WINDOW);
                            store.durable[cell] = store.durable[cell].max(lagged);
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
        assert!(
            peak >= 2,
            "expected a transient split-brain-serve window, saw {peak}"
        );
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
        assert!(
            worst > 0,
            "expected a non-empty RPO window under async replication"
        );
    }

    // The RPO BOUND ("lost arm died young"): the loss on any handoff never
    // exceeds the replication lag window — only recently-acked writes are at
    // risk, never the whole history. A replicator that fell permanently behind
    // would break this.
    #[test]
    fn rpo_loss_is_bounded_by_the_lag_window() {
        let worst = (0..5_000u64)
            .map(|seed| run(seed, Buggify::None, TTL_MS / 4).unwrap().max_rpo_loss)
            .max()
            .unwrap();
        assert!(
            worst <= RPO_WINDOW,
            "RPO loss {worst} exceeded the lag window {RPO_WINDOW}"
        );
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
            run(seed, Buggify::None, TTL_MS / 4)
                .unwrap()
                .alarm_fires
                .iter()
                .any(|&n| n >= 2)
        });
        assert!(
            repeated,
            "expected a handoff to re-fire an alarm (at-least-once semantics)"
        );
    }

    // Storage timeouts turned "hangs forever" into "reports failure about
    // work that may have happened." Every durability invariant inside `run`
    // — epoch monotonicity, one-winner-per-epoch, epoch-prefix fencing,
    // durable monotonicity, alarm-consume monotonicity — must survive that,
    // because celld cannot distinguish a timed-out write from a lost one.
    #[test]
    fn ambiguous_storage_completions_preserve_every_durability_invariant() {
        let (mut cas, mut renew) = (false, false);
        for seed in 0..4_000u64 {
            match run_with_ambiguity(seed, Buggify::None, TTL_MS / 4, true) {
                Err(msg) => panic!("{msg}"),
                Ok(o) => {
                    cas |= o.saw_ambiguous_cas;
                    renew |= o.saw_ambiguous_renew;
                }
            }
        }
        assert!(cas, "no schedule produced an ambiguous ownership CAS");
        assert!(renew, "no schedule produced an ambiguous lease renewal");
    }

    // Teeth for the ambiguous schedules themselves: with fencing sabotaged,
    // they must still catch the violation. Otherwise the invariant test
    // above could be passing because ambiguity somehow masks the checks.
    #[test]
    fn ambiguous_schedules_still_catch_broken_fencing() {
        let caught = (0..2_000u64).any(|seed| {
            run_with_ambiguity(seed, Buggify::NoEpochAdvance, TTL_MS / 4, true).is_err()
        });
        assert!(caught, "ambiguous schedules lost their fencing teeth");
    }

    // The liveness price of ambiguity, made explicit rather than assumed: a
    // node that fences on a renewal which actually landed leaves its cells
    // un-takeable until the bucket record expires, and a CAS that landed
    // while the caller believed it lost leaves a record with no server. Both
    // are acceptable (they cost availability, not correctness) but the sim
    // must keep exercising them or the invariant test above goes vacuous.
    #[test]
    fn ambiguity_costs_liveness_not_safety() {
        let mut alarms_still_fire = true;
        for seed in 0..2_000u64 {
            let o = run_with_ambiguity(seed, Buggify::None, TTL_MS / 4, true).unwrap();
            alarms_still_fire &= o.alarm_fires.iter().all(|&n| n >= 1);
        }
        assert!(
            alarms_still_fire,
            "ambiguous completions must not drop an alarm entirely"
        );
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
                let ow = owner.map(|(n, e)| Owner {
                    node: n.to_string(),
                    epoch: e,
                });
                let d = acquire(ow.as_ref(), "me", live);
                let expect = match &ow {
                    None => Acquire::GiveUp,
                    Some(o) if o.node == "me" => Acquire::Take {
                        epoch: o.epoch + 1,
                        takeover: false,
                    },
                    Some(o) => match live {
                        None => Acquire::NeedLiveness,
                        Some(true) => Acquire::Defer,
                        Some(false) => Acquire::Take {
                            epoch: o.epoch + 1,
                            takeover: true,
                        },
                    },
                };
                assert_eq!(
                    d, expect,
                    "acquire table mismatch owner={ow:?} live={live:?}"
                );
                // Every acquisition strictly advances the fencing epoch.
                if let Acquire::Take { epoch, .. } = d {
                    assert!(epoch > ow.as_ref().unwrap().epoch);
                }
            }
        }
    }
}

/// An effect-executor over the REAL `celld_logic::lifecycle::on_event`: it
/// performs each Effect against a modeled bucket and feeds the result back as
/// an Event, pumping to quiescence. This is how `tests/dst` drives the shipping
/// state machine (not a model) — the seed of the p0f-replacement driver.
#[cfg(test)]
mod executor {
    use celld_logic::cell::Owner;
    use celld_logic::lifecycle::{AlarmLocal, Cell, Effect, Event, Gen, Phase};

    /// The single-owner bucket the executor performs effects against.
    struct Bucket {
        own: Option<(String, u64, u64)>, // (node, epoch, etag)
        next_etag: u64,
        owner_lease_fresh: bool,
        alarm: Option<AlarmLocal>, // the cell's durable alarm truth
    }

    impl Bucket {
        fn new() -> Self {
            Bucket {
                own: None,
                next_etag: 0,
                owner_lease_fresh: false,
                alarm: None,
            }
        }

        /// Perform one effect; return the event it produces, if any. `RunAlarm`
        /// yields no event — the handler outcome arrives separately, as in prod.
        fn perform(&mut self, node: &str, eff: Effect, runs: &mut Vec<Gen>) -> Option<Event> {
            match eff {
                Effect::Get => Some(match &self.own {
                    None => Event::GetMissing,
                    Some((n, e, tag)) => Event::GetOwner {
                        owner: Owner {
                            node: n.clone(),
                            epoch: *e,
                        },
                        etag: tag.to_string(),
                    },
                }),
                Effect::GetOwnerLease { .. } => Some(Event::OwnerLive {
                    live: self.owner_lease_fresh,
                }),
                Effect::CasCreate { epoch } => {
                    if self.own.is_some() {
                        return Some(Event::CasRejected);
                    }
                    self.next_etag += 1;
                    self.own = Some((node.to_string(), epoch, self.next_etag));
                    Some(Event::CasOk {
                        epoch,
                        etag: self.next_etag.to_string(),
                    })
                }
                Effect::CasWrite { etag, epoch, .. } => {
                    let matches = self
                        .own
                        .as_ref()
                        .is_some_and(|(_, _, t)| t.to_string() == etag);
                    if !matches {
                        return Some(Event::CasRejected);
                    }
                    self.next_etag += 1;
                    self.own = Some((node.to_string(), epoch, self.next_etag));
                    Some(Event::CasOk {
                        epoch,
                        etag: self.next_etag.to_string(),
                    })
                }
                Effect::RestoreTruth { .. } => Some(Event::RestoreOk { alarm: self.alarm }),
                Effect::StartRuntime { .. } => Some(Event::RuntimeReady),
                Effect::PublishResident { .. } => Some(Event::PublishOk),
                Effect::ArmDurable { gen, due_wall_ms } => {
                    self.alarm = Some(AlarmLocal {
                        gen,
                        due_wall_ms,
                        retry: 0,
                        counted_retry: 0,
                    });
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
                Effect::StartServing { .. }
                | Effect::StopServing
                | Effect::PutWakeEntry { .. }
                | Effect::DeleteWakeEntries => None,
            }
        }
    }

    /// Feed one event and process every follow-up effect to quiescence.
    /// Returns the alarm gens whose handler was run during this pump.
    fn pump(
        cell: &mut Cell,
        bucket: &mut Bucket,
        node: &str,
        mono: u64,
        wall: u64,
        ev: Event,
    ) -> Vec<Gen> {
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

        pump(
            &mut cell,
            &mut bucket,
            "a",
            0,
            0,
            Event::ArmAlarm {
                gen: 7,
                due_wall_ms: 500,
            },
        );
        assert!(bucket.alarm.is_some(), "alarm is durable");

        // I5: not due -> no run.
        assert!(pump(&mut cell, &mut bucket, "a", 0, 400, Event::Tick).is_empty());
        // due -> run-first.
        assert_eq!(
            pump(&mut cell, &mut bucket, "a", 0, 500, Event::Tick),
            vec![7]
        );
        // still running -> no double fire.
        assert!(pump(&mut cell, &mut bucket, "a", 0, 600, Event::Tick).is_empty());
        // success consumes durably.
        pump(
            &mut cell,
            &mut bucket,
            "a",
            0,
            600,
            Event::AlarmOutcome {
                gen: 7,
                ok: true,
                counts_against_limit: true,
            },
        );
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
        pump(
            &mut cell,
            &mut bucket,
            "a",
            0,
            0,
            Event::ArmAlarm {
                gen: 3,
                due_wall_ms: 200,
            },
        );

        // The node "restarts": a fresh Cell re-activates the same bucket (its
        // own record shows node "a", so it advances the epoch and restores).
        let mut restarted = Cell::new("a");
        pump(&mut restarted, &mut bucket, "a", 0, 0, Event::Activate);
        assert!(restarted.ready());
        assert!(restarted.alarm.is_some(), "durable alarm restored");
        // and it fires when due.
        assert_eq!(
            pump(&mut restarted, &mut bucket, "a", 0, 200, Event::Tick),
            vec![3]
        );
    }

    /// Drive one cell to a terminal acquisition phase, performing each effect.
    fn drive(node: &str, cell: &mut Cell, bucket: &mut Bucket, mut ev: Event) {
        let mut runs = Vec::new();
        loop {
            let mut next = None;
            for effect in cell.on_event(0, 0, ev) {
                if let Some(v) = bucket.perform(node, effect, &mut runs) {
                    next = Some(v);
                }
            }
            match &cell.phase {
                Phase::Owned { .. } | Phase::Idle | Phase::Fenced => return,
                _ => ev = next.expect("a non-terminal acquisition step yields an event"),
            }
        }
    }

    // Two nodes race to CREATE the same missing cell: both observe it absent,
    // both attempt the epoch-1 create, the CAS serializes ONE winner, and the
    // loser GIVES UP (back to Idle) rather than looping. This is the wrapper
    // contention contract production now runs via `acquire_via_core`; the
    // single-node executor tests never exercised a loser.
    #[test]
    fn racing_creators_yield_one_owner_and_a_clean_loser() {
        let mut bucket = Bucket::new();
        let mut runs = Vec::new();
        let mut a = Cell::new("a");
        let mut b = Cell::new("b");
        // Both probe the empty record BEFORE either writes (interleaved gets).
        let ga = a.on_event(0, 0, Event::Activate).pop().unwrap();
        let gb = b.on_event(0, 0, Event::Activate).pop().unwrap();
        let a0 = bucket.perform("a", ga, &mut runs).unwrap();
        let b0 = bucket.perform("b", gb, &mut runs).unwrap();
        assert_eq!(a0, Event::GetMissing);
        assert_eq!(b0, Event::GetMissing);
        drive("a", &mut a, &mut bucket, a0);
        drive("b", &mut b, &mut bucket, b0);
        assert!(
            matches!(a.phase, Phase::Owned { epoch: 1, .. }),
            "first creator owns e1"
        );
        assert_eq!(b.phase, Phase::Idle, "the loser gives up, does not loop");
        assert_eq!(
            bucket.own.as_ref().map(|o| (o.0.as_str(), o.1)),
            Some(("a", 1))
        );
    }
}

/// The multi-node, fault-injecting executor: N nodes each drive the REAL
/// `lifecycle::on_event` (ownership + run-first alarm + fail-closed hibernation)
/// against one shared bucket, under clock skew (incl. BACKWARD steps), partition,
/// crash (losing un-replicated writes), replication brownout, and wake-entry
/// drop. Checks I2, I6 (liveness), I7 (fail-closed entry), and no-resurrection.
/// The alarm's durable truth is modeled PER EPOCH (restore takes the highest
/// replicated epoch), so the `RestoreStale` tooth — restoring a superseded
/// epoch's still-armed truth — makes the resurrection check bite.
#[cfg(test)]
mod mnexec {
    use celld_logic::cell::Owner;
    use celld_logic::lease::{decide, LeaseAction, LeaseTick};
    use celld_logic::lifecycle::{AlarmLocal, Cell, Effect, Event, Gen};
    use std::collections::BTreeMap;

    const NODES: usize = 3;
    const TTL: i64 = 3_000;
    const REPL_LAG: i64 = 150; // alarm-truth commit -> durable
    const ALARM_DUE_WALL: u64 = 15_000;
    const ALARM_GEN: Gen = 1;
    const TICK: i64 = 50;
    const HORIZON: i64 = 400; // ticks

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Bug {
        None,
        /// Restore a superseded (non-highest) epoch's still-armed truth — the
        /// epoch-fence break that lets a durably-consumed alarm re-fire (I4').
        RestoreStale,
        /// Hibernate without persisting the wake entry — the fail-closed break
        /// (I7): a hibernated armed cell with no entry loses the wake.
        NoFailClosed,
        /// The sweep DELETES a hibernated cell's wake entry instead of
        /// re-asserting it (I7).
        EagerEntryDelete,
        /// Never take over a dead owner's cell — the reconciliation break
        /// (I6): a permanently-dead owner's cell orphans and its alarm never
        /// fires.
        NoDeadNodeReconciliation,
    }

    /// Per-epoch durable alarm truth (what an owner replicated to `e<epoch>/`).
    #[derive(Clone, Copy, Default)]
    struct EpochTruth {
        alarm: Option<AlarmLocal>,
        replicated: bool,
    }

    struct World {
        own: Option<(usize, u64, u64)>, // (node, epoch, etag)
        next_etag: u64,
        lease_expires: [i64; NODES],
        truth: BTreeMap<u64, EpochTruth>, // epoch -> its durable alarm truth
        repl: Vec<(u64, Option<AlarmLocal>, i64)>, // (epoch, value, apply_tick)
        armed: bool,
        arm_durable: bool,            // the arm reached a replicated epoch prefix
        runs: Vec<(Gen, i64, u64)>,   // (gen, tick, firing epoch)
        consumed: Option<(i64, u64)>, // (tick, epoch) the consume went durable
        wake_entry: bool,             // a durable wake entry exists for the cell
        stall_until: i64,             // replication brownout: no truth flushes until then
        // A restore returned an armed alarm AFTER the durable consume — a stale
        // restore (resurrection). Real restore-highest returns None post-consume.
        stale_restore: bool,
    }

    impl World {
        fn new() -> Self {
            World {
                own: None,
                next_etag: 0,
                lease_expires: [0; NODES],
                truth: BTreeMap::new(),
                repl: Vec::new(),
                armed: false,
                arm_durable: false,
                runs: Vec::new(),
                consumed: None,
                wake_entry: false,
                stall_until: 0,
                stale_restore: false,
            }
        }

        /// The alarm a fresh activation restores: highest replicated epoch's
        /// truth (or, under the tooth, a superseded still-armed epoch's).
        fn restore(&self, bug: Bug) -> Option<AlarmLocal> {
            let replicated = || self.truth.iter().filter(|(_, t)| t.replicated);
            if bug == Bug::RestoreStale {
                if let Some((_, t)) = replicated().find(|(_, t)| t.alarm.is_some()) {
                    return t.alarm; // a still-armed superseded epoch
                }
            }
            replicated().next_back().and_then(|(_, t)| t.alarm)
        }

        /// Apply due replications, then recompute the durable-consume moment.
        fn tick_replication(&mut self, now: i64) {
            if now < self.stall_until {
                return; // brownout: the replicator is stalled, nothing flushes
            }
            let due: Vec<_> = self
                .repl
                .iter()
                .filter(|(_, _, at)| *at <= now)
                .cloned()
                .collect();
            self.repl.retain(|(_, _, at)| *at > now);
            for (epoch, value, _) in due {
                if value.is_some() {
                    self.arm_durable = true;
                }
                let e = self.truth.entry(epoch).or_default();
                e.alarm = value;
                e.replicated = true;
            }
            if self.armed && self.consumed.is_none() {
                if let Some((epoch, t)) = self.truth.iter().rfind(|(_, t)| t.replicated) {
                    if t.alarm.is_none() {
                        self.consumed = Some((now, *epoch));
                    }
                }
            }
        }
    }

    struct Node {
        cell: Cell,
        lease_held: bool,
        last_ok_mono: i64,
        since_renew_mono: i64,
        skew: i64,
        down_until: i64,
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

    /// One node's per-step environment (clocks, reachability, tooth, tick).
    #[derive(Clone, Copy)]
    struct Env {
        reachable: bool,
        mono: i64,
        wall: i64,
        bug: Bug,
        t: i64,
    }

    /// Perform one effect against the world, returning the event it produces (if
    /// any). Bucket effects fail when the node is partitioned. The node's own
    /// epoch is `my_epoch` (for epoch-fenced replication).
    fn perform(
        w: &mut World,
        node: usize,
        my_epoch: Option<u64>,
        env: Env,
        eff: Effect,
    ) -> Option<Event> {
        let (reachable, bug, t) = (env.reachable, env.bug, env.t);
        let wall = env.wall.max(0) as u64;
        match eff {
            Effect::Get if !reachable => Some(Event::GetFailed),
            Effect::Get => Some(match &w.own {
                None => Event::GetMissing,
                Some((n, e, tag)) => Event::GetOwner {
                    owner: Owner {
                        node: n.to_string(),
                        epoch: *e,
                    },
                    etag: tag.to_string(),
                },
            }),
            Effect::GetOwnerLease { node: owner } if reachable => {
                let owner_id: usize = owner.parse().unwrap();
                Some(Event::OwnerLive {
                    live: w.lease_expires[owner_id] > wall as i64,
                })
            }
            Effect::GetOwnerLease { .. } => Some(Event::OwnerLeaseFailed),
            Effect::CasCreate { .. } if !reachable => Some(Event::CasFailed),
            Effect::CasCreate { epoch } => {
                if w.own.is_some() {
                    return Some(Event::CasRejected);
                }
                w.next_etag += 1;
                w.own = Some((node, epoch, w.next_etag));
                Some(Event::CasOk {
                    epoch,
                    etag: w.next_etag.to_string(),
                })
            }
            Effect::CasWrite { .. } if !reachable => Some(Event::CasFailed),
            // The reconciliation break: never seize a dead owner's cell.
            Effect::CasWrite { takeover: true, .. } if bug == Bug::NoDeadNodeReconciliation => {
                Some(Event::CasFailed)
            }
            Effect::CasWrite { etag, epoch, .. } => {
                let matches = w
                    .own
                    .as_ref()
                    .is_some_and(|(_, _, t)| t.to_string() == etag);
                if !matches {
                    return Some(Event::CasRejected);
                }
                w.next_etag += 1;
                w.own = Some((node, epoch, w.next_etag));
                Some(Event::CasOk {
                    epoch,
                    etag: w.next_etag.to_string(),
                })
            }
            Effect::RestoreTruth { .. } if !reachable => Some(Event::RestoreFailed),
            Effect::RestoreTruth { .. } => {
                let a = w.restore(bug);
                // A restore after the durable consume must see None; an armed
                // result is a stale restore (the RestoreStale tooth).
                if a.is_some() && w.consumed.is_some_and(|(tc, _)| tc <= t) {
                    w.stale_restore = true;
                }
                Some(Event::RestoreOk { alarm: a })
            }
            Effect::StartRuntime { .. } => Some(Event::RuntimeReady),
            Effect::PublishResident { .. } => Some(Event::PublishOk),
            // Alarm-truth writes replicate to THIS node's epoch prefix, with lag,
            // only while it is the record owner (epoch-fence).
            Effect::ArmDurable { gen, due_wall_ms } => {
                if my_epoch == w.own.map(|o| o.1) {
                    let e = my_epoch.unwrap();
                    w.repl.push((
                        e,
                        Some(AlarmLocal {
                            gen,
                            due_wall_ms,
                            retry: 0,
                            counted_retry: 0,
                        }),
                        t + REPL_LAG,
                    ));
                }
                None
            }
            Effect::ConsumeAlarm { .. } => {
                if let Some(e) = my_epoch {
                    if my_epoch == w.own.map(|o| o.1) {
                        w.repl.push((e, None, t + REPL_LAG));
                    }
                }
                None
            }
            Effect::RunAlarm { gen, epoch, .. } => {
                w.runs.push((gen, t, epoch));
                None
            }
            // The wake entry is a direct bucket PUT (durable on success). Under
            // NoFailClosed the executor reports OK without persisting it — the
            // fail-closed-gate bypass that I7 must catch.
            Effect::PutWakeEntry { .. } if !reachable => Some(Event::WakeEntryFailed),
            Effect::PutWakeEntry { .. } => {
                // Only the current record owner's entry ops touch the bucket
                // entry (epoch-fence — real celld's WakeCore uses adopt/verified
                // for this; here we gate on ownership).
                if bug != Bug::NoFailClosed && w.own.map(|o| o.0) == Some(node) {
                    w.wake_entry = true;
                }
                Some(Event::WakeEntryOk)
            }
            Effect::DeleteWakeEntries => {
                if w.own.map(|o| o.0) == Some(node) {
                    w.wake_entry = false;
                }
                None
            }
            Effect::StartServing { .. } | Effect::StopServing => None,
        }
    }

    /// Feed one event and pump every follow-up effect to quiescence.
    fn pump(node: usize, n: &mut Node, w: &mut World, env: Env, ev: Event) {
        let mut queue = std::collections::VecDeque::from([ev]);
        while let Some(ev) = queue.pop_front() {
            let my_epoch = match n.cell.phase {
                celld_logic::lifecycle::Phase::Owned { epoch, .. } => Some(epoch),
                celld_logic::lifecycle::Phase::Claiming { epoch } => Some(epoch),
                _ => None,
            };
            for eff in n.cell.on_event(env.mono as u64, env.wall.max(0) as u64, ev) {
                let run_gen = matches!(&eff, Effect::RunAlarm { .. });
                if let Some(next) = perform(w, node, my_epoch, env, eff) {
                    queue.push_back(next);
                }
                // A run's handler completes successfully next: deliver the outcome.
                if run_gen {
                    queue.push_back(Event::AlarmOutcome {
                        gen: ALARM_GEN,
                        ok: true,
                        counts_against_limit: true,
                    });
                }
            }
        }
    }

    /// Returns the number of handler runs (Ok) — >1 is the accepted at-least-once
    /// tail; I4' bounds it to before the durable consume.
    fn run(seed: u64, bug: Bug, skew_max: i64) -> Result<usize, String> {
        let mut rng = Rng(seed);
        let mut w = World::new();
        let mut nodes: Vec<Node> = (0..NODES)
            .map(|_| Node {
                cell: Cell::new(rng.below(NODES as u64).to_string()), // placeholder id
                lease_held: false,
                last_ok_mono: -TTL,
                since_renew_mono: -TTL,
                skew: (rng.below((2 * skew_max + 1) as u64) as i64) - skew_max,
                down_until: 0,
            })
            .collect();
        for (i, n) in nodes.iter_mut().enumerate() {
            n.cell = Cell::new(i.to_string());
        }
        let mut prev_epoch = 0u64;

        for step in 0..HORIZON {
            let t = step * TICK;
            // brownout: the replicator (litestream) stalls for a spell.
            if rng.below(1000) < 6 {
                w.stall_until = t + REPL_LAG * 5;
            }
            // a durable wake entry is dropped (~torn PUT / bucket brownout); the
            // owner's sweep re-asserts it (below).
            if w.wake_entry && rng.below(1000) < 10 {
                w.wake_entry = false;
            }
            w.tick_replication(t);
            let order: Vec<usize> = {
                let mut v: Vec<usize> = (0..NODES).collect();
                for i in (1..NODES).rev() {
                    v.swap(i, rng.below((i + 1) as u64) as usize);
                }
                v
            };
            for id in order {
                if rng.below(100) < 3 {
                    nodes[id].down_until = t + TICK * (2 + rng.below(6) as i64);
                }
                // NTP correction: the wall clock steps (including BACKWARD). The
                // fence is monotonic, so this must not break liveness or fencing.
                if rng.below(100) < 4 {
                    nodes[id].skew = (rng.below((2 * skew_max + 1) as u64) as i64) - skew_max;
                }
                // Crash: lose in-memory state AND un-replicated writes at this
                // epoch (the crash window). The bucket records persist; the
                // restarted node re-acquires on demand.
                if rng.below(1000) < 4 {
                    if let celld_logic::lifecycle::Phase::Owned { epoch, .. } = nodes[id].cell.phase
                    {
                        w.repl.retain(|(e, _, _)| *e != epoch);
                    }
                    nodes[id].cell = Cell::new(id.to_string());
                    nodes[id].lease_held = false;
                    nodes[id].last_ok_mono = t - TTL;
                    nodes[id].since_renew_mono = t - TTL;
                }
                // permanent death: a node never returns. Its cells must be taken
                // over by a survivor (dead-node reconciliation). Keep >=1 node alive.
                if rng.below(1_000) < 5 {
                    let alive = nodes
                        .iter()
                        .filter(|n| n.down_until <= t + 50 * TICK)
                        .count();
                    if alive > 1 {
                        nodes[id].down_until = HORIZON * TICK + 1;
                    }
                }
                let reachable = t >= nodes[id].down_until;
                let mono = t;
                let wall = t + nodes[id].skew;
                let env = Env {
                    reachable,
                    mono,
                    wall,
                    bug,
                    t,
                };

                // node lease
                let n = &mut nodes[id];
                let owns_any = matches!(n.cell.phase, celld_logic::lifecycle::Phase::Owned { .. });
                let tick = LeaseTick {
                    lease_held: n.lease_held,
                    active_cells: owns_any as usize,
                    idle_long_enough: false,
                    elapsed_since_ok_ms: (mono - n.last_ok_mono).max(0) as u64,
                    elapsed_since_renew_ms: (mono - n.since_renew_mono).max(0) as u64,
                    ttl_ms: TTL as u64,
                    lazy: false,
                };
                match decide(&tick) {
                    LeaseAction::Renew if reachable => {
                        w.lease_expires[id] = wall + TTL;
                        n.last_ok_mono = mono;
                        n.since_renew_mono = mono;
                    }
                    LeaseAction::Renew => n.since_renew_mono = mono,
                    LeaseAction::Fence | LeaseAction::Release => {
                        n.lease_held = false;
                        pump(id, n, &mut w, env, Event::NodeFenced);
                    }
                    LeaseAction::NoLease if reachable => {
                        // A node-lease lapse is process::exit in celld — a
                        // restart. A fresh process re-acquires its cells on
                        // demand (advancing epoch), which recovers an orphaned
                        // cell whose record still names this (now restarted) node.
                        n.cell = Cell::new(id.to_string());
                        n.lease_held = true;
                        n.last_ok_mono = mono;
                        n.since_renew_mono = mono;
                        w.lease_expires[id] = wall + TTL;
                    }
                    LeaseAction::NoLease | LeaseAction::Hold => {}
                }

                if reachable && nodes[id].lease_held {
                    if matches!(nodes[id].cell.phase, celld_logic::lifecycle::Phase::Idle) {
                        pump(id, &mut nodes[id], &mut w, env, Event::Activate);
                    }
                    pump(id, &mut nodes[id], &mut w, env, Event::Tick);
                    // arm the alarm once, when first resident with nothing restored
                    if nodes[id].cell.ready() && !w.armed && nodes[id].cell.alarm.is_none() {
                        w.armed = true;
                        pump(
                            id,
                            &mut nodes[id],
                            &mut w,
                            env,
                            Event::ArmAlarm {
                                gen: ALARM_GEN,
                                due_wall_ms: ALARM_DUE_WALL,
                            },
                        );
                    }
                    // the eviction sweep occasionally hibernates a resident cell
                    if nodes[id].cell.resident && rng.below(100) < 6 {
                        pump(id, &mut nodes[id], &mut w, env, Event::BeginHibernate);
                    }
                    // ...and re-asserts the wake entry for a hibernated armed cell
                    // it owns (WakeFlusher::reconcile — recovers a dropped entry).
                    if w.own.map(|o| o.0) == Some(id) {
                        let c = &nodes[id].cell;
                        if matches!(c.phase, celld_logic::lifecycle::Phase::Owned { .. })
                            && !c.resident
                            && c.alarm.is_some()
                        {
                            match bug {
                                Bug::NoFailClosed => {}                        // never persist (I7 tooth)
                                Bug::EagerEntryDelete => w.wake_entry = false, // delete (I7 tooth)
                                _ => w.wake_entry = true, // reconcile / re-assert
                            }
                        }
                    }
                }
            }

            // invariants
            if let Some((_, epoch, _)) = w.own {
                if epoch < prev_epoch {
                    return Err(format!("seed {seed}: I2: epoch {epoch} < {prev_epoch}"));
                }
                prev_epoch = epoch;
            }
            // RESURRECTION: a restore after the durable consume must see the
            // consumed (None) truth. A firing owner that restored an armed alarm
            // BEFORE the consume was durable, and fires late, is celld's accepted
            // at-least-once — not a resurrection. Only a stale RESTORE is.
            if w.stale_restore {
                return Err(format!(
                    "seed {seed}: RESURRECTION: an armed alarm was restored after its durable consume"
                ));
            }
            // I7: the record owner's hibernated armed cell must have a durable
            // wake entry — the fail-closed gate. (A superseded owner's stale
            // hibernated cell is not the record's concern.)
            if let Some((owner, _, _)) = w.own {
                // A partitioned/crashed owner cannot re-assert its entry (p0f's
                // "unless orphaned by crash-before-flush") — exempt it.
                let owner_reachable = t >= nodes[owner].down_until;
                let c = &nodes[owner].cell;
                if owner_reachable
                    && matches!(c.phase, celld_logic::lifecycle::Phase::Owned { .. })
                    && !c.resident
                    && c.alarm.is_some()
                    && !w.wake_entry
                {
                    return Err(format!(
                        "seed {seed}: I7: node {owner}'s hibernated armed cell has no wake entry"
                    ));
                }
            }
            // I3: the monotonic self-fence bounds the overshoot — a node that is
            // serving has renewed its lease within TTL. (Holds BECAUSE the fence
            // reads the mono delta; a wall-clock fence would overshoot under the
            // backward-skew fault.)
            for (id, n) in nodes.iter().enumerate() {
                let serving = matches!(n.cell.phase, celld_logic::lifecycle::Phase::Owned { .. })
                    && n.cell.serving;
                if serving && (t - n.last_ok_mono) > TTL {
                    return Err(format!(
                        "seed {seed}: I3: node {id} serving {}ms past its lease (fence overshoot)",
                        (t - n.last_ok_mono) - TTL
                    ));
                }
            }
        }
        // I6 liveness: a DURABLY armed alarm must fire. Orphan recovery is the
        // node restart re-acquiring its own cell on demand (a lease lapse is
        // process::exit) plus tier-2 self-wake. An arm lost before it replicated
        // is the accepted RPO gap, not a liveness failure.
        if w.arm_durable && w.runs.is_empty() {
            return Err(format!("seed {seed}: I6: durably-armed alarm never fired"));
        }
        Ok(w.runs.len())
    }

    // The REAL decisions, driving on_event through ownership + alarm + fail-closed
    // hibernation under skew/partition/repl-lag, uphold: I2 (epoch monotonic),
    // I6 (a durably-armed alarm always fires — recovered by restart + tier-2),
    // I7 (a hibernated armed cell has a durable wake entry), and NO RESURRECTION
    // (once epoch E consumes, no owner at epoch >= E re-fires). The stronger p0f
    // I4' — "no rerun after durable success" at ALL — does NOT hold (finding below).
    #[test]
    fn real_decisions_uphold_i2_i6_i7_and_no_resurrection() {
        for seed in 0..3_000u64 {
            if let Err(msg) = run(seed, Bug::None, TTL / 4) {
                panic!("{msg}");
            }
        }
    }

    // Teeth: restoring a superseded epoch's still-armed truth lets a FRESH owner
    // (epoch >= the consuming epoch) re-fire a consumed alarm — the resurrection
    // check must catch it, or it is vacuous.
    #[test]
    fn restore_stale_tooth_resurrects_a_consumed_alarm() {
        let caught = (0..3_000u64).any(|seed| run(seed, Bug::RestoreStale, TTL / 4).is_err());
        assert!(
            caught,
            "resurrection check failed to catch a stale-epoch restore"
        );
    }

    // Teeth: hibernating without persisting the wake entry drops a hibernated
    // armed cell's only revival record — I7 (and thus I6) must catch it.
    #[test]
    fn no_fail_closed_tooth_loses_the_wake_entry() {
        let caught = (0..3_000u64).any(|seed| run(seed, Bug::NoFailClosed, TTL / 4).is_err());
        assert!(caught, "I7 failed to catch a fail-closed-gate bypass");
    }

    // Teeth: a sweep that DELETES a hibernated cell's wake entry (instead of
    // re-asserting it) loses the wake — I7 must catch it.
    #[test]
    fn eager_entry_delete_tooth_loses_the_wake_entry() {
        let caught = (0..3_000u64).any(|seed| run(seed, Bug::EagerEntryDelete, TTL / 4).is_err());
        assert!(caught, "I7 failed to catch an eager entry delete");
    }

    // Teeth: never seizing a dead owner's cell orphans a permanently-dead node's
    // cell — its durably-armed alarm never fires (I6).
    #[test]
    fn no_dead_node_reconciliation_tooth_orphans_a_dead_owners_alarm() {
        let caught =
            (0..3_000u64).any(|seed| run(seed, Bug::NoDeadNodeReconciliation, TTL / 4).is_err());
        assert!(
            caught,
            "I6 failed to catch disabled dead-node reconciliation"
        );
    }

    // THE FINDING (reconciliation): celld's run-first alarm is NOT p0f's I4'.
    // Because there is no claim-then-run, a lingering superseded owner (its
    // monotonic self-fence not yet fired) can re-run the handler even AFTER a
    // durable consume — so alarms are at-least-once, full stop, and handlers must
    // be idempotent. Some schedule re-runs the handler more than once.
    #[test]
    fn alarms_are_at_least_once_not_i4prime() {
        let most = (0..3_000u64)
            .filter_map(|seed| run(seed, Bug::None, TTL / 4).ok())
            .max()
            .unwrap();
        assert!(
            most >= 2,
            "expected a handoff to re-run the handler, saw {most}"
        );
    }
}
