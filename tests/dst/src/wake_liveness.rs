// Wake-entry liveness under crash and hibernation, driving the REAL
// `celld_coord::wake::WakeCore` — the deterministic proof that deleting the
// dead-node activation sweep was safe.
//
// The modeled contract (arm-time durability, 2026-08-01):
//   - an acked arm PUTs its minute-bucketed entry BEFORE the arm can enter
//     replicated truth (the output gate);
//   - a consumed alarm's entry is deleted only after the consuming commit
//     replicates;
//   - dead-owner discovery is the due scan over entries — there is NO
//     reconciliation sweep anywhere in this model.
//
//   INV-NO-STRANDED-ALARM  at quiescence, an alarm present in replicated
//     truth is always discoverable: its wake entry exists, or a live
//     resident owner holds it locally. An armed-but-undiscoverable alarm
//     can only fire again by coincidental client demand — a lost wake.
//
// Buggify teeth invert the two halves of the contract: skipping the
// arm-time PUT strands arms whose owner dies resident; deleting the entry
// on the local (unreplicated) consume strands re-fire obligations when the
// consume is lost to the replication lag. Both must be caught, or the
// invariant is vacuous.

// Index loops here deliberately walk several parallel per-cell arrays.
#![allow(clippy::needless_range_loop)]

use celld_coord::wake::parse_entry_key;
use celld_coord::wake::Op;
use celld_coord::wake::WakeCore;
use celld_coord::Etag;
use celld_coord::ObjectStore;
use celld_coord::StoreResult;
use std::collections::BTreeMap;

const NODES: usize = 3;
const CELLS: usize = 4;
const TICK_MS: i64 = 50;
const TICKS: i64 = 700;
// Production shape: the periodic flusher is SLOWER than replication
// (5 s flush vs ~1 s lag). The pre-gate lost-wake window is exactly
// flush - lag; inverting the inequality makes the NoArmTimePut tooth
// vacuous because the flusher repairs the entry before the arm is even
// durable.
const REPL_LAG_MS: i64 = 100;
const FLUSH_EVERY: i64 = 10; // flusher cadence in ticks (500 ms)
const WAKER_EVERY: i64 = 8; // due-scan cadence in ticks
/// Ticks between a flusher DECISION and its store call landing. Production's
/// gap is an awaited network round trip; one tick is enough for an arm to
/// interleave, which is all the race needs.
const APPLY_DELAY_TICKS: i64 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Buggify {
    None,
    /// Ack arms without the entry PUT — the pre-gate flush-window hole.
    NoArmTimePut,
    /// Delete the entry on the LOCAL consume, before it replicates.
    EarlyEntryDelete,
}

/// The bucket's wake prefix, behind the coord `ObjectStore` port so the
/// production `reconcile` executor runs unmodified.
#[derive(Default)]
struct WakeBucket {
    objects: BTreeMap<String, u64>,
    next_etag: u64,
}

impl WakeBucket {
    fn has_entry_for(&self, cell: &str) -> bool {
        self.objects
            .keys()
            .any(|k| parse_entry_key(k).is_some_and(|(_, c)| c == cell))
    }
}

impl ObjectStore for WakeBucket {
    fn get(&mut self, key: &str) -> StoreResult<Option<(Vec<u8>, Etag)>> {
        Ok(self.objects.get(key).map(|e| (Vec::new(), format!("\"{e}\""))))
    }
    fn put_if_absent(&mut self, key: &str, _body: &[u8]) -> StoreResult<Etag> {
        self.next_etag += 1;
        self.objects.insert(key.to_string(), self.next_etag);
        Ok(format!("\"{}\"", self.next_etag))
    }
    fn put_if_match(&mut self, key: &str, _etag: &Etag, body: &[u8]) -> StoreResult<Etag> {
        self.put_if_absent(key, body)
    }
    fn put(&mut self, key: &str, _body: &[u8]) -> StoreResult<Etag> {
        self.next_etag += 1;
        self.objects.insert(key.to_string(), self.next_etag);
        Ok(format!("\"{}\"", self.next_etag))
    }
    fn list(&mut self, prefix: &str) -> StoreResult<Vec<(String, Etag)>> {
        Ok(self
            .objects
            .range(prefix.to_string()..)
            .take_while(|(k, _)| k.starts_with(prefix))
            .map(|(k, e)| (k.clone(), format!("\"{e}\"")))
            .collect())
    }
    fn delete(&mut self, key: &str) -> StoreResult<()> {
        self.objects.remove(key);
        Ok(())
    }
}

