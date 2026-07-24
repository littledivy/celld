// SPDX-License-Identifier: Apache-2.0
//
// Cells integration harness for Workerd-derived Durable Object storage cases.
// The JavaScript fixture runs through the real raw-rusty_v8 runtime and native
// storage ops, rather than calling Rust storage helpers directly.

use super::{init_engine_for_tests, CellJob, DoCallReq, RpcCallReq, Worker};
use crate::{asyncrt, storage};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);
static TEST_ROUTES: OnceLock<Mutex<HashMap<String, std::sync::mpsc::Sender<CellJob>>>> =
    OnceLock::new();
static INSTALL_TEST_ROUTES: Once = Once::new();

fn test_routes() -> &'static Mutex<HashMap<String, std::sync::mpsc::Sender<CellJob>>> {
    TEST_ROUTES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn install_test_routes() {
    INSTALL_TEST_ROUTES.call_once(|| {
        let (do_sender, mut do_receiver) =
            tokio::sync::mpsc::unbounded_channel::<DoCallReq>();
        super::set_do_call_tx(do_sender);
        std::thread::spawn(move || {
            while let Some(request) = do_receiver.blocking_recv() {
                let routes = test_routes().lock().unwrap();
                let route = routes
                    .get(&request.scope)
                    .or_else(|| routes.get("*"))
                    .cloned();
                drop(routes);
                let Some(route) = route else {
                    let _ = request
                        .reply
                        .send(Err(anyhow::anyhow!("no test route for {}", request.scope)));
                    continue;
                };
                let _ = route.send(CellJob::Fetch {
                    scope: request.scope,
                    name: request.name,
                    url: request.url,
                    method: request.method,
                    body: request.body,
                    headers: request.headers,
                    reply: request.reply,
                });
            }
        });

        let (rpc_sender, mut rpc_receiver) =
            tokio::sync::mpsc::unbounded_channel::<RpcCallReq>();
        super::set_rpc_call_tx(rpc_sender);
        std::thread::spawn(move || {
            while let Some(request) = rpc_receiver.blocking_recv() {
                let routes = test_routes().lock().unwrap();
                let route = routes
                    .get(&request.scope)
                    .or_else(|| routes.get("*"))
                    .cloned();
                drop(routes);
                let Some(route) = route else {
                    let _ = request
                        .reply
                        .send(Err(anyhow::anyhow!("no test route for {}", request.scope)));
                    continue;
                };
                let _ = route.send(CellJob::Rpc {
                    scope: request.scope,
                    name: request.name,
                    method: request.method,
                    args: request.args,
                    reply: request.reply,
                });
            }
        });
    });
}

struct TestDatabase {
    scope: String,
    path: PathBuf,
}

impl TestDatabase {
    fn new() -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("RuntimeStorageDO:{sequence}");
        Self::for_scope(scope)
    }

    fn for_scope(scope: String) -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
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

