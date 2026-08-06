// SPDX-License-Identifier: Apache-2.0
//
// Derived from Cloudflare Workerd:
//   src/workerd/util/sqlite-kv-test.c++
//   commit 191a27f941300dd8956f2afeb66c10a651108c0b
//
// Cells-specific translation of the portable local-SQLite KV behavior.
// Workerd's output-gate-only allowUnconfirmed option has no Cells equivalent;
// see sqlite-kv-cases.md.

use super::{
    close, delete, delete_all_with_alarm, delete_many, get_stored, list_stored_with_options, open,
    put_many, put_many_serialized, put_serialized, set_query_only_for_test, StoredValue,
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
        let scope = format!("WorkerdSqliteKv:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-workerd-sqlite-kv-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open test database");
        Self { scope, path }
    }

    fn scope(&self) -> &str {
        &self.scope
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

fn entries(values: &[(&str, &[u8])]) -> Vec<(String, Vec<u8>)> {
    values
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.to_vec()))
        .collect()
}

fn value(scope: &str, key: &str) -> Option<Vec<u8>> {
    match get_stored(scope, key).expect("read KV value") {
        Some(StoredValue::V8(value)) => Some(value),
        Some(StoredValue::LegacyJson(_)) => panic!("expected byte value"),
        None => None,
    }
}

fn list(
    scope: &str,
    begin: Option<&str>,
    end: Option<&str>,
    limit: Option<usize>,
    reverse: bool,
) -> Vec<(String, Vec<u8>)> {
    list_stored_with_options(scope, begin, end, None, None, limit, reverse)
        .expect("list KV")
        .into_iter()
        .map(|(key, value)| match value {
            StoredValue::V8(value) => (key, value),
            StoredValue::LegacyJson(_) => panic!("expected byte value"),
        })
        .collect()
}

#[test]
fn sqlite_kv_get_put_delete_and_ordered_ranges() {
    let database = TestDatabase::new();
    let scope = database.scope();
    for (key, value) in [
        ("foo", b"abc".as_slice()),
        ("bar", b"def".as_slice()),
        ("baz", b"123".as_slice()),
        ("qux", b"321".as_slice()),
    ] {
        put_serialized(scope, key, value).expect("put KV");
    }

    assert_eq!(value(scope, "foo"), Some(b"abc".to_vec()));
    assert_eq!(value(scope, "bar"), Some(b"def".to_vec()));
    assert_eq!(value(scope, "corge"), None);

    assert_eq!(
        list(scope, None, None, None, false),
        entries(&[
            ("bar", b"def"),
            ("baz", b"123"),
            ("foo", b"abc"),
            ("qux", b"321"),
        ]),
    );
    assert_eq!(
        list(scope, Some("cat"), None, None, false),
        entries(&[("foo", b"abc"), ("qux", b"321")]),
    );
    assert_eq!(
        list(scope, Some("foo"), None, None, false),
        entries(&[("foo", b"abc"), ("qux", b"321")]),
    );
    assert_eq!(
        list(scope, Some("fop"), None, None, false),
        entries(&[("qux", b"321")]),
    );
    assert_eq!(
        list(scope, Some("foo "), None, None, false),
        entries(&[("qux", b"321")]),
    );
    assert_eq!(
        list(scope, None, Some("cat"), None, false),
        entries(&[("bar", b"def"), ("baz", b"123")]),
    );
    assert_eq!(
        list(scope, None, Some("foo"), None, false),
        entries(&[("bar", b"def"), ("baz", b"123")]),
    );
    assert_eq!(
        list(scope, None, Some("fop"), None, false),
        entries(&[("bar", b"def"), ("baz", b"123"), ("foo", b"abc")]),
    );
    assert_eq!(
        list(scope, None, None, Some(2), false),
        entries(&[("bar", b"def"), ("baz", b"123")]),
    );
    assert_eq!(
        list(scope, Some("baz"), None, Some(2), false),
        entries(&[("baz", b"123"), ("foo", b"abc")]),
    );
    assert_eq!(
        list(scope, None, Some("foo"), Some(1), false),
        entries(&[("bar", b"def")]),
    );
    assert_eq!(
        list(scope, None, None, None, true),
        entries(&[
            ("qux", b"321"),
            ("foo", b"abc"),
            ("baz", b"123"),
            ("bar", b"def"),
        ]),
    );
    assert_eq!(
        list(scope, Some("foo"), None, None, true),
        entries(&[("qux", b"321"), ("foo", b"abc")]),
    );
    assert_eq!(
        list(scope, None, Some("foo"), None, true),
        entries(&[("baz", b"123"), ("bar", b"def")]),
    );
    assert_eq!(
        list(scope, None, None, Some(2), true),
        entries(&[("qux", b"321"), ("foo", b"abc")]),
    );

    assert!(delete(scope, "baz").unwrap());
    assert!(!delete(scope, "corge").unwrap());
    put_serialized(scope, "foo", b"hello").expect("overwrite KV");
    assert_eq!(
        list(scope, None, None, None, false),
        entries(&[("bar", b"def"), ("foo", b"hello"), ("qux", b"321")]),
    );

    delete_all_with_alarm(scope, false).expect("delete all KV");
    assert!(list(scope, None, None, None, false).is_empty());
    assert_eq!(value(scope, "bar"), None);

    put_serialized(scope, "bar", b"ghi").expect("put after deleteAll");
    put_serialized(scope, "corge", b"garply").expect("put after deleteAll");
    assert_eq!(
        list(scope, None, None, None, false),
        entries(&[("bar", b"ghi"), ("corge", b"garply")]),
    );
}