struct Node {
    alive: bool,
    down_until: i64,
    core: WakeCore,
    resident: [bool; CELLS],
    armed_local: [Option<i64>; CELLS],
    consumed_pending_repl: [Option<i64>; CELLS], // consume commit time
    arm_pending_repl: [Option<(i64, i64)>; CELLS], // (commit time, due)
    /// Ops the flusher DECIDED but has not performed yet, with the tick they
    /// land on. Production's executor is async: `decide` returns, the store
    /// call is awaited, and arms interleave in that window. Applying ops
    /// atomically hid the 2026-08-02 stranded-alarm race entirely, so the
    /// sim now carries the gap explicitly.
    pending: Vec<(String, Op, i64)>,
}

impl Node {
    fn fresh() -> Self {
        Node {
            alive: true,
            down_until: 0,
            core: WakeCore::new(),
            resident: [false; CELLS],
            armed_local: [None; CELLS],
            consumed_pending_repl: [None; CELLS],
            arm_pending_repl: [None; CELLS],
            pending: Vec::new(),
        }
    }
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

#[derive(Default)]
pub struct Obs {
    pub fires: [u32; CELLS],
    /// cells that spent ANY tick with a replicated arm undiscoverable —
    /// no entry, and no live owner that knows the alarm (armed locally or
    /// mid-consume). Client demand may rescue one later; the stranded tick
    /// already happened.
    pub stranded: usize,
    /// a fire on a process that did not arm the alarm (crash/entry-driven)
    pub saw_entry_wake: bool,
    /// a fire that required waking a hibernated (non-resident) cell
    pub saw_hibernated_wake: bool,
}

fn scope(cell: usize) -> String {
    format!("Agent:c{cell}")
}

pub fn run(seed: u64, bug: Buggify) -> Obs {
    let mut rng = Rng(seed);
    let mut bucket = WakeBucket::default();
    let mut nodes: Vec<Node> = (0..NODES).map(|_| Node::fresh()).collect();
    // replicated truth per cell: the armed due time, if unconsumed
    let mut armed_durable: [Option<i64>; CELLS] = [None; CELLS];
    let mut owner: [Option<usize>; CELLS] = [None; CELLS];
    let mut armed_by: [Option<usize>; CELLS] = [None; CELLS];
    let mut arm_at: [i64; CELLS] = [0; CELLS];
    for (cell, at) in arm_at.iter_mut().enumerate() {
        *at = (rng.below(120) as i64) * TICK_MS;
        // bootstrap: every cell starts resident somewhere, ready to arm
        let id = rng.below(NODES as u64) as usize;
        owner[cell] = Some(id);
        nodes[id].resident[cell] = true;
    }
    let mut obs = Obs::default();
    let mut stranded_cells = [false; CELLS];

    for t in (0..TICKS).map(|s| s * TICK_MS) {
        // crash / revival: a crashed process loses its core, residency, and
        // unreplicated local truth; its ownership lapses with its lease.
        for id in 0..NODES {
            if nodes[id].alive && rng.below(400) < 2 {
                nodes[id].alive = false;
                nodes[id].down_until = t + TICK_MS * (8 + rng.below(40) as i64);
                for cell in 0..CELLS {
                    if owner[cell] == Some(id) {
                        owner[cell] = None;
                    }
                }
            }
            if !nodes[id].alive && t >= nodes[id].down_until {
                nodes[id] = Node::fresh();
            }
        }

        for id in 0..NODES {
            if !nodes[id].alive {
                continue;
            }
            for cell in 0..CELLS {
                if owner[cell] != Some(id) {
                    continue;
                }
                let s = scope(cell);
                // arm at the cell's scheduled moment; re-arm if a previous
                // attempt died young (crash inside the replication lag), so
                // schedules actually reach the replicated-armed state the
                // invariant is about — production alarms recur.
                // Recurring alarms are the norm (the chat and alarm-probe
                // workloads both re-arm inside the handler), and the
                // consume/arm race NEEDS a re-arm while a consume-delete is
                // in flight. Arming only once per cell hid it completely.
                if nodes[id].resident[cell]
                    && t >= arm_at[cell]
                    && nodes[id].armed_local[cell].is_none()
                    && nodes[id].arm_pending_repl[cell].is_none()
                {
                    let due = t + 8_000 + (rng.below(4_000) as i64);
                    if bug != Buggify::NoArmTimePut {
                        // the arm-time gate: entry lands before the ack
                        if let Some(celld_coord::wake::Op::Put { key, due_ms }) =
                            nodes[id].core.arm(&s, due)
                        {
                            bucket.put(&key, b"").unwrap();
                            nodes[id].core.confirm_put(&s, due_ms, key);
                        }
                    }
                    nodes[id].armed_local[cell] = Some(due);
                    nodes[id].arm_pending_repl[cell] = Some((t, due));
                    // The row has a value again, so an unreplicated consume
                    // is superseded rather than racing this arm.
                    nodes[id].consumed_pending_repl[cell] = None;
                    armed_by[cell] = Some(id);
                }
                // replication of the arm and of the consume (lagged)
                if let Some((committed, due)) = nodes[id].arm_pending_repl[cell] {
                    if t >= committed + REPL_LAG_MS {
                        armed_durable[cell] = Some(due);
                        nodes[id].arm_pending_repl[cell] = None;
                    }
                }
                if let Some(committed) = nodes[id].consumed_pending_repl[cell] {
                    if t >= committed + REPL_LAG_MS {
                        armed_durable[cell] = None;
                        nodes[id].consumed_pending_repl[cell] = None;
                    }
                }
                // fire a due alarm on the resident owner
                if nodes[id].resident[cell] {
                    if let Some(due) = nodes[id].armed_local[cell] {
                        if t >= due {
                            obs.fires[cell] += 1;
                            if armed_by[cell] != Some(id) {
                                obs.saw_entry_wake = true;
                            }
                            nodes[id].armed_local[cell] = None;
                            nodes[id].consumed_pending_repl[cell] = Some(t);
                            // Re-arm soon: lands while the consume-delete
                            // this fire triggered is still in flight.
                            arm_at[cell] = t + TICK_MS * (1 + (rng.below(3) as i64));
                        }
                    }
                }
                // hibernate an idle resident (fail-closed: an armed cell
                // needs a proven entry)
                if nodes[id].resident[cell] && rng.below(40) == 0 {
                    let can = match nodes[id].armed_local[cell] {
                        Some(due) => nodes[id].core.covered(&s, due),
                        None => true,
                    };
                    if can {
                        nodes[id].resident[cell] = false;
                    }
                }
            }
            // flusher cadence: the production reconcile executor
            if (t / TICK_MS) % FLUSH_EVERY == id as i64 % FLUSH_EVERY {
                for cell in 0..CELLS {
                    if owner[cell] != Some(id) || !nodes[id].resident[cell] {
                        continue;
                    }
                    let s = scope(cell);
                    let mirror = nodes[id].armed_local[cell].unwrap_or(-1);
                    let consume_durable = match bug {
                        Buggify::EarlyEntryDelete => true,
                        _ => {
                            mirror >= 0
                                || (nodes[id].consumed_pending_repl[cell].is_none()
                                    && armed_durable[cell].is_none())
                        }
                    };
                    // DECIDE now; the store work lands a tick later, so an
                    // arm can ride into the window exactly as production.
                    let ops = nodes[id].core.decide(&s, mirror, consume_durable);
                    let land = t + TICK_MS * APPLY_DELAY_TICKS;
                    for op in ops {
                        nodes[id].pending.push((s.clone(), op, land));
                    }
                }
            }
            // APPLY whatever is now due. Deletes re-check `take_delete`, the
            // guard an arm uses to cancel a consume-delete it rode past.
            let due_now: Vec<(String, Op, i64)> = {
                let (ready, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut nodes[id].pending)
                    .into_iter()
                    .partition(|(_, _, land)| *land <= t);
                nodes[id].pending = keep;
                ready
            };
            for (s, op, _) in due_now {
                match op {
                    Op::Put { key, due_ms } => {
                        bucket.put(&key, b"").unwrap();
                        nodes[id].core.confirm_put(&s, due_ms, key);
                    }
                    Op::Delete { key } => {
                        if nodes[id].core.take_delete(&s, &key) {
                            bucket.delete(&key).unwrap();
                            nodes[id].core.retire(&s, &key);
                        }
                    }
                }
            }
        }

        // the fleet waker: due-scan over entries, activation for orphans;
        // the owner's own heap wakes its hibernated residents
        if (t / TICK_MS) % WAKER_EVERY == 0 {
            let due: Vec<(String, i64)> = bucket
                .objects
                .keys()
                .filter_map(|k| parse_entry_key(k))
                .filter(|(minute, _)| *minute <= t)
                .map(|(minute, cell)| (cell, minute))
                .collect();
            for (cell_s, minute) in due {
                let Some(cell) = (0..CELLS).find(|c| scope(*c) == cell_s) else {
                    continue;
                };
                match owner[cell] {
                    Some(id) if nodes[id].alive => {
                        if !nodes[id].resident[cell] {
                            nodes[id].resident[cell] = true; // tier-2 heap
                            obs.saw_hibernated_wake = true;
                            nodes[id].core.adopt(&scope(cell), minute);
                        }
                    }
                    _ => {
                        // orphan: activate on any live node, restoring
                        // REPLICATED truth (the unreplicated tail is lost)
                        let Some(id) = (0..NODES).find(|n| nodes[*n].alive) else {
                            continue;
                        };
                        owner[cell] = Some(id);
                        nodes[id].resident[cell] = true;
                        nodes[id].armed_local[cell] = armed_durable[cell];
                        nodes[id].core.adopt(&scope(cell), minute);
                        obs.saw_hibernated_wake = true;
                        if armed_durable[cell].is_none() {
                            // spurious wake: nothing armed; the adopted
                            // entry is consumed by the next flush
                        }
                    }
                }
            }
        }

        // INV-NO-STRANDED-ALARM, checked at EVERY tick boundary: an alarm
        // in replicated truth is always discoverable — its entry exists, or
        // a live owner knows it (armed locally, or mid-consume with the
        // clearing commit still replicating). A later demand rescue cannot
        // un-happen a stranded tick.
        for cell in 0..CELLS {
            if armed_durable[cell].is_none() || stranded_cells[cell] {
                continue;
            }
            let discoverable = bucket.has_entry_for(&scope(cell))
                || owner[cell].is_some_and(|id| {
                    nodes[id].alive
                        && (nodes[id].armed_local[cell].is_some()
                            || nodes[id].consumed_pending_repl[cell].is_some())
                });
            if !discoverable {
                stranded_cells[cell] = true;
                obs.stranded += 1;
            }
        }

        // background client demand keeps the non-entry path honest
        if rng.below(12) == 0 {
            let cell = rng.below(CELLS as u64) as usize;
            if let Some(id) = match owner[cell] {
                Some(id) if nodes[id].alive => Some(id),
                _ => (0..NODES).find(|n| nodes[*n].alive),
            } {
                if owner[cell] != Some(id) {
                    owner[cell] = Some(id);
                    nodes[id].armed_local[cell] = armed_durable[cell];
                }
                nodes[id].resident[cell] = true;
            }
        }
    }

    obs
}

#[cfg(test)]
mod tests {
    use super::*;

