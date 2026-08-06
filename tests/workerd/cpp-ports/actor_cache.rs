// SPDX-License-Identifier: Apache-2.0
//
// Derived from Cloudflare Workerd:
//   src/workerd/io/actor-cache-test.c++
//   commit 191a27f941300dd8956f2afeb66c10a651108c0b
//
// Cells-specific translation. Workerd's ActorCache fronts a remote storage
// RPC service; Cells uses local SQLite. These tests translate the portable
// storage semantics and intentionally do not emulate Workerd's cache/RPC
// observability. See actor-cache-cases.md.

use super::{
    clear_alarm_if_due, close, delete_alarm, delete_all_with_alarm, delete_many, due_alarm, get,
    get_alarm, get_many, list, open, put, put_many, set_alarm, set_query_only_for_test,
    transaction,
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
        let scope = format!("WorkerdActorCache:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-workerd-actor-cache-{}-{sequence}.sqlite",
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

    fn reopen(&self) {
        close(&self.scope);
        open(
            &self.scope,
            self.path.to_str().expect("temporary path is UTF-8"),
        )
        .expect("reopen test database");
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
fn actor_cache_single_key_basics() {
    let database = TestDatabase::new();
    let scope = database.scope();

    assert_eq!(get(scope, "foo"), None);
    put(scope, "foo", "bar");
    assert_eq!(get(scope, "foo").as_deref(), Some("bar"));

    put(scope, "foo", "baz");
    assert_eq!(get(scope, "foo").as_deref(), Some("baz"));

    assert_eq!(delete_many(scope, &keys(&["foo"])).unwrap(), 1);
    assert_eq!(get(scope, "foo"), None);
    assert_eq!(delete_many(scope, &keys(&["foo"])).unwrap(), 0);
}

#[test]
fn actor_cache_multi_key_basics() {
    let database = TestDatabase::new();
    let scope = database.scope();

    put_many(scope, &strings(&[("foo", "123"), ("bar", "456")])).unwrap();
    assert_eq!(
        get_many(scope, &keys(&["foo", "bar", "baz", "qux"])).unwrap(),
        strings(&[("bar", "456"), ("foo", "123")]),
    );

    put_many(scope, &strings(&[("foo", "321"), ("bar", "654")])).unwrap();
    assert_eq!(
        get_many(scope, &keys(&["foo", "bar"])).unwrap(),
        strings(&[("bar", "654"), ("foo", "321")]),
    );

    assert_eq!(
        delete_many(scope, &keys(&["foo", "bar", "baz", "qux"])).unwrap(),
        2,
    );
    assert!(get_many(scope, &keys(&["foo", "bar"])).unwrap().is_empty());
}

#[test]
fn actor_cache_more_puts() {
    let database = TestDatabase::new();
    let scope = database.scope();

    put(scope, "foo", "bar");
    put(scope, "foo", "bar");
    assert_eq!(get(scope, "foo").as_deref(), Some("bar"));

    put(scope, "foo", "baz");
    assert_eq!(get(scope, "foo").as_deref(), Some("baz"));
}

#[test]
fn actor_cache_more_deletes() {
    let database = TestDatabase::new();
    let scope = database.scope();

    put(scope, "foo", "bar");
    assert_eq!(delete_many(scope, &keys(&["foo"])).unwrap(), 1);
    assert_eq!(delete_many(scope, &keys(&["foo", "bar"])).unwrap(), 0);

    put(scope, "foo", "baz");
    assert_eq!(delete_many(scope, &keys(&["foo"])).unwrap(), 1);
    assert_eq!(get(scope, "foo"), None);
}

#[test]
fn actor_cache_more_multi_puts() {
    let database = TestDatabase::new();
    let scope = database.scope();

    put_many(
        scope,
        &strings(&[
            ("foo", "123"),
            ("bar", "456"),
            ("foo", "321"),
            ("baz", "654"),
            ("corge", "987"),
        ]),
    )
    .unwrap();

    assert_eq!(
        get_many(
            scope,
            &keys(&["foo", "bar", "baz", "qux", "corge", "grault"]),
        )
        .unwrap(),
        strings(&[
            ("bar", "456"),
            ("baz", "654"),
            ("corge", "987"),
            ("foo", "321"),
        ]),
    );
}

#[test]
fn actor_cache_more_multi_deletes() {
    let database = TestDatabase::new();
    let scope = database.scope();

    put_many(
        scope,
        &strings(&[
            ("foo", "123"),
            ("bar", "456"),
            ("corge", "987"),
            ("garply", "abcd"),
        ]),
    )
    .unwrap();
    assert_eq!(
        delete_many(scope, &keys(&["bar", "qux", "corge", "grault"])).unwrap(),
        2,
    );
    assert_eq!(
        get_many(
            scope,
            &keys(&["foo", "bar", "corge", "garply", "grault", "qux"]),
        )
        .unwrap(),
        strings(&[("foo", "123"), ("garply", "abcd")]),
    );
}

#[test]
fn actor_cache_multi_put_is_atomic_on_storage_error() {
    let database = TestDatabase::new();
    let scope = database.scope();

    database.exec_as_engine(
        "CREATE TRIGGER reject_bad_actor_cache_key \
         BEFORE INSERT ON _cf_KV WHEN NEW.k='bad' \
         BEGIN SELECT RAISE(ABORT, 'rejected test key'); END;",
    );

    let result = put_many(
        scope,
        &strings(&[("before-error", "must roll back"), ("bad", "rejected")]),
    );
    assert!(result.is_err());
    assert_eq!(get(scope, "before-error"), None);
}

#[test]
fn actor_cache_delete_all_preserves_or_deletes_alarm_as_requested() {
    let database = TestDatabase::new();
    let scope = database.scope();

    put_many(scope, &strings(&[("foo", "123"), ("bar", "456")])).unwrap();
    set_alarm(scope, 12_345).unwrap();
    delete_all_with_alarm(scope, false).unwrap();

    assert!(get_many(scope, &keys(&["foo", "bar"])).unwrap().is_empty());
    assert_eq!(get_alarm(scope), Some(12_345));

    put(scope, "after", "789");
    delete_all_with_alarm(scope, true).unwrap();
    assert_eq!(get(scope, "after"), None);
    assert_eq!(get_alarm(scope), None);
}

fn populate_list_database(scope: &str) {
    put_many(
        scope,
        &strings(&[
            ("bar", "456"),
            ("baz", "789"),
            ("foo", "123"),
            ("garply", "54321"),
            ("qux", "555"),
        ]),
    )
    .unwrap();
}

#[test]
fn actor_cache_list() {
    let database = TestDatabase::new();
    let scope = database.scope();
    populate_list_database(scope);

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, false).unwrap(),
        strings(&[
            ("bar", "456"),
            ("baz", "789"),
            ("foo", "123"),
            ("garply", "54321"),
        ]),
    );
    assert!(list(scope, Some("bar"), Some("qux"), Some(0), false)
        .unwrap()
        .is_empty());
    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(2), false).unwrap(),
        strings(&[("bar", "456"), ("baz", "789")]),
    );
    assert_eq!(get(scope, "qux").as_deref(), Some("555"));
}

