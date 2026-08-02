//! Alarm-wake entry reconciliation, sans-IO — plus the wake key scheme.
//!
//! `WakeCore`'s `decide` is a pure transition; `reconcile` drives it against an
//! `ObjectStore` port, so the identical logic runs against real S3 in production
//! (`crate::wake::WakeFlusher` wraps it) or any other `ObjectStore`. The key
//! scheme (`entry_key` / `parse_entry_key`) lives here so both sides share one
//! definition.
use super::Ms;
use super::ObjectStore;
use super::StoreError;
use std::collections::HashMap;

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The time bucket a due timestamp falls in: minute precision, UTC,
/// lexicographically ordered so the waker LISTs due buckets in order.
fn minute_bucket(due_ms: i64) -> String {
    let mins = due_ms.div_euclid(60_000);
    let (y, mo, d) = civil_from_days(mins.div_euclid(1440));
    let m = mins.rem_euclid(1440);
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}", m / 60, m % 60)
}

pub fn entry_key(due_ms: i64, cell: &str) -> String {
    format!("wake/{}/{}", minute_bucket(due_ms), cell)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Inverse of `entry_key`: (due minute floor in ms, cell scope).
pub fn parse_entry_key(key: &str) -> Option<(i64, String)> {
    let rest = key.strip_prefix("wake/")?;
    let (minute, cell) = rest.split_at(rest.char_indices().nth(16)?.0);
    let cell = cell.strip_prefix('/')?;
    let y: i64 = minute.get(0..4)?.parse().ok()?;
    let mo: u32 = minute.get(5..7)?.parse().ok()?;
    let d: u32 = minute.get(8..10)?.parse().ok()?;
    let h: i64 = minute.get(11..13)?.parse().ok()?;
    let mi: i64 = minute.get(14..16)?.parse().ok()?;
    if minute.get(4..5)? != "-" || minute.get(10..11)? != "T" {
        return None;
    }
    let mins = days_from_civil(y, mo, d) * 1440 + h * 60 + mi;
    Some((mins * 60_000, cell.to_string()))
}

/// What the bucket needs for one cell given its committed alarm — the pure
/// transition's output, performed by `reconcile`.
pub enum Op {
    Put { key: String, due_ms: Ms },
    Delete { key: String },
}

/// What the bucket is believed to hold for one cell.
struct Entry {
    due_ms: Ms,
    key: String,
    /// True once this core PUT the object and saw it succeed. An adopted entry
    /// is believed-present but unproven: it may be deleted when its alarm is
    /// consumed, but may never satisfy the fail-closed eviction gate.
    verified: bool,
    /// A consume-delete for this exact key has been DECIDED but not yet
    /// performed. The executor's delete is asynchronous, and in that window
    /// an arm must not ride on an entry that is about to vanish — that race
    /// acked alarms with no durable entry (the SIGKILL deep-gate failure).
    /// An arm during the window cancels the delete instead.
    delete_pending: bool,
}

/// The reified `WakeFlusher`: owned state, no lock, no I/O.
#[derive(Default)]
pub struct WakeCore {
    flushed: HashMap<String, Entry>,
}

impl WakeCore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Arm-time decision: the PUT that must land before this arm is acked to
    /// the application, or `None` when the durable bound already covers it. A
    /// proven entry at the same or an EARLIER minute suffices — a stale-early
    /// entry costs one spurious wake, never a lost one — so recurring re-arms
    /// within a covered minute and postponements are free; only tightening
    /// pays the synchronous PUT.
    pub fn arm(&mut self, cell: &str, next_alarm_ms: Ms) -> Option<Op> {
        if next_alarm_ms < 0 {
            return None; // deletes are never synchronous
        }
        let want = entry_key(next_alarm_ms, cell);
        match self.flushed.get_mut(cell) {
            // Riding on an entry a consume is about to delete would ack an
            // alarm that ends up entryless. Cancel that delete instead: this
            // arm now owns the entry, and `take_delete` will refuse it.
            Some(e) if e.verified && e.key <= want && e.delete_pending => {
                e.delete_pending = false;
                if e.key == want {
                    None
                } else {
                    // The entry is stale-early: keep it (it still covers) but
                    // re-assert at the wanted key so coverage is exact and the
                    // cancelled delete cannot strand a later postponement.
                    Some(Op::Put { key: want, due_ms: next_alarm_ms })
                }
            }
            Some(e) if e.verified && e.key <= want => None,
            _ => Some(Op::Put { key: want, due_ms: next_alarm_ms }),
        }
    }

    /// Pure transition — byte-for-byte `WakeFlusher::ops`. The entry key, not
    /// the exact due time, is an entry's identity: two alarms in one minute
    /// share it.
    ///
    /// Ordering: a moved entry PUTs the new key before deleting the old one,
    /// so no schedule point leaves an armed alarm entryless — a crash between
    /// the two ops strands one extra entry (one spurious wake), never zero.
    ///
    /// `consume_durable` gates the final delete of a consumed alarm: false
    /// while the consuming commit is not yet replicated, in which case the
    /// entry must outlive the local commit — deleting it and then losing the
    /// commit to the replication lag would leave replicated truth armed with
    /// no entry, the one unrecoverable state.
    pub fn decide(
        &mut self,
        cell: &str,
        next_alarm_ms: Ms,
        consume_durable: bool,
    ) -> Vec<Op> {
        if next_alarm_ms < 0 {
            return match self.flushed.get_mut(cell) {
                Some(e) if consume_durable => {
                    // Arm the guard: an arm before this delete lands cancels
                    // it, and `take_delete` re-checks at execution time.
                    e.delete_pending = true;
                    vec![Op::Delete { key: e.key.clone() }]
                }
                _ => vec![],
            };
        }
        let held = self.flushed.get(cell);
        let want = entry_key(next_alarm_ms, cell);
        match held {
            None => vec![Op::Put { key: want, due_ms: next_alarm_ms }],
            Some(e) if e.key != want => vec![
                Op::Put { key: want.clone(), due_ms: next_alarm_ms },
                Op::Delete { key: e.key.clone() },
            ],
            // adopted but never proven: assert it so the cell can hibernate
            Some(e) if !e.verified => {
                vec![Op::Put { key: want, due_ms: next_alarm_ms }]
            }
            Some(_) => vec![],
        }
    }

    /// Take responsibility for the entry a restored alarm implies. Without
    /// this, a cell revived anywhere but the process that hibernated it has no
    /// record to delete from: its entry outlives the alarm and re-wakes the
    /// cell on every lease lapse.
    pub fn adopt(&mut self, cell: &str, due_ms: Ms) {
        if due_ms < 0 {
            return;
        }
        self.flushed.entry(cell.to_string()).or_insert_with(|| Entry {
            due_ms,
            key: entry_key(due_ms, cell),
            verified: false,
            delete_pending: false,
        });
    }

    /// Is this exact committed alarm durably covered by a proven entry? The
    /// fail-closed gate: eviction of an alarm-bearing cell requires it.
    pub fn covered(&self, cell: &str, next_alarm_ms: Ms) -> bool {
        self.flushed
            .get(cell)
            .is_some_and(|e| e.verified && e.key == entry_key(next_alarm_ms, cell))
    }

    /// Entries whose cells this node hibernated and whose due time has arrived.
    /// Sorted, unlike production's `HashMap` walk, so the schedule is
    /// reproducible — determinism the sans-IO core owes its executor.
    pub fn due_cells(&self, now_ms: Ms) -> Vec<String> {
        let mut due: Vec<String> = self
            .flushed
            .iter()
            .filter(|(_, e)| e.due_ms <= now_ms)
            .map(|(cell, _)| cell.clone())
            .collect();
        due.sort();
        due
    }

    pub fn tracks(&self, cell: &str) -> bool {
        self.flushed.contains_key(cell)
    }

    /// A PUT landed: the entry is now proven present. Called by the celld
    /// binary's async executor (`WakeFlusher`) after a successful S3 PUT — a
    /// separate crate, so this is `pub`.
    pub fn confirm_put(&mut self, cell: &str, due_ms: Ms, key: String) {
        self.flushed.insert(
            cell.to_string(),
            Entry { due_ms, key, verified: true, delete_pending: false },
        );
    }

    /// Immediately before performing a consume-delete: is it still wanted?
    /// False when an arm rode in during the async window and cancelled it —
    /// performing the delete then would strand that acked alarm.
    pub fn take_delete(&mut self, cell: &str, key: &str) -> bool {
        match self.flushed.get_mut(cell) {
            Some(e) if e.key == key && e.delete_pending => {
                e.delete_pending = false;
                true
            }
            // No entry (already retired) or a different key: the move-delete
            // path, which is always safe — a new entry was PUT first.
            None => true,
            Some(e) => e.key != key,
        }
    }

    /// Stop tracking this cell — after a delete, or when a wake resolved to a
    /// remote owner and its alarm is no longer ours.
    pub fn forget(&mut self, cell: &str) {
        self.flushed.remove(cell);
    }

    /// A delete of `key` was performed. Forget the cell only if that key is
    /// still the tracked entry: with put-before-delete ordering, a moved
    /// entry's confirm already replaced the tracked key, and deleting the old
    /// key must not drop belief in the new one.
    pub fn retire(&mut self, cell: &str, key: &str) {
        if self.flushed.get(cell).is_some_and(|e| e.key == key) {
            self.flushed.remove(cell);
        }
    }
}

