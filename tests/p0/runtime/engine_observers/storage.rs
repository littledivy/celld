// Copyright 2026 Deno Land Inc. Apache-2.0 license.

pub fn sql_limit_for_test(scope: &str, category: i32) -> anyhow::Result<i32> {
    with(scope, |connection| {
        // SAFETY: a negative new value queries the live connection's current
        // limit without changing it.
        Ok(unsafe { rusqlite::ffi::sqlite3_limit(connection.handle(), category, -1) })
    })
    .unwrap_or_else(|| Err(anyhow::anyhow!("no db for {scope}")))
}

pub fn sql_statement_cache_stats(scope: &str) -> (usize, usize, usize) {
    sql_statement_caches(|caches| {
        caches.borrow().get(scope).map_or((0, 0, 0), |cache| {
            (
                cache.entries.len(),
                cache.total_size,
                cache
                    .entries
                    .values()
                    .filter(|entry| !entry.statement.is_null())
                    .count(),
            )
        })
    })
}

/// Retry count of `scope`'s alarm if it is due at/before `now_ms` (each cell
/// thread self-polls its own db between requests — no central scheduler).
pub fn due_alarm(scope: &str, now_ms: i64) -> Option<i64> {
    due_alarm_entry(scope, now_ms).map(|(_, retry)| retry)
}
