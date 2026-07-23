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