fn test_worker_for_script(
    scope: &str,
    script_name: &str,
    delete_all_deletes_alarm: bool,
) -> Worker {
    init_engine_for_tests();
    asyncrt::init();
    Worker::load(
        include_str!("actor-sqlite-runtime.js"),
        script_name,
        &["RuntimeStorageDO".to_string()],
        &[("NS".to_string(), "RuntimeStorageDO".to_string())],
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

fn test_worker(scope: &str, delete_all_deletes_alarm: bool) -> Worker {
    test_worker_for_script(scope, "workerd-test-script", delete_all_deletes_alarm)
}

fn rpc(worker: &mut Worker, scope: &str, method: &str) -> serde_json::Value {
    let (_sender, receiver) = std::sync::mpsc::channel();
    rpc_with_receiver(worker, scope, method, &receiver)
}

fn rpc_with_receiver(
    worker: &mut Worker,
    scope: &str,
    method: &str,
    receiver: &std::sync::mpsc::Receiver<CellJob>,
) -> serde_json::Value {
    let result = worker
        .dispatch_rpc(scope, method, "[]", receiver)
        .unwrap_or_else(|error| panic!("{method} failed: {error:#}"));
    serde_json::from_str(&result).expect("RPC result is JSON")
}

fn fetch_do(
    worker: &mut Worker,
    scope: &str,
    url: &str,
    method: &str,
    body: &str,
) -> super::HttpResponse {
    let (_sender, receiver) = std::sync::mpsc::channel();
    let (reply, result) = tokio::sync::oneshot::channel();
    worker.dispatch_to_and_reply(
        scope,
        url,
        method,
        body,
        &[],
        &receiver,
        reply,
    );
    result
        .blocking_recv()
        .expect("fetch reply channel")
        .expect("DO fetch succeeds")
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
fn workerd_sync_kv_contract_runs_through_raw_v8() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSyncKv"),
        json!({
            "missing": null,
            "foo": 123,
            "forward": [["bar", "abc"], ["foo", 123]],
            "reverse": [["foo", 123], ["bar", "abc"]],
            "invalidationMessage":
                "kv.list() iterator was invalidated because a new call to kv.list() was started. \
                 Only one kv.list() iterator can exist at a time.",
            "current": [["bar", "abc"], ["foo", 123]],
            "prefix": [["bar", "abc"], ["baz", false]],
            "limited": [["bar", "abc"]],
            "reverseLimited": [["foo", 123]],
            "range": [["bar", "abc"], ["baz", false]],
            "exclusiveEnd": [["bar", "abc"]],
            "inclusiveStart": [["bar", "abc"], ["baz", false]],
            "startAfter": [["baz", false]],
            "absentDelete": false,
            "presentDelete": true,
            "final": [["baz", false], ["clone", {
                "map": {},
            }], ["foo", 123]],
            "rolledBack": null,
            "cloneAnswer": 42,
            "cloneIsolated": true,
        }),
    );
}

#[test]
fn workerd_sync_kv_list_deserializes_rows_lazily() {
    let database = TestDatabase::new();
    storage::put_serialized(&database.scope, "lazy:b", &[0xff, 0x0e, 0x06])
        .expect("seed corrupt second row");
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "exerciseSyncKvLazyList");
    assert_eq!(result["created"], true);
    assert_eq!(result["first"], json!(["lazy:a", "first"]));
    assert_eq!(result["creationError"], "");
    assert!(result["secondError"]
        .as_str()
        .is_some_and(|message| message.contains("deserialization")
            && message.contains("lazy:b")), "{result}");
}

#[test]
fn sync_kv_native_cursor_is_invalidated_and_finalized_with_its_cell() {
    let database = TestDatabase::new();
    storage::put(&database.scope, "a", "1");
    let first = storage::sync_list_start(
        &database.scope,
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .expect("start first cursor");
    let second = storage::sync_list_start(
        &database.scope,
        None,
        None,
        None,
        None,
        None,
        false,
    )
    .expect("start replacement cursor");

    assert!(storage::sync_list_next(first).is_err());
    assert_eq!(
        storage::sync_list_next(second)
            .expect("step replacement cursor")
            .map(|(key, _)| key),
        Some("a".to_string()),
    );
    storage::close(&database.scope);
    assert!(storage::sync_list_next(second).is_err());
}

#[test]
fn workerd_sql_restricts_reserved_names_case_insensitively() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlReservedNames"),
        json!({
            "blocked": [true, true, true, true, true],
            "ordinaryVirtualTableWorked": true,
        }),
    );
}

#[test]
fn workerd_sql_copies_resizable_array_buffer_bindings_before_cursor_reads() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "exerciseSqlResizableArrayBufferBindings",
        ),
        json!({
            "rabLength": 64,
            "rabBytesMatch": true,
            "viewLength": 32,
            "viewBytesMatch": true,
            "ordinaryLength": 8,
            "ordinaryBytesMatch": true,
        }),
    );
}

#[test]
fn workerd_sql_cursor_basics_match_object_raw_and_one_contracts() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlCursorBasics"),
        json!({
            "numberRows": [{"123": 123}],
            "rawRows": [[123]],
            "rawRemaining": 0,
            "singleBinding": 456,
            "multipleBindings": 579,
            "blobIsArrayBuffer": true,
            "blobBytes": [255],
            "manualRows": [
                {"done": false, "value": {"value": 1}},
                {"done": false, "value": {"value": "foo"}},
                {"done": false, "value": {"value": 3}},
                {"done": true},
            ],
            "arrayRows": [{"value": 1}, {"value": 2}],
            "remainingAfterArray": 0,
            "oneRow": {"foo": 123, "bar": "abc"},
            "remainingAfterOne": 0,
            "multipleError":
                "Expected exactly one result from SQL query, but got multiple results",
            "emptyError":
                "Expected exactly one result from SQL query, but got no results",
        }),
    );
}

#[test]
fn workerd_sql_cursor_counters_are_per_statement_and_advance_with_iteration() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlCursorCounters"),
        json!({
            "insertRowsWritten": 3,
            "selectRowsWritten": 0,
            "rowsRead": [1, 2, 3, 3, 3],
        }),
    );
}