#[test]
fn actor_cache_list_all() {
    let database = TestDatabase::new();
    let scope = database.scope();
    populate_list_database(scope);

    assert_eq!(
        list(scope, None, None, None, false).unwrap(),
        strings(&[
            ("bar", "456"),
            ("baz", "789"),
            ("foo", "123"),
            ("garply", "54321"),
            ("qux", "555"),
        ]),
    );
    assert_eq!(
        list(scope, Some("baz"), None, None, false).unwrap(),
        strings(&[
            ("baz", "789"),
            ("foo", "123"),
            ("garply", "54321"),
            ("qux", "555"),
        ]),
    );
    assert_eq!(
        list(scope, None, Some("foo"), None, false).unwrap(),
        strings(&[("bar", "456"), ("baz", "789")]),
    );
}

#[test]
fn actor_cache_list_with_limit() {
    let database = TestDatabase::new();
    let scope = database.scope();
    populate_list_database(scope);

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(3), false).unwrap(),
        strings(&[("bar", "456"), ("baz", "789"), ("foo", "123")]),
    );
    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(4), false).unwrap(),
        strings(&[
            ("bar", "456"),
            ("baz", "789"),
            ("foo", "123"),
            ("garply", "54321"),
        ]),
    );
}

#[test]
fn actor_cache_list_with_limit_ignores_absent_entries() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[
            ("bar", "456"),
            ("bar1", "deleted"),
            ("bar2", "deleted"),
            ("bar3", "deleted"),
            ("baz", "789"),
            ("foo", "123"),
        ]),
    )
    .unwrap();
    delete_many(scope, &keys(&["bar1", "bar2", "bar3"])).unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(3), false).unwrap(),
        strings(&[("bar", "456"), ("baz", "789"), ("foo", "123")]),
    );
}

