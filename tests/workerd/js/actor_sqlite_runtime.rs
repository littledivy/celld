// SPDX-License-Identifier: Apache-2.0
//
// Cells integration harness for Workerd-derived Durable Object storage cases.
// The JavaScript fixture runs through the real raw-rusty_v8 runtime and native
// storage ops, rather than calling Rust storage helpers directly.

use super::{
    init_engine_for_tests, next_do_request_id, parse_request_id, request_id_string, CellJob,
    Compat, DoCallReq, FetchRequest, RpcCallReq, Worker, WorkerConfig,
    WorkerConfigOptions,
};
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
// These process-global routes model the production router, but individual
// cases install and remove entries from the same map. Running those cases in
// parallel lets one teardown remove or shadow another case's route, turning a
// one-second cancellation assertion into the five-minute handler budget (or a
// permanently waiting subrequest). Production requests do not mutate a test
// route registry, so serialize only this fixture family.
static TEST_ROUTE_CASE: Mutex<()> = Mutex::new(());

fn lock_test_route_case() -> std::sync::MutexGuard<'static, ()> {
    TEST_ROUTE_CASE.lock().unwrap()
}

pub(super) fn test_routes(
) -> &'static Mutex<HashMap<String, std::sync::mpsc::Sender<CellJob>>> {
    TEST_ROUTES.get_or_init(|| Mutex::new(HashMap::new()))
}

#[test]
fn cancellation_request_ids_are_unique_and_lossless_across_the_js_http_boundary() {
    let first = next_do_request_id();
    let second = next_do_request_id();
    assert_ne!(first, second);
    assert_eq!(parse_request_id(&request_id_string(first)), Some(first));
    assert_eq!(parse_request_id(&request_id_string(second)), Some(second));
    assert_eq!(request_id_string(first).len(), 32);
}

/// Resolve a route for `scope`: exact match, then a per-class wildcard
/// (`Class:*`) for callers that cannot know the hashed id ahead of time, then
/// the global wildcard. Shared by the fetch and RPC routers — they had
/// diverged, so a class-wildcard route worked for `fetch()` but not for an
/// RPC method on the same object.
fn resolve_test_route(
    routes: &HashMap<String, std::sync::mpsc::Sender<CellJob>>,
    scope: &str,
) -> Option<std::sync::mpsc::Sender<CellJob>> {
    if let Some(route) = routes.get(scope) {
        return Some(route.clone());
    }
    if let Some((class, _)) = scope.split_once(':') {
        if let Some(route) = routes.get(&format!("{class}:*")) {
            return Some(route.clone());
        }
    }
    routes.get("*").cloned()
}

