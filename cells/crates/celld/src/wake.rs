//! Alarm wake for hibernated cells (wiki/alarms.md, on by default).
//!
//! Committed alarm state is mirrored into the bucket as
//! `wake/<YYYY-MM-DDTHH:MM>/<cell>` so a wake hint survives fence, crash,
//! and deploy; the sweep hibernates alarm-bearing cells behind a durable
//! entry, a per-node heap plus boot scan re-activates them, and a per-fleet
//! advisory waker revives orphans whose owner died.
//!
//! Invariants (simulation-backed, p0f 2026-07-24):
//! - arm durable ⟹ entry exists, within one sweep tick of the commit;
//! - only completed activation or a durable consume deletes an entry — a
//!   stale entry costs one spurious wake, a missing entry costs a lost wake;
//! - the flusher never touches the request path: it reads the lock-free
//!   `next_alarm_ms` mirror on the existing 5 s sweep tick.
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;
use std::collections::HashMap;
use std::sync::Mutex;
use tracing::{info, warn};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode { Off, Shadow, On }

/// CELLS_ALARM_WAKE: "on" (default) | "shadow" | "off".
/// On hibernates alarm-bearing cells behind durable wake entries and wakes
/// them when due; shadow writes entries but keeps the residency pin; off is
/// the pre-wake behavior (pin forever, no entries, no waker).
pub fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("CELLS_ALARM_WAKE").as_deref() {
        Ok("shadow") => Mode::Shadow,
        Ok("off") => Mode::Off,
        _ => Mode::On,
    })
}

pub fn enabled() -> bool { mode() != Mode::Off }

/// Stay-resident threshold: alarms due sooner than this keep their cell
/// resident (residency is cheaper than a wake cycle below the break-even —
/// wiki/alarms.md economics). Alarms further out hibernate behind an entry.
pub fn resident_ms() -> i64 {
    static MS: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *MS.get_or_init(|| {
        std::env::var("CELLS_ALARM_RESIDENT_MS").ok()
            .and_then(|v| v.parse().ok()).unwrap_or(3_600_000)
    })
}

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
    if minute.get(4..5)? != "-" || minute.get(10..11)? != "T" { return None; }
    let mins = days_from_civil(y, mo, d) * 1440 + h * 60 + mi;
    Some((mins * 60_000, cell.to_string()))
}

/// Scan the due wake buckets: used by the boot-time orphan scan and the
/// Phase 3 waker tick. Keys sort by due minute, so paging stops at the first
/// future bucket — the scan is O(due entries), never O(all entries).
/// Due entries as (cell, minute_ms). The minute is carried out so a reviving
/// node can adopt the entry it acted on: without it, a cell whose restored
/// truth has no alarm leaves the entry that woke it in the bucket forever.
pub async fn due_scan(c: &Client, bucket: &str, now_ms: i64) -> Vec<(String, i64)> {
    let mut due = Vec::new();
    let mut token: Option<String> = None;
    'pages: loop {
        let mut req = c.list_objects_v2().bucket(bucket).prefix("wake/");
        if let Some(t) = &token { req = req.continuation_token(t); }
        let page = match req.send().await {
            Ok(page) => page,
            Err(e) => { warn!(error = %e, "wake due scan list failed"); break; }
        };
        for object in page.contents() {
            let Some(key) = object.key() else { continue };
            if let Some((minute_ms, cell)) = parse_entry_key(key) {
                if minute_ms > now_ms { break 'pages; } // sorted: all later
                due.push((cell, minute_ms));
            }
        }
        match page.next_continuation_token() {
            Some(t) => token = Some(t.to_string()),
            None => break,
        }
    }
    due.sort();
    due.dedup_by(|a, b| a.0 == b.0);
    due
}

/// Advisory waker-role lease: one holder per fleet to avoid N nodes polling.
/// Correctness never depends on it — concurrent wakers race activation CAS
/// harmlessly — so every failure path just returns false and skips a tick.
pub async fn try_hold_waker(
    c: &Client,
    bucket: &str,
    node: &str,
    now_ms: i64,
    ttl_ms: i64,
) -> bool {
    const KEY: &str = "wake/waker.json";
    let body = |expires: i64| {
        ByteStream::from(
            format!("{{\"node\":{node:?},\"expires_ms\":{expires}}}").into_bytes(),
        )
    };
    let current = c.get_object().bucket(bucket).key(KEY).send().await;
    match current {
        Err(_) => {
            // absent (or unreadable): claim if absent
            c.put_object().bucket(bucket).key(KEY)
                .if_none_match("*")
                .body(body(now_ms + ttl_ms)).send().await.is_ok()
        }
        Ok(resp) => {
            let etag = resp.e_tag().unwrap_or_default().to_string();
            let bytes = match resp.body.collect().await {
                Ok(b) => b.into_bytes(),
                Err(_) => return false,
            };
            let text = String::from_utf8_lossy(&bytes);
            let held_by_us = text.contains(&format!("\"node\":{node:?}"));
            let expires = text.rsplit("\"expires_ms\":").next()
                .and_then(|t| t.trim_end_matches('}').trim().parse::<i64>().ok())
                .unwrap_or(0);
            if held_by_us || expires <= now_ms {
                c.put_object().bucket(bucket).key(KEY)
                    .if_match(etag)
                    .body(body(now_ms + ttl_ms)).send().await.is_ok()
            } else {
                false
            }
        }
    }
}