#[test]
fn actor_cache_list_start_point_is_not_present() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("baz", "789"), ("foo", "123")])).unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, false).unwrap(),
        strings(&[("baz", "789"), ("foo", "123")]),
    );
    assert_eq!(get(scope, "bar"), None);
}

#[test]
fn actor_cache_list_multiple_ranges() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("a", "1"), ("b", "2"), ("y", "9")])).unwrap();

    assert_eq!(
        list(scope, Some("a"), Some("c"), None, false).unwrap(),
        strings(&[("a", "1"), ("b", "2")]),
    );
    assert_eq!(
        list(scope, Some("x"), Some("z"), None, false).unwrap(),
        strings(&[("y", "9")]),
    );
}

#[test]
fn actor_cache_list_starting_from_known_value() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("bar", "123"), ("baz", "456")])).unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, false).unwrap(),
        strings(&[("bar", "123"), ("baz", "456")]),
    );
}

#[test]
fn actor_cache_list_starting_from_unknown_value() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("baz", "456"), ("foo", "123")])).unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, false).unwrap(),
        strings(&[("baz", "456"), ("foo", "123")]),
    );
}

fn assert_consecutive_ranges(reverse_order: bool, midpoint_present: bool) {
    let database = TestDatabase::new();
    let scope = database.scope();
    let mut entries = strings(&[("baz", "456"), ("foo", "123")]);
    if midpoint_present {
        entries.push(("corge".into(), "789".into()));
    }
    put_many(scope, &entries).unwrap();

    let first = || list(scope, Some("bar"), Some("corge"), None, false).unwrap();
    let second = || list(scope, Some("corge"), Some("qux"), None, false).unwrap();
    if reverse_order {
        assert_eq!(
            second(),
            if midpoint_present {
                strings(&[("corge", "789"), ("foo", "123")])
            } else {
                strings(&[("foo", "123")])
            },
        );
        assert_eq!(first(), strings(&[("baz", "456")]));
    } else {
        assert_eq!(first(), strings(&[("baz", "456")]));
        assert_eq!(
            second(),
            if midpoint_present {
                strings(&[("corge", "789"), ("foo", "123")])
            } else {
                strings(&[("foo", "123")])
            },
        );
    }
    let expected = if midpoint_present {
        strings(&[("baz", "456"), ("corge", "789"), ("foo", "123")])
    } else {
        strings(&[("baz", "456"), ("foo", "123")])
    };
    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, false).unwrap(),
        expected,
    );
}

#[test]
fn actor_cache_list_consecutively_absent_midpoint() {
    assert_consecutive_ranges(false, false);
}

#[test]
fn actor_cache_list_consecutively_reverse_absent_midpoint() {
    assert_consecutive_ranges(true, false);
}

#[test]
fn actor_cache_list_consecutively_present_midpoint() {
    assert_consecutive_ranges(false, true);
}

#[test]
fn actor_cache_list_consecutively_reverse_present_midpoint() {
    assert_consecutive_ranges(true, true);
}

#[test]
fn actor_cache_list_starting_and_ending_in_empty_gaps() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put(scope, "foo", "123");

    assert_eq!(
        list(scope, Some("baz"), Some("qux"), None, false).unwrap(),
        strings(&[("foo", "123")]),
    );
    assert!(list(scope, Some("bar"), Some("foo"), None, false)
        .unwrap()
        .is_empty());
}

#[test]
fn actor_cache_list_with_limit_and_new_puts_past_limit() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[
            ("bar", "456"),
            ("baz", "654"),
            ("corge", "123"),
            ("foo", "789"),
            ("grault", "321"),
        ]),
    )
    .unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(3), false).unwrap(),
        strings(&[("bar", "456"), ("baz", "654"), ("corge", "123")]),
    );
    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(4), false).unwrap(),
        strings(&[
            ("bar", "456"),
            ("baz", "654"),
            ("corge", "123"),
            ("foo", "789"),
        ]),
    );
}

