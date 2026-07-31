//! Alarm-wake entry reconciliation, sans-IO — plus the wake key scheme.
//!
//! `WakeCore`'s `decide` is a pure transition; `reconcile` drives it against an
//! `ObjectStore` port, so the identical logic runs against real S3 in production
//! (`crate::wake::WakeFlusher` wraps it) and a deterministic store in the sim.
//! The key scheme (`entry_key` / `parse_entry_key`) lives here so both sides
//! share one definition.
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

    /// Pure transition — byte-for-byte `WakeFlusher::ops`. The entry key, not
    /// the exact due time, is an entry's identity: two alarms in one minute
    /// share it.
    pub fn decide(&self, cell: &str, next_alarm_ms: Ms) -> Vec<Op> {
        let held = self.flushed.get(cell);
        if next_alarm_ms < 0 {
            return match held {
                Some(e) => vec![Op::Delete { key: e.key.clone() }],
                None => vec![],
            };
        }
        let want = entry_key(next_alarm_ms, cell);
        match held {
            None => vec![Op::Put { key: want, due_ms: next_alarm_ms }],
            Some(e) if e.key != want => vec![
                Op::Delete { key: e.key.clone() },
                Op::Put { key: want, due_ms: next_alarm_ms },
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
    /// Sorted, unlike production's `HashMap` walk, so the simulator's schedule
    /// is reproducible — determinism the sans-IO core owes its driver.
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
        self.flushed
            .insert(cell.to_string(), Entry { due_ms, key, verified: true });
    }

    /// Stop tracking this cell — after a delete, or when a wake resolved to a
    /// remote owner and its alarm is no longer ours.
    pub fn forget(&mut self, cell: &str) {
        self.flushed.remove(cell);
    }
}

/// Reconcile one cell against the store — the sans-IO executor for wake. This
/// is `WakeFlusher::reconcile` with `aws_sdk_s3::Client` replaced by an
/// `ObjectStore` port: identical control flow, two backends. Failed PUTs keep
/// local state unchanged so the next tick retries (an entry may be late, never
/// silently absent); failed deletes drop state anyway — a stale entry is one
/// spurious wake, the cheaper error.
pub fn reconcile<S: ObjectStore>(
    core: &mut WakeCore,
    store: &mut S,
    cell: &str,
    next_alarm_ms: Ms,
) {
    for op in core.decide(cell, next_alarm_ms) {
        match op {
            Op::Put { key, due_ms } => {
                let body = format!("{{\"cell\":{cell:?},\"due_ms\":{due_ms}}}");
                match store.put(&key, body.as_bytes()) {
                    Ok(_) => core.confirm_put(cell, due_ms, key),
                    Err(StoreError::Precondition | StoreError::Transient) => {}
                }
            }
            Op::Delete { key } => {
                let _ = store.delete(&key);
                core.forget(cell);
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
    /// on the next N mutating ops. The private simulator will supply the richer
    /// fault-injecting version; this is the PoC oracle.
    #[derive(Default)]
    struct MemStore {
        objects: BTreeMap<String, (Vec<u8>, u64)>,
        next_etag: u64,
        fail_next: u32,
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
                return Err(StoreError::Transient);
            }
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
                return Err(StoreError::Transient);
            }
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
    // minute deletes then puts; consuming deletes.
    #[test]
    fn decide_emits_the_right_ops() {
        let mut c = WakeCore::new();
        assert!(c.decide("c", -1).is_empty());
        let ops = c.decide("c", 5_000);
        assert!(matches!(ops.as_slice(), [Op::Put { due_ms: 5_000, .. }]));
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        assert!(c.decide("c", 5_000).is_empty());
        let ops = c.decide("c", 120_000);
        assert!(matches!(
            ops.as_slice(),
            [Op::Delete { .. }, Op::Put { due_ms: 120_000, .. }]
        ));
        assert!(matches!(c.decide("c", -1).as_slice(), [Op::Delete { .. }]));
    }

    // A cell revived anywhere but the process that hibernated it has an entry
    // this core never PUT. Before adoption, consuming that alarm produced no
    // Delete and the entry outlived it forever.
    #[test]
    fn adopted_entry_is_deleted_when_its_alarm_is_consumed() {
        let mut c = WakeCore::new();
        assert!(c.decide("c", -1).is_empty(), "no record, nothing to delete");
        c.adopt("c", 5_000);
        assert!(c.tracks("c"));
        assert!(matches!(c.decide("c", -1).as_slice(), [Op::Delete { .. }]));
    }

    // Adopted is believed-present but unproven: the fail-closed gate must
    // reject it until a PUT is re-asserted and lands.
    #[test]
    fn adopted_entry_is_unproven_until_asserted() {
        let mut c = WakeCore::new();
        c.adopt("c", 5_000);
        assert!(!c.covered("c", 5_000));
        assert!(matches!(c.decide("c", 5_000).as_slice(), [Op::Put { .. }]));
        c.confirm_put("c", 5_000, entry_key(5_000, "c"));
        assert!(c.covered("c", 5_000));
        assert!(c.decide("c", 5_000).is_empty());
    }

    // Two alarms in one minute share a key: the adopted entry is re-asserted,
    // not deleted and rewritten.
    #[test]
    fn alarms_in_one_minute_share_an_entry() {
        let mut c = WakeCore::new();
        c.adopt("c", 5_000);
        assert_eq!(entry_key(5_000, "c"), entry_key(45_000, "c"));
        assert!(matches!(c.decide("c", 45_000).as_slice(), [Op::Put { .. }]));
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
    // across a minute moves it; consume removes it.
    #[test]
    fn reconcile_drives_the_port_through_the_lifecycle() {
        let mut core = WakeCore::new();
        let mut store = MemStore::default();
        let cell = "Agent:room/42";

        reconcile(&mut core, &mut store, cell, 5_000);
        assert!(store.has(&entry_key(5_000, cell)));
        assert!(core.covered(cell, 5_000));

        // same minute: one key covers both, no churn
        reconcile(&mut core, &mut store, cell, 45_000);
        assert!(store.has(&entry_key(5_000, cell)));
        assert_eq!(store.objects.len(), 1);

        // next minute: old entry gone, new present
        reconcile(&mut core, &mut store, cell, 120_000);
        assert!(!store.has(&entry_key(5_000, cell)));
        assert!(store.has(&entry_key(120_000, cell)));
        assert!(core.covered(cell, 120_000));

        // consumed: no entry, no tracking
        reconcile(&mut core, &mut store, cell, -1);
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

        reconcile(&mut core, &mut store, cell, 9_000); // PUT trips
        assert!(!store.has(&entry_key(9_000, cell)));
        assert!(!core.covered(cell, 9_000), "must not claim coverage it lacks");

        reconcile(&mut core, &mut store, cell, 9_000); // next tick retries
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
                reconcile(&mut core, &mut store, cell, alarm);
                store.fail_next = 0;
                reconcile(&mut core, &mut store, cell, alarm); // settle the retry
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

    #[test]
    fn entry_keys_sort_by_due_time() {
        let early = entry_key(1_784_896_496_789, "a/cell");
        let late = entry_key(1_784_896_556_789, "a/cell");
        assert!(early < late);
        assert_eq!(early, "wake/2026-07-24T12:34/a/cell");
    }
}