pub(super) fn install_test_routes() {
    INSTALL_TEST_ROUTES.call_once(|| {
        let (do_sender, mut do_receiver) =
            tokio::sync::mpsc::unbounded_channel::<DoCallReq>();
        super::set_do_call_tx(do_sender);
        std::thread::spawn(move || {
            while let Some(request) = do_receiver.blocking_recv() {
                let routes = test_routes().lock().unwrap();
                let route = resolve_test_route(&routes, &request.scope);
                drop(routes);
                let Some(route) = route else {
                    let _ = request
                        .reply
                        .send(Err(anyhow::anyhow!("no test route for {}", request.scope)));
                    continue;
                };
                if let (Some(request_id), Some(cancel)) =
                    (request.request_id, request.cancel)
                {
                    // Re-resolve the route when the abort fires rather than
                    // holding a Sender clone: a parked clone would keep the
                    // target's channel alive, so its recv-loop never ends and
                    // the test's join() hangs (holding TEST_ROUTE_CASE).
                    let scope_ = request.scope.clone();
                    std::thread::spawn(move || {
                        if cancel.blocking_recv().is_ok() {
                            let route =
                                resolve_test_route(&test_routes().lock().unwrap(), &scope_);
                            if let Some(route) = route {
                                let _ = route.send(CellJob::AbortFetch { request_id });
                            }
                        }
                    });
                }
                let _ = route.send(CellJob::Fetch {
                    request_id: request.request_id,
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
                let route = resolve_test_route(&routes, &request.scope);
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
        Self::open_with(scope, storage::open)
    }

    /// Like `new()`, but the connection routes through the fault-injection
    /// VFS so `sql.setWriteFaultForTest()` can fail its writes.
    fn with_fault_vfs() -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        Self::open_with(
            format!("RuntimeStorageDO:{sequence}"),
            storage::open_with_fault_vfs_for_test,
        )
    }

    fn open_with(
        scope: String,
        open: fn(&str, &str) -> anyhow::Result<()>,
    ) -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cells-workerd-js-storage-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        open(&scope, path.to_str().expect("temporary path is UTF-8"))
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

fn test_worker_for_script_with_owned(
    script_name: &str,
    delete_all_deletes_alarm: bool,
    owned: &[String],
) -> Worker {
    init_engine_for_tests();
    asyncrt::init();
    Worker::load(
        WorkerConfigOptions {
            src: include_str!("actor-sqlite-runtime.js").to_string(),
            script_name: script_name.to_string(),
            do_classes: vec![
                "RuntimeStorageDO".to_string(),
                "FailingInitializationDO".to_string(),
                "WebSocketHibernationDO".to_string(),
            ],
            bindings: vec![("NS".to_string(), "RuntimeStorageDO".to_string())],
            r2_bindings: Vec::new(),
            ai_binding: None,
            vars: Vec::new(),
            node: "test-node".to_string(),
            text: Vec::new(),
            compat: Compat {
                delete_all_deletes_alarm,
                // The upstream suites this fixture merges run with the js_rpc
                // compat flag (actor-stub-test.wd-test), and the fixture classes
                // deliberately do not extend DurableObject, exactly like
                // upstream's DurableObjectExample.
                js_rpc: true,
                fetcher_get_put_delete: false,
            },
        },
        owned,
    )
    .expect("load storage integration worker")
}

fn test_worker_for_script(
    scope: &str,
    script_name: &str,
    delete_all_deletes_alarm: bool,
) -> Worker {
    test_worker_for_script_with_owned(
        script_name,
        delete_all_deletes_alarm,
        &[scope.to_string()],
    )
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
    rpc_with_args(worker, scope, method, "[]", receiver)
}

fn rpc_with_args(
    worker: &mut Worker,
    scope: &str,
    method: &str,
    args: &str,
    receiver: &std::sync::mpsc::Receiver<CellJob>,
) -> serde_json::Value {
    let result = worker
        .dispatch_rpc(scope, method, args, receiver)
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
    fetch_do_with_headers(worker, scope, url, method, body, &[])
}

fn fetch_do_with_headers(
    worker: &mut Worker,
    scope: &str,
    url: &str,
    method: &str,
    body: &str,
    headers: &[(String, String)],
) -> super::HttpResponse {
    let (_sender, receiver) = std::sync::mpsc::channel();
    let (reply, result) = tokio::sync::oneshot::channel();
    worker.dispatch_to_and_reply(
        scope,
        FetchRequest {
            url,
            method,
            body: body.as_bytes(),
            headers,
            request_id: None,
        },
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
fn workerd_actor_kv_full_surface_runs_through_raw_v8() {
    // delete-all-deletes-alarm-test's sibling actor-kv-test: run the whole async
    // KV surface in one actor and assert every result. `manyKeys` excludes the
    // absent `testKey2` (multi-key get returns present keys only), `remaining`
    // proves deleteAll cleared the store, and `txn` proves a synchronous
    // transaction callback's return value flows back out.
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseActorKv"),
        json!({
            "missing": null,
            "manyKeys": ["foo2", "testKey1"],
            "manyFoo2": "bar2",
            "deleted": true,
            "afterDelete": null,
            "listedKeys": ["foo1", "foo2", "foo3", "foo4"],
            "remaining": 0,
            "hadAlarm": true,
            "alarmAfter": null,
            "txn": "test",
        }),
    );
}

#[test]
fn workerd_importable_exports_surface_runs_through_raw_v8() {
    // importable-exports-test: `cloudflare:workers` `exports` exposes the
    // module's own exports. The three DO classes appear as namespaces, the
    // `StoredStubGreeter` entrypoint class and the plain `marker` export by
    // value; `default` (the fetch entrypoint) is omitted; the surface
    // persists across `scheduler.wait()`. Namespace RPC itself is covered
    // by actor-stub-test.
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseExports"),
        json!({
            "keys": ["FailingInitializationDO", "RuntimeStorageDO", "StoredStubGreeter", "WebSocketHibernationDO", "marker"],
            "persistedAfterWait": ["FailingInitializationDO", "RuntimeStorageDO", "StoredStubGreeter", "WebSocketHibernationDO", "marker"],
            "hasNamespace": true,
            "idIsHex64": true,
            "idStable": true,
            "marker": { "hello": "world" },
            "defaultOmitted": true,
        }),
    );
}

#[test]
fn workerd_ctx_id_name_recovery_runs_through_raw_v8() {
    // server-test.c++ ctx.id.name cases: a unique id has no name; an
    // idFromName() name <= 1024 bytes is recovered on the actor as
    // ctx.id.name; a name > 1024 bytes is dropped (undefined) — matching
    // production, which "preserve[s] the name on the id, but only if it's
    // <= 1024 bytes" (server.c++). The full name still seeds the routing
    // hash, so the caller-side id keeps it and dispatch stays deterministic.
    let _route_case = lock_test_route_case();
    install_test_routes();
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    // Discover the three deterministic target scopes and route each one
    // specifically — a shared "*" route would clobber the concurrent
    // exerciseStub test.
    let targets = rpc(&mut worker, &database.scope, "idNameTargets");
    let scopes: Vec<String> = targets
        .as_array()
        .unwrap()
        .iter()
        .map(|id| format!("RuntimeStorageDO:{}", id.as_str().unwrap()))
        .collect();
    let (sender, receiver) = std::sync::mpsc::channel();
    {
        let mut routes = test_routes().lock().unwrap();
        for scope in &scopes {
            routes.insert(scope.clone(), sender.clone());
        }
    }

    assert_eq!(
        rpc_with_receiver(&mut worker, &database.scope, "exerciseIdName", &receiver),
        json!({
            "unique": "undefined",
            "short": "retained-name-123",
            "long": "undefined",
            "callerLongName": 1025,
            "longRoutesStably": true,
        }),
    );

    drop(receiver);
    let mut routes = test_routes().lock().unwrap();
    for scope in &scopes {
        routes.remove(scope);
    }
}

#[test]
fn workerd_api_rtti_durable_object_id_surface_is_exposed() {
    // api-rtti-test.c++ "ServiceWorkerGlobalScope": the generated API type
    // graph exposes DurableObjectId. Cells has no RTTI graph, so the JS
    // analog asserts the DurableObjectId surface on every id the runtime
    // hands out, that they share one type, and that equals() ties them
    // together. See cpp-ports/api-rtti-cases.md.
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(&mut worker, &database.scope, "exerciseDurableObjectIdSurface"),
        json!({
            "surface": true,
            "oneType": true,
            "equalsAcrossOrigins": true,
        }),
    );
}

#[test]
fn workerd_get_exported_handler_rejects_do_class_and_missing_entrypoints() {
    // worker-getexportedhandler-test.c++, dynamic-dispatch cases: resolving
    // an exported Durable Object class as a stateless entrypoint and
    // resolving a name with no export both throw Workerd's TypeErrors. Both
    // the fetch and RPC dispatch paths go through the same seam, and an
    // exported-but-unconfigured `extends DurableObject` class is recognized
    // too. See cpp-ports/worker-getexportedhandler-cases.md.
    init_engine_for_tests();
    asyncrt::init();
    let script = r#"
      import { DurableObject } from "cloudflare:workers";
      export class SomeActor extends DurableObject {}
      export class UnboundActor extends DurableObject {}
      export class ProbeDO extends DurableObject {
        async probe() {
          const message = async (f) => {
            try { await f(); return "no error"; }
            catch (e) {
              return e instanceof TypeError
                ? e.message : "not a TypeError: " + e;
            }
          };
          return {
            actorFetch:
              await message(() => this.env.TO_ACTOR.fetch("https://i/")),
            actorRpc: await message(() => this.env.TO_ACTOR.someMethod()),
            unboundFetch:
              await message(() => this.env.TO_UNBOUND.fetch("https://i/")),
            missingFetch:
              await message(() => this.env.TO_MISSING.fetch("https://i/")),
            missingRpc: await message(() => this.env.TO_MISSING.someMethod()),
          };
        }
      }
      export default { async fetch(req) { return new Response("ok"); } };
    "#;
    let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
    let database = TestDatabase::for_scope(format!("ProbeDO:{sequence}"));
    let entrypoint_service = |binding: &str, entrypoint: &str| {
        (
            binding.to_string(),
            "getexportedhandler-script".to_string(),
            Some(entrypoint.to_string()),
        )
    };
    let config = std::sync::Arc::new(
        WorkerConfig::new(WorkerConfigOptions {
            src: script.to_string(),
            script_name: "getexportedhandler-script".to_string(),
            do_classes: vec!["ProbeDO".to_string(), "SomeActor".to_string()],
            bindings: Vec::new(),
            r2_bindings: Vec::new(),
            ai_binding: None,
            vars: Vec::new(),
            node: "test-node".to_string(),
            text: Vec::new(),
            compat: Compat::default(),
        })
        .with_services(vec![
            entrypoint_service("TO_ACTOR", "SomeActor"),
            entrypoint_service("TO_UNBOUND", "UnboundActor"),
            entrypoint_service("TO_MISSING", "nonExistent"),
        ]),
    );
    let mut worker =
        Worker::load_config(config, std::slice::from_ref(&database.scope))
            .expect("load getexportedhandler worker");

    let do_class_message = |name: &str| {
        format!(
            "The entrypoint name {name} refers to a Durable Object class, \
             but the incoming request is trying to invoke it as a stateless \
             worker.",
        )
    };
    let missing_message = "The entrypoint name nonExistent was not found in \
                           this worker. Ensure the worker exports an \
                           entrypoint with that name.";
    assert_eq!(
        rpc(&mut worker, &database.scope, "probe"),
        json!({
            "actorFetch": do_class_message("SomeActor"),
            "actorRpc": do_class_message("SomeActor"),
            "unboundFetch": do_class_message("UnboundActor"),
            "missingFetch": missing_message,
            "missingRpc": missing_message,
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
fn workerd_sql_to_array_stops_materializing_after_heap_limit_condemnation() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "exerciseSqlToArrayHeapLimit",
        ),
        json!({
            "fiveRows": [
                {"v": 1},
                {"v": 2},
                {"v": 3},
                {"v": 4},
                {"v": 5},
            ],
            "nonEmptyError": "result set is too large to fit in memory",
            "emptyRows": [],
        }),
    );
}

#[test]
fn workerd_block_concurrency_while_allows_64_levels_and_rejects_65() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        worker
            .dispatch_rpc(
                &database.scope,
                "probeBlockConcurrencyAtDepth",
                "[63]",
                &std::sync::mpsc::channel().1,
            )
            .expect("depth 64 remains legal"),
        r#"{"threw":false,"message":""}"#,
    );
    assert_eq!(
        worker
            .dispatch_rpc(
                &database.scope,
                "probeBlockConcurrencyAtDepth",
                "[64]",
                &std::sync::mpsc::channel().1,
            )
            .expect("depth 65 is reported"),
        concat!(
            r#"{"threw":true,"message":"#,
            r#""blockConcurrencyWhile() calls are nested too deeply."}"#,
        ),
    );
    assert_eq!(
        worker
            .dispatch_rpc(
                &database.scope,
                "probeBlockConcurrencyAtDepth",
                "[0]",
                &std::sync::mpsc::channel().1,
            )
            .expect("limit rejection does not break the input gate"),
        r#"{"threw":false,"message":""}"#,
    );
}

#[test]
fn failed_concurrency_blocks_reset_only_in_memory_actor_state() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "concurrencyBlockGeneration",
        ),
        json!({"generation": 1, "marker": null}),
    );
    let (_sender, receiver) = std::sync::mpsc::channel();
    let error = worker
        .dispatch_rpc(
            &database.scope,
            "failConcurrencyBlock",
            "[]",
            &receiver,
        )
        .expect_err("failed critical section rejects its event");
    assert!(error.to_string().contains("test broken critical section"));
    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "concurrencyBlockGeneration",
        ),
        json!({"generation": 2, "marker": "persisted"}),
    );

    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "catchFailedConcurrencyBlock",
        ),
        json!(2),
    );
    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "concurrencyBlockGeneration",
        ),
        json!({"generation": 3, "marker": "persisted"}),
    );
}

