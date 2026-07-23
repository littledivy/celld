//! Cell storage: SQLite backing for the Durable Object storage API.
//!
//! DO's `ctx.storage` is async in JS but synchronous underneath (local SQLite).
//! We expose synchronous Rust ops to V8 and wrap them in `async` in the JS
//! harness — same contract, no thread-hopping. Each cell is its OWN db file
//! (its own replicated, epoch-fenced bucket prefix), so the JS thread holds a
//! `scope -> Connection` map: `open` on activate, `close` on hibernate. The
//! `scope` column survives from the single-db era and still keys rows, but a
//! db now holds exactly one cell.
use rusqlite::Connection;
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static DBS: RefCell<HashMap<String, Connection>> =
        RefCell::new(HashMap::new());
}

fn schema(c: &Connection) -> anyhow::Result<()> {
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.execute(
        "CREATE TABLE IF NOT EXISTS kv \
         (scope TEXT, k TEXT, v TEXT, PRIMARY KEY(scope,k))", [])?;
    c.execute(
        "CREATE TABLE IF NOT EXISTS alarms \
         (scope TEXT PRIMARY KEY, at_ms INTEGER, retry INTEGER DEFAULT 0)", [])?;
    Ok(())
}

/// Open (or replace) the connection for `scope`'s db file.
pub fn open(scope: &str, path: &str) -> anyhow::Result<()> {
    let c = Connection::open(path)?;
    schema(&c)?;
    DBS.with(|d| d.borrow_mut().insert(scope.to_string(), c));
    Ok(())
}

/// Drop `scope`'s connection (hibernate) so litestream can release the file.
pub fn close(scope: &str) {
    DBS.with(|d| d.borrow_mut().remove(scope));
}

fn with<T>(scope: &str, f: impl FnOnce(&Connection) -> T) -> Option<T> {
    DBS.with(|d| d.borrow().get(scope).map(f))
}

pub fn get(scope: &str, key: &str) -> Option<String> {
    with(scope, |c| c.query_row(
        "SELECT v FROM kv WHERE scope=?1 AND k=?2",
        [scope, key], |r| r.get::<_, String>(0)).ok())?
}

pub fn put(scope: &str, key: &str, val: &str) {
    with(scope, |c| c.execute(
        "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3) \
         ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
        [scope, key, val]));
}

pub fn delete(scope: &str, key: &str) {
    with(scope, |c| c.execute(
        "DELETE FROM kv WHERE scope=?1 AND k=?2", [scope, key]));
}

pub fn set_alarm(scope: &str, at_ms: i64) {
    with(scope, |c| c.execute(
        "INSERT INTO alarms(scope,at_ms,retry) VALUES(?1,?2,0) \
         ON CONFLICT(scope) DO UPDATE SET at_ms=excluded.at_ms, retry=0",
        rusqlite::params![scope, at_ms]));
}

pub fn get_alarm(scope: &str) -> Option<i64> {
    with(scope, |c| c.query_row(
        "SELECT at_ms FROM alarms WHERE scope=?1", [scope],
        |r| r.get::<_, i64>(0)).ok())?
}

pub fn delete_alarm(scope: &str) {
    with(scope, |c| c.execute(
        "DELETE FROM alarms WHERE scope=?1", [scope]));
}

/// Retry count of `scope`'s alarm if it is due at/before `now_ms` (each cell
/// thread self-polls its own db between requests — no central scheduler).
pub fn due_alarm(scope: &str, now_ms: i64) -> Option<i64> {
    with(scope, |c| c.query_row(
        "SELECT retry FROM alarms WHERE scope=?1 AND at_ms<=?2",
        rusqlite::params![scope, now_ms], |r| r.get::<_, i64>(0)).ok()).flatten()
}

/// Delete the fired alarm unless the handler re-armed it to the future.
pub fn clear_alarm_if_due(scope: &str, fired_at_ms: i64) {
    with(scope, |c| c.execute(
        "DELETE FROM alarms WHERE scope=?1 AND at_ms<=?2",
        rusqlite::params![scope, fired_at_ms]));
}

/// Reschedule a failed alarm with exponential backoff (2s,4s,…), up to 6.
pub fn bump_alarm(scope: &str, now_ms: i64) {
    with(scope, |c| {
        let retry: i64 = c.query_row(
            "SELECT retry FROM alarms WHERE scope=?1", [scope],
            |r| r.get(0)).unwrap_or(0);
        if retry >= 6 {
            let _ = c.execute("DELETE FROM alarms WHERE scope=?1", [scope]);
        } else {
            let _ = c.execute(
                "UPDATE alarms SET at_ms=?2, retry=retry+1 WHERE scope=?1",
                rusqlite::params![scope, now_ms + 2000 * (1 << retry)]);
        }
    });
}
