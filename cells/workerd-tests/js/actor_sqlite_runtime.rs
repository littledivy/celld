// SPDX-License-Identifier: Apache-2.0
//
// Cells integration harness for Workerd-derived Durable Object storage cases.
// The JavaScript fixture runs through the real raw-rusty_v8 runtime and native
// storage ops, rather than calling Rust storage helpers directly.

use super::{init_engine_for_tests, Worker};
use crate::{asyncrt, storage};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);

struct TestDatabase {
    scope: String,
    path: PathBuf,
}

impl TestDatabase {
    fn new() -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("RuntimeStorageDO:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-workerd-js-storage-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open test database");
        Self { scope, path }
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        storage::close(&self.scope);
        let _ = std::fs::remove_file(&self.path);
        let path = self.path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }
}

fn test_worker(scope: &str, delete_all_deletes_alarm: bool) -> Worker {
    init_engine_for_tests();
    asyncrt::init();
    Worker::load(
        include_str!("actor-sqlite-runtime.js"),
        &["RuntimeStorageDO".to_string()],
        &[],
        &[],
        None,
        &[],
        &[scope.to_string()],
        "test-node",
        &[],
        delete_all_deletes_alarm,
    )
    .expect("load storage integration worker")
}

fn rpc(worker: &mut Worker, scope: &str, method: &str) -> serde_json::Value {
    let (_sender, receiver) = std::sync::mpsc::channel();
    let result = worker
        .dispatch_rpc(scope, method, "[]", &receiver)
        .unwrap_or_else(|error| panic!("{method} failed: {error:#}"));
    serde_json::from_str(&result).expect("RPC result is JSON")
}

#[test]
fn workerd_storage_contract_runs_through_raw_v8() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseKv"),
        json!({
            "single": "one",
            "firstDelete": true,
            "secondDelete": false,
            "many": [["a", 1], ["c", 3]],
            "deleted": 1,
            "forward": [["b", 2], ["c", 3]],
            "reverse": [["pre2", 12], ["pre1", 11]],
            "prefix": [["pre1", 11], ["pre2", 12]],
        }),
    );

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseNestedTransactions",),
        json!({
            "outer": 1,
            "nested": 2,
            "after": 4,
        }),
    );

    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "exerciseBatchAtomicityInsideTransaction",
        ),
        json!({
            "threw": true,
            "deleteThrew": true,
            "good": null,
            "bad": null,
            "goodDelete": "must stay",
            "badDelete": "must stay",
            "after": "kept",
        }),
    );
}

#[test]
fn workerd_storage_uses_structured_clone_values() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "exerciseStructuredCloneValues",
        ),
        json!({
            "date": "2026-07-23T12:34:56.789Z",
            "map": 42,
            "mapWasCloned": true,
            "set": "a,b",
            "bytes": "0,1,127,255",
            "big": "9007199254740993",
            "pattern": "cells/gi",
            "cycle": true,
        }),
    );

    let storage::StoredValue::V8(bytes) = storage::get_stored(&database.scope, "structured")
        .unwrap()
        .expect("stored structured-clone value")
    else {
        panic!("structured-clone values must use SQLite BLOB storage");
    };
    assert_eq!(&bytes[..2], &[0xff, 0x0f]);
}

#[test]
fn workerd_storage_reads_v8_wire_formats_through_version_15() {
    let database = TestDatabase::new();
    for (key, bytes) in [
        ("wire-v0", &[0x54][..]),
        ("wire-v13", &[0xff, 0x0d, 0x54][..]),
        ("wire-v14", &[0xff, 0x0e, 0x54][..]),
        ("wire-v15", &[0xff, 0x0f, 0x54][..]),
    ] {
        storage::put_serialized(&database.scope, key, bytes).unwrap();
    }
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "readHistoricalSerializedBooleans",
        ),
        json!([true, true, true, true]),
    );
}

#[test]
fn workerd_storage_reads_cells_legacy_json_rows() {
    let database = TestDatabase::new();
    storage::put(
        &database.scope,
        "legacy-json",
        r#"{"kept":"across-upgrade"}"#,
    );
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "readLegacyJsonValue"),
        json!({
            "kept": "across-upgrade",
        }),
    );
}

#[test]
fn workerd_delete_all_preserves_alarm_by_default_through_raw_v8() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseDeleteAll"),
        json!({
            "alarm": 123456,
        }),
    );
}

