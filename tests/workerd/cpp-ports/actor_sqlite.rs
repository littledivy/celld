// SPDX-License-Identifier: Apache-2.0
//
// Derived from Cloudflare Workerd:
//   src/workerd/io/actor-sqlite-test.c++
//   commit 191a27f941300dd8956f2afeb66c10a651108c0b
//
// Cells-specific translation. See actor-sqlite-cases.md.

use super::{
    begin_alarm_handler, close, delete_alarm, due_alarm, due_alarm_entry, finish_alarm_handler,
    finish_alarm_handler_with_retry_policy, get, get_alarm, get_many, open, put, put_many,
    set_alarm, transaction,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);

struct TestDatabase {
    scope: String,
    path: PathBuf,
}

impl TestDatabase {
    fn new() -> Self {
        // A cell.s storage belongs to the isolate that hosts it. A test has
        // no isolate, so the thread stands in for one.
        crate::storage::install_for_test();
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("WorkerdActorSqlite:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-workerd-actor-sqlite-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        open(&scope, path.to_str().expect("temporary path is UTF-8")).expect("open test database");
        Self { scope, path }
    }

    fn scope(&self) -> &str {
        &self.scope
    }

    /// Run SQL the way the engine does, outside the application authorizer.
    ///
    /// `_cf_KV` is reserved against application SQL (denoland/celld#122), and
    /// these ports install a trigger on it to force a mid-batch write failure.
    /// workerd's originals reach the table through the raw SQLite handle for
    /// the same reason, so a second connection to the same file is the
    /// faithful port — not a hole in the reservation, which is exactly what
    /// `workerd_sql_authorizer_protects_transaction_and_process_boundaries`
    /// exists to pin.
    fn exec_as_engine(&self, sql: &str) {
        let connection = rusqlite::Connection::open(&self.path).expect("open engine connection");
        connection.execute_batch(sql).expect("engine SQL");
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        close(&self.scope);
        let _ = std::fs::remove_file(&self.path);
        let path = self.path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }
}

fn strings(values: &[(&str, &str)]) -> Vec<(String, String)> {
    values
        .iter()
        .map(|(key, value)| ((*key).into(), (*value).into()))
        .collect()
}

fn keys(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}

#[test]
fn initial_alarm_value_is_unset() {
    let database = TestDatabase::new();
    assert_eq!(get_alarm(database.scope()), None);
}

#[test]
fn can_set_and_get_alarm() {
    let database = TestDatabase::new();
    set_alarm(database.scope(), 1).unwrap();
    assert_eq!(get_alarm(database.scope()), Some(1));
}

#[test]
fn put_multiple_is_atomic() {
    let database = TestDatabase::new();
    let scope = database.scope();

    put_many(
        scope,
        &strings(&[("foo", "bar"), ("foo2", "bar2"), ("foo3", "bar3")]),
    )
    .unwrap();

    assert_eq!(
        get_many(scope, &keys(&["foo", "foo2", "foo3"])).unwrap(),
        strings(&[("foo", "bar"), ("foo2", "bar2"), ("foo3", "bar3")]),
    );
}

#[test]
fn put_multiple_rolls_back_on_error() {
    let database = TestDatabase::new();
    let scope = database.scope();
    database.exec_as_engine(
        "CREATE TRIGGER reject_bad_actor_sqlite_key \
         BEFORE INSERT ON _cf_KV WHEN NEW.k='bad' \
         BEGIN SELECT RAISE(ABORT, 'rejected test key'); END;",
    );

    let result = put_many(
        scope,
        &strings(&[
            ("foo", "bar"),
            ("foo2", "bar2"),
            ("bad", "must fail"),
            ("foo3", "bar3"),
        ]),
    );

    assert!(result.is_err());
    assert!(
        get_many(scope, &keys(&["foo", "foo2", "foo3"]))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn alarm_write_is_transactional_with_storage_ops() {
    let database = TestDatabase::new();
    let scope = database.scope();

    transaction(scope, |transaction| {
        transaction.set_alarm(1)?;
        transaction.put("foo", "bar")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(get_alarm(scope), Some(1));
    assert_eq!(get(scope, "foo").as_deref(), Some("bar"));

    database.exec_as_engine(
        "CREATE TRIGGER reject_bad_actor_sqlite_transaction \
         BEFORE INSERT ON _cf_KV WHEN NEW.k='bad' \
         BEGIN SELECT RAISE(ABORT, 'rejected test key'); END;",
    );
    let result: anyhow::Result<()> = transaction(scope, |transaction| {
        transaction.set_alarm(2)?;
        transaction.put("good", "must roll back")?;
        transaction.put("bad", "must fail")?;
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(get_alarm(scope), Some(1));
    assert_eq!(get(scope, "good"), None);
}

#[test]
fn storage_op_without_alarm_change_leaves_alarm_unset() {
    let database = TestDatabase::new();
    put(database.scope(), "foo", "bar");
    assert_eq!(get(database.scope(), "foo").as_deref(), Some("bar"));
    assert_eq!(get_alarm(database.scope()), None);
}

#[test]
fn can_clear_alarm() {
    let database = TestDatabase::new();
    set_alarm(database.scope(), 1).unwrap();
    delete_alarm(database.scope()).unwrap();
    assert_eq!(get_alarm(database.scope()), None);
}

#[test]
fn can_set_alarm_twice_and_repeat_the_same_value() {
    let database = TestDatabase::new();
    let scope = database.scope();

    set_alarm(scope, 1).unwrap();
    set_alarm(scope, 2).unwrap();
    assert_eq!(get_alarm(scope), Some(2));

    set_alarm(scope, 2).unwrap();
    assert_eq!(get_alarm(scope), Some(2));
}

#[test]
fn overdue_alarm_is_due_immediately() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 2).unwrap();

    assert_eq!(due_alarm(scope, 1), None);
    assert_eq!(due_alarm(scope, 5), Some(0));
}

#[test]
fn successful_handler_cleanup_clears_due_alarm() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();

    begin_alarm_handler(scope, 1);
    finish_alarm_handler(scope, true, 1);

    assert_eq!(get_alarm(scope), None);
}

#[test]
fn handler_cleanup_preserves_rearmed_alarm() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();
    begin_alarm_handler(scope, 1);
    set_alarm(scope, 2).unwrap();

    finish_alarm_handler(scope, true, 1);

    assert_eq!(get_alarm(scope), Some(2));
}

#[test]
fn failed_handler_preserves_alarm_for_retry() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();

    begin_alarm_handler(scope, 1);
    finish_alarm_handler(scope, false, 10);

    assert_eq!(get_alarm(scope), Some(2_010));
    assert_eq!(due_alarm(scope, 2_009), None);
    assert_eq!(due_alarm(scope, 2_010), Some(1));
}

#[test]
fn counted_failures_abandon_original_alarm_after_retry_limit() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();

    for expected_retry in 0..=6 {
        let (scheduled_at, retry) =
            due_alarm_entry(scope, i64::MAX).expect("alarm remains scheduled");
        assert_eq!(retry, expected_retry);
        begin_alarm_handler(scope, scheduled_at);
        finish_alarm_handler(scope, false, scheduled_at);
    }

    assert_eq!(get_alarm(scope), None);
}

#[test]
fn abandoning_absent_alarm_is_a_no_op() {
    let database = TestDatabase::new();
    let scope = database.scope();

    begin_alarm_handler(scope, 1);
    finish_alarm_handler(scope, false, 1);

    assert_eq!(get_alarm(scope), None);
}

#[test]
fn uncounted_failures_do_not_abandon_alarm() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();