#[test]
fn workerd_sql_cursor_steps_rows_lazily_across_the_v8_boundary() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "exerciseSqlCursorLaziness");
    assert_eq!(result["created"], true);
    assert_eq!(result["first"], json!({"value": 1}));
    assert_eq!(result["creationError"], "");
    assert!(
        result["secondError"]
            .as_str()
            .is_some_and(|message| message.contains("malformed JSON")),
        "{result}",
    );
}

#[test]
fn workerd_sql_cursors_can_be_interleaved_on_one_actor_connection() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlCursorInterleaving"),
        json!({
            "joined": [[1, "a"], [1, "b"], [2, "a"], [2, "b"]],
            "outerRowsRead": 2,
        }),
    );
}

#[test]
fn workerd_sql_prepared_statements_are_reusable_and_cursor_independent() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "exerciseSqlPreparedBasics");
    assert_eq!(result["firstRows"], json!([{"789": 789}]));
    assert_eq!(result["secondRows"], json!([{"789": 789}]));
    assert_eq!(result["boundRows"], json!([{"value": 456}]));
    assert!(result["bindingError"]
        .as_str()
        .is_some_and(|message| message.contains("Wrong number of parameter bindings")));
    assert_eq!(result["whitespaceRows"], json!([{"1": 1}]));
}

#[test]
fn workerd_sql_multi_statement_exec_streams_the_final_statement() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlMultiStatement"),
        json!({
            "rows": [{"value": 123}],
            "rowsWritten": 2,
            "preparedRows": [{"value": 2}],
            "boundRows": [{"value": 9}],
            "trailingCommentError": "SQL error: SQL code did not contain a statement",
        }),
    );
}

#[test]
fn workerd_sql_database_size_tracks_used_sqlite_pages() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "exerciseSqlDatabaseSize");
    assert_eq!(result["beforePositive"], true);
    assert_eq!(result["grewByPage"], true);
    assert_eq!(result["reclaimed"], true);
    assert!(result["growth"].as_u64().is_some_and(|growth| growth >= 4096));
}

#[test]
fn workerd_sql_ingest_executes_only_complete_statements() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "exerciseSqlIngest");
    assert_eq!(
        result["remainders"],
        json!([
            "    ",
            "",
            " SELECT 456",
            " SELECT 45",
            " SELECT ",
            " SELECT",
            " SELEC",
            " S",
            " ",
            "",
            "SELECT 123",
        ]),
    );
    assert_eq!(
        result["partial"],
        json!({
            "remainder": " INSERT INTO sql_ingest_rows VALUES (3, 'three')",
            "rowsWritten": 2,
            "statementCount": 2,
        }),
    );
    assert_eq!(result["trailingComment"], " -- trailing comment");
    assert!(result["syntaxErrors"]
        .as_array()
        .is_some_and(|errors| errors.iter().all(|error| error
            .as_str()
            .is_some_and(|error| error.to_ascii_lowercase().contains("syntax error")))));
    assert_eq!(result["streamRemainder"], "");
    assert_eq!(result["streamRowsWritten"], 3);
    assert_eq!(result["streamStatementCount"], 3);
    assert_eq!(
        result["rows"],
        json!([
            {"value": 1, "label": "one"},
            {"value": 2, "label": "two"},
            {"value": 4, "label": "😳"},
            {"value": 5, "label": "🫠"},
            {"value": 6, "label": "🔥😎🔥"},
        ]),
    );
}