    // The theorem the sweep deletion rests on: across seeded crash,
    // hibernation, and takeover schedules, no alarm in replicated truth is
    // ever stranded — entries alone make every armed alarm discoverable,
    // with no reconciliation sweep in the model.
    #[test]
    fn no_replicated_arm_is_ever_stranded_without_a_sweep() {
        let (mut entry_wake, mut hibernated_wake) = (false, false);
        for seed in 0..3_000u64 {
            let o = run(seed, Buggify::None);
            assert_eq!(
                o.stranded, 0,
                "seed {seed}: a replicated arm became undiscoverable"
            );
            entry_wake |= o.saw_entry_wake;
            hibernated_wake |= o.saw_hibernated_wake;
        }
        // Anti-vacuity: schedules really did fire alarms through the
        // entry-driven paths the invariant is about.
        assert!(entry_wake, "no schedule fired an alarm on a non-arming process");
        assert!(hibernated_wake, "no schedule woke a hibernated cell");
    }

    // Tooth: acking arms without the entry PUT reopens the flush-window
    // hole — some crash schedule strands a replicated arm.
    #[test]
    fn skipping_the_arm_time_put_strands_alarms() {
        let caught = (0..3_000u64).any(|seed| run(seed, Buggify::NoArmTimePut).stranded > 0);
        assert!(caught, "NoArmTimePut sabotage was never caught; invariant is vacuous");
    }

    // Tooth: deleting the entry on the local consume, before the consuming
    // commit replicates, strands the re-fire obligation when that commit is
    // lost with its process.
    #[test]
    fn early_entry_delete_strands_refire_obligations() {
        let caught =
            (0..3_000u64).any(|seed| run(seed, Buggify::EarlyEntryDelete).stranded > 0);
        assert!(caught, "EarlyEntryDelete sabotage was never caught; invariant is vacuous");
    }
}