    for _ in 0..100 {
        let (scheduled_at, _) =
            due_alarm_entry(scope, i64::MAX).expect("uncounted failure preserves alarm");
        begin_alarm_handler(scope, scheduled_at);
        finish_alarm_handler_with_retry_policy(scope, false, scheduled_at, false);
    }

    assert!(get_alarm(scope).is_some());
}

#[test]
fn get_alarm_returns_null_during_handler() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();

    begin_alarm_handler(scope, 1);
    assert_eq!(get_alarm(scope), None);
    finish_alarm_handler(scope, true, 1);

    assert_eq!(get_alarm(scope), None);
}

#[test]
fn alarm_changed_by_handler_wins_over_cleanup() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();

    begin_alarm_handler(scope, 1);
    assert_eq!(get_alarm(scope), None);
    set_alarm(scope, 2).unwrap();
    assert_eq!(get_alarm(scope), Some(2));
    finish_alarm_handler(scope, true, 1);

    assert_eq!(get_alarm(scope), Some(2));
}

#[test]
fn alarm_changed_by_failing_handler_wins_over_retry() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();

    begin_alarm_handler(scope, 1);
    set_alarm(scope, 2).unwrap();
    finish_alarm_handler(scope, false, 10);

    assert_eq!(get_alarm(scope), Some(2));
    assert_eq!(due_alarm(scope, 2), Some(0));
}

#[test]
fn rolled_back_alarm_change_does_not_cancel_handler_cleanup() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();
    begin_alarm_handler(scope, 1);

    let result: anyhow::Result<()> = transaction(scope, |transaction| {
        transaction.set_alarm(2)?;
        anyhow::bail!("roll back alarm change")
    });
    assert!(result.is_err());
    assert_eq!(get_alarm(scope), None);

    finish_alarm_handler(scope, true, 1);
    assert_eq!(get_alarm(scope), None);
}