#[test]
fn failed_constructor_concurrency_block_retries_with_a_fresh_actor() {
    let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
    let database = TestDatabase::for_scope(format!("FailingInitializationDO:{sequence}"));
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();

    let error = worker
        .dispatch_rpc(&database.scope, "status", "[]", &receiver)
        .expect_err("failed initialization rejects the first event");
    assert!(error.to_string().contains("test initialization failure"));
    assert_eq!(
        rpc(&mut worker, &database.scope, "status"),
        json!({"attempt": 2, "ready": true}),
    );
}

#[test]
fn stalled_concurrency_block_times_out_and_resets_the_actor() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();

    assert_eq!(
        worker
            .dispatch_rpc(
                &database.scope,
                "configureConcurrencyBlockTimeoutForTest",
                "[25]",
                &receiver,
            )
            .expect("configure short test timeout"),
        "1",
    );
    let error = worker
        .dispatch_rpc(
            &database.scope,
            "timeoutConcurrencyBlock",
            "[]",
            &receiver,
        )
        .expect_err("stalled critical section must time out");
    assert!(
        error.to_string().contains(
            "A call to blockConcurrencyWhile() in a Durable Object waited for too long. \
             The call was canceled and the Durable Object was reset."
        ),
        "{error:#}",
    );
    assert_eq!(
        rpc(
            &mut worker,
            &database.scope,
            "concurrencyBlockTimeoutGeneration",
        ),
        json!({"generation": 2, "marker": "persisted"}),
    );
}

#[test]
fn durable_object_abort_is_uncatchable_resets_and_discards_unflushed_writes() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();

    assert_eq!(
        rpc(&mut worker, &database.scope, "seedAbortState"),
        json!(1),
    );
    let error = worker
        .dispatch_rpc(&database.scope, "abortActor", "[]", &receiver)
        .expect_err("abort rejects the active event");
    assert!(error.to_string().contains("test abort reason"), "{error:#}");
    assert_eq!(
        rpc(&mut worker, &database.scope, "readAbortState"),
        json!({
            "generation": 2,
            "committed": "persisted",
            "unflushed": null,
        }),
    );

    let error = worker
        .dispatch_rpc(&database.scope, "catchActorAbort", "[]", &receiver)
        .expect_err("user code cannot catch actor termination");
    assert!(
        error.to_string().contains("test caught abort reason"),
        "{error:#}",
    );
    assert_eq!(
        rpc(&mut worker, &database.scope, "readAbortState"),
        json!({
            "generation": 3,
            "committed": "persisted",
            "unflushed": null,
        }),
    );
}

#[test]
fn workerd_process_exit_is_uncatchable_and_resets_the_actor() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();

    assert_eq!(
        rpc(&mut worker, &database.scope, "seedProcessExitState"),
        json!(1),
    );
    let error = worker
        .dispatch_rpc(&database.scope, "processExitActor", "[]", &receiver)
        .expect_err("process.exit rejects the active event");
    assert!(
        error
            .to_string()
            .contains("The Node.js process.exit(123)"),
        "{error:#}",
    );
    assert_eq!(
        rpc(&mut worker, &database.scope, "readProcessExitState"),
        json!({
            "generation": 2,
            "committed": "persisted",
            "unflushed": null,
            "finallyRan": null,
        }),
    );
}

#[test]
fn workerd_process_exit_during_module_evaluation_stops_evaluation() {
    init_engine_for_tests();
    asyncrt::init();
    let source = r#"
      process.exit(9999);
      throw new Error("code after process.exit must not run");
      export default { fetch() { return new Response("unreachable"); } };
    "#;
    let result = Worker::load(
        WorkerConfigOptions {
            src: source.to_string(),
            script_name: "process-exit-module-test".to_string(),
            do_classes: Vec::new(),
            bindings: Vec::new(),
            r2_bindings: Vec::new(),
            ai_binding: None,
            vars: Vec::new(),
            node: "test-node".to_string(),
            text: Vec::new(),
            compat: Compat::default(),
        },
        &[],
    );
    let error = match result {
        Ok(_) => panic!("process.exit must stop module evaluation"),
        Err(error) => error,
    };
    assert!(
        error
            .to_string()
            .contains("The Node.js process.exit(9999) API was called."),
        "{error:#}",
    );
    assert!(!error.to_string().contains("code after"), "{error:#}");
}