#[test]
fn workerd_streaming_request_body_ingests_sql_incrementally() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let statements = (0..256)
        .map(|id| {
            format!(
                "INSERT INTO sql_streaming_ingest VALUES \
                 ({id}, 'row-{id}-😳-{}');",
                "x".repeat(384),
            )
        })
        .collect::<String>();
    const BODY_CHUNK_SIZE: usize = 64 * 1024;
    let emoji_offset = statements.find('😳').expect("input contains multibyte text");
    let comment_overhead = 3;
    let padding = (BODY_CHUNK_SIZE - 1 + BODY_CHUNK_SIZE
        - ((comment_overhead + emoji_offset) % BODY_CHUNK_SIZE))
        % BODY_CHUNK_SIZE;
    let input = format!("--{}\n{statements}", "p".repeat(padding));
    assert_eq!(
        input.as_bytes()
            .windows("😳".len())
            .position(|window| window == "😳".as_bytes())
            .expect("encoded input contains emoji")
            % BODY_CHUNK_SIZE,
        BODY_CHUNK_SIZE - 1,
    );

    let response = fetch_do(
        &mut worker,
        &database.scope,
        "https://example.test/streaming-ingestion",
        "POST",
        &input,
    );
    assert_eq!(response.status, 200);
    let result: serde_json::Value = serde_json::from_slice(&response.body).unwrap_or_else(|error| {
        panic!(
            "streaming response is JSON: {error}; body={:?}",
            String::from_utf8_lossy(&response.body),
        )
    });
    assert!(result["chunkCount"].as_u64().is_some_and(|count| count > 1));
    assert_eq!(result["rowsWritten"], 256);
    assert_eq!(result["statementCount"], 256);
    assert_eq!(result["remainder"], "");
    assert_eq!(result["count"], 256);
    assert_eq!(result["corrupted"], 0);
    assert!(result["first"]
        .as_str()
        .is_some_and(|value| value.starts_with("row-0-😳-")));
    assert!(result["last"]
        .as_str()
        .is_some_and(|value| value.starts_with("row-255-😳-")));
}

#[test]
fn workerd_sql_duplicate_columns_preserve_raw_rows_and_last_object_value() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlDuplicateColumns"),
        json!({
            "objectWidths": [5, 5, 5, 5],
            "duplicateValues": [7, 1, 7, 1],
            "columnsBefore": ["a", "b", "c", "c", "d", "e"],
            "columnsAfter": ["a", "b", "c", "c", "d", "e"],
            "rawRows": [
                [1, 2, 3, 7, 8, 9],
                [1, 2, 3, 1, 2, 3],
                [4, 5, 6, 7, 8, 9],
                [4, 5, 6, 1, 2, 3],
            ],
            "execColumns": ["a", "b", "c", "c", "d", "e"],
            "execRawWidth": 6,
            "emptyColumns": [],
        }),
    );
}

#[test]
fn workerd_sql_cursor_survives_parent_storage_collection() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlCursorLifetime"),
        json!({
            "rows": [{"value": 1}, {"value": 2}, {"value": 3}],
            "columns": ["value"],
            "preparedRows": [{"value": 4}, {"value": 5}],
            "preparedColumns": ["value"],
        }),
    );
}

#[test]
fn workerd_sql_enforces_compound_select_resource_limit() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(
        &mut worker,
        &database.scope,
        "exerciseSqlCompoundSelectLimit",
    );
    assert_eq!(result["withinLimit"], json!([1, 2, 3, 4, 5]));
    assert!(result["overLimitError"]
        .as_str()
        .is_some_and(|error| error.contains("too many terms in compound SELECT")));
}

#[test]
fn workerd_sql_enforces_connection_resource_budgets() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let result = rpc(&mut worker, &database.scope, "exerciseSqlResourceLimits");

    assert_eq!(result["columnsWithin"], 1);
    assert!(result["columnsOver"]
        .as_str()
        .is_some_and(|error| error.contains("too many columns")));
    assert_eq!(result["functionArgsWithin"], 255);
    assert!(result["functionArgsOver"]
        .as_str()
        .is_some_and(|error| error.contains("too many arguments")));
    assert_eq!(result["variablesWithin"], 100);
    assert!(result["variablesOver"]
        .as_str()
        .is_some_and(|error| error.contains("variable number must be between")));
    assert_eq!(result["likeWithin"], 0);
    assert!(result["likeOver"]
        .as_str()
        .is_some_and(|error| error.contains("LIKE or GLOB pattern too complex")));
    assert_eq!(result["sqlLengthWithin"], 1);
    assert!(result["sqlLengthOver"]
        .as_str()
        .is_some_and(|error| error.contains("string or blob too big")));
}

#[test]
fn workerd_sql_connection_limits_match_upstream_security_budgets() {
    let database = TestDatabase::new();
    for (category, expected) in [
        (rusqlite::ffi::SQLITE_LIMIT_LENGTH, 2_200_000),
        (rusqlite::ffi::SQLITE_LIMIT_SQL_LENGTH, 100_000),
        (rusqlite::ffi::SQLITE_LIMIT_COLUMN, 100),
        (rusqlite::ffi::SQLITE_LIMIT_EXPR_DEPTH, 100),
        (rusqlite::ffi::SQLITE_LIMIT_COMPOUND_SELECT, 5),
        (rusqlite::ffi::SQLITE_LIMIT_VDBE_OP, 25_000),
        (rusqlite::ffi::SQLITE_LIMIT_FUNCTION_ARG, 127),
        (rusqlite::ffi::SQLITE_LIMIT_ATTACHED, 0),
        (rusqlite::ffi::SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 50),
        (rusqlite::ffi::SQLITE_LIMIT_VARIABLE_NUMBER, 100),
        (rusqlite::ffi::SQLITE_LIMIT_TRIGGER_DEPTH, 10),
        (rusqlite::ffi::SQLITE_LIMIT_WORKER_THREADS, 0),
    ] {
        assert_eq!(
            storage::sql_limit_for_test(&database.scope, category)
                .expect("read SQLite connection limit"),
            expected,
            "SQLite limit category {category}",
        );
    }
}

