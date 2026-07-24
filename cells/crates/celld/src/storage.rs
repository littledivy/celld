//! Cell storage: SQLite backing for the Durable Object storage API.
//!
//! DO's `ctx.storage` is async in JS but synchronous underneath (local SQLite).
//! We expose synchronous Rust ops to V8 and wrap them in `async` in the JS
//! harness — same contract, no thread-hopping. Each cell is its OWN db file
//! (its own replicated, epoch-fenced bucket prefix), so the JS thread holds a
//! `scope -> Connection` map: `open` on activate, `close` on hibernate. The
//! `scope` column survives from the single-db era and still keys rows, but a
//! db now holds exactly one cell.
use rusqlite::{Connection, OptionalExtension};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

thread_local! {
    static DBS: RefCell<HashMap<String, Connection>> =
        RefCell::new(HashMap::new());
    static ACTIVE_ALARMS: RefCell<HashMap<String, ActiveAlarm>> =
        RefCell::new(HashMap::new());
}

#[derive(Clone, Copy)]
struct ActiveAlarm {
    fired_at_ms: i64,
    generation: Option<i64>,
}

fn schema(c: &Connection) -> anyhow::Result<()> {
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.execute(
        "CREATE TABLE IF NOT EXISTS kv \
         (scope TEXT, k TEXT, v TEXT, PRIMARY KEY(scope,k))",
        [],
    )?;
    c.execute(
        "CREATE TABLE IF NOT EXISTS alarms \
         (scope TEXT PRIMARY KEY, at_ms INTEGER, retry INTEGER DEFAULT 0, \
          counted_retry INTEGER NOT NULL DEFAULT 0, \
          generation INTEGER NOT NULL DEFAULT 0)",
        [],
    )?;
    c.execute(
        "CREATE TABLE IF NOT EXISTS cell_metadata \
         (scope TEXT PRIMARY KEY, actor_name TEXT)",
        [],
    )?;
    let alarm_columns = {
        let mut statement = c.prepare("PRAGMA table_info(alarms)")?;
        let columns = statement.query_map([], |row| row.get::<_, String>(1))?;
        columns.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if !alarm_columns.iter().any(|column| column == "generation") {
        c.execute(
            "ALTER TABLE alarms ADD COLUMN generation INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !alarm_columns
        .iter()
        .any(|column| column == "counted_retry")
    {
        c.execute(
            "ALTER TABLE alarms ADD COLUMN counted_retry INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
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
    ACTIVE_ALARMS.with(|alarms| alarms.borrow_mut().remove(scope));
}

fn with<T>(scope: &str, f: impl FnOnce(&Connection) -> T) -> Option<T> {
    DBS.with(|d| d.borrow().get(scope).map(f))
}

fn with_mut<T>(scope: &str, f: impl FnOnce(&mut Connection) -> T) -> Option<T> {
    DBS.with(|d| d.borrow_mut().get_mut(scope).map(f))
}

static NEXT_BATCH_SAVEPOINT: AtomicU64 = AtomicU64::new(1);

fn with_batch_savepoint<T>(
    connection: &Connection,
    callback: impl FnOnce(&Connection) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let sequence = NEXT_BATCH_SAVEPOINT.fetch_add(1, Ordering::Relaxed);
    let name = format!("cells_batch_{sequence}");
    connection.execute_batch(&format!("SAVEPOINT {name};"))?;
    match callback(connection) {
        Ok(value) => {
            connection.execute_batch(&format!("RELEASE {name};"))?;
            Ok(value)
        }
        Err(error) => {
            let _ = connection.execute_batch(&format!("ROLLBACK TO {name}; RELEASE {name};"));
            Err(error)
        }
    }
}

fn json_to_sql(v: &serde_json::Value) -> rusqlite::types::Value {
    use rusqlite::types::Value;
    match v {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Integer(*b as i64),
        serde_json::Value::Number(n) if n.is_i64() => Value::Integer(n.as_i64().unwrap()),
        serde_json::Value::Number(n) => Value::Real(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => Value::Text(s.clone()),
        serde_json::Value::Object(o) if o.contains_key("__celld_bytes") => {
            let bytes = o
                .get("__celld_bytes")
                .and_then(|v| v.as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|v| v.as_u64().map(|n| n as u8))
                        .collect()
                })
                .unwrap_or_default();
            Value::Blob(bytes)
        }
        _ => Value::Null,
    }
}

fn vref_to_json(v: rusqlite::types::ValueRef) -> serde_json::Value {
    use rusqlite::types::ValueRef;
    match v {
        ValueRef::Null => serde_json::Value::Null,
        ValueRef::Integer(i) => serde_json::json!(i),
        ValueRef::Real(f) => serde_json::json!(f),
        ValueRef::Text(t) => serde_json::Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => serde_json::json!({ "__celld_bytes": b }),
    }
}

pub enum StoredValue {
    LegacyJson(String),
    V8(Vec<u8>),
}

fn stored_value(value: rusqlite::types::ValueRef<'_>) -> StoredValue {
    match value {
        rusqlite::types::ValueRef::Blob(bytes) => StoredValue::V8(bytes.to_vec()),
        rusqlite::types::ValueRef::Text(bytes) => {
            StoredValue::LegacyJson(String::from_utf8_lossy(bytes).into_owned())
        }
        value => StoredValue::LegacyJson(vref_to_json(value).to_string()),
    }
}

/// Run SQL on the cell's own SQLite (the DO `ctx.storage.sql` API). Cloudflare
/// accepts schema batches in one `exec()` call, so execute multi-statement,
/// parameter-free input as a batch. Queries and parameterized statements still
/// use a prepared statement so their cursor rows are returned.
#[allow(clippy::type_complexity)]
pub fn sql_exec(
    scope: &str,
    query: &str,
    binds: &[serde_json::Value],
) -> Result<(Vec<String>, Vec<Vec<serde_json::Value>>, u64), String> {
    let run = with(scope, |c| {
        if binds.is_empty() && query.matches(';').count() > 1 {
            c.execute_batch(query).map_err(|e| e.to_string())?;
            return Ok((Vec::new(), Vec::new(), c.changes()));
        }
        let mut stmt = c.prepare(query).map_err(|e| e.to_string())?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let n = cols.len();
        let params = rusqlite::params_from_iter(binds.iter().map(json_to_sql));
        let mut rows = stmt.query(params).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let mut r = Vec::with_capacity(n);
            for i in 0..n {
                r.push(vref_to_json(row.get_ref(i).map_err(|e| e.to_string())?));
            }
            out.push(r);
        }
        Ok((cols, out, c.changes()))
    });
    run.unwrap_or_else(|| Err(format!("no db for {scope}")))
}

pub fn get(scope: &str, key: &str) -> Option<String> {
    with(scope, |c| {
        c.query_row(
            "SELECT v FROM kv WHERE scope=?1 AND k=?2",
            [scope, key],
            |r| r.get::<_, String>(0),
        )
        .ok()
    })?
}

pub fn get_stored(scope: &str, key: &str) -> anyhow::Result<Option<StoredValue>> {
    with(scope, |c| {
        c.query_row(
            "SELECT v FROM kv WHERE scope=?1 AND k=?2",
            [scope, key],
            |row| Ok(stored_value(row.get_ref(0)?)),
        )
        .optional()
        .map_err(Into::into)
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

/// Fetch multiple keys in storage order, omitting absent keys. Duplicate input
/// keys are coalesced, matching Durable Object storage's map-like result.
pub fn get_many(scope: &str, keys: &[String]) -> anyhow::Result<Vec<(String, String)>> {
    get_many_stored(scope, keys)?
        .into_iter()
        .map(|(key, value)| match value {
            StoredValue::LegacyJson(value) => Ok((key, value)),
            StoredValue::V8(_) => Err(anyhow::anyhow!(
                "structured-clone value cannot be read as legacy JSON",
            )),
        })
        .collect()
}

pub fn get_many_stored(
    scope: &str,
    keys: &[String],
) -> anyhow::Result<Vec<(String, StoredValue)>> {
    let mut keys = keys.to_vec();
    keys.sort();
    keys.dedup();
    with(scope, |c| {
        let mut statement = c.prepare("SELECT v FROM kv WHERE scope=?1 AND k=?2")?;
        let mut values = Vec::new();
        for key in keys {
            if let Some(value) = statement
                .query_row(rusqlite::params![scope, key], |row| {
                    Ok(stored_value(row.get_ref(0)?))
                })
                .optional()?
            {
                values.push((key, value));
            }
        }
        Ok(values)
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

pub fn put(scope: &str, key: &str, val: &str) {
    with(scope, |c| {
        c.execute(
            "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3) \
         ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
            [scope, key, val],
        )
    });
}

pub fn put_serialized(scope: &str, key: &str, value: &[u8]) -> anyhow::Result<()> {
    with(scope, |c| {
        c.execute(
            "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3) \
             ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
            rusqlite::params![scope, key, value],
        )
        .map(|_| ())
        .map_err(Into::into)
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

/// Atomically apply a multi-key put.
pub fn put_many(scope: &str, entries: &[(String, String)]) -> anyhow::Result<()> {
    with_mut(scope, |c| {
        if !c.is_autocommit() {
            return with_batch_savepoint(c, |c| {
                let mut statement = c.prepare(
                    "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3) \
                     ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
                )?;
                for (key, value) in entries {
                    statement.execute(rusqlite::params![scope, key, value])?;
                }
                Ok(())
            });
        }
        let transaction = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3) \
                 ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
            )?;
            for (key, value) in entries {
                statement.execute(rusqlite::params![scope, key, value])?;
            }
        }
        transaction.commit()?;
        Ok(())
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

pub fn put_many_serialized(
    scope: &str,
    entries: &[(String, Vec<u8>)],
) -> anyhow::Result<()> {
    with_mut(scope, |c| {
        let write = |c: &Connection| -> anyhow::Result<()> {
            let mut statement = c.prepare(
                "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3) \
                 ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
            )?;
            for (key, value) in entries {
                statement.execute(rusqlite::params![scope, key, value])?;
            }
            Ok(())
        };
        if !c.is_autocommit() {
            return with_batch_savepoint(c, write);
        }
        let transaction = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        write(&transaction)?;
        transaction.commit()?;
        Ok(())
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

pub fn delete(scope: &str, key: &str) -> bool {
    let deleted = with(scope, |c| {
        c.execute("DELETE FROM kv WHERE scope=?1 AND k=?2", [scope, key])
    })
    .and_then(Result::ok)
    .unwrap_or(0);
    deleted > 0
}

/// Atomically delete multiple keys and return the number that existed.
pub fn delete_many(scope: &str, keys: &[String]) -> anyhow::Result<usize> {
    with_mut(scope, |c| {
        if !c.is_autocommit() {
            return with_batch_savepoint(c, |c| {
                let mut statement = c.prepare("DELETE FROM kv WHERE scope=?1 AND k=?2")?;
                let mut deleted = 0;
                for key in keys {
                    deleted += statement.execute(rusqlite::params![scope, key])?;
                }
                Ok(deleted)
            });
        }
        let transaction = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut deleted = 0;
        {
            let mut statement = transaction.prepare("DELETE FROM kv WHERE scope=?1 AND k=?2")?;
            for key in keys {
                deleted += statement.execute(rusqlite::params![scope, key])?;
            }
        }
        transaction.commit()?;
        Ok(deleted)
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

/// List a half-open key range in bytewise SQLite text order.
pub fn list(
    scope: &str,
    begin: Option<&str>,
    end: Option<&str>,
    limit: Option<usize>,
    reverse: bool,
) -> anyhow::Result<Vec<(String, String)>> {
    list_with_options(scope, begin, end, None, None, limit, reverse)
}

/// List storage using the full Durable Object key-filter surface. Predicates
/// stay in SQLite so large objects are not materialized and filtered in V8.
pub fn list_with_options(
    scope: &str,
    begin: Option<&str>,
    end: Option<&str>,
    start_after: Option<&str>,
    prefix: Option<&str>,
    limit: Option<usize>,
    reverse: bool,
) -> anyhow::Result<Vec<(String, String)>> {
    list_stored_with_options(scope, begin, end, start_after, prefix, limit, reverse)?
        .into_iter()
        .map(|(key, value)| match value {
            StoredValue::LegacyJson(value) => Ok((key, value)),
            StoredValue::V8(_) => Err(anyhow::anyhow!(
                "structured-clone value cannot be read as legacy JSON",
            )),
        })
        .collect()
}

pub fn list_stored_with_options(
    scope: &str,
    begin: Option<&str>,
    end: Option<&str>,
    start_after: Option<&str>,
    prefix: Option<&str>,
    limit: Option<usize>,
    reverse: bool,
) -> anyhow::Result<Vec<(String, StoredValue)>> {
    with(scope, |c| {
        use rusqlite::types::Value;

        let order = if reverse { "DESC" } else { "ASC" };
        let mut query = String::from("SELECT k,v FROM kv WHERE scope=?");
        let mut parameters = vec![Value::Text(scope.to_string())];
        if let Some(begin) = begin {
            query.push_str(" AND k>=?");
            parameters.push(Value::Text(begin.to_string()));
        }
        if let Some(start_after) = start_after {
            query.push_str(" AND k>?");
            parameters.push(Value::Text(start_after.to_string()));
        }
        if let Some(end) = end {
            query.push_str(" AND k<?");
            parameters.push(Value::Text(end.to_string()));
        }
        if let Some(prefix) = prefix {
            query.push_str(" AND k>=?");
            parameters.push(Value::Text(prefix.to_string()));
            if let Some(upper_bound) = prefix_upper_bound(prefix) {
                query.push_str(" AND k<?");
                parameters.push(Value::Text(upper_bound));
            }
        }
        query.push_str(&format!(" ORDER BY k {order} LIMIT ?"));
        parameters.push(Value::Integer(
            limit.unwrap_or(usize::MAX).min(i64::MAX as usize) as i64,
        ));
        let mut statement = c.prepare(&query)?;
        let rows = statement.query_map(rusqlite::params_from_iter(parameters), |row| {
            Ok((row.get(0)?, stored_value(row.get_ref(1)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

/// Smallest string strictly above every string beginning with `prefix` under
/// SQLite's default binary UTF-8 collation.
fn prefix_upper_bound(prefix: &str) -> Option<String> {
    let mut characters = prefix.chars().collect::<Vec<_>>();
    for index in (0..characters.len()).rev() {
        let mut next = characters[index] as u32 + 1;
        while next <= char::MAX as u32 {
            if let Some(character) = char::from_u32(next) {
                characters.truncate(index);
                characters.push(character);
                return Some(characters.into_iter().collect());
            }
            next += 1;
        }
    }
    None
}

/// A local SQLite transaction implementing the portable portion of Workerd's
/// ActorCache transaction contract.
pub struct KvTransaction<'connection> {
    scope: String,
    transaction: rusqlite::Transaction<'connection>,
}

impl KvTransaction<'_> {
    pub fn get(&self, key: &str) -> anyhow::Result<Option<String>> {
        match self.transaction.query_row(
            "SELECT v FROM kv WHERE scope=?1 AND k=?2",
            rusqlite::params![self.scope, key],
            |row| row.get(0),
        ) {
            Ok(value) => Ok(Some(value)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn get_many(&self, keys: &[String]) -> anyhow::Result<Vec<(String, String)>> {
        let mut keys = keys.to_vec();
        keys.sort();
        keys.dedup();
        let mut statement = self
            .transaction
            .prepare("SELECT v FROM kv WHERE scope=?1 AND k=?2")?;
        let mut values = Vec::new();
        for key in keys {
            if let Some(value) = statement
                .query_row(rusqlite::params![self.scope, key], |row| {
                    row.get::<_, String>(0)
                })
                .optional()?
            {
                values.push((key, value));
            }
        }
        Ok(values)
    }

    pub fn put(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.transaction.execute(
            "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3) \
             ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
            rusqlite::params![self.scope, key, value],
        )?;
        Ok(())
    }

    pub fn put_many(&self, entries: &[(String, String)]) -> anyhow::Result<()> {
        let mut statement = self.transaction.prepare(
            "INSERT INTO kv(scope,k,v) VALUES(?1,?2,?3) \
             ON CONFLICT(scope,k) DO UPDATE SET v=excluded.v",
        )?;
        for (key, value) in entries {
            statement.execute(rusqlite::params![self.scope, key, value])?;
        }
        Ok(())
    }

    pub fn delete_many(&self, keys: &[String]) -> anyhow::Result<usize> {
        let mut statement = self
            .transaction
            .prepare("DELETE FROM kv WHERE scope=?1 AND k=?2")?;
        let mut deleted = 0;
        for key in keys {
            deleted += statement.execute(rusqlite::params![self.scope, key])?;
        }
        Ok(deleted)
    }

    pub fn get_alarm(&self) -> anyhow::Result<Option<i64>> {
        Ok(self
            .transaction
            .query_row(
                "SELECT at_ms FROM alarms WHERE scope=?1",
                [self.scope.as_str()],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_alarm(&self, at_ms: i64) -> anyhow::Result<()> {
        self.transaction.execute(
            "INSERT INTO alarms(scope,at_ms,retry,counted_retry,generation) \
             VALUES(?1,?2,0,0,random()) \
             ON CONFLICT(scope) DO UPDATE SET \
               at_ms=excluded.at_ms, retry=0, counted_retry=0, generation=random()",
            rusqlite::params![self.scope, at_ms],
        )?;
        Ok(())
    }

    pub fn delete_alarm(&self) -> anyhow::Result<()> {
        self.transaction
            .execute("DELETE FROM alarms WHERE scope=?1", [self.scope.as_str()])?;
        Ok(())
    }

    pub fn list(
        &self,
        begin: Option<&str>,
        end: Option<&str>,
        limit: Option<usize>,
        reverse: bool,
    ) -> anyhow::Result<Vec<(String, String)>> {
        let order = if reverse { "DESC" } else { "ASC" };
        let query = format!(
            "SELECT k,v FROM kv \
             WHERE scope=?1 AND (?2 IS NULL OR k>=?2) AND (?3 IS NULL OR k<?3) \
             ORDER BY k {order} LIMIT ?4",
        );
        let mut statement = self.transaction.prepare(&query)?;
        let rows = statement.query_map(
            rusqlite::params![
                self.scope,
                begin,
                end,
                limit.unwrap_or(usize::MAX).min(i64::MAX as usize) as i64,
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

/// Run a KV transaction and commit only if the callback succeeds.
pub fn transaction<T>(
    scope: &str,
    callback: impl FnOnce(&KvTransaction<'_>) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    with_mut(scope, |connection| {
        let transaction =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let transaction = KvTransaction {
            scope: scope.to_string(),
            transaction,
        };
        let value = callback(&transaction)?;
        transaction.transaction.commit()?;
        Ok(value)
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

/// Persist the optional human-readable name associated with an idFromName()
/// actor. This is runtime identity metadata, not user storage, so deleteAll()
/// must not remove it.
pub fn set_actor_name(scope: &str, name: &str) -> anyhow::Result<()> {
    with(scope, |connection| -> anyhow::Result<()> {
        connection.execute(
            "INSERT INTO cell_metadata(scope, actor_name) VALUES(?1, ?2) \
             ON CONFLICT(scope) DO NOTHING",
            rusqlite::params![scope, name],
        )?;
        let stored: Option<String> = connection
            .query_row(
                "SELECT actor_name FROM cell_metadata WHERE scope=?1",
                [scope],
                |row| row.get(0),
            )
            .optional()?;
        if stored.as_deref() != Some(name) {
            anyhow::bail!("actor name conflicts with persisted identity for {scope}");
        }
        Ok(())
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

pub fn get_actor_name(scope: &str) -> anyhow::Result<Option<String>> {
    with(scope, |connection| {
        connection
            .query_row(
                "SELECT actor_name FROM cell_metadata WHERE scope=?1",
                [scope],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

/// Delete all user storage, optionally deleting the alarm. Workerd's
/// ActorCache exposes this distinction internally; compatibility flags decide
/// which form the public JS deleteAll() operation selects.
pub fn delete_all_with_alarm(scope: &str, delete_alarm: bool) -> anyhow::Result<()> {
    with(scope, |c| -> anyhow::Result<()> {
        let mut statement = c.prepare(
            "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        )?;
        let tables = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        c.execute_batch("PRAGMA foreign_keys=OFF; BEGIN IMMEDIATE;")?;
        let result = (|| -> anyhow::Result<()> {
            for table in tables {
                if table == "cell_metadata" || (!delete_alarm && table == "alarms") {
                    continue;
                }
                let quoted = table.replace('"', "\"\"");
                c.execute_batch(&format!("DROP TABLE IF EXISTS \"{quoted}\";"))?;
            }
            c.execute_batch("COMMIT;")?;
            schema(c)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = c.execute_batch("ROLLBACK;");
        }
        let _ = c.execute_batch("PRAGMA foreign_keys=ON;");
        result
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

pub fn set_alarm(scope: &str, at_ms: i64) {
    with(scope, |c| {
        c.execute(
            "INSERT INTO alarms(scope,at_ms,retry,counted_retry,generation) \
             VALUES(?1,?2,0,0,random()) \
             ON CONFLICT(scope) DO UPDATE SET \
               at_ms=excluded.at_ms, retry=0, counted_retry=0, generation=random()",
            rusqlite::params![scope, at_ms],
        )
    });
}

pub fn get_alarm(scope: &str) -> Option<i64> {
    let alarm = alarm_state(scope);
    let hidden_during_handler = ACTIVE_ALARMS.with(|alarms| {
        alarms
            .borrow()
            .get(scope)
            .is_some_and(|active| active.generation == alarm.map(|(_, generation)| generation))
    });
    if hidden_during_handler {
        None
    } else {
        alarm.map(|(at_ms, _)| at_ms)
    }
}

pub fn delete_alarm(scope: &str) {
    with(scope, |c| {
        c.execute("DELETE FROM alarms WHERE scope=?1", [scope])
    });
}

/// Retry count of `scope`'s alarm if it is due at/before `now_ms` (each cell
/// thread self-polls its own db between requests — no central scheduler).
pub fn due_alarm(scope: &str, now_ms: i64) -> Option<i64> {
    due_alarm_entry(scope, now_ms).map(|(_, retry)| retry)
}

/// Scheduled time and retry count for an alarm due at/before `now_ms`.
pub fn due_alarm_entry(scope: &str, now_ms: i64) -> Option<(i64, i64)> {
    with(scope, |c| {
        c.query_row(
            "SELECT at_ms,retry FROM alarms WHERE scope=?1 AND at_ms<=?2",
            rusqlite::params![scope, now_ms],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok()
    })
    .flatten()
}

fn alarm_state(scope: &str) -> Option<(i64, i64)> {
    with(scope, |connection| {
        connection
            .query_row(
                "SELECT at_ms,generation FROM alarms WHERE scope=?1",
                [scope],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok()
    })?
}

/// Enter an alarm handler. Until the handler changes the alarm, `getAlarm()`
/// observes null as required by the Durable Object contract.
pub fn begin_alarm_handler(scope: &str, fired_at_ms: i64) {
    let generation = alarm_state(scope).map(|(_, generation)| generation);
    ACTIVE_ALARMS.with(|alarms| {
        alarms.borrow_mut().insert(
            scope.to_string(),
            ActiveAlarm {
                fired_at_ms,
                generation,
            },
        );
    });
}

/// Finish an alarm handler. A successful handler consumes its original alarm;
/// a failed handler reschedules it. Any alarm explicitly changed by the
/// handler wins over automatic cleanup or retry.
pub fn finish_alarm_handler(scope: &str, succeeded: bool, now_ms: i64) {
    finish_alarm_handler_with_retry_policy(scope, succeeded, now_ms, true);
}

pub fn finish_alarm_handler_with_retry_policy(
    scope: &str,
    succeeded: bool,
    now_ms: i64,
    retry_counts_against_limit: bool,
) {
    let active = ACTIVE_ALARMS.with(|alarms| alarms.borrow_mut().remove(scope));
    let Some(active) = active else {
        return;
    };
    let current_generation = alarm_state(scope).map(|(_, generation)| generation);
    if active.generation != current_generation {
        return;
    }
    if succeeded {
        with(scope, |connection| {
            connection.execute(
                "DELETE FROM alarms WHERE scope=?1 AND at_ms=?2",
                rusqlite::params![scope, active.fired_at_ms],
            )
        });
    } else {
        bump_alarm_with_policy(scope, now_ms, retry_counts_against_limit);
    }
}

/// Delete the fired alarm unless the handler re-armed it to the future.
pub fn clear_alarm_if_due(scope: &str, fired_at_ms: i64) {
    with(scope, |c| {
        c.execute(
            "DELETE FROM alarms WHERE scope=?1 AND at_ms<=?2",
            rusqlite::params![scope, fired_at_ms],
        )
    });
}

pub fn bump_alarm_with_policy(scope: &str, now_ms: i64, counts_against_limit: bool) {
    with(scope, |c| {
        let (retry, counted_retry): (i64, i64) = c
            .query_row(
                "SELECT retry,counted_retry FROM alarms WHERE scope=?1",
                [scope],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap_or((0, 0));
        if counts_against_limit && counted_retry >= 6 {
            let _ = c.execute("DELETE FROM alarms WHERE scope=?1", [scope]);
        } else {
            let backoff_shift = retry.clamp(0, 6) as u32;
            let _ = c.execute(
                "UPDATE alarms SET at_ms=?2, retry=retry+1, \
                   counted_retry=counted_retry+?3 WHERE scope=?1",
                rusqlite::params![
                    scope,
                    now_ms.saturating_add(2000 * (1_i64 << backoff_shift)),
                    i64::from(counts_against_limit),
                ],
            );
        }
    });
}

#[cfg(test)]
#[path = "../../../workerd-tests/cpp-ports/actor_cache.rs"]
mod workerd_actor_cache_tests;

#[cfg(test)]
#[path = "../../../workerd-tests/cpp-ports/actor_sqlite.rs"]
mod workerd_actor_sqlite_tests;
