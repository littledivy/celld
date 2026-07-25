//! Durable wake entries for alarm-bearing cells (wiki/alarms.md Phase 1).
//!
//! Write-side shadow only: committed alarm state is mirrored into the bucket
//! as `wake/<YYYY-MM-DDTHH:MM>/<cell>` so a wake hint survives fence, crash,
//! and deploy. Nothing reads the entries yet and the residency pin stays;
//! Phase 2 lifts the pin, Phase 3 adds the waker that LISTs due buckets.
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

/// CELLS_ALARM_WAKE: "" (off, default) | "shadow" | "on" (Phase 2).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        matches!(std::env::var("CELLS_ALARM_WAKE").as_deref(), Ok("shadow") | Ok("on"))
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

enum Op {
    Put { key: String, due_ms: i64 },
    Delete { key: String },
}

/// Mirrors each resident cell's committed next-alarm into the bucket. One
/// instance per node, driven from the eviction sweep tick.
pub struct WakeFlusher {
    /// cell -> (flushed due_ms, its key)
    flushed: Mutex<HashMap<String, (i64, String)>>,
    /// cells whose alarm pin was already shadow-logged this arming
    logged: Mutex<HashMap<String, i64>>,
}

impl WakeFlusher {
    pub fn new() -> Self {
        WakeFlusher { flushed: Mutex::new(HashMap::new()), logged: Mutex::new(HashMap::new()) }
    }

    /// Pure transition: what the bucket needs given the committed alarm state.
    fn ops(&self, cell: &str, next_alarm_ms: i64) -> Vec<Op> {
        let flushed = self.flushed.lock().unwrap();
        match (flushed.get(cell), next_alarm_ms) {
            (None, ms) if ms >= 0 => vec![Op::Put { key: entry_key(ms, cell), due_ms: ms }],
            (Some((old, old_key)), ms) if ms >= 0 && *old != ms => vec![
                Op::Delete { key: old_key.clone() },
                Op::Put { key: entry_key(ms, cell), due_ms: ms },
            ],
            (Some((_, old_key)), ms) if ms < 0 => vec![Op::Delete { key: old_key.clone() }],
            _ => vec![],
        }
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
                            self.flushed.lock().unwrap()
                                .insert(cell.to_string(), (due_ms, key));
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

    /// Shadow log, once per (cell, arming): the pin held a cell resident that
    /// hibernation would otherwise have taken.
    pub fn log_pinned(&self, cell: &str, next_alarm_ms: i64, idle_s: u64) {
        let mut logged = self.logged.lock().unwrap();
        if logged.get(cell) == Some(&next_alarm_ms) { return; }
        logged.insert(cell.to_string(), next_alarm_ms);
        let covered = self.flushed.lock().unwrap()
            .get(cell).map(|(ms, _)| *ms == next_alarm_ms).unwrap_or(false);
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
        f.flushed.lock().unwrap().insert("c".into(), (5_000, entry_key(5_000, "c")));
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
}