#[test]
fn workerd_sql_fts5_search_helpers_vocab_and_triggers_match() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlFts"),
        json!({
            "stemmedIds": [1, 2],
            "rankedIds": [2, 1],
            "scoresOrdered": true,
            "highlights": [
                "This is the content of document <b>2</b> (of <b>2</b>).",
                "This is the contents of document 1 (of <b>2</b>).",
            ],
            "snippets": [
                "...document <b>2</b> (of <b>2</b>).",
                "...document 1 (of <b>2</b>).",
            ],
            "vocab": {
                "row": {"doc": 2, "cnt": 2},
                "col": {"col": "content", "doc": 2, "cnt": 2},
                "instances": 2,
            },
            "afterUpdate": [2],
            "afterDelete": [],
        }),
    );
}

#[test]
fn workerd_sql_check_and_foreign_key_constraints_are_transactional() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "exerciseSqlConstraints");
    assert!(result["checkError"]
        .as_str()
        .is_some_and(|error| error.contains("CHECK constraint failed")));
    assert!(result["alterCheckError"]
        .as_str()
        .is_some_and(|error| error.contains("CHECK constraint failed")));
    assert_eq!(
        result["quickCheck"],
        json!([
            {"quick_check": "CHECK constraint failed in sql_checks"},
            {"quick_check": "CHECK constraint failed in sql_checks"},
        ]),
    );
    assert_eq!(result["foreignKeysEnabled"], 1);
    assert!(result["immediateForeignKeyError"]
        .as_str()
        .is_some_and(|error| error.contains("FOREIGN KEY constraint failed")));
    assert!(result["deferredCommitError"]
        .as_str()
        .is_some_and(|error| error.contains("FOREIGN KEY constraint failed")));
    assert_eq!(result["rowsAfterFailedCommit"], json!([1]));
    assert_eq!(
        result["violations"],
        json!([{
            "table": "sql_fk_posts",
            "rowid": 3,
            "parent": "sql_fk_users",
            "fkid": 0,
        }]),
    );
    assert_eq!(result["repairedViolations"], json!([]));
}

#[test]
fn workerd_sqlite_full_poisoning_rolls_back_and_resets_on_reopen() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();
    let error = worker
        .dispatch_rpc(
            &database.scope,
            "exerciseSqlCriticalFull",
            "[]",
            &receiver,
        )
        .expect_err("critical SQL error breaks the event");
    let full_error = error.to_string();
    assert!(
        full_error.contains("database or disk is full"),
        "{full_error}",
    );

    drop(worker);
    storage::close(&database.scope);
    storage::open(
        &database.scope,
        database.path.to_str().expect("temporary path is UTF-8"),
    )
    .expect("reopen database after critical error");
    let mut recovered = test_worker(&database.scope, false);
    assert_eq!(
        rpc(&mut recovered, &database.scope, "sqlCriticalFullIds"),
        json!([1]),
    );
}

#[test]
fn workerd_sqlite_full_does_not_mask_explicit_rollback_error() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();
    let error = worker
        .dispatch_rpc(
            &database.scope,
            "exerciseSqlCriticalFullRollback",
            "[]",
            &receiver,
        )
        .expect_err("critical SQL error overrides the caught rollback error");
    assert!(
        error.to_string().contains("database or disk is full"),
        "{error:#}",
    );

    drop(worker);
    storage::close(&database.scope);
    storage::open(
        &database.scope,
        database.path.to_str().expect("temporary path is UTF-8"),
    )
    .expect("reopen database after critical rollback");
    let mut recovered = test_worker(&database.scope, false);
    assert_eq!(
        rpc(&mut recovered, &database.scope, "sqlCriticalRollbackIds"),
        json!([1]),
    );
}

#[test]
fn workerd_async_transaction_can_explicitly_roll_back_nested_writes() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlManualRollback"),
        json!({
            "result": "rolled back",
            "syncResult": "sync rolled back",
            "ids": [1],
        }),
    );
}