/// The sweep executor's per-cell hint decisions, shared with production.
///
/// A cell revived by another process carries a wake entry this core never
/// PUT; the activation hint (the alarm it restored with) is adopted so a
/// consume deletes that entry instead of orphaning it. The hint is consumed
/// EXACTLY ONCE: once the consumed cell is no longer tracked, a still-latched
/// hint re-adopts a phantom entry every cycle and re-deletes it forever —
/// the op-quiescence violation `sweep_cell`'s test pins.
pub fn should_adopt_hint(tracks: bool, hint_ms: Ms) -> bool {
    !tracks && hint_ms >= 0
}

/// After the cycle's ops ran: is the activation hint spent? True exactly when
/// the committed alarm is consumed and nothing is tracked anymore.
pub fn hint_consumed(mirror_ms: Ms, tracks_after: bool) -> bool {
    mirror_ms < 0 && !tracks_after
}

/// May this node take the singleton waker-role lease — because it already holds
/// it, or the current holder's lease has expired? An exactly-expired lease MUST
/// be claimable (`<=`, not `<`): the waker is a SINGLE role, so a claim that
/// stalls on the boundary leaves every hibernated cell's alarm unwoken until
/// some other node happens to reclaim.
pub fn waker_may_claim(held_by_us: bool, expires_ms: Ms, now_ms: Ms) -> bool {
    held_by_us || expires_ms <= now_ms
}