#[test]
fn workerd_process_exit_replaces_the_default_worker_isolate() {
    init_engine_for_tests();
    asyncrt::init();
    let source = r#"
      let requestCount = 0;
      let finallyRan = false;

      export default {
        fetch(request) {
          requestCount++;
          if (new URL(request.url).pathname === "/exit") {
            try {
              process.exit(123);
            } finally {
              finallyRan = true;
            }
          }
          return new Response(JSON.stringify({ requestCount, finallyRan }));
        },
      };
    "#;
    let mut worker = Worker::load(
        WorkerConfigOptions {
            src: source.to_string(),
            script_name: "process-exit-worker-test".to_string(),
            do_classes: Vec::new(),
            bindings: Vec::new(),
            r2_bindings: Vec::new(),
            ai_binding: None,
            vars: Vec::new(),
            node: "test-node".to_string(),
            text: Vec::new(),
            compat: Compat::default(),
        },
        &[],
    )
    .expect("load process-exit worker");

    let (reply, result) = tokio::sync::oneshot::channel();
    worker
        .fetch_and_reply("http://cell/exit", "GET", b"", &[], reply)
        .expect("replace the exited Worker isolate");
    let exit_result = result
        .blocking_recv()
        .expect("process-exit reply channel");
    let error = match exit_result {
        Ok(_) => panic!("process.exit must reject the active Worker event"),
        Err(error) => error,
    };
    assert!(
        error
            .to_string()
            .contains("The Node.js process.exit(123) API was called."),
        "{error:#}",
    );

    let (reply, result) = tokio::sync::oneshot::channel();
    worker
        .fetch_and_reply("http://cell/state", "GET", b"", &[], reply)
        .expect("keep the replacement Worker isolate healthy");
    let response = result
        .blocking_recv()
        .expect("post-exit reply channel")
        .expect("replacement isolate serves the next request");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&response.body)
            .expect("state response is JSON"),
        json!({
            "requestCount": 1,
            "finallyRan": false,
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

/// Shared driver for the injected critical-error cases: the exercise RPC must
/// fail the enclosing event with the canonical SQLite message even though the
/// fixture catches every JS error, and reopening the database must clear the
/// poison after the rollback left only the committed row.
fn assert_injected_critical_error(
    database: TestDatabase,
    exercise: &str,
    ids: &str,
    expected: &str,
) {
    let mut worker = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();
    let error = worker
        .dispatch_rpc(&database.scope, exercise, "[]", &receiver)
        .expect_err("critical SQL error breaks the event");
    storage::set_write_fault_for_test(false);
    assert!(error.to_string().contains(expected), "{error:#}");

    drop(worker);
    storage::close(&database.scope);
    storage::open(
        &database.scope,
        database.path.to_str().expect("temporary path is UTF-8"),
    )
    .expect("reopen database after injected critical error");
    let mut recovered = test_worker(&database.scope, false);
    assert_eq!(rpc(&mut recovered, &database.scope, ids), json!([1]));
}

#[test]
fn workerd_sqlite_interrupt_poisons_and_resets_on_reopen() {
    assert_injected_critical_error(
        TestDatabase::new(),
        "exerciseSqlCriticalInterrupt",
        "sqlCriticalInterruptIds",
        "interrupted",
    );
}

#[test]
fn workerd_sqlite_nomem_poisons_and_resets_on_reopen() {
    assert_injected_critical_error(
        TestDatabase::new(),
        "exerciseSqlCriticalNomem",
        "sqlCriticalNomemIds",
        "out of memory",
    );
}

#[test]
fn workerd_sqlite_ioerr_poisons_and_resets_on_reopen() {
    assert_injected_critical_error(
        TestDatabase::with_fault_vfs(),
        "exerciseSqlCriticalIoerr",
        "sqlCriticalIoerrIds",
        "disk I/O error",
    );
}

#[test]
fn workerd_sqlite_commit_time_ioerr_poisons_and_resets_on_reopen() {
    assert_injected_critical_error(
        TestDatabase::with_fault_vfs(),
        "exerciseSqlCommitIoerr",
        "sqlCommitIoerrIds",
        "disk I/O error",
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
            "getByNameEquivalent": true,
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
    let _route_case = lock_test_route_case();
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
            "freshEquivalentStub": true,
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

/// The shape `exerciseRpcClone` reports when every js-rpc structured-clone
/// slice survives the round trip. `fn_crossing` names the transport's stub
/// story: both the owned fast path and the routed host channel carry
/// functions as callable stub markers now — the routed dispatch re-enters
/// the origin isolate, where the isolate-tokened markers revive.
fn rpc_clone_ok(fn_crossing: &str) -> serde_json::Value {
    json!({
        "date": true,
        "undefinedSurvives": true,
        "voidReturn": true,
        "bigint": true,
        "mapSet": true,
        "bytes": true,
        "nestedUndefined": true,
        "cycle": true,
        "fnCrossing": fn_crossing,
    })
}

/// js-rpc-test slice: DO stub arguments and returns cross by V8 structured
/// clone. Routed flavor — the target scope is not owned, so every payload
/// rides `__rpc_call` and the host channel's clone bytes.
#[test]
fn structured_clone_do_rpc_survives_the_host_channel() {
    let _route_case = lock_test_route_case();
    install_test_routes();
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);
    let (_sender, resolve_receiver) = std::sync::mpsc::channel();
    let target_id = rpc_with_args(
        &mut worker,
        &database.scope,
        "rpcCloneTargetId",
        r#"["rpc-clone-routed"]"#,
        &resolve_receiver,
    );
    let target_scope =
        format!("RuntimeStorageDO:{}", target_id.as_str().expect("target id"));
    let _target_database = TestDatabase::for_scope(target_scope.clone());
    let (sender, receiver) = std::sync::mpsc::channel();
    test_routes().lock().unwrap().insert(target_scope.clone(), sender);

    assert_eq!(
        rpc_with_args(
            &mut worker,
            &database.scope,
            "exerciseRpcClone",
            r#"["rpc-clone-routed"]"#,
            &receiver,
        ),
        rpc_clone_ok("stub:42"),
    );

    drop(receiver);
    test_routes().lock().unwrap().remove(&target_scope);
}

/// Owned flavor — the target scope is owned by the calling isolate, so the
/// same payloads take the in-isolate `__dispatchRpc` fast path (still one
/// structured clone each way, like Workerd's same-isolate extract).
#[test]
fn structured_clone_do_rpc_survives_the_owned_fast_path() {
    let database = TestDatabase::new();
    let mut bootstrap = test_worker(&database.scope, false);
    let (_sender, receiver) = std::sync::mpsc::channel();
    let target_id = rpc_with_args(
        &mut bootstrap,
        &database.scope,
        "rpcCloneTargetId",
        r#"["rpc-clone-owned"]"#,
        &receiver,
    );
    drop(bootstrap);
    let target_scope =
        format!("RuntimeStorageDO:{}", target_id.as_str().expect("target id"));
    let _target_database = TestDatabase::for_scope(target_scope.clone());
    let owned = vec![database.scope.clone(), target_scope];
    let mut worker =
        test_worker_for_script_with_owned("workerd-test-script", false, &owned);

    assert_eq!(
        rpc_with_args(
            &mut worker,
            &database.scope,
            "exerciseRpcClone",
            r#"["rpc-clone-owned"]"#,
            &receiver,
        ),
        rpc_clone_ok("stub:42"),
    );
}

/// stub-storage-test slice: stored stubs revive in a fresh isolate. A
/// loopback service stub persists as entrypoint name + props and a
/// Durable Object stub as its HMAC'd id — never as a transient handle
/// id — so a restart re-mints working stubs from the row alone.
#[test]
fn workerd_stored_stubs_survive_isolate_restart() {
    let database = TestDatabase::new();
    {
        let mut worker = test_worker(&database.scope, false);
        assert_eq!(
            rpc(&mut worker, &database.scope, "storeDurableStubs"),
            json!(true),
        );
    }
    let mut worker = test_worker(&database.scope, false);
    assert_eq!(
        rpc(&mut worker, &database.scope, "useStoredStubs"),
        json!({
            "greeting": "Yo, Alice!",
            "peerIdMatches": true,
            "peerName": "stub-store-peer",
        }),
    );
}

#[test]
fn workerd_broken_stub_stays_broken_until_replaced() {
    let _route_case = lock_test_route_case();
    install_test_routes();
    let source_database = TestDatabase::new();
    let mut source_worker = test_worker(&source_database.scope, false);
    let target_id = rpc(&mut source_worker, &source_database.scope, "brokenStubTargetId")
        .as_str()
        .expect("broken stub target ID")
        .to_string();
    let target_scope = format!("RuntimeStorageDO:{target_id}");
    let (route_sender, route_receiver) = std::sync::mpsc::channel();
    test_routes()
        .lock()
        .unwrap()
        .insert(target_scope.clone(), route_sender.clone());

    let (ready_sender, ready_receiver) = std::sync::mpsc::channel();
    let target_scope_for_thread = target_scope.clone();
    let target_thread = std::thread::spawn(move || {
        let _database = TestDatabase::for_scope(target_scope_for_thread.clone());
        let mut worker = test_worker(&target_scope_for_thread, false);
        let (_unused_sender, event_receiver) = std::sync::mpsc::channel();
        ready_sender.send(()).unwrap();
        while let Ok(job) = route_receiver.recv() {
            match job {
                CellJob::Rpc {
                    scope,
                    name,
                    method,
                    args,
                    reply,
                } => {
                    if let Some(name) = name {
                        worker.set_id_name(&scope, &name).unwrap();
                    }
                    let result = worker.dispatch_rpc_data(&scope, &method, args, &event_receiver);
                    let _ = reply.send(result);
                }
                CellJob::Shutdown => break,
                _ => panic!("broken-stub route received a non-RPC job"),
            }
        }
    });
    ready_receiver.recv().unwrap();

    assert_eq!(
        rpc(
            &mut source_worker,
            &source_database.scope,
            "exerciseBrokenStub",
        ),
        json!({
            "beforeAbort": 0,
            "abortReason": "test abort reason",
            "brokenReason": "test abort reason",
            "replacementIsFresh": true,
            "afterReplacement": 0,
        }),
    );

    // Drop every sender before join so the target's recv-loop ends on
    // disconnect. A Shutdown job can be swallowed by dispatch_to_and_reply's
    // reentrant pump on the same receiver, leaving the outer loop blocked.
    test_routes().lock().unwrap().remove(&target_scope);
    drop(route_sender);
    target_thread.join().unwrap();
}

#[test]
fn workerd_process_exit_breaks_only_the_observing_stub_until_replaced() {
    let _route_case = lock_test_route_case();
    install_test_routes();
    let source_database = TestDatabase::new();
    let mut source_worker = test_worker(&source_database.scope, false);
    let target_id = rpc(
        &mut source_worker,
        &source_database.scope,
        "processExitStubTargetId",
    )
    .as_str()
    .expect("process-exit stub target ID")
    .to_string();
    let target_scope = format!("RuntimeStorageDO:{target_id}");
    let (route_sender, route_receiver) = std::sync::mpsc::channel();
    test_routes()
        .lock()
        .unwrap()
        .insert(target_scope.clone(), route_sender.clone());

    let (ready_sender, ready_receiver) = std::sync::mpsc::channel();
    let target_scope_for_thread = target_scope.clone();
    let target_thread = std::thread::spawn(move || {
        let _database = TestDatabase::for_scope(target_scope_for_thread.clone());
        let mut worker = test_worker(&target_scope_for_thread, false);
        let (_unused_sender, event_receiver) = std::sync::mpsc::channel();
        ready_sender.send(()).unwrap();
        while let Ok(job) = route_receiver.recv() {
            match job {
                CellJob::Rpc {
                    scope,
                    name,
                    method,
                    args,
                    reply,
                } => {
                    if let Some(name) = name {
                        worker.set_id_name(&scope, &name).unwrap();
                    }
                    let result = worker.dispatch_rpc_data(&scope, &method, args, &event_receiver);
                    let _ = reply.send(result);
                }
                CellJob::Shutdown => break,
                _ => panic!("process-exit route received a non-RPC job"),
            }
        }
    });
    ready_receiver.recv().unwrap();

    assert_eq!(
        rpc(
            &mut source_worker,
            &source_database.scope,
            "exerciseProcessExitBrokenStub",
        ),
        json!({
            "beforeExit": 0,
            "exitReason": "The Node.js process.exit(123) API was called.",
            "brokenReason": "The Node.js process.exit(123) API was called.",
            "replacementIsFresh": true,
            "afterReplacement": 0,
        }),
    );

    // Drop every sender before join so the target's recv-loop ends on
    // disconnect. A Shutdown job can be swallowed by dispatch_to_and_reply's
    // reentrant pump on the same receiver, leaving the outer loop blocked.
    test_routes().lock().unwrap().remove(&target_scope);
    drop(route_sender);
    target_thread.join().unwrap();
}

#[test]
fn workerd_abort_signal_cancels_a_routed_durable_object_fetch() {
    let _route_case = lock_test_route_case();
    install_test_routes();
    let source_database = TestDatabase::new();
    let mut source_worker = test_worker(&source_database.scope, false);
    let target_id = rpc(
        &mut source_worker,
        &source_database.scope,
        "requestSignalTargetId",
    )
    .as_str()
    .expect("request-signal target ID")
    .to_string();
    let target_scope = format!("RuntimeStorageDO:{target_id}");
    let (route_sender, route_receiver) = std::sync::mpsc::channel();
    test_routes()
        .lock()
        .unwrap()
        .insert(target_scope.clone(), route_sender.clone());

    let (ready_sender, ready_receiver) = std::sync::mpsc::channel();
    let target_scope_for_thread = target_scope.clone();
    let target_thread = std::thread::spawn(move || {
        let _database = TestDatabase::for_scope(target_scope_for_thread.clone());
        let mut worker = test_worker(&target_scope_for_thread, false);
        ready_sender.send(()).unwrap();
        while let Ok(job) = route_receiver.recv() {
            match job {
                CellJob::Fetch {
                    request_id,
                    scope,
                    name,
                    url,
                    method,
                    body,
                    headers,
                    reply,
                } => {
                    if let Some(name) = name {
                        worker.set_id_name(&scope, &name).unwrap();
                    }
                    worker.dispatch_to_and_reply(
                        &scope,
                        FetchRequest {
                            url: &url,
                            method: &method,
                            body: &body,
                            headers: &headers,
                            request_id,
                        },
                        &route_receiver,
                        reply,
                    );
                }
                CellJob::Shutdown => break,
                _ => panic!("request-signal route received an unexpected job"),
            }
        }
    });
    ready_receiver.recv().unwrap();

    assert_eq!(
        rpc(
            &mut source_worker,
            &source_database.scope,
            "exerciseRequestSignalCancellation",
        ),
        json!({
            "validState": {
                "aborted": false,
                "signalPresent": true,
            },
            "validAfterState": {
                "aborted": false,
                "reason": null,
            },
            "serverError": true,
            "errorState": {
                "aborted": false,
                "reason": null,
            },
            "errorName": "TimeoutError",
            "errorMessage": "The operation was aborted due to timeout",
            "state": {
                "aborted": true,
                "reason": "The client has disconnected",
            },
        }),
    );

    // Drop every sender before join so the target's recv-loop ends on
    // disconnect. A Shutdown job can be swallowed by dispatch_to_and_reply's
    // reentrant pump on the same receiver, leaving the outer loop blocked.
    test_routes().lock().unwrap().remove(&target_scope);
    drop(route_sender);
    target_thread.join().unwrap();
}

// The owned in-isolate fast path (`__cell.owned[scope]` in doFetch) must
// carry the same cancellation contract as the routed channel above: a
// completed nested call never spuriously aborts, an abandoned call rejects
// the caller with its own timeout reason, and the nested actor's
// `request.signal` aborts with the canonical disconnect message.
#[test]
fn workerd_abort_signal_cancels_an_owned_inline_durable_object_fetch() {
    let source_database = TestDatabase::new();
    let mut bootstrap = test_worker(&source_database.scope, false);
    let target_id = rpc(
        &mut bootstrap,
        &source_database.scope,
        "requestSignalInlineTargetId",
    )
    .as_str()
    .expect("request-signal inline target ID")
    .to_string();
    let target_scope = format!("RuntimeStorageDO:{target_id}");
    drop(bootstrap);
    let _target_database = TestDatabase::for_scope(target_scope.clone());
    let owned = vec![source_database.scope.clone(), target_scope];
    let mut worker =
        test_worker_for_script_with_owned("workerd-test-script", false, &owned);

    assert_eq!(
        rpc(
            &mut worker,
            &source_database.scope,
            "exerciseRequestSignalInlineCancellation",
        ),
        json!({
            "validState": {
                "aborted": false,
                "signalPresent": true,
            },
            "validAfterState": {
                "aborted": false,
                "reason": null,
            },
            "serverError": true,
            "errorState": {
                "aborted": false,
                "reason": null,
            },
            "errorName": "TimeoutError",
            "errorMessage": "The operation was aborted due to timeout",
            "state": {
                "aborted": true,
                "reason": "The client has disconnected",
            },
        }),
    );
}

#[test]
fn workerd_aborted_parent_request_does_not_abort_its_wait_until_subrequest() {
    let _route_case = lock_test_route_case();
    install_test_routes();
    let source_database = TestDatabase::new();
    let mut source_worker = test_worker(&source_database.scope, false);
    let ids = rpc(
        &mut source_worker,
        &source_database.scope,
        "requestSignalSubrequestIds",
    );
    let parent_scope = format!(
        "RuntimeStorageDO:{}",
        ids["parent"].as_str().expect("request-signal parent ID"),
    );
    let child_scope = format!(
        "RuntimeStorageDO:{}",
        ids["child"].as_str().expect("request-signal child ID"),
    );
    let (parent_sender, parent_receiver) = std::sync::mpsc::channel();
    let (child_sender, child_receiver) = std::sync::mpsc::channel();
    {
        let mut routes = test_routes().lock().unwrap();
        routes.insert(parent_scope.clone(), parent_sender.clone());
        routes.insert(child_scope.clone(), child_sender.clone());
    }

    let spawn_target = |
        scope: String,
        receiver: std::sync::mpsc::Receiver<CellJob>,
        ready: std::sync::mpsc::Sender<()>,
    | {
        std::thread::spawn(move || {
            let _database = TestDatabase::for_scope(scope.clone());
            let mut worker = test_worker(&scope, false);
            ready.send(()).unwrap();
            while let Ok(job) = receiver.recv() {
                match job {
                    CellJob::Fetch {
                        request_id,
                        scope,
                        name,
                        url,
                        method,
                        body,
                        headers,
                        reply,
                    } => {
                        if let Some(name) = name {
                            worker.set_id_name(&scope, &name).unwrap();
                        }
                        worker.dispatch_to_and_reply(
                            &scope,
                            FetchRequest {
                                url: &url,
                                method: &method,
                                body: &body,
                                headers: &headers,
                                request_id,
                            },
                            &receiver,
                            reply,
                        );
                    }
                    CellJob::Shutdown => break,
                    _ => panic!("request-signal subrequest route received an unexpected job"),
                }
            }
        })
    };
    let (parent_ready, parent_started) = std::sync::mpsc::channel();
    let (child_ready, child_started) = std::sync::mpsc::channel();
    let parent_thread = spawn_target(parent_scope.clone(), parent_receiver, parent_ready);
    let child_thread = spawn_target(child_scope.clone(), child_receiver, child_ready);
    parent_started.recv().unwrap();
    child_started.recv().unwrap();

    assert_eq!(
        rpc(
            &mut source_worker,
            &source_database.scope,
            "exerciseRequestSignalSubrequestIsolation",
        ),
        json!({
            "errorName": "TimeoutError",
            "errorMessage": "The operation was aborted due to timeout",
            "parentState": {
                "aborted": true,
                "reason": "The client has disconnected",
                "subrequestCompleted": true,
            },
            "childState": {
                "aborted": false,
                "completed": true,
                "signalPresent": true,
            },
        }),
    );

    // Drop every sender before join (see the single-route teardown note).
    {
        let mut routes = test_routes().lock().unwrap();
        routes.remove(&parent_scope);
        routes.remove(&child_scope);
    }
    drop(parent_sender);
    drop(child_sender);
    parent_thread.join().unwrap();
    child_thread.join().unwrap();
}

#[test]
fn workerd_canceling_response_reader_aborts_the_producing_request() {
    let _route_case = lock_test_route_case();
    install_test_routes();
    let source_database = TestDatabase::new();
    let mut source_worker = test_worker(&source_database.scope, false);
    let target_id = rpc(
        &mut source_worker,
        &source_database.scope,
        "requestSignalStreamTargetId",
    )
    .as_str()
    .expect("request-signal stream target ID")
    .to_string();
    let target_scope = format!("RuntimeStorageDO:{target_id}");
    let (route_sender, route_receiver) = std::sync::mpsc::channel();
    test_routes()
        .lock()
        .unwrap()
        .insert(target_scope.clone(), route_sender.clone());

    let (ready_sender, ready_receiver) = std::sync::mpsc::channel();
    let target_scope_for_thread = target_scope.clone();
    let target_thread = std::thread::spawn(move || {
        let _database = TestDatabase::for_scope(target_scope_for_thread.clone());
        let mut worker = test_worker(&target_scope_for_thread, false);
        ready_sender.send(()).unwrap();
        while let Ok(job) = route_receiver.recv() {
            match job {
                CellJob::Fetch {
                    request_id,
                    scope,
                    name,
                    url,
                    method,
                    body,
                    headers,
                    reply,
                } => {
                    if let Some(name) = name {
                        worker.set_id_name(&scope, &name).unwrap();
                    }
                    worker.dispatch_to_and_reply(
                        &scope,
                        FetchRequest {
                            url: &url,
                            method: &method,
                            body: &body,
                            headers: &headers,
                            request_id,
                        },
                        &route_receiver,
                        reply,
                    );
                }
                CellJob::Shutdown => break,
                _ => panic!("request-signal stream route received an unexpected job"),
            }
        }
    });
    ready_receiver.recv().unwrap();

    assert_eq!(
        rpc(
            &mut source_worker,
            &source_database.scope,
            "exerciseRequestSignalResponseCancellation",
        ),
        json!({
            "completed": "hello world",
            "completedState": {
                "aborted": false,
                "bodyCancelled": false,
                "reason": null,
            },
            "first": "hello world",
            "done": false,
            "state": {
                "aborted": true,
                "bodyCancelled": true,
                "reason": "The client has disconnected",
            },
        }),
    );

    // Drop every sender before join so the target's recv-loop ends on
    // disconnect. A Shutdown job can be swallowed by dispatch_to_and_reply's
    // reentrant pump on the same receiver, leaving the outer loop blocked.
    test_routes().lock().unwrap().remove(&target_scope);
    drop(route_sender);
    target_thread.join().unwrap();
}

#[test]
fn workerd_canceling_forwarded_response_reader_aborts_each_producing_request() {
    let _route_case = lock_test_route_case();
    install_test_routes();
    let source_database = TestDatabase::new();
    let mut source_worker = test_worker(&source_database.scope, false);
    let ids = rpc(
        &mut source_worker,
        &source_database.scope,
        "requestSignalForwardedStreamIds",
    );
    let forwarder_scope = format!(
        "RuntimeStorageDO:{}",
        ids["forwarder"]
            .as_str()
            .expect("request-signal stream forwarder ID"),
    );
    let target_scope = format!(
        "RuntimeStorageDO:{}",
        ids["target"]
            .as_str()
            .expect("request-signal stream target ID"),
    );
    let (forwarder_sender, forwarder_receiver) = std::sync::mpsc::channel();
    let (target_sender, target_receiver) = std::sync::mpsc::channel();
    {
        let mut routes = test_routes().lock().unwrap();
        routes.insert(forwarder_scope.clone(), forwarder_sender.clone());
        routes.insert(target_scope.clone(), target_sender.clone());
    }

    let spawn_target = |
        scope: String,
        receiver: std::sync::mpsc::Receiver<CellJob>,
        ready: std::sync::mpsc::Sender<()>,
    | {
        std::thread::spawn(move || {
            let _database = TestDatabase::for_scope(scope.clone());
            let mut worker = test_worker(&scope, false);
            ready.send(()).unwrap();
            while let Ok(job) = receiver.recv() {
                match job {
                    CellJob::Fetch {
                        request_id,
                        scope,
                        name,
                        url,
                        method,
                        body,
                        headers,
                        reply,
                    } => {
                        if let Some(name) = name {
                            worker.set_id_name(&scope, &name).unwrap();
                        }
                        worker.dispatch_to_and_reply(
                            &scope,
                            FetchRequest {
                                url: &url,
                                method: &method,
                                body: &body,
                                headers: &headers,
                                request_id,
                            },
                            &receiver,
                            reply,
                        );
                    }
                    CellJob::Shutdown => break,
                    _ => panic!("forwarded response route received an unexpected job"),
                }
            }
        })
    };
    let (forwarder_ready, forwarder_started) = std::sync::mpsc::channel();
    let (target_ready, target_started) = std::sync::mpsc::channel();
    let forwarder_thread =
        spawn_target(forwarder_scope.clone(), forwarder_receiver, forwarder_ready);
    let target_thread = spawn_target(target_scope.clone(), target_receiver, target_ready);
    forwarder_started.recv().unwrap();
    target_started.recv().unwrap();

    assert_eq!(
        rpc(
            &mut source_worker,
            &source_database.scope,
            "exerciseRequestSignalForwardedResponseCancellation",
        ),
        json!({
            "completed": "hello world",
            "completedForwarderState": {
                "aborted": false,
                "reason": null,
            },
            "completedTargetState": {
                "aborted": false,
                "bodyCancelled": false,
                "reason": null,
            },
            "first": "hello world",
            "done": false,
            "forwarderState": {
                "aborted": true,
                "reason": "The client has disconnected",
            },
            "targetState": {
                "aborted": true,
                "bodyCancelled": true,
                "reason": "The client has disconnected",
            },
        }),
    );

    // Drop every sender before join (see the single-route teardown note).
    {
        let mut routes = test_routes().lock().unwrap();
        routes.remove(&forwarder_scope);
        routes.remove(&target_scope);
    }
    drop(forwarder_sender);
    drop(target_sender);
    forwarder_thread.join().unwrap();
    target_thread.join().unwrap();
}

#[test]
fn workerd_canceling_inline_forwarded_response_aborts_each_request() {
    let source_database = TestDatabase::new();
    let mut bootstrap = test_worker(&source_database.scope, false);
    let ids = rpc(
        &mut bootstrap,
        &source_database.scope,
        "requestSignalInlineForwardedStreamIds",
    );
    let forwarder_scope = format!(
        "RuntimeStorageDO:{}",
        ids["forwarder"]
            .as_str()
            .expect("request-signal stream forwarder ID"),
    );
    let target_scope = format!(
        "RuntimeStorageDO:{}",
        ids["target"]
            .as_str()
            .expect("request-signal stream target ID"),
    );
    drop(bootstrap);
    let _forwarder_database = TestDatabase::for_scope(forwarder_scope.clone());
    let _target_database = TestDatabase::for_scope(target_scope.clone());
    let owned = vec![
        source_database.scope.clone(),
        forwarder_scope,
        target_scope,
    ];
    let mut worker =
        test_worker_for_script_with_owned("workerd-test-script", false, &owned);

    assert_eq!(
        rpc(
            &mut worker,
            &source_database.scope,
            "exerciseRequestSignalInlineForwardedResponseCancellation",
        ),
        json!({
            "completed": "hello world",
            "completedForwarderState": {
                "aborted": false,
                "reason": null,
            },
            "completedTargetState": {
                "aborted": false,
                "bodyCancelled": false,
                "reason": null,
            },
            "first": "hello world",
            "done": false,
            "forwarderState": {
                "aborted": true,
                "reason": "The client has disconnected",
            },
            "targetState": {
                "aborted": true,
                "bodyCancelled": true,
                "reason": "The client has disconnected",
            },
        }),
    );
}

#[test]
fn cross_node_proxy_preserves_streaming_response_backpressure() {
    use std::io::{Read, Write};

    asyncrt::init();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (release_sender, release_receiver) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).unwrap();
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\n\
                     x-cells-peer-version: {}\r\n\
                     x-celld-body-stream: 1\r\n\
                     transfer-encoding: chunked\r\n\
                     connection: close\r\n\r\n\
                     5\r\nhello\r\n",
                    crate::peer_auth::PROTOCOL_VERSION_TEXT,
                )
                .as_bytes(),
            )
            .unwrap();
        socket.flush().unwrap();
        release_receiver.recv().unwrap();
        socket.write_all(b"6\r\n world\r\n0\r\n\r\n").unwrap();
    });

    let client = reqwest::Client::new();
    let auth = crate::peer_auth::PeerAuth::new([7; 32], "stream-test").unwrap();
    let owner = crate::ownership::ResolvedOwner {
        node: "stream-owner".to_string(),
        addr: address.to_string(),
        expires_ms: u64::MAX,
        epoch: 1,
        peer_protocol: crate::peer_auth::PROTOCOL_VERSION,
    };
    let mut response = asyncrt::block_on(async {
        let storage_config = crate::control_plane::ManagedStorageConfig {
            bucket: "stream-test".to_string(),
            endpoint: "http://127.0.0.1:1".to_string(),
            region: "auto".to_string(),
            access_key_id: "stream-test".to_string(),
            secret_access_key: "stream-test".to_string(),
            session_token: None,
        };
        let storage = crate::s3(
            Some(&storage_config.endpoint),
            &storage_config.region,
            Some(&storage_config),
            false,
        )
        .await;
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            crate::proxy(
                crate::PeerClient {
                    http: &client,
                    auth: &auth,
                    storage: &storage,
                    bucket: &storage_config.bucket,
                },
                &owner,
                crate::DoRequest {
                    scope: "RuntimeStorageDO:test",
                    name: None,
                    url: "http://example.com/",
                    method: "GET",
                    body: b"",
                    headers: &[],
                    request_id: None,
                },
            ),
        )
        .await
        .expect("proxy returns after headers")
        .expect("streaming proxy response")
    });
    assert!(response.body.is_empty());
    assert!(!response
        .headers
        .iter()
        .any(|(name, _)| name == "x-celld-body-stream"));
    let mut stream = response.stream.take().expect("streaming body");
    release_sender.send(()).unwrap();
    let chunks = asyncrt::block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            let mut body = Vec::new();
            while let Some(chunk) = stream.recv().await {
                body.extend(chunk.expect("stream chunk"));
            }
            body
        })
        .await
        .expect("stream completes")
    });
    assert_eq!(chunks, b"hello world");
    server.join().unwrap();
}