#[test]
fn workerd_async_manual_rollback_preserves_critical_sql_error() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();
    let error = worker
        .dispatch_rpc(
            &database.scope,
            "exerciseSqlCriticalFullAsyncRollback",
            "[]",
            &receiver,
        )
        .expect_err("critical SQL error breaks async rollback event");
    assert!(
        error.to_string().contains("database or disk is full"),
        "{error:#}",
    );

    drop(worker);
    storage::close(&database.scope);
    storage::open(
        &database.scope,
        database.path.to_str().expect("temporary path is UTF-8"),
    )
    .expect("reopen database after async critical rollback");
    let mut recovered = test_worker(&database.scope, false);
    assert_eq!(
        rpc(&mut recovered, &database.scope, "sqlCriticalAsyncIds"),
        json!([1]),
    );
}

#[test]
fn workerd_sql_statement_cache_reuses_idle_queries_and_survives_schema_changes() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseSqlStatementCache"),
        json!({
            "literal": [false, true, true],
            "computed": [false, true],
            "beforeAlterReused": false,
            "beforeAlterRows": [{"a": 1}],
            "afterAlterReused": true,
            "afterAlterRows": [{"a": 1, "b": null}],
            "overlapReused": false,
            "overlapRows": [{"value": 1}, {"value": 2}, {"value": 3}],
            "firstRows": [{"value": 1}, {"value": 2}, {"value": 3}],
            "afterBusyReused": true,
            "afterBusyRows": [{"value": 1}, {"value": 2}, {"value": 3}],
        }),
    );
}

#[test]
fn workerd_sql_authorizer_protects_transaction_and_process_boundaries() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "exerciseSqlAuthorization");
    assert_eq!(
        result["denied"],
        json!([true, true, true, true, true, true, true, true, true]),
    );
    assert!(result["denialMessages"]
        .as_array()
        .is_some_and(|messages| messages.iter().all(|message| message
            .as_str()
            .is_some_and(|message| message.to_ascii_lowercase().contains("not authorized")))));
    assert_eq!(result["dataVersionIsNumber"], true);
    assert_eq!(result["tableInfoName"], "value");
    assert_eq!(result["quickCheck"], "ok");
    assert_eq!(result["abs"], 123);
    assert_eq!(result["validBoolean"], 1);
    assert_eq!(result["optimizeAllowed"], true);
    assert_eq!(result["analyzeAllowed"], true);
}

#[test]
fn native_sql_cursors_finalize_on_exhaustion_and_cell_close() {
    let database = TestDatabase::new();
    storage::sql_exec(
        &database.scope,
        "CREATE TABLE cursor_lifecycle(value INTEGER); \
         INSERT INTO cursor_lifecycle VALUES (1), (2);",
        &[],
    )
    .expect("seed cursor rows");

    let (cursor, columns, first, _, _) =
        storage::sql_cursor_start(
            &database.scope,
            "SELECT value FROM cursor_lifecycle ORDER BY value",
            &[],
        )
        .expect("start cursor");
    assert_ne!(cursor, 0);
    assert_eq!(columns, vec!["value"]);
    assert_eq!(first, Some(vec![json!(1)]));
    assert_eq!(
        storage::sql_cursor_next(cursor).expect("second row").0,
        Some(vec![json!(2)]),
    );
    assert_eq!(
        storage::sql_cursor_next(cursor).expect("cursor exhaustion").0,
        None,
    );
    assert!(storage::sql_cursor_next(cursor).is_err());

    let (abandoned, _, _, _, _) =
        storage::sql_cursor_start(
            &database.scope,
            "SELECT value FROM cursor_lifecycle",
            &[],
        )
        .expect("start abandoned cursor");
    storage::close(&database.scope);
    assert!(storage::sql_cursor_next(abandoned).is_err());
}