#[test]
fn workerd_delete_all_deletes_alarm_in_modern_compatibility_mode() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, true);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseDeleteAll"),
        json!({
            "alarm": null,
        }),
    );
}

#[test]
fn workerd_repeated_delete_all_preserves_unset_alarm() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "exerciseRepeatedDeleteAllWithoutAlarm",
        ),
        json!({
            "alarm": null,
        }),
    );
}

#[test]
fn workerd_alarm_transactions_run_through_raw_v8() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseAlarmTransactions",),
        json!({
            "rolledBack": 2000,
            "nestedRollback": 3000,
            "committed": 3000,
        }),
    );
}

#[test]
fn workerd_alarm_handler_hides_and_consumes_alarm_through_raw_v8() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();

    rpc(&mut worker, &database.scope, "configureAlarm");
    storage::begin_alarm_handler(&database.scope, 123456);
    worker
        .fire_alarm(&database.scope, 0, &receiver)
        .expect("run alarm handler");
    storage::finish_alarm_handler(&database.scope, true, 123456);

    assert_eq!(
        rpc(&mut worker, &database.scope, "readAlarmObservation"),
        json!({
            "observed": "null",
            "alarm": null,
        }),
    );
}

#[test]
fn workerd_rearmed_alarm_survives_handler_cleanup_through_raw_v8() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();

    let args = serde_json::to_string(&json!(["rearm"])).unwrap();
    worker
        .dispatch_rpc(&database.scope, "configureAlarm", &args, &receiver)
        .expect("configure rearming alarm");
    storage::begin_alarm_handler(&database.scope, 123456);
    worker
        .fire_alarm(&database.scope, 0, &receiver)
        .expect("run rearming alarm handler");
    storage::finish_alarm_handler(&database.scope, true, 123456);

    assert_eq!(
        rpc(&mut worker, &database.scope, "readAlarmObservation"),
        json!({
            "observed": "null",
            "alarm": 654321,
        }),
    );
}

#[test]
fn workerd_deferred_alarm_transactions_run_through_raw_v8() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    rpc(&mut worker, &database.scope, "configureAlarm");
    storage::begin_alarm_handler(&database.scope, 123456);
    let result = rpc(
        &mut worker,
        &database.scope,
        "exerciseDeferredAlarmTransactions",
    );
    assert_eq!(
        result,
        json!({
            "duringHandler": null,
            "rootRollback": null,
            "nestedRollback": null,
            "committed": 3000,
        }),
    );
    storage::finish_alarm_handler(&database.scope, true, 123456);

    assert_eq!(storage::get_alarm(&database.scope), Some(3000));
}

#[test]
fn workerd_user_alarm_failures_count_toward_retry_limit() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();
    let args = serde_json::to_string(&json!(["fail"])).unwrap();

    worker
        .dispatch_rpc(&database.scope, "configureAlarm", &args, &receiver)
        .expect("configure failing alarm");
    for _ in 0..=6 {
        let (scheduled_at, retry) =
            storage::due_alarm_entry(&database.scope, i64::MAX).expect("alarm scheduled");
        storage::begin_alarm_handler(&database.scope, scheduled_at);
        let error = worker
            .fire_alarm(&database.scope, retry, &receiver)
            .expect_err("alarm handler rejects");
        assert!(error.counts_against_limit());
        storage::finish_alarm_handler_with_retry_policy(
            &database.scope,
            false,
            scheduled_at,
            error.counts_against_limit(),
        );
    }

    assert_eq!(storage::get_alarm(&database.scope), None);
}

fn assert_delete_all_during_alarm(delete_all_deletes_alarm: bool) {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, delete_all_deletes_alarm);

    rpc(&mut worker, &database.scope, "configureAlarm");
    storage::begin_alarm_handler(&database.scope, 123456);
    assert_eq!(
        rpc(&mut worker, &database.scope, "deleteAllDuringAlarm"),
        json!({
            "alarm": null,
        }),
    );
    storage::finish_alarm_handler(&database.scope, true, 123456);

    assert_eq!(storage::get_alarm(&database.scope), None);
    assert_eq!(storage::get(&database.scope, "discardedDuringAlarm"), None,);
}

#[test]
fn workerd_delete_all_preserves_deferred_alarm_cleanup() {
    assert_delete_all_during_alarm(false);
}

#[test]
fn workerd_delete_all_with_alarm_deletion_cancels_deferred_cleanup() {
    assert_delete_all_during_alarm(true);
}
