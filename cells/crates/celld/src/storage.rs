//! Cell storage: SQLite backing for the Durable Object storage API.
//!
//! DO's `ctx.storage` is async in JS but synchronous underneath (local SQLite).
//! We expose synchronous Rust ops to V8 and wrap them in `async` in the JS
//! harness — same contract, no thread-hopping. Rows are scoped by DO instance
//! key (`<class>:<id>`) within one table, since a single cell process may host
//! more than one object during this bring-up.
use rusqlite::Connection;
use std::cell::RefCell;

thread_local! {
    static DB: RefCell<Option<Connection>> = const { RefCell::new(None) };
}

pub fn open(path: &str) -> anyhow::Result<()> {
    let c = Connection::open(path)?;
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.execute(
        "CREATE TABLE IF NOT EXISTS kv (scope TEXT, k TEXT, v TEXT, PRIMARY KEY(scope,k))",
        [],
    )?;
    // one pending alarm per DO instance (scope); at_ms is the absolute wake time
    c.execute(
        "CREATE TABLE IF NOT EXISTS alarms (scope TEXT PRIMARY KEY, at_ms INTEGER, retry INTEGER DEFAULT 0)",
        [],
    )?;
    DB.with(|d| *d.borrow_mut() = Some(c));
    Ok(())
}

pub fn get(scope: &str, key: &str) -> Option<String> {
    DB.with(|d| {
        let d = d.borrow();
        let c = d.as_ref()?;
        c.query_row(
            "SELECT v FROM kv WHERE scope=?1 AND k=?2",
            [scope, key],
            |r| r.get::<_, String>(0),
        )
        .ok()
    })
}

pub fn put(scope: &str, key: &str, val: &str) {
    DB.with(|d| {
        if let Some(c) = d.borrow().as_ref() {
            let _ = c.execute(
                "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3)
                 ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
                [scope, key, val],
            );
        }
    });
}

pub fn delete(scope: &str, key: &str) {
    DB.with(|d| {
        if let Some(c) = d.borrow().as_ref() {
            let _ = c.execute("DELETE FROM kv WHERE scope=?1 AND k=?2", [scope, key]);
        }
    });
}

pub fn set_alarm(scope: &str, at_ms: i64) {
    DB.with(|d| {
        if let Some(c) = d.borrow().as_ref() {
            let _ = c.execute(
                "INSERT INTO alarms(scope,at_ms,retry) VALUES(?1,?2,0)
                 ON CONFLICT(scope) DO UPDATE SET at_ms=excluded.at_ms, retry=0",
                rusqlite::params![scope, at_ms],
            );
        }
    });
}

pub fn get_alarm(scope: &str) -> Option<i64> {
    DB.with(|d| {
        let d = d.borrow();
        let c = d.as_ref()?;
        c.query_row("SELECT at_ms FROM alarms WHERE scope=?1", [scope], |r| r.get::<_, i64>(0)).ok()
    })
}

pub fn delete_alarm(scope: &str) {
    DB.with(|d| {
        if let Some(c) = d.borrow().as_ref() {
            let _ = c.execute("DELETE FROM alarms WHERE scope=?1", [scope]);
        }
    });
}

/// The earliest alarm due at or before `now_ms`, with its current retry count.
pub fn next_due(now_ms: i64) -> Option<(String, i64)> {
    DB.with(|d| {
        let d = d.borrow();
        let c = d.as_ref()?;
        c.query_row(
            "SELECT scope, retry FROM alarms WHERE at_ms<=?1 ORDER BY at_ms LIMIT 1",
            [now_ms],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        ).ok()
    })
}

/// Reschedule a failed alarm for retry with exponential backoff (DO contract:
/// at-least-once, backoff from 2s, up to 6 retries).
pub fn bump_retry(scope: &str, now_ms: i64) -> bool {
    DB.with(|d| {
        let d = d.borrow();
        let Some(c) = d.as_ref() else { return false };
        let retry: i64 = c.query_row("SELECT retry FROM alarms WHERE scope=?1", [scope], |r| r.get(0)).unwrap_or(0);
        if retry >= 6 {
            let _ = c.execute("DELETE FROM alarms WHERE scope=?1", [scope]);
            return false; // exhausted
        }
        let backoff = 2000i64 * (1 << retry); // 2s, 4s, 8s, ...
        let _ = c.execute("UPDATE alarms SET at_ms=?2, retry=retry+1 WHERE scope=?1",
            rusqlite::params![scope, now_ms + backoff]);
        true
    })
}