#[test]
fn native_sql_statement_cache_is_bounded_and_cleared_with_its_cell() {
    let database = TestDatabase::new();
    let padding = "x".repeat(1024);
    for value in 0..1_100 {
        let query = format!("SELECT {value} AS value /* {padding} */");
        let (cursor, _, row, _, _) =
            storage::sql_cursor_start(&database.scope, &query, &[])
                .expect("prepare cache entry");
        assert_eq!(row, Some(vec![json!(value)]));
        assert_ne!(cursor, 0);
        assert_eq!(
            storage::sql_cursor_next(cursor)
                .expect("finish cached query")
                .0,
            None,
        );
    }

    let (entries, bytes, idle) =
        storage::sql_statement_cache_stats(&database.scope);
    assert!(entries < 1_100);
    assert!(bytes <= 1024 * 1024);
    assert_eq!(idle, entries);

    let newest = format!("SELECT 1099 AS value /* {padding} */");
    let (cursor, _, _, _, newest_reused) =
        storage::sql_cursor_start(&database.scope, &newest, &[])
            .expect("reuse newest cache entry");
    assert!(newest_reused);
    storage::sql_cursor_next(cursor).expect("finish newest query");

    let oldest = format!("SELECT 0 AS value /* {padding} */");
    let (cursor, _, _, _, oldest_reused) =
        storage::sql_cursor_start(&database.scope, &oldest, &[])
            .expect("recompile evicted oldest entry");
    assert!(!oldest_reused);
    storage::sql_cursor_next(cursor).expect("finish oldest query");
    let (cursor, _, _, _, oldest_reused_again) =
        storage::sql_cursor_start(&database.scope, &oldest, &[])
            .expect("reuse reinserted oldest entry");
    assert!(oldest_reused_again);
    storage::sql_cursor_next(cursor).expect("finish oldest query again");

    storage::close(&database.scope);
    assert_eq!(
        storage::sql_statement_cache_stats(&database.scope),
        (0, 0, 0),
    );
}

#[test]
fn reserved_sql_objects_cannot_be_read_mutated_or_dropped() {
    let database = TestDatabase::new();
    storage::close(&database.scope);
    let connection = rusqlite::Connection::open(&database.path).expect("open seed database");
    connection
        .execute_batch(
            "CREATE TABLE _cf_secret(value TEXT); \
             INSERT INTO _cf_secret VALUES ('hidden');",
        )
        .expect("seed reserved table before installing runtime authorizer");
    drop(connection);
    storage::open(
        &database.scope,
        database.path.to_str().expect("temporary path is UTF-8"),
    )
    .expect("reopen with runtime authorizer");

    for query in [
        "SELECT * FROM _cf_secret",
        "INSERT INTO _cf_secret VALUES ('other')",
        "UPDATE _cf_secret SET value='changed'",
        "DELETE FROM _cf_secret",
        "ALTER TABLE _cf_secret RENAME TO exposed",
        "DROP TABLE _cf_secret",
    ] {
        let error = storage::sql_exec(&database.scope, query, &[])
            .expect_err("reserved object access must be rejected");
        let error_lower = error.to_ascii_lowercase();
        assert!(
            error_lower.contains("not authorized") || error_lower.contains("prohibited"),
            "{error}",
        );
    }
}

#[test]
fn workerd_durable_object_ids_and_stubs_match_namespace_contract() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let result = rpc(&mut worker, &database.scope, "exerciseIds");

    assert_eq!(result["id"].as_str().map(str::len), Some(64));
    assert!(result["id"]
        .as_str()
        .is_some_and(|id| id.bytes().all(|byte| byte.is_ascii_hexdigit())));
    assert_eq!(
        result,
        json!({
            "id": result["id"],
            "name": "foo",
            "jurisdiction": null,
            "roundTripName": null,
            "roundTripEquals": true,
            "unique": true,
            "invalidLength": true,
            "invalidMac": true,
            "unsupportedJurisdiction": true,
            "nullJurisdiction": true,
            "getByNameIdentity": true,
            "stubName": "foo",
            "stubIdIdentity": true,
        }),
    );
}

#[test]
fn durable_object_ids_are_stable_per_script_and_isolated_between_scripts() {
    let database = TestDatabase::new();
    let mut first = test_worker_for_script(&database.scope, "script-a", false);
    let first_id = rpc(&mut first, &database.scope, "exerciseIds")["id"]
        .as_str()
        .expect("first ID")
        .to_string();

    let mut redeploy = test_worker_for_script(&database.scope, "script-a", false);
    let redeploy_id = rpc(&mut redeploy, &database.scope, "exerciseIds")["id"]
        .as_str()
        .expect("redeploy ID")
        .to_string();
    assert_eq!(redeploy_id, first_id);

    let mut other_script = test_worker_for_script(&database.scope, "script-b", false);
    let (_sender, receiver) = std::sync::mpsc::channel();
    let args = serde_json::to_string(&json!([first_id])).unwrap();
    let result = other_script
        .dispatch_rpc(&database.scope, "namespaceIdentity", &args, &receiver)
        .expect("check other script namespace");
    let result: serde_json::Value = serde_json::from_str(&result).expect("namespace result");
    assert_ne!(result["id"], redeploy_id);
    assert_eq!(result["acceptsCandidate"], false);
}