#[test]
fn actor_cache_list_overwrite_endpoint() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("corge", "789"), ("foo", "123")])).unwrap();
    put(scope, "qux", "456");

    assert_eq!(
        list(scope, Some("corge"), Some("xyzzy"), Some(3), false).unwrap(),
        strings(&[("corge", "789"), ("foo", "123"), ("qux", "456")]),
    );
}

#[test]
fn actor_cache_list_delete_endpoint() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[
            ("corge", "789"),
            ("foo", "123"),
            ("qux", "456"),
            ("waldo", "555"),
        ]),
    )
    .unwrap();
    assert_eq!(delete_many(scope, &keys(&["qux"])).unwrap(), 1);

    assert_eq!(
        list(scope, Some("corge"), Some("xyzzy"), Some(4), false).unwrap(),
        strings(&[("corge", "789"), ("foo", "123"), ("waldo", "555")]),
    );
}

#[test]
fn actor_cache_list_delete_endpoint_empty_range() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put(scope, "qux", "555");
    assert_eq!(delete_many(scope, &keys(&["qux"])).unwrap(), 1);

    assert!(list(scope, Some("corge"), Some("xyzzy"), Some(4), false)
        .unwrap()
        .is_empty());
}

#[test]
fn actor_cache_list_reverse() {
    let database = TestDatabase::new();
    let scope = database.scope();
    populate_list_database(scope);

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, true).unwrap(),
        strings(&[
            ("garply", "54321"),
            ("foo", "123"),
            ("baz", "789"),
            ("bar", "456"),
        ]),
    );
    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(2), true).unwrap(),
        strings(&[("garply", "54321"), ("foo", "123")]),
    );
    assert_eq!(get(scope, "qux").as_deref(), Some("555"));
}

#[test]
fn actor_cache_list_reverse_all() {
    let database = TestDatabase::new();
    let scope = database.scope();
    populate_list_database(scope);

    assert_eq!(
        list(scope, None, None, None, true).unwrap(),
        strings(&[
            ("qux", "555"),
            ("garply", "54321"),
            ("foo", "123"),
            ("baz", "789"),
            ("bar", "456"),
        ]),
    );
    assert_eq!(
        list(scope, Some("baz"), None, None, true).unwrap(),
        strings(&[
            ("qux", "555"),
            ("garply", "54321"),
            ("foo", "123"),
            ("baz", "789"),
        ]),
    );
    assert_eq!(
        list(scope, None, Some("foo"), None, true).unwrap(),
        strings(&[("baz", "789"), ("bar", "456")]),
    );
}

#[test]
fn actor_cache_list_reverse_with_limit() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[
            ("baa", "xyz"),
            ("bar", "456"),
            ("baz", "789"),
            ("foo", "123"),
        ]),
    )
    .unwrap();

    assert_eq!(
        list(scope, Some("abc"), Some("qux"), Some(3), true).unwrap(),
        strings(&[("foo", "123"), ("baz", "789"), ("bar", "456")]),
    );
    assert_eq!(
        list(scope, Some("abc"), Some("qux"), Some(4), true).unwrap(),
        strings(&[
            ("foo", "123"),
            ("baz", "789"),
            ("bar", "456"),
            ("baa", "xyz"),
        ]),
    );
}

#[test]
fn actor_cache_list_reverse_with_limit_ignores_absent_entries() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[
            ("bar", "456"),
            ("bar1", "deleted"),
            ("bar2", "deleted"),
            ("bar3", "deleted"),
            ("baz", "789"),
            ("foo", "123"),
        ]),
    )
    .unwrap();
    delete_many(scope, &keys(&["bar1", "bar2", "bar3"])).unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(3), true).unwrap(),
        strings(&[("foo", "123"), ("baz", "789"), ("bar", "456")]),
    );
}

#[test]
fn actor_cache_list_reverse_start_point_is_not_present() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("baz", "789"), ("foo", "123")])).unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, true).unwrap(),
        strings(&[("foo", "123"), ("baz", "789")]),
    );
}