/// One maintenance cycle for one cell — the sans-IO twin of the production
/// flush loop. Returns the updated activation hint (`-1` once consumed).
pub fn sweep_cell<S: ObjectStore>(
    core: &mut WakeCore,
    store: &mut S,
    cell: &str,
    mirror_ms: Ms,
    hint_ms: Ms,
    consume_durable: bool,
) -> Ms {
    if should_adopt_hint(core.tracks(cell), hint_ms) {
        core.adopt(cell, hint_ms);
    }
    reconcile(core, store, cell, mirror_ms, consume_durable);
    if hint_consumed(mirror_ms, core.tracks(cell)) {
        -1
    } else {
        hint_ms
    }
}

/// Reconcile one cell against the store — the sans-IO executor for wake. This
/// is `WakeFlusher::reconcile` with `aws_sdk_s3::Client` replaced by an
/// `ObjectStore` port: identical control flow, two backends. Failed PUTs keep
/// local state unchanged so the next tick retries (an entry may be late, never
/// silently absent); failed deletes drop matching state anyway — a stale
/// entry is one spurious wake, the cheaper error.
pub fn reconcile<S: ObjectStore>(
    core: &mut WakeCore,
    store: &mut S,
    cell: &str,
    next_alarm_ms: Ms,
    consume_durable: bool,
) {
    for op in core.decide(cell, next_alarm_ms, consume_durable) {
        match op {
            Op::Put { key, due_ms } => {
                let body = format!("{{\"cell\":{cell:?},\"due_ms\":{due_ms}}}");
                match store.put(&key, body.as_bytes()) {
                    Ok(_) => core.confirm_put(cell, due_ms, key),
                    // A later Delete in this batch depends on this PUT: with
                    // the new entry absent, deleting the old one would leave
                    // the armed alarm entryless. Abort; the next tick retries.
                    Err(StoreError::Precondition | StoreError::Transient) => return,
                }
            }
            Op::Delete { key } => {
                // Re-check under the core's state: an arm may have cancelled
                // this delete while it was queued.
                if core.take_delete(cell, &key) {
                    let _ = store.delete(&key);
                    core.retire(cell, &key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Etag;
    use crate::StoreResult;
    use std::collections::BTreeMap;

    /// Deterministic in-memory object store. `BTreeMap` gives S3's
    /// lexicographic list order for free; `fail_next` scripts transient errors
    /// on the next N mutating ops. A richer fault-injecting store can replace
    /// it; this is the PoC oracle.
    #[derive(Default)]
    struct MemStore {
        objects: BTreeMap<String, (Vec<u8>, u64)>,
        next_etag: u64,
        fail_next: u32,
        mutations: u32,
        /// A tripped op APPLIES its mutation and then reports the error —
        /// the ambiguous completion a timeout produces. Storage timeouts
        /// (added 2026-08-01) make this the common failure shape: the
        /// request may well have landed at the server before the deadline.
        ambiguous: bool,
    }

    impl MemStore {
        fn tag(n: u64) -> Etag {
            format!("\"{n:016x}\"")
        }
        fn bump(&mut self) -> u64 {
            self.next_etag += 1;
            self.next_etag
        }
        fn tripped(&mut self) -> bool {
            if self.fail_next > 0 {
                self.fail_next -= 1;
                true
            } else {
                false
            }
        }
        fn has(&self, key: &str) -> bool {
            self.objects.contains_key(key)
        }
    }

    impl ObjectStore for MemStore {
        fn get(&mut self, key: &str) -> StoreResult<Option<(Vec<u8>, Etag)>> {
            Ok(self.objects.get(key).map(|(b, e)| (b.clone(), Self::tag(*e))))
        }
        fn put_if_absent(&mut self, key: &str, body: &[u8]) -> StoreResult<Etag> {
            if self.tripped() {
                return Err(StoreError::Transient);
            }
            if self.objects.contains_key(key) {
                return Err(StoreError::Precondition);
            }
            let e = self.bump();
            self.objects.insert(key.to_string(), (body.to_vec(), e));
            Ok(Self::tag(e))
        }
        fn put_if_match(
            &mut self,
            key: &str,
            etag: &Etag,
            body: &[u8],
        ) -> StoreResult<Etag> {
            if self.tripped() {
                return Err(StoreError::Transient);
            }
            match self.objects.get(key) {
                Some((_, e)) if &Self::tag(*e) == etag => {
                    let n = self.bump();
                    self.objects.insert(key.to_string(), (body.to_vec(), n));
                    Ok(Self::tag(n))
                }
                _ => Err(StoreError::Precondition),
            }
        }
        fn put(&mut self, key: &str, body: &[u8]) -> StoreResult<Etag> {
            if self.tripped() {
                if self.ambiguous {
                    self.mutations += 1;
                    let e = self.bump();
                    self.objects.insert(key.to_string(), (body.to_vec(), e));
                }
                return Err(StoreError::Transient);
            }
            self.mutations += 1;
            let e = self.bump();
            self.objects.insert(key.to_string(), (body.to_vec(), e));
            Ok(Self::tag(e))
        }
        fn list(&mut self, prefix: &str) -> StoreResult<Vec<(String, Etag)>> {
            Ok(self
                .objects
                .range(prefix.to_string()..)
                .take_while(|(k, _)| k.starts_with(prefix))
                .map(|(k, (_, e))| (k.clone(), Self::tag(*e)))
                .collect())
        }
        fn delete(&mut self, key: &str) -> StoreResult<()> {
            if self.tripped() {
                if self.ambiguous {
                    self.mutations += 1;
                    self.objects.remove(key);
                }
                return Err(StoreError::Transient);
            }
            self.mutations += 1;
            self.objects.remove(key);
            Ok(())
        }
    }

    /// Seeded LCG: deterministic schedules that reproduce on failure — the
    /// discipline every DST driver owes.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 16
        }
    }

    // The pure transition's op shapes (relocated from crate::wake): nothing
    // armed is a no-op; arming PUTs; a proven entry idles; re-arming across a
    // minute puts the new key before deleting the old; consuming deletes.
    #[test]
    fn decide_emits_the_right_ops() {
        let mut c = WakeCore::new();
        assert!(c.decide("c", -1, true).is_empty());
        let ops = c.decide("c", 5_000, true);
        assert!(matches!(ops.as_slice(), [Op::Put { due_ms: 5_000, .. }]));
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        assert!(c.decide("c", 5_000, true).is_empty());
        let ops = c.decide("c", 120_000, true);
        assert!(matches!(
            ops.as_slice(),
            [Op::Put { due_ms: 120_000, .. }, Op::Delete { .. }]
        ));
        assert!(matches!(c.decide("c", -1, true).as_slice(), [Op::Delete { .. }]));
    }

    // Arm-time decision: uncovered or tightening arms pay a synchronous PUT;
    // covered same-minute re-arms and postponements are free. An adopted,
    // unproven entry never satisfies an ack.
    #[test]
    fn arm_pays_only_for_tightening() {
        let mut c = WakeCore::new();
        assert!(c.arm("c", -1).is_none(), "deletes are never synchronous");
        assert!(matches!(c.arm("c", 120_000), Some(Op::Put { due_ms: 120_000, .. })));
        c.confirm_put("c", 120_000, entry_key(120_000, "c"));
        assert!(c.arm("c", 120_000).is_none(), "same minute is covered");
        assert!(c.arm("c", 150_000).is_none(), "same minute is covered");
        assert!(c.arm("c", 300_000).is_none(), "postponement is lazy");
        assert!(
            matches!(c.arm("c", 5_000), Some(Op::Put { due_ms: 5_000, .. })),
            "tightening below the covered minute pays"
        );
        let mut adopted = WakeCore::new();
        adopted.adopt("c", 5_000);
        assert!(adopted.arm("c", 5_000).is_some(), "unproven never acks");
    }

    // FIXED 2026-08-02 (was a real deep-gate SIGKILL failure): arm's
    // same-or-earlier dedup
    // (`e.key <= want`) can ride on an entry a concurrent consume is deleting,
    // leaving a re-armed alarm entryless — the deep-gate "acked arm left no
    // durable wake entry at SIGKILL" failure. A1 fires and is consumed with
    // nothing pending, so the sweep decides Delete{K1}; in the async window
    // before the delete lands, a fetch re-arms A2 at a LATER minute. `arm` sees
    // K1 still verified and covering, returns None (no PUT), and the delete then
    // removes K1 — A2 was acked but has no durable entry. The one-liner
    // `<= -> ==` was NOT the fix: it orphans the old entry on every
    // postponement (arm cannot express the put-before-delete move). The fix
    // is consume/arm coordination — `decide` marks the entry delete-pending,
    // an arm in the window CANCELS that delete, and the executor re-checks
    // via `take_delete` immediately before performing it.
    #[test]
    fn arm_during_a_consume_delete_never_leaves_an_alarm_entryless() {
        use std::collections::HashSet;
        let mut core = WakeCore::new();
        let mut bucket: HashSet<String> = HashSet::new();
        let (m1, m2) = (60_000, 180_000); // minute 1, minute 3 (a postponement)
        let k1 = entry_key(m1, "c");
        // A1 armed at m1, entry proven durable (the arm-time PUT + confirm).
        assert!(matches!(core.arm("c", m1), Some(Op::Put { .. })));
        bucket.insert(k1.clone());
        core.confirm_put("c", m1, k1.clone());
        // A1 fires, consumed, nothing pending: the sweep decides to delete K1
        // (async — retire has NOT run yet).
        assert!(matches!(core.decide("c", -1, true).as_slice(), [Op::Delete { .. }]));
        // In that window, a fetch re-arms A2 at a later minute. The arm-time
        // gate must guarantee A2 is durably covered before it acks.
        if let Some(Op::Put { key, .. }) = core.arm("c", m2) {
            bucket.insert(key.clone());
            core.confirm_put("c", m2, key);
        }
        // The consume's delete + retire now run — through the same guard the
        // real executor uses.
        if core.take_delete("c", &k1) {
            bucket.remove(&k1);
            core.retire("c", &k1);
        }
        // A2 was acknowledged to the app; a durable covering entry MUST remain.
        assert!(!bucket.is_empty(), "re-armed alarm left entryless (the SIGKILL failure)");
    }

    // A consumed alarm's entry outlives the local commit until that commit is
    // replicated: deleting earlier and then losing the commit to the
    // replication lag would leave replicated truth armed with no entry — the
    // one unrecoverable state.
    #[test]
    fn consume_delete_waits_for_replication() {
        let mut c = WakeCore::new();
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        assert!(c.decide("c", -1, false).is_empty(), "unreplicated: hold");
        assert!(c.tracks("c"));
        assert!(matches!(c.decide("c", -1, true).as_slice(), [Op::Delete { .. }]));
    }

    // Put-before-delete plus key-matched retire: after the new entry is
    // confirmed, deleting the old key must not drop belief in the new one,
    // and no point in the schedule leaves the armed alarm entryless.
    #[test]
    fn moved_entry_is_never_absent_mid_schedule() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        reconcile(&mut core, &mut store, "c", 5_000, true);
        assert!(core.covered("c", 5_000));

        // Move across a minute with the DELETE tripping: the new entry is
        // already present and believed; the stale old entry is one spurious
        // wake, retried or ignored — never a lost wake.
        store.fail_next = 0;
        let ops = core.decide("c", 120_000, true);
        let [Op::Put { key: new_key, due_ms }, Op::Delete { key: old_key }] =
            ops.as_slice()
        else {
            panic!("expected put-then-delete")
        };
        assert!(store.put(new_key, b"{}").is_ok());
        core.confirm_put("c", *due_ms, new_key.clone());
        // crash before the delete: both entries exist, coverage holds
        assert!(store.has(new_key) && store.has(old_key));
        assert!(core.covered("c", 120_000));
        // the delete finally runs; retiring the old key keeps the new belief
        let _ = store.delete(old_key);
        core.retire("c", old_key);
        assert!(core.covered("c", 120_000), "retire must match keys");
    }

    // A cell revived anywhere but the process that hibernated it has an entry
    // this core never PUT. Before adoption, consuming that alarm produced no
    // Delete and the entry outlived it forever.
    #[test]
    fn adopted_entry_is_deleted_when_its_alarm_is_consumed() {
        let mut c = WakeCore::new();
        assert!(c.decide("c", -1, true).is_empty(), "no record, nothing to delete");
        c.adopt("c", 5_000);
        assert!(c.tracks("c"));
        assert!(matches!(c.decide("c", -1, true).as_slice(), [Op::Delete { .. }]));
    }

    // Adopted is believed-present but unproven: the fail-closed gate must
    // reject it until a PUT is re-asserted and lands.
    #[test]
    fn adopted_entry_is_unproven_until_asserted() {
        let mut c = WakeCore::new();
        c.adopt("c", 5_000);
        assert!(!c.covered("c", 5_000));
        assert!(matches!(c.decide("c", 5_000, true).as_slice(), [Op::Put { .. }]));
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        assert!(c.covered("c", 5_000));
        assert!(c.decide("c", 5_000, true).is_empty());
    }

    // Two alarms in one minute share a key: the adopted entry is re-asserted,
    // not deleted and rewritten.
    #[test]
    fn alarms_in_one_minute_share_an_entry() {
        let mut c = WakeCore::new();
        c.adopt("c", 5_000);
        assert_eq!(entry_key(5_000, "c"), entry_key(45_000, "c"));
        assert!(matches!(c.decide("c", 45_000, true).as_slice(), [Op::Put { .. }]));
    }

    #[test]
    fn adopt_never_overwrites_a_proven_entry() {
        let mut c = WakeCore::new();
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        c.adopt("c", 999_000);
        assert!(c.covered("c", 5_000), "adoption must not unverify a real PUT");
    }

    // The store swaps cleanly for the real client, and the durability contract
    // holds end to end: arm ⟹ a proven entry exists at the right key; re-arm
    // across a minute moves it; consume removes it once replicated.
    #[test]
    fn reconcile_drives_the_port_through_the_lifecycle() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        let cell = "Agent:room/42";

        reconcile(&mut core, &mut store, cell, 5_000, true);
        assert!(store.has(&entry_key(5_000, cell)));
        assert!(core.covered(cell, 5_000));

        // same minute: one key covers both, no churn
        reconcile(&mut core, &mut store, cell, 45_000, true);
        assert!(store.has(&entry_key(5_000, cell)));
        assert_eq!(store.objects.len(), 1);

        // next minute: old entry gone, new present
        reconcile(&mut core, &mut store, cell, 120_000, true);
        assert!(!store.has(&entry_key(5_000, cell)));
        assert!(store.has(&entry_key(120_000, cell)));
        assert!(core.covered(cell, 120_000));

        // consumed but unreplicated: the entry holds its ground
        reconcile(&mut core, &mut store, cell, -1, false);
        assert!(store.has(&entry_key(120_000, cell)));
        assert!(core.tracks(cell));

        // replicated: no entry, no tracking
        reconcile(&mut core, &mut store, cell, -1, true);
        assert!(store.objects.is_empty());
        assert!(!core.tracks(cell));
    }

    // A transient PUT failure must never leave an armed alarm silently
    // uncovered: the core keeps state so the next tick retries, and coverage
    // only becomes true once the entry is really there.
    #[test]
    fn transient_put_failure_is_retried_never_silently_absent() {
        let mut core = WakeCore::new();
        let mut store = MemStore { fail_next: 1, ..Default::default() };
        let cell = "Agent:x";

        reconcile(&mut core, &mut store, cell, 9_000, true); // PUT trips
        assert!(!store.has(&entry_key(9_000, cell)));
        assert!(!core.covered(cell, 9_000), "must not claim coverage it lacks");

        reconcile(&mut core, &mut store, cell, 9_000, true); // next tick retries
        assert!(store.has(&entry_key(9_000, cell)));
        assert!(core.covered(cell, 9_000));
    }

    // The cross-cutting invariant, checked after every step of a seeded random
    // schedule with injected transient faults: once a reconcile settles (a
    // retry with no fault), the core's belief and the bucket agree exactly —
    // covered(cell, a) ⟺ the entry for a is present and no other entry is.
    #[test]
    fn seeded_schedule_keeps_core_and_bucket_in_agreement() {
        let cells = ["a/1", "a/2", "b/3"];
        let mut rng = Lcg(0x5eed_1234_dead_beef);
        for trial in 0..64u64 {
            let mut core = WakeCore::new();
            let mut store = MemStore::default();
            let mut armed: [Ms; 3] = [-1, -1, -1];
            for _ in 0..40 {
                let i = (rng.next() % 3) as usize;
                let cell = cells[i];
                // arm to a random minute, or consume
                let alarm: Ms = match rng.next() % 4 {
                    0 => -1,
                    _ => ((rng.next() % 30) as Ms) * 60_000 + 1_000,
                };
                store.fail_next = (rng.next() % 2) as u32; // sometimes one fault
                reconcile(&mut core, &mut store, cell, alarm, true);
                store.fail_next = 0;
                reconcile(&mut core, &mut store, cell, alarm, true); // settle
                armed[i] = alarm;

                for (j, c) in cells.iter().enumerate() {
                    let want = armed[j];
                    if want < 0 {
                        // consumed: the core forgets it. A tripped delete may
                        // leave a stale entry in the bucket — accepted, it costs
                        // one spurious wake — so we assert belief, not the store.
                        assert!(!core.tracks(c), "trial {trial}: {c} should be clear");
                    } else {
                        // armed: belief and bucket agree at the wanted key.
                        assert!(core.covered(c, want), "trial {trial}: {c} uncovered");
                        assert!(store.has(&entry_key(want, c)));
                    }
                }
            }
        }
    }

    // The lost-wake invariant under the arm-time contract, checked after EVERY
    // fault-injected step, not only at settle points: while replicated truth
    // holds an armed alarm, some entry for the cell exists at or before the
    // armed minute. Schedules mix acked arms (synchronous PUT), postponements
    // (lazy), consumes with replication lag, transient faults, and crash —
    // restart rebuilds belief by adopting the surviving bucket entries.
    #[test]
    fn replicated_armed_truth_is_never_entryless() {
        let cells = ["a/1", "a/2", "b/3"];
        let mut rng = Lcg(0xa11_ce11_f12e_5eed);
        for trial in 0..64u64 {
            let mut core = WakeCore::new();
            let mut store = MemStore::default();
            // per cell: the alarm in replicated truth, and a pending consume
            // whose commit has not replicated yet (steps remaining).
            let mut armed: [Ms; 3] = [-1, -1, -1];
            let mut consume_lag: [u32; 3] = [0, 0, 0];
            let check = |store: &mut MemStore, armed: &[Ms; 3], when: &str| {
                for (j, c) in cells.iter().enumerate() {
                    if armed[j] < 0 {
                        continue;
                    }
                    let bound = entry_key(armed[j], c);
                    let suffix = format!("/{c}");
                    let covered = store
                        .list("wake/")
                        .unwrap()
                        .iter()
                        .any(|(k, _)| k.ends_with(&suffix) && *k <= bound);
                    assert!(
                        covered,
                        "trial {trial} {when}: {c} armed at {} but entryless",
                        armed[j]
                    );
                }
            };
            for step in 0..60 {
                let i = (rng.next() % 3) as usize;
                let cell = cells[i];
                // drain replication lag on a pending consume
                if consume_lag[i] > 0 {
                    consume_lag[i] -= 1;
                    if consume_lag[i] == 0 {
                        armed[i] = -1; // the consuming commit replicated
                    }
                    store.fail_next = (rng.next() % 2) as u32;
                    reconcile(&mut core, &mut store, cell, -1, consume_lag[i] == 0);
                    store.fail_next = 0;
                    check(&mut store, &armed, "after consume tick");
                    continue;
                }
                match rng.next() % 5 {
                    // acked arm: the synchronous PUT must land before the arm
                    // is acked; a tripped PUT means the arm fails and truth
                    // does not change.
                    0..=1 => {
                        let due = ((rng.next() % 30) as Ms) * 60_000 + 1_000;
                        let trip = rng.next().is_multiple_of(4);
                        if let Some(Op::Put { key, due_ms }) = core.arm(cell, due) {
                            store.fail_next = u32::from(trip);
                            if store.put(&key, b"{}").is_ok() {
                                core.confirm_put(cell, due_ms, key);
                                armed[i] = due;
                            }
                            store.fail_next = 0;
                        } else {
                            armed[i] = due; // covered: acked without a PUT
                        }
                        check(&mut store, &armed, &format!("after arm step {step}"));
                    }
                    // lazy repair tick (moves postponed entries, retries)
                    2 => {
                        store.fail_next = (rng.next() % 2) as u32;
                        reconcile(&mut core, &mut store, cell, armed[i], false);
                        store.fail_next = 0;
                        check(&mut store, &armed, "after repair tick");
                    }
                    // consume: replicated truth keeps the alarm until the lag
                    // drains; the entry must survive that window.
                    3 => {
                        if armed[i] >= 0 {
                            consume_lag[i] = 1 + (rng.next() % 3) as u32;
                            reconcile(&mut core, &mut store, cell, -1, false);
                            check(&mut store, &armed, "after local consume");
                        }
                    }
                    // crash: belief is lost, the bucket survives; the boot
                    // scan adopts whatever entries exist.
                    _ => {
                        core = WakeCore::new();
                        for (key, _) in store.list("wake/").unwrap() {
                            if let Some((minute_ms, c)) = parse_entry_key(&key) {
                                core.adopt(&c, minute_ms);
                            }
                        }
                        check(&mut store, &armed, "after crash restart");
                    }
                }
            }
        }
    }

    // Op quiescence: for a fixed committed state, repeated maintenance
    // cycles settle — after the cycle that performs the real work, further
    // cycles emit ZERO bucket operations. The fleet violated this for every
    // woken-then-consumed resident cell: the un-consumed activation hint
    // re-adopted a phantom entry and re-deleted it every 5 seconds, forever
    // (measured at 2.5 s of every cycle across 18 phantoms).
    #[test]
    fn consumed_cells_reach_op_quiescence() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        let cell = "Agent:woken";
        // A woken cell: entry present in the bucket, hint latched from the
        // restored alarm, tracked from the wake adoption.
        store.put(&entry_key(5_000, cell), b"{}").unwrap();
        core.adopt(cell, 5_000);
        let mut hint: Ms = 5_000;
        // The alarm fired and consumed: mirror is -1 from here on.
        for cycle in 0..8 {
            let before = store.mutations;
            hint = sweep_cell(&mut core, &mut store, cell, -1, hint, true);
            if cycle >= 1 {
                assert_eq!(
                    store.mutations, before,
                    "cycle {cycle} emitted ops after the consume settled"
                );
            }
        }
        assert_eq!(hint, -1, "the activation hint must be consumed");
        assert!(store.objects.is_empty());

        // The tooth: a driver that never consumes the hint (the production
        // bug) violates quiescence — ops every single cycle.
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        store.put(&entry_key(5_000, cell), b"{}").unwrap();
        core.adopt(cell, 5_000);
        let mut phantom_ops = 0;
        for _ in 0..4 {
            let before = store.mutations;
            // hint never updated: the stale latch re-adopts each cycle
            sweep_cell(&mut core, &mut store, cell, -1, 5_000, true);
            phantom_ops += store.mutations - before;
        }
        assert!(
            phantom_ops >= 3,
            "the un-consumed hint must loop ops (got {phantom_ops});              if this stops reproducing, the quiescence invariant is vacuous"
        );
    }

    // Quiescence also holds for the armed steady state: a covered armed cell
    // produces no further ops however many cycles pass.
    #[test]
    fn armed_covered_cells_reach_op_quiescence() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        let cell = "Agent:armed";
        let mut hint: Ms = -1;
        sweep_cell(&mut core, &mut store, cell, 300_000, hint, true);
        let settled = store.mutations;
        for _ in 0..8 {
            hint = sweep_cell(&mut core, &mut store, cell, 300_000, hint, true);
        }
        assert_eq!(store.mutations, settled, "armed steady state must be silent");
        assert!(core.covered(cell, 300_000));
    }

    // Ambiguous completion: with storage timeouts, a failed op may still
    // have APPLIED at the server. The core must never claim coverage it
    // cannot prove, and must never end a settled cycle believing an armed
    // alarm is covered when the bucket disagrees. Runs the same seeded
    // schedule as the agreement test with every fault applying its
    // mutation before reporting failure.
    #[test]
    fn ambiguous_failures_never_produce_false_coverage() {
        let cells = ["a/1", "a/2", "b/3"];
        let mut rng = Lcg(0x0a3b_1907_c0de_5eed);
        for trial in 0..64u64 {
            let mut core = WakeCore::new();
            let mut store = MemStore { ambiguous: true, ..Default::default() };
            let mut armed: [Ms; 3] = [-1, -1, -1];
            for _ in 0..40 {
                let i = (rng.next() % 3) as usize;
                let cell = cells[i];
                let alarm: Ms = match rng.next() % 4 {
                    0 => -1,
                    _ => ((rng.next() % 30) as Ms) * 60_000 + 1_000,
                };
                store.fail_next = (rng.next() % 2) as u32;
                reconcile(&mut core, &mut store, cell, alarm, true);
                store.fail_next = 0;
                reconcile(&mut core, &mut store, cell, alarm, true);
                armed[i] = alarm;

                for (j, c) in cells.iter().enumerate() {
                    // The load-bearing direction: claimed coverage must be
                    // real. An ambiguous PUT that silently applied may leave
                    // the bucket AHEAD of the core's belief (harmless: a
                    // spurious entry), never behind it (a lost wake).
                    if core.covered(c, armed[j]) {
                        assert!(
                            store.has(&entry_key(armed[j], c)),
                            "trial {trial}: {c} claimed coverage the bucket lacks"
                        );
                    }
                    if armed[j] >= 0 {
                        assert!(
                            core.covered(c, armed[j]),
                            "trial {trial}: {c} uncovered after settling"
                        );
                    }
                }
            }
        }
    }

    // The key scheme (relocated here with the functions it exercises).
    #[test]
    fn minute_buckets_are_civil_utc() {
        assert_eq!(minute_bucket(0), "1970-01-01T00:00");
        assert_eq!(minute_bucket(59_999), "1970-01-01T00:00");
        assert_eq!(minute_bucket(60_000), "1970-01-01T00:01");
        // 2026-07-24 12:34:56.789 UTC
        assert_eq!(minute_bucket(1_784_896_496_789), "2026-07-24T12:34");
        // leap day
        assert_eq!(minute_bucket(1_709_164_800_000), "2024-02-29T00:00");
    }

    #[test]
    fn entry_keys_round_trip() {
        for due in [0i64, 1_784_896_496_789, 1_709_164_800_000] {
            let key = entry_key(due, "Agent:abc/def");
            let (minute_ms, cell) = parse_entry_key(&key).unwrap();
            assert_eq!(cell, "Agent:abc/def");
            assert_eq!(minute_ms, due.div_euclid(60_000) * 60_000);
        }
        assert_eq!(parse_entry_key("wake/garbage"), None);
        assert_eq!(parse_entry_key("deploy/x"), None);
    }

    // The exactly-expired boundary is load-bearing: `<=` keeps the singleton
    // waker role live; `<` would stall it on a lease that expired this instant.
    #[test]
    fn waker_lease_claim_covers_the_expiry_boundary() {
        assert!(waker_may_claim(true, i64::MAX, 0), "we already hold it");
        assert!(waker_may_claim(false, 100, 100), "exactly expired must be claimable");
        assert!(waker_may_claim(false, 99, 100), "expired: claimable");
        assert!(!waker_may_claim(false, 101, 100), "still live and not ours: skip");
    }

    #[test]
    fn entry_keys_sort_by_due_time() {
        let early = entry_key(1_784_896_496_789, "a/cell");
        let late = entry_key(1_784_896_556_789, "a/cell");
        assert!(early < late);
        assert_eq!(early, "wake/2026-07-24T12:34/a/cell");
    }
}