#[test]
fn workerd_durable_object_stub_dispatch_matches_remote_contract() {
    install_test_routes();
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let target_id = rpc(&mut worker, &database.scope, "stubTargetId")
        .as_str()
        .expect("stub target ID")
        .to_string();
    let target_scope = format!("RuntimeStorageDO:{target_id}");
    let _target_database = TestDatabase::for_scope(target_scope.clone());
    let (sender, receiver) = std::sync::mpsc::channel();
    let mut routes = test_routes().lock().unwrap();
    routes.insert(target_scope.clone(), sender.clone());
    routes.insert("*".to_string(), sender);
    drop(routes);

    assert_eq!(
        rpc_with_receiver(&mut worker, &database.scope, "exerciseStub", &receiver),
        json!({
            "keys": ["id", "name"],
            "name": "stub-target",
            "idIdentity": true,
            "stableIdentity": true,
            "foo": "foo from remote",
            "thisCheck": true,
            "fetch": "OK",
            "rejected": true,
            "nullishJurisdiction": true,
            "baz": "called baz",
            "keysAfterExtension": ["baz", "id", "name"],
        }),
    );

    drop(receiver);
    let mut routes = test_routes().lock().unwrap();
    routes.remove(&target_scope);
    routes.remove("*");
}

#[test]
fn workerd_named_id_survives_delete_all_and_isolate_restart() {
    let seed_database = TestDatabase::new();
    let mut seed_worker = test_worker(&seed_database.scope, false);
    let id = rpc(&mut seed_worker, &seed_database.scope, "exerciseIds")
        .get("id")
        .and_then(serde_json::Value::as_str)
        .expect("named ID")
        .to_string();
    drop(seed_worker);
    drop(seed_database);

    let scope = format!("RuntimeStorageDO:{id}");
    let database = TestDatabase::for_scope(scope.clone());
    storage::set_actor_name(&scope, "foo").expect("persist actor name");

    let mut worker = test_worker(&scope, false);
    worker.set_id_name(&scope, "foo").expect("inject actor name");
    assert!(worker.set_id_name(&scope, "bar").is_err());
    assert_eq!(
        rpc(&mut worker, &scope, "readContextId"),
        json!({ "id": id, "name": "foo" }),
    );
    rpc(&mut worker, &scope, "exerciseDeleteAll");
    drop(worker);

    storage::close(&scope);
    storage::open(
        &scope,
        database.path.to_str().expect("temporary path is UTF-8"),
    )
    .expect("reopen test database");
    let persisted_name = storage::get_actor_name(&scope)
        .expect("read actor name")
        .expect("actor name survived deleteAll");
    let mut reloaded_worker = test_worker(&scope, false);
    reloaded_worker
        .set_id_name(&scope, &persisted_name)
        .expect("inject persisted actor name");
    assert_eq!(
        rpc(&mut reloaded_worker, &scope, "readContextId"),
        json!({ "id": id, "name": "foo" }),
    );

    let (_sender, receiver) = std::sync::mpsc::channel();
    let (scheduled_at, retry) =
        storage::due_alarm_entry(&scope, i64::MAX).expect("preserved alarm");
    storage::begin_alarm_handler(&scope, scheduled_at);
    reloaded_worker
        .fire_alarm(&scope, retry, &receiver)
        .expect("alarm handler");
    storage::finish_alarm_handler(&scope, true, scheduled_at);
    assert_eq!(
        rpc(&mut reloaded_worker, &scope, "readAlarmIdName"),
        json!("foo"),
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
fn workerd_storage_deserialization_errors_include_actor_and_key() {
    let database = TestDatabase::new();
    storage::put_serialized(&database.scope, "corrupt", &[0xff, 0x0e, 0x06])
        .expect("seed corrupt V8 value");
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "readCorruptValue");
    assert_eq!(result["threw"], true);
    let message = result["message"].as_str().expect("error message");
    assert!(message.contains(&database.scope), "{message}");
    assert!(message.contains("corrupt"), "{message}");

    let sync_result = rpc(&mut worker, &database.scope, "readCorruptSyncValue");
    assert_eq!(sync_result["threw"], true);
    let sync_message = sync_result["message"].as_str().expect("sync error message");
    assert!(sync_message.contains(&database.scope), "{sync_message}");
    assert!(sync_message.contains("corrupt"), "{sync_message}");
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