#[test]
fn actor_cache_list_reverse_multiple_ranges() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("a", "1"), ("b", "2"), ("y", "9")])).unwrap();

    assert_eq!(
        list(scope, Some("a"), Some("c"), None, true).unwrap(),
        strings(&[("b", "2"), ("a", "1")]),
    );
    assert_eq!(
        list(scope, Some("x"), Some("z"), None, true).unwrap(),
        strings(&[("y", "9")]),
    );
}

#[test]
fn actor_cache_list_reverse_starting_from_known_value() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("bar", "123"), ("baz", "456")])).unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, true).unwrap(),
        strings(&[("baz", "456"), ("bar", "123")]),
    );
}

#[test]
fn actor_cache_list_reverse_starting_from_unknown_value() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(scope, &strings(&[("baz", "456"), ("foo", "123")])).unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, true).unwrap(),
        strings(&[("foo", "123"), ("baz", "456")]),
    );
}

fn assert_consecutive_reverse_ranges(reverse_order: bool, midpoint_present: bool) {
    let database = TestDatabase::new();
    let scope = database.scope();
    let mut entries = strings(&[("baz", "456"), ("foo", "123")]);
    if midpoint_present {
        entries.push(("corge".into(), "789".into()));
    }
    put_many(scope, &entries).unwrap();

    let first = || list(scope, Some("bar"), Some("corge"), None, true).unwrap();
    let second = || list(scope, Some("corge"), Some("qux"), None, true).unwrap();
    if reverse_order {
        assert_eq!(
            second(),
            if midpoint_present {
                strings(&[("foo", "123"), ("corge", "789")])
            } else {
                strings(&[("foo", "123")])
            },
        );
        assert_eq!(first(), strings(&[("baz", "456")]));
    } else {
        assert_eq!(first(), strings(&[("baz", "456")]));
        assert_eq!(
            second(),
            if midpoint_present {
                strings(&[("foo", "123"), ("corge", "789")])
            } else {
                strings(&[("foo", "123")])
            },
        );
    }
    let expected = if midpoint_present {
        strings(&[("foo", "123"), ("corge", "789"), ("baz", "456")])
    } else {
        strings(&[("foo", "123"), ("baz", "456")])
    };
    assert_eq!(
        list(scope, Some("bar"), Some("qux"), None, true).unwrap(),
        expected,
    );
}

#[test]
fn actor_cache_list_reverse_consecutively_absent_midpoint() {
    assert_consecutive_reverse_ranges(false, false);
}

#[test]
fn actor_cache_list_reverse_consecutively_reverse_absent_midpoint() {
    assert_consecutive_reverse_ranges(true, false);
}

#[test]
fn actor_cache_list_reverse_consecutively_present_midpoint() {
    assert_consecutive_reverse_ranges(false, true);
}

#[test]
fn actor_cache_list_reverse_consecutively_reverse_present_midpoint() {
    assert_consecutive_reverse_ranges(true, true);
}

#[test]
fn actor_cache_list_reverse_starting_and_ending_in_empty_gaps() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put(scope, "foo", "123");

    assert_eq!(
        list(scope, Some("baz"), Some("qux"), None, true).unwrap(),
        strings(&[("foo", "123")]),
    );
    assert!(list(scope, Some("bar"), Some("foo"), None, true)
        .unwrap()
        .is_empty());
}

#[test]
fn actor_cache_list_reverse_with_limit_and_new_puts_past_limit() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[
            ("bar", "321"),
            ("baz", "789"),
            ("corge", "123"),
            ("foo", "654"),
            ("grault", "456"),
        ]),
    )
    .unwrap();

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(3), true).unwrap(),
        strings(&[("grault", "456"), ("foo", "654"), ("corge", "123")]),
    );
    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(4), true).unwrap(),
        strings(&[
            ("grault", "456"),
            ("foo", "654"),
            ("corge", "123"),
            ("baz", "789"),
        ]),
    );
}

#[test]
fn actor_cache_list_reverse_overwrite_endpoint() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[("corge", "789"), ("foo", "123"), ("qux", "456")]),
    )
    .unwrap();

    assert_eq!(
        list(scope, Some("corge"), Some("xyzzy"), Some(3), true).unwrap(),
        strings(&[("qux", "456"), ("foo", "123"), ("corge", "789")]),
    );
}