#[test]
fn sqlite_kv_accepts_documented_key_size_and_rejects_over_limit() {
    let database = TestDatabase::new();
    let scope = database.scope();
    let documented_limit = "k".repeat(2_000_000);
    put_serialized(scope, &documented_limit, b"hello")
        .expect("documented 2 MB key remains valid");
    assert_eq!(value(scope, &documented_limit), Some(b"hello".to_vec()));

    let over_actual_limit = "x".repeat(2_400_000);
    let error = put_serialized(scope, &over_actual_limit, b"hello")
        .expect_err("2.4 MB key exceeds Workerd's 2.2 MB SQLite limit");
    assert!(
        error.to_string().contains("string or blob too big"),
        "{error:#}",
    );
}

#[test]
fn sqlite_kv_multi_put_overwrites_atomically_and_empty_is_a_true_noop() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_many_serialized(
        scope,
        &entries(&[("foo", b"abc"), ("bar", b"def"), ("baz", b"123")]),
    )
    .expect("multi-put");
    assert_eq!(value(scope, "foo"), Some(b"abc".to_vec()));
    assert_eq!(value(scope, "bar"), Some(b"def".to_vec()));
    assert_eq!(value(scope, "baz"), Some(b"123".to_vec()));

    put_many_serialized(
        scope,
        &entries(&[("foo", b"xyz"), ("bar", b"uvw")]),
    )
    .expect("overwriting multi-put");
    assert_eq!(value(scope, "foo"), Some(b"xyz".to_vec()));
    assert_eq!(value(scope, "bar"), Some(b"uvw".to_vec()));
    assert_eq!(value(scope, "baz"), Some(b"123".to_vec()));

    // A zero-entry batch must not begin a write transaction. Query-only mode
    // makes the otherwise-invisible lock/transaction work fail observably.
    set_query_only_for_test(scope, true).expect("make connection read-only");
    put_many_serialized(scope, &[]).expect("empty multi-put is a no-op");
    put_many(scope, &[]).expect("empty legacy multi-put is a no-op");
    assert_eq!(
        delete_many(scope, &[]).expect("empty multi-delete is a no-op"),
        0,
    );
    assert_eq!(value(scope, "foo"), Some(b"xyz".to_vec()));
}

#[test]
fn sqlite_kv_multi_put_rolls_back_when_a_late_key_exceeds_the_limit() {
    let database = TestDatabase::new();
    let scope = database.scope();
    put_serialized(scope, "existing", b"value").expect("seed existing value");

    let oversized = "x".repeat(2_400_000);
    let batch = vec![
        ("key1".to_string(), b"value1".to_vec()),
        ("key2".to_string(), b"value2".to_vec()),
        (oversized, b"value3".to_vec()),
    ];
    let error = put_many_serialized(scope, &batch).expect_err("oversized batch must fail");
    assert!(
        error.to_string().contains("string or blob too big"),
        "{error:#}",
    );
    assert_eq!(value(scope, "key1"), None);
    assert_eq!(value(scope, "key2"), None);
    assert_eq!(value(scope, "existing"), Some(b"value".to_vec()));
}