enum Op {
    Put { key: String, due_ms: i64 },
    Delete { key: String },
}

/// Mirrors each resident cell's committed next-alarm into the bucket. One
/// instance per node, driven from the eviction sweep tick.
/// What the bucket is believed to hold for one cell.
struct Entry {
    due_ms: i64,
    key: String,
    /// True once this process PUT the object and saw it succeed. An adopted
    /// entry is believed-present but unproven, so it may be deleted when the
    /// alarm is consumed but may never satisfy the fail-closed gate.
    verified: bool,
}

pub struct WakeFlusher {
    flushed: Mutex<HashMap<String, Entry>>,
    /// cells whose alarm pin was already shadow-logged this arming
    logged: Mutex<HashMap<String, i64>>,
}

impl WakeFlusher {
    pub fn new() -> Self {
        WakeFlusher { flushed: Mutex::new(HashMap::new()), logged: Mutex::new(HashMap::new()) }
    }

    /// Pure transition: what the bucket needs given the committed alarm state.
    /// The entry key, not the exact due time, is the identity of an entry —
    /// two alarms in the same minute share one.
    fn ops(&self, cell: &str, next_alarm_ms: i64) -> Vec<Op> {
        let flushed = self.flushed.lock().unwrap();
        let held = flushed.get(cell);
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
            // adopted but never proven: assert it, so the cell can hibernate
            Some(e) if !e.verified => vec![Op::Put { key: want, due_ms: next_alarm_ms }],
            Some(_) => vec![],
        }
    }

    /// Take responsibility for the entry that must exist for a restored
    /// alarm. Without this, a cell revived anywhere but the process that
    /// hibernated it has no record to delete from: its entry outlives the
    /// alarm, is re-LISTed by every waker tick, and revives the cell again on
    /// every lease lapse.
    pub fn adopt(&self, cell: &str, due_ms: i64) {
        if due_ms < 0 { return; }
        self.flushed.lock().unwrap()
            .entry(cell.to_string())
            .or_insert_with(|| Entry {
                due_ms,
                key: entry_key(due_ms, cell),
                verified: false,
            });
    }

    /// Is this cell's entry state already known to this process?
    pub fn tracks(&self, cell: &str) -> bool {
        self.flushed.lock().unwrap().contains_key(cell)
    }

    /// Reconcile one cell. Failed PUTs keep local state unchanged so the next
    /// tick retries (an entry may be late, never silently absent); failed
    /// deletes drop state anyway — a stale entry is one spurious wake.
    pub async fn reconcile(&self, c: &Client, bucket: &str, cell: &str, next_alarm_ms: i64) {
        for op in self.ops(cell, next_alarm_ms) {
            match op {
                Op::Put { key, due_ms } => {
                    let body = format!("{{\"cell\":{:?},\"due_ms\":{}}}", cell, due_ms);
                    match c.put_object().bucket(bucket).key(&key)
                        .body(ByteStream::from(body.into_bytes())).send().await {
                        Ok(_) => {
                            self.flushed.lock().unwrap().insert(
                                cell.to_string(),
                                Entry { due_ms, key, verified: true },
                            );
                        }
                        Err(e) => warn!(%cell, %key, error = %e, "wake entry put failed"),
                    }
                }
                Op::Delete { key } => {
                    if let Err(e) = c.delete_object().bucket(bucket).key(&key).send().await {
                        warn!(%cell, %key, error = %e, "wake entry delete failed");
                    }
                    self.flushed.lock().unwrap().remove(cell);
                }
            }
        }
    }

    /// Is this exact committed alarm durably covered by a bucket entry?
    /// The fail-closed gate: eviction of an alarm-bearing cell requires it.
    pub fn covered(&self, cell: &str, next_alarm_ms: i64) -> bool {
        self.flushed.lock().unwrap().get(cell)
            .is_some_and(|e| e.verified && e.key == entry_key(next_alarm_ms, cell))
    }

    /// Entries whose cells this node hibernated and whose due time has
    /// arrived — the tier-2 wake heap, derived from flusher state.
    pub fn due_cells(&self, now_ms: i64) -> Vec<String> {
        self.flushed.lock().unwrap().iter()
            .filter(|(_, e)| e.due_ms <= now_ms)
            .map(|(cell, _)| cell.clone())
            .collect()
    }

    /// A wake for `cell` resolved to a remote owner: its alarm is no longer
    /// this node's to track.
    pub fn forget(&self, cell: &str) {
        self.flushed.lock().unwrap().remove(cell);
        self.logged.lock().unwrap().remove(cell);
    }

    /// Shadow log, once per (cell, arming): the pin held a cell resident that
    /// hibernation would otherwise have taken.
    pub fn log_pinned(&self, cell: &str, next_alarm_ms: i64, idle_s: u64) {
        let mut logged = self.logged.lock().unwrap();
        if logged.get(cell) == Some(&next_alarm_ms) { return; }
        logged.insert(cell.to_string(), next_alarm_ms);
        let covered = self.covered(cell, next_alarm_ms);
        info!(%cell, next_alarm_ms, idle_s, covered,
            "alarm pin held cell resident (shadow: would hibernate)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn flusher_transitions() {
        let f = WakeFlusher::new();
        // nothing armed: no ops
        assert!(f.ops("c", -1).is_empty());
        // armed: put
        let ops = f.ops("c", 5_000);
        assert!(matches!(ops.as_slice(), [Op::Put { due_ms: 5_000, .. }]));
        f.flushed.lock().unwrap().insert("c".into(), Entry {
            due_ms: 5_000, key: entry_key(5_000, "c"), verified: true,
        });
        // unchanged: no ops
        assert!(f.ops("c", 5_000).is_empty());
        // re-armed: delete old, put new
        let ops = f.ops("c", 120_000);
        assert!(matches!(ops.as_slice(),
            [Op::Delete { .. }, Op::Put { due_ms: 120_000, .. }]));
        // consumed: delete
        let ops = f.ops("c", -1);
        assert!(matches!(ops.as_slice(), [Op::Delete { .. }]));
    }

    // A cell revived anywhere but the process that hibernated it (boot scan,
    // waker, or a request landing on another node) has an entry this flusher
    // never PUT. Before adoption, consuming that alarm produced no Delete and
    // the entry outlived it forever.
    #[test]
    fn adopted_entry_is_deleted_when_its_alarm_is_consumed() {
        let f = WakeFlusher::new();
        assert!(f.ops("c", -1).is_empty(), "no record, nothing to delete");
        f.adopt("c", 5_000);
        assert!(f.tracks("c"));
        assert!(matches!(f.ops("c", -1).as_slice(), [Op::Delete { .. }]));
    }

    #[test]
    fn adopted_entry_is_unproven_until_asserted() {
        let f = WakeFlusher::new();
        f.adopt("c", 5_000);
        // believed present, but this process never wrote it: the fail-closed
        // eviction gate must not accept it...
        assert!(!f.covered("c", 5_000));
        // ...and reconcile re-asserts the same key rather than idling, so the
        // cell can hibernate on a later tick.
        assert!(matches!(f.ops("c", 5_000).as_slice(), [Op::Put { .. }]));
        f.flushed.lock().unwrap().insert("c".into(), Entry {
            due_ms: 5_000, key: entry_key(5_000, "c"), verified: true,
        });
        assert!(f.covered("c", 5_000));
        assert!(f.ops("c", 5_000).is_empty());
    }

    #[test]
    fn alarms_in_one_minute_share_an_entry() {
        let f = WakeFlusher::new();
        f.adopt("c", 5_000);
        // re-armed 40s later, same minute bucket: one key covers both, so the
        // adopted entry is asserted rather than deleted and rewritten.
        // (`.all()` here would pass on an empty vec — bind the shape.)
        assert_eq!(entry_key(5_000, "c"), entry_key(45_000, "c"));
        assert!(matches!(f.ops("c", 45_000).as_slice(), [Op::Put { .. }]));
    }

    #[test]
    fn adopt_never_overwrites_a_proven_entry() {
        let f = WakeFlusher::new();
        f.flushed.lock().unwrap().insert("c".into(), Entry {
            due_ms: 5_000, key: entry_key(5_000, "c"), verified: true,
        });
        f.adopt("c", 999_000);
        assert!(f.covered("c", 5_000), "adoption must not unverify a real PUT");
    }
}