#[test]
fn actor_cache_list_reverse_delete_endpoint() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[("baz", "555"), ("corge", "789"), ("foo", "123")]),
    )
    .unwrap();
    assert_eq!(delete_many(scope, &keys(&["corge"])).unwrap(), 1);

    assert_eq!(
        list(scope, Some("bar"), Some("qux"), Some(4), true).unwrap(),
        strings(&[("foo", "123"), ("baz", "555")]),
    );
}

#[test]
fn actor_cache_transaction_read_through() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[
            ("baz", "456"),
            ("foo", "123"),
            ("grault", "555"),
            ("qux", "789"),
        ]),
    )
    .unwrap();

    transaction(scope, |transaction| {
        assert_eq!(transaction.get("foo")?.as_deref(), Some("123"));
        assert_eq!(transaction.get("bar")?, None);
        assert_eq!(
            transaction.get_many(&keys(&["foo", "bar", "baz", "qux", "corge"]))?,
            strings(&[("baz", "456"), ("foo", "123"), ("qux", "789")]),
        );
        assert_eq!(
            transaction.list(Some("a"), Some("z"), Some(10), false)?,
            strings(&[
                ("baz", "456"),
                ("foo", "123"),
                ("grault", "555"),
                ("qux", "789"),
            ]),
        );
        assert_eq!(
            transaction.list(Some("a"), Some("z"), None, true)?,
            strings(&[
                ("qux", "789"),
                ("grault", "555"),
                ("foo", "123"),
                ("baz", "456"),
            ]),
        );
        Ok(())
    })
    .unwrap();
}

fn assert_transaction_overlay(pre_read: bool) {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[
            ("baz", "456"),
            ("foo", "123"),
            ("grault", "555"),
            ("qux", "789"),
        ]),
    )
    .unwrap();
    if pre_read {
        assert_eq!(
            list(scope, Some("a"), Some("z"), None, true).unwrap(),
            strings(&[
                ("qux", "789"),
                ("grault", "555"),
                ("foo", "123"),
                ("baz", "456"),
            ]),
        );
    }

    transaction(scope, |transaction| {
        transaction.put("foo", "321")?;
        transaction.put_many(&strings(&[("bar", "654"), ("qux", "987")]))?;
        assert_eq!(
            transaction.delete_many(&keys(&["grault", "baz", "garply"]))?,
            2,
        );

        assert_eq!(transaction.get("foo")?.as_deref(), Some("321"));
        assert_eq!(transaction.get("baz")?, None);
        assert_eq!(
            transaction.get_many(&keys(&["foo", "bar", "baz", "qux", "corge"]))?,
            strings(&[("bar", "654"), ("foo", "321"), ("qux", "987")]),
        );
        assert_eq!(
            transaction.list(Some("a"), Some("z"), Some(10), false)?,
            strings(&[("bar", "654"), ("foo", "321"), ("qux", "987")]),
        );
        assert_eq!(
            transaction.list(Some("a"), Some("z"), None, true)?,
            strings(&[("qux", "987"), ("foo", "321"), ("bar", "654")]),
        );
        Ok(())
    })
    .unwrap();

    assert_eq!(
        get_many(scope, &keys(&["foo", "bar", "baz", "qux", "grault"])).unwrap(),
        strings(&[("bar", "654"), ("foo", "321"), ("qux", "987")]),
    );
}

#[test]
fn actor_cache_transaction_overlay_changes() {
    assert_transaction_overlay(false);
}

#[test]
fn actor_cache_transaction_overlay_changes_precached() {
    assert_transaction_overlay(true);
}

