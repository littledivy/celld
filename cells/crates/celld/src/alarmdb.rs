//! Scheduler-side view of the alarms table. The JS thread owns the primary
//! SQLite connection (thread-local); the alarm scheduler runs on a tokio thread
//! and needs its own connection to poll due alarms. SQLite WAL permits
//! concurrent readers + one writer, and alarm writes are low-frequency.
use rusqlite::Connection;
use std::sync::Mutex;

pub struct AlarmDb(Mutex<Connection>);

impl AlarmDb {
    pub fn open(path: &str) -> anyhow::Result<AlarmDb> {
        let c = Connection::open(path)?;
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.execute(
            "CREATE TABLE IF NOT EXISTS alarms (scope TEXT PRIMARY KEY, at_ms INTEGER, retry INTEGER DEFAULT 0)",
            [],
        )?;
        Ok(AlarmDb(Mutex::new(c)))
    }

    pub fn next_due(&self, now_ms: i64) -> Option<(String, i64)> {
        let c = self.0.lock().ok()?;
        c.query_row(
            "SELECT scope, retry FROM alarms WHERE at_ms<=?1 ORDER BY at_ms LIMIT 1",
            [now_ms],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        ).ok()
    }

    /// Delete the fired alarm ONLY if the handler did not re-arm it to the future
    /// (at_ms still <= the time we fired at).
    pub fn clear_if_due(&self, scope: &str, fired_at_ms: i64) {
        if let Ok(c) = self.0.lock() {
            let _ = c.execute("DELETE FROM alarms WHERE scope=?1 AND at_ms<=?2",
                rusqlite::params![scope, fired_at_ms]);
        }
    }

    /// Reschedule a failed alarm with exponential backoff (2s,4s,…), up to 6.
    pub fn bump(&self, scope: &str, now_ms: i64) {
        if let Ok(c) = self.0.lock() {
            let retry: i64 = c.query_row("SELECT retry FROM alarms WHERE scope=?1", [scope], |r| r.get(0)).unwrap_or(0);
            if retry >= 6 {
                let _ = c.execute("DELETE FROM alarms WHERE scope=?1", [scope]);
            } else {
                let backoff = 2000i64 * (1 << retry);
                let _ = c.execute("UPDATE alarms SET at_ms=?2, retry=retry+1 WHERE scope=?1",
                    rusqlite::params![scope, now_ms + backoff]);
            }
        }
    }
}