#[test]
fn workerd_regular_and_hibernatable_websockets_use_distinct_event_paths() {
    let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
    let scope = format!("WebSocketHibernationDO:{sequence}");
    let _database = TestDatabase::for_scope(scope.clone());
    let mut worker = test_worker(&scope, false);
    let (_event_sender, event_receiver) = std::sync::mpsc::channel();
    let headers = vec![("Upgrade".to_string(), "websocket".to_string())];

    let response = fetch_do_with_headers(
        &mut worker,
        &scope,
        "http://example.com/",
        "GET",
        "",
        &headers,
    );
    assert_eq!(response.status, 101);
    let regular = response.ws.expect("regular WebSocket target");
    assert!(super::has_regular_websocket(&scope));
    let (regular_sender, mut regular_receiver) = tokio::sync::mpsc::unbounded_channel();
    super::ws_register(regular.id, regular_sender);
    worker
        .dispatch_ws(&scope, regular.id, "Hi from Worker!", &event_receiver)
        .expect("dispatch regular WebSocket message");
    match regular_receiver.try_recv().expect("regular message response") {
        super::WsOut::Text(message) => assert_eq!(message, "regular message from DO"),
        super::WsOut::Close(_, _) => panic!("regular message unexpectedly closed the socket"),
    }
    worker
        .dispatch_ws_closed(
            &scope,
            regular.id,
            1000,
            "bye from Worker!",
            true,
            &event_receiver,
        )
        .expect("dispatch regular WebSocket close");
    match regular_receiver.try_recv().expect("regular close response") {
        super::WsOut::Close(code, reason) => {
            assert_eq!(code, 1000);
            assert_eq!(reason, "regular close from DO");
        }
        super::WsOut::Text(_) => panic!("regular close unexpectedly sent a message"),
    }
    assert_eq!(
        rpc(&mut worker, &scope, "closeObservation"),
        json!({
            "kind": "regular",
            "code": 1000,
            "reason": "bye from Worker!",
            "wasClean": true,
        }),
    );
    super::ws_unregister(regular.id);
    assert!(!super::has_regular_websocket(&scope));

    let response = fetch_do_with_headers(
        &mut worker,
        &scope,
        "http://example.com/hibernation",
        "GET",
        "",
        &headers,
    );
    assert_eq!(response.status, 101);
    let hibernatable = response.ws.expect("hibernatable WebSocket target");
    assert!(!super::has_regular_websocket(&scope));
    let (hibernatable_sender, mut hibernatable_receiver) =
        tokio::sync::mpsc::unbounded_channel();
    super::ws_register(hibernatable.id, hibernatable_sender);
    assert_eq!(
        rpc(&mut worker, &scope, "socketInventory"),
        json!({
            "count": 1,
            "attachment": {"kind": "hibernation"},
        }),
    );

    drop(worker);
    let mut reactivated = test_worker(&scope, false);
    assert_eq!(
        rpc(&mut reactivated, &scope, "socketInventory"),
        json!({
            "count": 1,
            "attachment": {"kind": "hibernation"},
        }),
    );
    reactivated
        .dispatch_ws(
            &scope,
            hibernatable.id,
            "Hi from Worker!",
            &event_receiver,
        )
        .expect("dispatch hibernatable WebSocket message");
    match hibernatable_receiver
        .try_recv()
        .expect("hibernatable message response")
    {
        super::WsOut::Text(message) => {
            assert_eq!(message, "Hibernatable message from DO.");
        }
        super::WsOut::Close(_, _) => {
            panic!("hibernatable message unexpectedly closed the socket");
        }
    }
    reactivated
        .dispatch_ws_closed(
            &scope,
            hibernatable.id,
            1000,
            "bye from Worker!",
            true,
            &event_receiver,
        )
        .expect("dispatch hibernatable WebSocket close");
    match hibernatable_receiver
        .try_recv()
        .expect("hibernatable close response")
    {
        super::WsOut::Close(code, reason) => {
            assert_eq!(code, 1000);
            assert_eq!(reason, "Hibernatable close from DO");
        }
        super::WsOut::Text(_) => {
            panic!("hibernatable close unexpectedly sent a message");
        }
    }
    assert_eq!(
        rpc(&mut reactivated, &scope, "closeObservation"),
        json!({
            "kind": "hibernatable",
            "code": 1000,
            "reason": "bye from Worker!",
            "wasClean": true,
        }),
    );
    super::ws_unregister(hibernatable.id);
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
        // alarmBefore confirms the alarm was set and readable; the absent `value`
        // confirms deleteAll() cleared KV; alarm==123456 confirms the default
        // (flag off) preserves the alarm.
        json!({
            "alarmBefore": 123456,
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
        // Flag on: deleteAll() also deletes the alarm (alarm==null), while KV is
        // still cleared (absent `value`).
        json!({
            "alarmBefore": 123456,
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
fn workerd_scheduled_alarm_can_wake_the_request_that_armed_it() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "waitForScheduledAlarm");
    assert_eq!(result["observedScheduledTime"], result["scheduledTime"]);
    assert_eq!(result["retryCount"], 0);
    assert_eq!(result["isRetry"], false);
    assert_eq!(result["alarmAfterHandler"], serde_json::Value::Null);
    assert!(
        result["firedAt"].as_i64().expect("alarm fire time")
            >= result["scheduledTime"].as_i64().expect("scheduled time"),
        "{result}",
    );
}

#[test]
fn workerd_alarm_deadline_refreshes_after_an_async_boundary() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(
        &mut worker,
        &database.scope,
        "waitForScheduledAlarmAfterAsyncBoundary",
    );
    assert_eq!(result["observedScheduledTime"], result["scheduledTime"]);
    assert_eq!(result["alarmAfterHandler"], serde_json::Value::Null);
}

#[test]
fn workerd_delete_alarm_before_and_during_handler_prevents_a_second_alarm() {
    let database = TestDatabase::new();
    let mut worker = test_worker(&database.scope, false);

    let result = rpc(&mut worker, &database.scope, "waitForAlarmDeletion");
    assert_eq!(result["observedDuringHandler"], serde_json::Value::Null);
    assert_eq!(result["deletedBeforeRunning"], serde_json::Value::Null);
    assert_eq!(result["alarmsTriggered"], 1);
    assert_eq!(result["alarmAfterHandler"], serde_json::Value::Null);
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