#[test]
fn actor_cache_transaction_multiple_put_batches_are_atomic() {
    let database = TestDatabase::new();
    let scope = database.scope();
    database.exec_as_engine(
        "CREATE TRIGGER reject_bad_transaction_key \
         BEFORE INSERT ON _cf_KV WHEN NEW.k='bad' \
         BEGIN SELECT RAISE(ABORT, 'rejected test key'); END;",
    );

    let result = transaction(scope, |transaction| {
        transaction.put_many(&strings(&[("foo", "123"), ("bar", "456"), ("baz", "789")]))?;
        transaction.put_many(&strings(&[
            ("qux", "555"),
            ("corge", "999"),
            ("bad", "must roll back"),
        ]))?;
        Ok(())
    });
    assert!(result.is_err());
    assert!(
        get_many(scope, &keys(&["foo", "bar", "baz", "qux", "corge"]))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn actor_cache_transaction_multiple_counted_delete_batches() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many(
        scope,
        &strings(&[("count1", "1"), ("count2", "2"), ("count3", "3")]),
    )
    .unwrap();

    let deleted = transaction(scope, |transaction| {
        transaction.delete_many(&keys(&["count1", "count2", "count3", "count4", "count5"]))
    })
    .unwrap();
    assert_eq!(deleted, 3);
    assert!(get_many(scope, &keys(&["count1", "count2", "count3"]))
        .unwrap()
        .is_empty());
}

#[test]
fn actor_cache_transaction_negative_list_range_returns_nothing() {
    let database = TestDatabase::new();
    let scope = database.scope();

    transaction(scope, |transaction| {
        transaction.put("foo", "123")?;
        assert!(transaction
            .list(Some("qux"), Some("bar"), None, false)?
            .is_empty());
        assert!(transaction
            .list(Some("qux"), Some("bar"), None, true)?
            .is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn actor_cache_alarm_get_put() {
    let database = TestDatabase::new();
    let scope = database.scope();

    assert_eq!(get_alarm(scope), None);
    transaction(scope, |transaction| {
        transaction.put("foo", "bar")?;
        transaction.set_alarm(1)?;
        assert_eq!(transaction.get_alarm()?, Some(1));
        Ok(())
    })
    .unwrap();
    assert_eq!(get(scope, "foo").as_deref(), Some("bar"));
    assert_eq!(get_alarm(scope), Some(1));

    set_alarm(scope, 2).unwrap();
    assert_eq!(get_alarm(scope), Some(2));
    assert_eq!(due_alarm(scope, 1), None);
    assert_eq!(due_alarm(scope, 2), Some(0));

    transaction(scope, |transaction| {
        transaction.delete_alarm()?;
        assert_eq!(transaction.get_alarm()?, None);
        Ok(())
    })
    .unwrap();
    assert_eq!(get_alarm(scope), None);
}

#[test]
fn actor_cache_alarm_and_kv_transaction_roll_back_together() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();
    database.exec_as_engine(
        "CREATE TRIGGER reject_bad_alarm_transaction \
         BEFORE INSERT ON _cf_KV WHEN NEW.k='bad' \
         BEGIN SELECT RAISE(ABORT, 'rejected test key'); END;",
    );

    let result = transaction(scope, |transaction| {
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
fn actor_cache_uncached_nonnull_alarm_get() {
    let database = TestDatabase::new();
    let scope = database.scope().to_string();
    set_alarm(&scope, 1).unwrap();

    database.reopen();

    assert_eq!(get_alarm(&scope), Some(1));
}

#[test]
fn actor_cache_delete_all_with_delete_alarm_deletes_alarm_after_success() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put(scope, "foo", "bar");
    set_alarm(scope, 1).unwrap();

    delete_all_with_alarm(scope, true).unwrap();

    assert_eq!(get(scope, "foo"), None);
    assert_eq!(get_alarm(scope), None);
}

#[test]
fn actor_cache_delete_all_without_delete_alarm_preserves_alarm() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put(scope, "foo", "bar");
    set_alarm(scope, 1).unwrap();

    delete_all_with_alarm(scope, false).unwrap();

    assert_eq!(get(scope, "foo"), None);
    assert_eq!(get_alarm(scope), Some(1));
}

#[test]
fn actor_cache_delete_all_failure_with_delete_alarm_preserves_alarm() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put(scope, "foo", "bar");
    set_alarm(scope, 1).unwrap();
    set_query_only_for_test(scope, true).unwrap();

    let result = delete_all_with_alarm(scope, true);

    assert!(result.is_err());
    assert_eq!(get(scope, "foo").as_deref(), Some("bar"));
    assert_eq!(get_alarm(scope), Some(1));
    set_query_only_for_test(scope, false).unwrap();
}

#[test]
fn actor_cache_old_alarm_cleanup_preserves_newer_alarm() {
    let database = TestDatabase::new();
    let scope = database.scope();
    set_alarm(scope, 1).unwrap();
    set_alarm(scope, 2).unwrap();

    clear_alarm_if_due(scope, 1);

    assert_eq!(get_alarm(scope), Some(2));
    delete_alarm(scope).unwrap();
    assert_eq!(get_alarm(scope), None);
}


