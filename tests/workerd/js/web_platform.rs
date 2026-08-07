// SPDX-License-Identifier: Apache-2.0
//
// Cells harness for Workerd's Web-platform (non-Durable-Object) test suites.
//
// Each upstream suite is a module of named `{ test() }` exports and imports
// `node:assert`. The runner appended below enumerates those exports through
// `cloudflare:workers` `exports` — so the vendored file is used verbatim,
// with no edits to keep it diffable against upstream — and reports one status
// per exported group.
//
// A group that Cells does not implement is recorded as a FAIL string and
// listed in the suite's case ledger rather than silently skipped.

use super::{init_engine_for_tests, Worker};
use crate::{asyncrt, storage};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

static NEXT_SUITE: AtomicU64 = AtomicU64::new(1);

/// Durable Object calls route through the process-global test route map
/// keyed by `{class}:*`, so two suites configuring the same DO class
/// name must not run concurrently — the second registration would steal
/// the first suite's dispatches. Suites that share a class name hold
/// this lock for their whole run.
static SHARED_DO_CLASS_SUITES: Mutex<()> = Mutex::new(());

fn shared_do_class_guard() -> std::sync::MutexGuard<'static, ()> {
    SHARED_DO_CLASS_SUITES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Suites bind services to themselves, so they need a stable script name.
const SUITE_SCRIPT: &str = "web-platform-suite";

/// Appended to each vendored suite. `exports` omits `default`, and the
/// harness namespace itself has no `test`, so only upstream groups run.
const RUNNER: &str = r#"
import {
  exports as __selfExports,
  DurableObject as __DurableObject,
} from "cloudflare:workers";
const __groups = () => Object.keys(__selfExports).filter((name) => {
  const group = __selfExports[name];
  return group && typeof group.test === "function";
});
const __running = new Map();
// Extends the base class so the harness's own RPC transport works without
// the js_rpc compat flag; aliased import so suites importing DurableObject
// themselves do not collide.
export class SuiteDO extends __DurableObject {
  groups() { return __groups(); }
  // The actor scope a binding+name resolves to, so the harness can open that
  // Durable Object's database on the isolate's own thread (the registry is
  // thread-local, so opening it anywhere else is invisible).
  doScope(binding, name) {
    return __cell.env[binding].idFromName(name)._scope();
  }
  // Groups run in two fetch phases so their stack shape matches Workerd's,
  // where tests are invoked from C++: /start fires the test through a
  // bound-function microtask trampoline (no JS caller frames) and does NOT
  // await it (no `at async` continuation frames while the body runs);
  // /result then awaits the stored promise. Several groups assert on stack
  // shape (inspect of Error stacks, breakLength thresholds on them).
  //
  // Fetch events rather than RPC on purpose: once a fetch event's waitUntil
  // work settles its region drops whatever ops are still pending, while a DO
  // RPC drains them all. A group that deliberately abandons a hung handler
  // (request-signal cancellation) leaves that handler's eternal timers
  // behind, and draining those would pin the dispatch until the handler
  // budget expires.
  async fetch(request) {
    const [, phase, name] = new URL(request.url).pathname.split("/");
    if (phase === "start") {
      // The real env and an execution context: suites reach for bindings and
      // ctx.waitUntil, and an empty object makes those undefined rather than
      // failing loudly. waitUntil work joins the drain below, so it settles
      // before /result reports.
      const waits = [];
      const ctx = {
        waitUntil(promise) {
          waits.push(Promise.resolve(promise).catch(() => {}));
        },
        passThroughOnException() {},
        // Workerd's test controller hands groups a real
        // ExecutionContext; suites like stub-storage-test reach its
        // loopback exports surface and default (empty) props.
        get exports() {
          const event = __beginEvent();
          __endEvent();
          return event.exports;
        },
        props: {},
      };
      const promise = Promise.resolve().then(
        __selfExports[name].test.bind(
          __selfExports[name], null, __cell.env, ctx));
      // A rejection before /result attaches must not trip the engine's
      // unhandled-rejection signal; the no-op sink is a plain callback, so it
      // adds no async frame.
      waits.push(promise.catch(() => {}));
      __running.set(name, promise);
      // Keep this event open until the group and its waitUntil work settle;
      // entries appended while draining are picked up by the index walk. The
      // gate touches the group promise only through plain callbacks — an
      // `await` (or allSettled) on it would thread `at async` frames into
      // stacks the inspect groups assert on.
      globalThis.__registerWaitUntil(new Promise((resolve) => {
        let index = 0;
        const step = () => {
          if (index === waits.length) { resolve(); return; }
          waits[index++].then(step, step);
        };
        step();
      }));
      return new Response("started");
    }
    const promise = __running.get(name);
    __running.delete(name);
    try {
      await promise;
      return new Response("pass");
    } catch (error) {
      return new Response("FAIL: " +
        ((error && (error.stack || error.message)) || String(error)));
    }
  }
}
// A suite's own default export (hoisted to __defaultSuite) may be a fetch
// or scheduled handler its service bindings target — or a class extending
// WorkerEntrypoint (js-rpc-test's DefaultService); delegate so those
// bindings work.
import { WorkerEntrypoint as __WorkerEntrypoint } from "cloudflare:workers";
export default {
  fetch(request, env, ctx) {
    const suite = __selfExports.__defaultSuite;
    if (typeof suite === "function" &&
        suite.prototype instanceof __WorkerEntrypoint)
      return new suite(ctx, env).fetch(request);
    if (suite && typeof suite.fetch === "function")
      return suite.fetch(request, env, ctx);
    return new Response("ok");
  },
  scheduled(ctrl, env, ctx) {
    const suite = __selfExports.__defaultSuite;
    if (suite && typeof suite.scheduled === "function")
      return suite.scheduled(ctrl, env, ctx);
  },
};
"#;

/// Modules Cells really implements, so a suite importing one is meaningfully
/// tested. Everything else resolves to the `__nodeStub` pass-through proxy,
/// under which assertions silently succeed — a suite importing such a module
/// would report green while testing nothing, which is how `node:assert`
/// itself hid before it was implemented. Extend this as modules land.
const REAL_MODULES: &[&str] = &[
    "assert",
    "assert/strict",
    "async_hooks",
    "timers/promises",
    "test",
    "events",
    "util",
    "path",
    "buffer",
    "crypto",
    "stream",
    "stream/promises",
    "stream/web",
    "stream/consumers",
];

/// Refuse to run a suite that imports a module Cells only stubs. Bare and
/// `node:`-prefixed specifiers are both checked: Workerd suites use each form,
/// and a bare `util` would otherwise slip past. `stubbed_ok` allows a suite to
/// import a listed stub anyway — only for suites where every group touching it
/// fails loudly and is ledgered (a stub import must never turn a group green).
fn reject_stubbed_imports(source: &str, stubbed_ok: &[&str]) {
    for line in source.lines() {
        let line = line.trim_start();
        if !line.starts_with("import") {
            continue;
        }
        let Some(rest) = line.split(" from ").nth(1) else { continue };
        let spec = rest.trim().trim_matches(|c| c == '\'' || c == '"' || c == ';');
        // Relative imports and cloudflare: builtins are not node modules.
        if spec.starts_with('.') || spec.starts_with("cloudflare:") {
            continue;
        }
        let bare = spec.strip_prefix("node:").unwrap_or(spec);
        if REAL_MODULES.contains(&bare) || stubbed_ok.contains(&bare) {
            continue;
        }
        panic!(
            "suite imports {spec}, which Cells only stubs — assertions from a \
             stubbed module silently succeed. Implement it before porting.",
        );
    }
}

/// Some suites are shaped `export default { test() {…} }` rather than named
/// groups, or `export default class X …` (js-rpc-test). `exports`
/// deliberately omits `default`, and the appended runner declares its own,
/// so rename it to a named export. The vendored file on disk is untouched;
/// this is an in-memory transform.
fn hoist_default_export(source: &str) -> String {
    const PREFIX: &str = "export default {";
    const CLASS_PREFIX: &str = "export default class ";
    let mut class_name = None;
    let mut out = String::with_capacity(source.len() + 64);
    for line in source.lines() {
        if let Some(rest) = line.strip_prefix(PREFIX) {
            out.push_str("export const __defaultSuite = {");
            out.push_str(rest);
        } else if let Some(rest) = line.strip_prefix(CLASS_PREFIX) {
            out.push_str("export class ");
            out.push_str(rest);
            class_name =
                Some(rest.split([' ', '{']).next().unwrap().to_string());
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    if let Some(name) = class_name {
        out.push_str(&format!("export const __defaultSuite = {name};\n"));
    }
    out
}

/// Extra bindings a suite needs, mirroring its upstream `.wd-test` config.
#[derive(Default)]
struct SuiteBindings {
    /// Durable Object classes the suite exports, and their `env` names.
    do_classes: Vec<String>,
    do_bindings: Vec<(String, String)>,
    /// `[[services]]` as (binding, target script, entrypoint). A target of
    /// `SUITE_SCRIPT` is the suite itself (in-isolate fast path); any other
    /// script must appear in `workers` below.
    services: Vec<(String, String, Option<String>)>,
    /// (binding, id name) pairs the suite instantiates, so their databases can
    /// be opened before the groups run.
    do_instances: Vec<(String, String)>,
    /// `json = "..."` bindings from the `.wd-test`, injected verbatim as JS
    /// expressions onto the suite's `env`.
    env_json: Vec<(String, String)>,
    /// Stubbed modules this suite may import anyway; see
    /// `reject_stubbed_imports`.
    stubbed_ok: Vec<&'static str>,
    /// Worker scripts co-hosted alongside the suite, so `[[services]]` can
    /// target scripts other than the suite's own. Each runs its own isolate
    /// on its own thread; the process-wide service router dispatches to it
    /// by script name.
    workers: Vec<ExtraWorker>,
    /// The suite worker's compatibility switches, mirroring the upstream
    /// `.wd-test` `compatibilityFlags`.
    compat: crate::js::Compat,
    /// Grant the suite an `env.loader` Worker Loader binding.
    loader: bool,
}

/// One co-hosted worker script, mirroring an additional `services` entry in
/// the upstream `.wd-test`.
struct ExtraWorker {
    script: String,
    source: String,
    /// The co-hosted worker's own `[[services]]`, if any.
    services: Vec<(String, String, Option<String>)>,
}

type HttpReply =
    tokio::sync::oneshot::Sender<anyhow::Result<super::HttpResponse>>;
type SvcRoutes = HashMap<String, std::sync::mpsc::Sender<SvcJob>>;

/// A job for a co-hosted worker's thread. Reply senders are forwarded from
/// the runtime's service-binding requests unchanged.
enum SvcJob {
    Fetch {
        url: String,
        method: String,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
        reply: HttpReply,
    },
    Rpc {
        entrypoint: String,
        method: String,
        args: Vec<u8>,
        reply: tokio::sync::oneshot::Sender<anyhow::Result<Vec<u8>>>,
    },
}

static SVC_ROUTES: OnceLock<Mutex<SvcRoutes>> = OnceLock::new();
static INSTALL_SVC_ROUTES: Once = Once::new();

fn svc_routes() -> &'static Mutex<SvcRoutes> {
    SVC_ROUTES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Install the process-wide service-binding router. Cross-script
/// `env.NAME.fetch()` and entrypoint RPC arrive on the runtime's global
/// channels (`__svc_call` / `__svc_rpc`); this routes them to co-hosted
/// workers by script name. Caller-abandonment cancellation is not modelled —
/// no vendored suite exercises it through this seam.
fn install_svc_routes() {
    INSTALL_SVC_ROUTES.call_once(|| {
        let (sender, mut receiver) =
            tokio::sync::mpsc::unbounded_channel::<super::SvcCallReq>();
        super::set_svc_call_tx(sender);
        std::thread::spawn(move || {
            while let Some(request) = receiver.blocking_recv() {
                let route =
                    svc_routes().lock().unwrap().get(&request.script).cloned();
                let Some(route) = route else {
                    let _ = request.reply.send(Err(anyhow::anyhow!(
                        "no co-hosted worker for script {}",
                        request.script,
                    )));
                    continue;
                };
                let _ = route.send(SvcJob::Fetch {
                    url: request.url,
                    method: request.method,
                    body: request.body,
                    headers: request.headers,
                    reply: request.reply,
                });
            }
        });

        let (sender, mut receiver) =
            tokio::sync::mpsc::unbounded_channel::<super::SvcRpcReq>();
        super::set_svc_rpc_tx(sender);
        std::thread::spawn(move || {
            while let Some(request) = receiver.blocking_recv() {
                let route =
                    svc_routes().lock().unwrap().get(&request.script).cloned();
                let Some(route) = route else {
                    let _ = request.reply.send(Err(anyhow::anyhow!(
                        "no co-hosted worker for script {}",
                        request.script,
                    )));
                    continue;
                };
                let _ = route.send(SvcJob::Rpc {
                    entrypoint: request.entrypoint,
                    method: request.method,
                    args: request.args,
                    reply: request.reply,
                });
            }
        });
    });
}

/// Host one co-hosted worker on its own thread. Dropping the returned sender
/// ends the loop and drops the isolate on that thread.
fn spawn_extra_worker(
    config: std::sync::Arc<crate::js::WorkerConfig>,
) -> std::sync::mpsc::Sender<SvcJob> {
    let (sender, receiver) = std::sync::mpsc::channel::<SvcJob>();
    std::thread::spawn(move || {
        asyncrt::init();
        let mut worker = Worker::load_config(config, &[])
            .expect("load co-hosted suite worker");
        for job in receiver {
            match job {
                SvcJob::Fetch { url, method, body, headers, reply } => {
                    // An Err is a failed post-exit isolate reload; dropping
                    // the loop drops later callers' reply channels, which
                    // reject rather than hang.
                    if worker
                        .fetch_and_reply(&url, &method, &body, &headers, reply)
                        .is_err()
                    {
                        break;
                    }
                }
                SvcJob::Rpc { entrypoint, method, args, reply } => {
                    let _ = reply.send(worker.dispatch_entrypoint_rpc(
                        &entrypoint, &method, args,
                    ));
                }
            }
        }
    });
    sender
}

/// Load one vendored suite and run every exported group.
fn run_suite(source: &str) -> serde_json::Map<String, serde_json::Value> {
    run_suite_with(source, SuiteBindings::default())
}

/// A suite's worker, and the pump that serves the Durable Object calls the
/// suite routes back to it.
///
/// The suite and its DOs share one isolate, and a DO call leaves through the
/// host `__do_call` seam and comes back as an event. That used to resolve
/// inside the caller's own run loop, which is why a receiver threaded into
/// the dispatcher was enough; events are separate entries now, so the caller
/// must be suspended — not blocking — while its own DO call runs.
///
/// Current-thread, so every turn and every storage call stays on the test's
/// thread, which is what `storage::install_for_test` stands in for an
/// isolate to serve.
struct SuiteWorker {
    runtime: tokio::runtime::Runtime,
    worker: std::sync::Arc<crate::pool::Slot>,
    pump: Option<tokio::task::JoinHandle<()>>,
}

impl SuiteWorker {
    fn new(
        worker: Worker,
        routed: Option<tokio::sync::mpsc::UnboundedReceiver<crate::js::CellJob>>,
    ) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("suite runtime");
        let worker = crate::pool::Slot::for_test(worker);
        let serving = worker.clone();
        let pump = routed.map(|mut routed| {
            runtime.spawn(async move {
                while let Some(job) = routed.recv().await {
                    tokio::spawn(crate::runtime::drive_cell(serving.clone(), job, None));
                }
            })
        });
        SuiteWorker {
            runtime,
            worker,
            pump,
        }
    }

    fn rpc(&self, scope: &str, method: &str, args: &str) -> anyhow::Result<String> {
        let worker = self.worker.clone();
        let job_scope = scope.to_string();
        let method = method.to_string();
        let args = args.to_string();
        self.runtime.block_on(async move {
            let (reply, receive) = tokio::sync::oneshot::channel();
            tokio::spawn(crate::runtime::drive_cell(
                worker,
                crate::js::CellJob::Rpc {
                    scope: job_scope,
                    name: None,
                    method,
                    args: crate::js::RpcData::Json(args),
                    reply,
                },
                None,
            ));
            let outcome = receive
                .await
                .map_err(|_| anyhow::anyhow!("suite dropped the RPC reply"))??;
            match outcome.data {
                crate::js::RpcData::Json(json) => anyhow::Ok(json),
                crate::js::RpcData::V8(_) => {
                    Err(anyhow::anyhow!("suite RPC answered bytes"))
                }
            }
        })
    }

    fn fetch(&self, scope: &str, url: &str) -> anyhow::Result<String> {
        let worker = self.worker.clone();
        let job_scope = scope.to_string();
        let url = url.to_string();
        self.runtime.block_on(async move {
            let (reply, receive) = tokio::sync::oneshot::channel();
            tokio::spawn(crate::runtime::drive_cell(
                worker,
                crate::js::CellJob::Fetch {
                    request_id: None,
                    scope: job_scope,
                    name: None,
                    url,
                    method: "GET".to_string(),
                    body: Vec::new(),
                    headers: Vec::new(),
                    reply,
                },
                None,
            ));
            let response = receive
                .await
                .map_err(|_| anyhow::anyhow!("suite fetch reply dropped"))??;
            anyhow::Ok(String::from_utf8_lossy(&response.body).into_owned())
        })
    }
}

impl Drop for SuiteWorker {
    fn drop(&mut self) {
        if let Some(pump) = self.pump.take() {
            pump.abort();
        }
    }
}

fn run_suite_with(
    source: &str,
    extra: SuiteBindings,
) -> serde_json::Map<String, serde_json::Value> {
    reject_stubbed_imports(source, &extra.stubbed_ok);
    init_engine_for_tests();
    asyncrt::init();
    // A cell's storage belongs to the isolate that hosts it. This suite opens
    // a database before it builds the worker that serves it, so the thread
    // stands in for the isolate and the worker joins it.
    storage::install_for_test();
    let sequence = NEXT_SUITE.fetch_add(1, Ordering::Relaxed);
    let scope = format!("SuiteDO:{sequence}");
    let path = std::env::temp_dir().join(format!(
        "cells-web-platform-{}-{sequence}.sqlite",
        std::process::id(),
    ));
    storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
        .expect("open suite database");

    // Co-hosted workers first, so a service binding evaluated during the
    // suite's module load already has a live target.
    if !extra.workers.is_empty() {
        install_svc_routes();
        let mut routes = svc_routes().lock().unwrap();
        for worker in &extra.workers {
            let config = std::sync::Arc::new(
                crate::js::WorkerConfig::new(crate::js::WorkerConfigOptions {
                    src: worker.source.clone(),
                    script_name: worker.script.clone(),
                    do_classes: Vec::new(),
                    bindings: Vec::new(),
                    r2_bindings: Vec::new(),
                    ai_binding: None,
                    vars: Vec::new(),
                    node: "test-node".to_string(),
                    text: Vec::new(),
                    compat: crate::js::Compat::default(),
                })
                .with_services(worker.services.clone()),
            );
            routes.insert(worker.script.clone(), spawn_extra_worker(config));
        }
    }

    let mut script = format!("{}\n{RUNNER}", hoist_default_export(source));
    // `.wd-test` `json = "..."` bindings: the value is a JSON document, which
    // is also a JS expression, so it is injected verbatim onto the env.
    for (name, value) in &extra.env_json {
        script.push_str(&format!("__cell.env[{name:?}] = {value};\n"));
    }
    let mut do_classes = vec!["SuiteDO".to_string()];
    do_classes.extend(extra.do_classes.iter().cloned());
    let mut bindings = vec![("NS".to_string(), "SuiteDO".to_string())];
    bindings.extend(extra.do_bindings.iter().cloned());
    let services = extra.services.clone();
    let loader =
        if extra.loader { Some("loader".to_string()) } else { None };
    let load = || {
        let config = std::sync::Arc::new(
            crate::js::WorkerConfig::new(crate::js::WorkerConfigOptions {
                src: script.clone(),
                script_name: SUITE_SCRIPT.to_string(),
                do_classes: do_classes.clone(),
                bindings: bindings.clone(),
                r2_bindings: Vec::new(),
                ai_binding: None,
                vars: Vec::new(),
                node: "test-node".to_string(),
                text: Vec::new(),
                compat: extra.compat,
            })
            .with_services(services.clone())
            .with_loader(loader.clone()),
        );
        Worker::load_config(config, std::slice::from_ref(&scope))
            .expect("load web-platform suite")
    };
    // Durable Object calls from a suite go through the host `__do_call` seam,
    // which needs a route. The router is a process-wide OnceLock, so this
    // shares the one the actor-sqlite harness installs rather than racing it.
    let (route_sender, route_receiver) = tokio::sync::mpsc::unbounded_channel();
    let routed = (!extra.do_classes.is_empty()).then_some(route_receiver);
    // Held in an Option so a failed group can drop its isolate *before* the
    // replacement is built: V8 requires isolates to be dropped in reverse
    // order of creation, and `load()` inside the constructor call would run
    // first.
    let mut suite = Some(SuiteWorker::new(load(), routed));
    if !extra.do_classes.is_empty() {
        super::conformance_runtime_tests::install_test_routes();
        let mut routes = super::conformance_runtime_tests::test_routes()
            .lock()
            .unwrap();
        for class in &extra.do_classes {
            // The id is a hash, so route the whole class.
            routes.insert(format!("{class}:*"), route_sender.clone());
        }
    }
    let mut suite_databases: Vec<(String, std::path::PathBuf)> = Vec::new();
    for (binding, id_name) in &extra.do_instances {
        let args = serde_json::to_string(&[binding, id_name]).unwrap();
        let raw = suite
            .as_ref()
            .unwrap()
            .rpc(&scope, "doScope", &args)
            .expect("resolve suite actor scope");
        let actor_scope: String =
            serde_json::from_str(&raw).expect("actor scope is JSON");
        let actor_path = std::env::temp_dir().join(format!(
            "cells-suite-do-{}-{sequence}-{binding}.sqlite",
            std::process::id(),
        ));
        storage::open(
            &actor_scope,
            actor_path.to_str().expect("temporary path is UTF-8"),
        )
        .expect("open suite actor database");
        suite_databases.push((actor_scope, actor_path));
    }

    let names: Vec<String> = serde_json::from_str(
        &suite
            .as_ref()
            .unwrap()
            .rpc(&scope, "groups", "[]")
            .expect("list suite groups"),
    )
    .expect("group list is JSON");

    // One dispatch per group. A group that stalls or aborts the actor would
    // otherwise take the whole suite with it and hide which one failed; on
    // failure the worker is reloaded so later groups still run.
    let mut results = serde_json::Map::new();
    for name in names {
        let phase = |phase: &str| {
            suite
                .as_ref()
                .unwrap()
                .fetch(&scope, &format!("http://suite/{phase}/{name}"))
        };
        let dispatched = phase("start").and_then(|_| phase("result"));
        let status = match dispatched {
            Ok(raw) => serde_json::Value::String(raw),
            Err(error) => {
                // The isolate goes before its replacement arrives, and the
                // route pump goes with it — the routes themselves stay, so
                // the rebuilt suite keeps serving them.
                let (again, receiver) = tokio::sync::mpsc::unbounded_channel();
                let routed =
                    (!extra.do_classes.is_empty()).then_some(receiver);
                if !extra.do_classes.is_empty() {
                    let mut routes = super::conformance_runtime_tests::test_routes()
                        .lock()
                        .unwrap();
                    for class in &extra.do_classes {
                        routes.insert(format!("{class}:*"), again.clone());
                    }
                }
                suite.take();
                suite = Some(SuiteWorker::new(load(), routed));
                serde_json::Value::String(format!("FAIL: {error:#}"))
            }
        };
        results.insert(name, status);
    }

    drop(suite);
    if !extra.workers.is_empty() {
        let mut routes = svc_routes().lock().unwrap();
        for worker_ in &extra.workers {
            // Dropping the sender ends the worker's thread, which drops its
            // isolate there.
            routes.remove(&worker_.script);
        }
    }
    if !extra.do_classes.is_empty() {
        let mut routes = super::conformance_runtime_tests::test_routes()
            .lock()
            .unwrap();
        for class in &extra.do_classes {
            routes.remove(&format!("{class}:*"));
        }
    }
    for (actor_scope, actor_path) in &suite_databases {
        storage::close(actor_scope);
        let _ = std::fs::remove_file(actor_path);
    }
    storage::close(&scope);
    let _ = std::fs::remove_file(&path);
    let path = path.to_string_lossy();
    let _ = std::fs::remove_file(format!("{path}-wal"));
    let _ = std::fs::remove_file(format!("{path}-shm"));

    results
}

/// Assert every group in `expected_pass` passed, and that the groups Cells is
/// known not to implement still fail. A newly passing known-failure is a
/// success that must be promoted, so it fails the test too.
fn check_suite(
    results: &serde_json::Map<String, serde_json::Value>,
    known_failures: &[&str],
) {
    let mut unexpected = Vec::new();
    let mut fixed = Vec::new();
    for (name, status) in results {
        let passed = status == "pass";
        let known = known_failures.contains(&name.as_str());
        if !passed && !known {
            unexpected.push(format!("{name}: {status}"));
        }
        if passed && known {
            fixed.push(name.clone());
        }
    }
    assert!(
        !results.is_empty(),
        "suite ran no groups — the runner did not see any exports",
    );
    assert!(
        unexpected.is_empty(),
        "unexpected failures ({}):\n  {}",
        unexpected.len(),
        unexpected.join("\n  "),
    );
    assert!(
        fixed.is_empty(),
        "these known failures now pass — promote them in the ledger: {}",
        fixed.join(", "),
    );
}

/// Cases that need a live peer or a feature celld has not implemented. Each
/// entry is a gap, not a difference of opinion.
const WEBSOCKET_CONSTRUCTOR_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_websocket_constructor_suite_runs_through_raw_v8() {
    // workerd runs this file with `websocket_standard_binary_type`, which is
    // what makes `binaryType` default to "blob".
    let results = run_suite_with(
        include_str!("websocket-constructor-test.js"),
        SuiteBindings {
            compat: crate::js::Compat {
                websocket_standard_binary_type: true,
                ..crate::js::Compat::default()
            },
            ..SuiteBindings::default()
        },
    );
    check_suite(&results, WEBSOCKET_CONSTRUCTOR_KNOWN_FAILURES);
}

#[test]
fn workerd_encoding_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("encoding-test.js"));
    check_suite(&results, ENCODING_KNOWN_FAILURES);
}

#[test]
fn workerd_textdecoder_utf16_odd_offset_suite_runs_through_raw_v8() {
    let results =
        run_suite(include_str!("textdecoder-utf16-odd-offset-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_url_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("url-test.js"));
    check_suite(&results, URL_KNOWN_FAILURES);
}

#[test]
fn workerd_form_data_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("form-data-test.js"));
    check_suite(&results, FORM_DATA_KNOWN_FAILURES);
}

/// See `form-data-cases.md`. Both remaining entries mean an application
/// accepts a malformed multipart body that Cloudflare rejects — a name or
/// filename ending in a backslash, and other Content-Disposition input that
/// needs stricter validation. Nothing an application sends is affected.
const FORM_DATA_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_navigator_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("navigator-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_no_to_string_tag_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("no-to-string-tag-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_response_json_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("response-json.js"));
    check_suite(&results, RESPONSE_JSON_KNOWN_FAILURES);
}

const RESPONSE_JSON_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_request_clone_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("request-clone-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_events_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("events-test.js"));
    check_suite(&results, EVENTS_KNOWN_FAILURES);
}

const EVENTS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn node_events_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("node-events-test.js"));
    check_suite(&results, NODE_EVENTS_KNOWN_FAILURES);
}

/// Workerd has no node:events suite at the pinned commit; these groups are
/// ported from Node's own corpus. See `node-events-cases.md`.
const NODE_EVENTS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_node_path_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("node-path-test.js"));
    check_suite(&results, NODE_PATH_KNOWN_FAILURES);
}

/// All 12 groups pass; `make_sure_posix_win32_works` was cleared by dynamic
/// `import()` of builtins plus `process.getBuiltinModule`. See
/// `node-path-cases.md`.
const NODE_PATH_KNOWN_FAILURES: &[&str] = &[];

// node:async_hooks. `bound-als-test.js` is vendored but not wired: its
// module-scope assert requires the compat flag
// `bind_asynclocalstorage_snapshot_to_request` and the per-request
// IoContext validation Cells does not model. See `async-hooks-cases.md`.

#[test]
fn workerd_als_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("als-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_als_gc_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("als-gc-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_async_hooks_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("async_hooks-nodejs-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_settimeout_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("settimeout-test.js"));
    check_suite(&results, SETTIMEOUT_KNOWN_FAILURES);
}

const SETTIMEOUT_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_blob_suite_runs_through_raw_v8() {
    // Mirrors blob-test.wd-test: `request-blob` bound to the suite itself,
    // which unblocked `test2`.
    let results = run_suite_with(
        include_str!("blob-test.js"),
        SuiteBindings {
            services: vec![
                ("request-blob".to_string(), SUITE_SCRIPT.to_string(), None),
            ],
            ..Default::default()
        },
    );
    check_suite(&results, BLOB_KNOWN_FAILURES);
}

const BLOB_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_fetch_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("fetch-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_transform_streams_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("transform-streams-test.js"));
    check_suite(&results, TRANSFORM_STREAMS_KNOWN_FAILURES);
}

const TRANSFORM_STREAMS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_compression_streams_suite_runs_through_raw_v8() {
    // Mirrors compression-streams-test.wd-test: SERVICE bound to the suite
    // itself, whose default fetch handler serves the compressed fixtures.
    let results = run_suite_with(
        include_str!("compression-streams-test.js"),
        SuiteBindings {
            services: vec![
                ("SERVICE".to_string(), SUITE_SCRIPT.to_string(), None),
            ],
            ..Default::default()
        },
    );
    check_suite(&results, COMPRESSION_STREAMS_KNOWN_FAILURES);
}

const COMPRESSION_STREAMS_KNOWN_FAILURES: &[&str] = &[];

/// The multi-worker seam itself: a suite whose `[[services]]` targets a
/// script other than its own, co-hosted by the harness. Not a vendored
/// upstream suite — Workerd's suites at the pinned commit all bind
/// themselves — but the seam the next cross-script suite will need, proven
/// against the real `__svc_call` path rather than the in-isolate fast path.
#[test]
fn cross_script_service_binding_reaches_cohosted_worker() {
    let suite = r#"
      import { strictEqual } from 'node:assert';
      export const crossScript = {
        async test(ctrl, env) {
          const res = await env.HELPER.fetch('http://helper/echo', {
            method: 'POST',
            body: 'marco',
          });
          strictEqual(res.status, 200);
          strictEqual(res.headers.get('x-helper'), 'yes');
          strictEqual(await res.text(), 'polo:marco');
        },
      };
    "#;
    let helper = r#"
      export default {
        async fetch(request) {
          return new Response('polo:' + await request.text(), {
            headers: { 'x-helper': 'yes' },
          });
        },
      };
    "#;
    let results = run_suite_with(
        suite,
        SuiteBindings {
            services: vec![
                ("HELPER".to_string(), "suite-helper-script".to_string(), None),
            ],
            workers: vec![ExtraWorker {
                script: "suite-helper-script".to_string(),
                source: helper.to_string(),
                services: Vec::new(),
            }],
            ..Default::default()
        },
    );
    check_suite(&results, &[]);
}

/// worker-loader-test slice (Phase 1 walking skeleton): `env.loader.load()`
/// spawns a fresh isolate from supplied code on its own thread, and the loaded
/// worker's default `fetch` runs and marshals a response back through the same
/// cross-isolate path as a service binding. Covers load+run, isolation with a
/// request body, and a clean rejection on a load failure. See
/// wiki/designs/worker-loader.md.
#[test]
fn workerd_worker_loader_basics_runs_through_raw_v8() {
    let results = run_suite_with(
        include_str!("worker-loader-test.js"),
        SuiteBindings { loader: true, ..Default::default() },
    );
    check_suite(&results, &[]);
}

/// js-rpc-test slice: `WorkerEntrypoint` RPC arguments and returns cross by
/// V8 structured clone — undefined, Date, Map, Set, BigInt, typed arrays,
/// and cycles survive; a function argument throws DataCloneError. Runs the
/// same exercise over both paths: the same-script in-isolate dispatch and
/// the co-hosted cross-isolate `__svc_rpc` channel.
#[test]
fn structured_clone_rpc_round_trips_across_service_bindings() {
    let suite = r#"
      import { strictEqual, deepStrictEqual, ok } from 'node:assert';
      import { WorkerEntrypoint } from 'cloudflare:workers';
      export class Local extends WorkerEntrypoint {
        echo(v) { return v; }
        nothing() {}
      }
      async function exercise(svc, local) {
        const date = await svc.echo(new Date(1234567890123));
        ok(date instanceof Date);
        strictEqual(date.getTime(), 1234567890123);
        strictEqual(await svc.echo(undefined), undefined);
        strictEqual(await svc.nothing(), undefined);
        strictEqual(await svc.echo(123n), 123n);
        const map = await svc.echo(new Map([['k', new Set([1n, 2n])]]));
        ok(map instanceof Map);
        ok(map.get('k') instanceof Set);
        deepStrictEqual([...map.get('k')], [1n, 2n]);
        const bytes = await svc.echo(new Uint8Array([7, 8, 9]));
        ok(bytes instanceof Uint8Array);
        deepStrictEqual([...bytes], [7, 8, 9]);
        const nested = await svc.echo({ list: [1, 'two', null], u: undefined });
        ok('u' in nested);
        strictEqual(nested.u, undefined);
        const cyclic = { name: 'loop' };
        cyclic.self = cyclic;
        const cycle = await svc.echo(cyclic);
        strictEqual(cycle.self, cycle);
        // A function crosses same-isolate transports as a callable stub;
        // cross-isolate it still fails the clone, as before stubs existed.
        if (local) {
          const fn = await svc.echo((n) => n * 7);
          strictEqual(await fn(6), 42);
        } else {
          let cloneError = '';
          try {
            await svc.echo(() => {});
          } catch (error) {
            cloneError = String(error && error.name);
          }
          strictEqual(cloneError, 'DataCloneError');
        }
      }
      export const sameScript = {
        async test(ctrl, env) { await exercise(env.SELF, true); },
      };
      export const crossScript = {
        async test(ctrl, env) { await exercise(env.HELPER, false); },
      };
    "#;
    let helper = r#"
      import { WorkerEntrypoint } from 'cloudflare:workers';
      export class Echo extends WorkerEntrypoint {
        echo(v) { return v; }
        nothing() {}
      }
      export default { fetch() { return new Response('ok'); } };
    "#;
    let results = run_suite_with(
        suite,
        SuiteBindings {
            services: vec![
                ("SELF".to_string(), SUITE_SCRIPT.to_string(),
                    Some("Local".to_string())),
                ("HELPER".to_string(), "sc-rpc-helper-script".to_string(),
                    Some("Echo".to_string())),
            ],
            workers: vec![ExtraWorker {
                script: "sc-rpc-helper-script".to_string(),
                source: helper.to_string(),
                services: Vec::new(),
            }],
            ..Default::default()
        },
    );
    check_suite(&results, &[]);
}

#[test]
fn workerd_streams_suite_runs_through_raw_v8() {
    // Mirrors streams-test.wd-test: `subrequest` bound to the suite itself,
    // whose default fetch handler serves the chunked fixture and echoes
    // request bodies.
    let results = run_suite_with(
        include_str!("streams-test.js"),
        SuiteBindings {
            services: vec![
                ("subrequest".to_string(), SUITE_SCRIPT.to_string(), None),
            ],
            ..Default::default()
        },
    );
    check_suite(&results, STREAMS_KNOWN_FAILURES);
}

/// All 52 groups pass. The last two clusters fell to the internal-stream
/// rebuild of `IdentityTransformStream`/`FixedLengthStream` and to body
/// streams learning BYOB mode and cancel poisoning — see
/// `streams-cases.md` (the streams-test.js section).
const STREAMS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_http_suite_runs_through_raw_v8() {
    // Mirrors http-test.wd-test's first service: SERVICE bound to the suite
    // itself, CACHE_ENABLED a json binding of false. The upstream's second
    // service re-runs the same script under the `cache_option_enabled`
    // compat flag, which Cells does not implement; see `http-cases.md`.
    let results = run_suite_with(
        include_str!("http-test.js"),
        SuiteBindings {
            services: vec![
                ("SERVICE".to_string(), SUITE_SCRIPT.to_string(), None),
            ],
            env_json: vec![
                ("CACHE_ENABLED".to_string(), "false".to_string()),
            ],
            ..Default::default()
        },
    );
    check_suite(&results, HTTP_KNOWN_FAILURES);
}

/// 3 groups, all passing. The `test` group (Workerd's exact `util.inspect`
/// of platform objects) was cleared by the real node:util port. See
/// `http-cases.md`.
const HTTP_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_node_util_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("node-util-test.js"));
    check_suite(&results, NODE_UTIL_KNOWN_FAILURES);
}

/// `util.getCallSites()` works and returns the documented shape. The group
/// fails on one assertion — `scriptName === "worker"`, which is Workerd's
/// `.wd-test` module name, where celld's bundle module is `worker.js`. An
/// application sees correct call sites; only the module's name differs, and
/// renaming it to match would change every stack trace celld reports. See
/// `node-util-cases.md`.
const NODE_UTIL_KNOWN_FAILURES: &[&str] = &["getCallSitesTest"];

#[test]
fn workerd_node_buffer_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("node-buffer-test.js"));
    check_suite(&results, NODE_BUFFER_KNOWN_FAILURES);
}

/// All 64 groups pass; see `node-buffer-cases.md` for what the suite forced
/// out of the (lazily compiled) `Buffer` implementation.
const NODE_BUFFER_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_node_buffer_concat_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("node-buffer-concat-test.js"));
    check_suite(&results, &[]);
}

#[test]
fn workerd_crypto_hash_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("crypto-hash-test.js"));
    check_suite(&results, CRYPTO_HASH_KNOWN_FAILURES);
}

/// All 6 groups pass; `hash_pipe_test` was cleared by the real node:stream
/// (Hash is a real Transform now). See `crypto-hash-cases.md`.
const CRYPTO_HASH_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_crypto_hmac_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("crypto-hmac-test.js"));
    check_suite(&results, CRYPTO_HMAC_KNOWN_FAILURES);
}

/// See `crypto-hmac-cases.md`.
const CRYPTO_HMAC_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_crypto_random_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("crypto-random-test.js"));
    check_suite(&results, CRYPTO_RANDOM_KNOWN_FAILURES);
}

/// See `crypto-random-cases.md`.
const CRYPTO_RANDOM_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_crypto_pbkdf2_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("crypto-pbkdf2-test.js"));
    check_suite(&results, CRYPTO_PBKDF2_KNOWN_FAILURES);
}

/// See `crypto-pbkdf2-cases.md`.
const CRYPTO_PBKDF2_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_crypto_hkdf_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("crypto-hkdf-test.js"));
    check_suite(&results, CRYPTO_HKDF_KNOWN_FAILURES);
}

/// See `crypto-hkdf-cases.md`.
const CRYPTO_HKDF_KNOWN_FAILURES: &[&str] = &[];

/// The PEM fixtures the upstream `crypto_keys-test.wd-test` binds onto `env`,
/// vendored from workerd alongside the suite. Every group in the suite reads
/// at least one, so without these the whole file failed before reaching any
/// celld code -- which is what made its 28-entry ledger read as a much larger
/// gap than it was. Throwaway test keys, Apache-2.0 with the suite.
const CRYPTO_KEY_FIXTURES: &[&str] = &[
    "agent1-cert.pem",
    "dh_private.pem",
    "dh_public.pem",
    "dsa_private.pem",
    "dsa_private_1025.pem",
    "dsa_private_encrypted.pem",
    "dsa_private_encrypted_1025.pem",
    "dsa_private_pkcs8.pem",
    "dsa_public.pem",
    "dsa_public_1025.pem",
    "ec_p256_private.pem",
    "ec_p256_public.pem",
    "ec_p384_private.pem",
    "ec_p384_public.pem",
    "ec_p521_private.pem",
    "ec_p521_public.pem",
    "ec_secp256k1_private.pem",
    "ec_secp256k1_public.pem",
    "ed25519_private.pem",
    "ed25519_public.pem",
    "ed448_private.pem",
    "ed448_public.pem",
    "rsa_private.pem",
    "rsa_private_2048.pem",
    "rsa_private_4096.pem",
    "rsa_private_b.pem",
    "rsa_private_encrypted.pem",
    "rsa_private_pkcs8.pem",
    "rsa_private_pkcs8_bad.pem",
    "rsa_pss_private_2048.pem",
    "rsa_pss_private_2048_sha1_sha1_20.pem",
    "rsa_pss_private_2048_sha256_sha256_16.pem",
    "rsa_pss_private_2048_sha512_sha256_20.pem",
    "rsa_pss_public_2048.pem",
    "rsa_pss_public_2048_sha1_sha1_20.pem",
    "rsa_pss_public_2048_sha256_sha256_16.pem",
    "rsa_pss_public_2048_sha512_sha256_20.pem",
    "rsa_public.pem",
    "rsa_public_2048.pem",
    "rsa_public_4096.pem",
    "rsa_public_b.pem",
    "x25519_private.pem",
    "x25519_public.pem",
    "x448_private.pem",
    "x448_public.pem",
];

/// Bind each fixture under its own name, the way the `.wd-test` does. The
/// value is a JSON string literal, which `env_json` injects verbatim.
fn crypto_key_fixture_bindings() -> Vec<(String, String)> {
    let files: std::collections::HashMap<&str, &str> = FIXTURE_SOURCES.iter().copied().collect();
    CRYPTO_KEY_FIXTURES
        .iter()
        .map(|name| {
            let body = files
                .get(name)
                .unwrap_or_else(|| panic!("fixture {name} is not vendored"));
            (
                (*name).to_string(),
                serde_json::to_string(body).expect("fixture is valid UTF-8"),
            )
        })
        .collect()
}

/// `include_str!` needs a literal path, so the table is written out rather
/// than built from `CRYPTO_KEY_FIXTURES`.
const FIXTURE_SOURCES: &[(&str, &str)] = &[
    ("agent1-cert.pem", include_str!("fixtures/agent1-cert.pem")),
    ("dh_private.pem", include_str!("fixtures/dh_private.pem")),
    ("dh_public.pem", include_str!("fixtures/dh_public.pem")),
    ("dsa_private.pem", include_str!("fixtures/dsa_private.pem")),
    ("dsa_private_1025.pem", include_str!("fixtures/dsa_private_1025.pem")),
    ("dsa_private_encrypted.pem", include_str!("fixtures/dsa_private_encrypted.pem")),
    ("dsa_private_encrypted_1025.pem", include_str!("fixtures/dsa_private_encrypted_1025.pem")),
    ("dsa_private_pkcs8.pem", include_str!("fixtures/dsa_private_pkcs8.pem")),
    ("dsa_public.pem", include_str!("fixtures/dsa_public.pem")),
    ("dsa_public_1025.pem", include_str!("fixtures/dsa_public_1025.pem")),
    ("ec_p256_private.pem", include_str!("fixtures/ec_p256_private.pem")),
    ("ec_p256_public.pem", include_str!("fixtures/ec_p256_public.pem")),
    ("ec_p384_private.pem", include_str!("fixtures/ec_p384_private.pem")),
    ("ec_p384_public.pem", include_str!("fixtures/ec_p384_public.pem")),
    ("ec_p521_private.pem", include_str!("fixtures/ec_p521_private.pem")),
    ("ec_p521_public.pem", include_str!("fixtures/ec_p521_public.pem")),
    ("ec_secp256k1_private.pem", include_str!("fixtures/ec_secp256k1_private.pem")),
    ("ec_secp256k1_public.pem", include_str!("fixtures/ec_secp256k1_public.pem")),
    ("ed25519_private.pem", include_str!("fixtures/ed25519_private.pem")),
    ("ed25519_public.pem", include_str!("fixtures/ed25519_public.pem")),
    ("ed448_private.pem", include_str!("fixtures/ed448_private.pem")),
    ("ed448_public.pem", include_str!("fixtures/ed448_public.pem")),
    ("rsa_private.pem", include_str!("fixtures/rsa_private.pem")),
    ("rsa_private_2048.pem", include_str!("fixtures/rsa_private_2048.pem")),
    ("rsa_private_4096.pem", include_str!("fixtures/rsa_private_4096.pem")),
    ("rsa_private_b.pem", include_str!("fixtures/rsa_private_b.pem")),
    ("rsa_private_encrypted.pem", include_str!("fixtures/rsa_private_encrypted.pem")),
    ("rsa_private_pkcs8.pem", include_str!("fixtures/rsa_private_pkcs8.pem")),
    ("rsa_private_pkcs8_bad.pem", include_str!("fixtures/rsa_private_pkcs8_bad.pem")),
    ("rsa_pss_private_2048.pem", include_str!("fixtures/rsa_pss_private_2048.pem")),
    ("rsa_pss_private_2048_sha1_sha1_20.pem", include_str!("fixtures/rsa_pss_private_2048_sha1_sha1_20.pem")),
    ("rsa_pss_private_2048_sha256_sha256_16.pem", include_str!("fixtures/rsa_pss_private_2048_sha256_sha256_16.pem")),
    ("rsa_pss_private_2048_sha512_sha256_20.pem", include_str!("fixtures/rsa_pss_private_2048_sha512_sha256_20.pem")),
    ("rsa_pss_public_2048.pem", include_str!("fixtures/rsa_pss_public_2048.pem")),
    ("rsa_pss_public_2048_sha1_sha1_20.pem", include_str!("fixtures/rsa_pss_public_2048_sha1_sha1_20.pem")),
    ("rsa_pss_public_2048_sha256_sha256_16.pem", include_str!("fixtures/rsa_pss_public_2048_sha256_sha256_16.pem")),
    ("rsa_pss_public_2048_sha512_sha256_20.pem", include_str!("fixtures/rsa_pss_public_2048_sha512_sha256_20.pem")),
    ("rsa_public.pem", include_str!("fixtures/rsa_public.pem")),
    ("rsa_public_2048.pem", include_str!("fixtures/rsa_public_2048.pem")),
    ("rsa_public_4096.pem", include_str!("fixtures/rsa_public_4096.pem")),
    ("rsa_public_b.pem", include_str!("fixtures/rsa_public_b.pem")),
    ("x25519_private.pem", include_str!("fixtures/x25519_private.pem")),
    ("x25519_public.pem", include_str!("fixtures/x25519_public.pem")),
    ("x448_private.pem", include_str!("fixtures/x448_private.pem")),
    ("x448_public.pem", include_str!("fixtures/x448_public.pem")),
];

/// `TextEncoderStream` / `TextDecoderStream`. `cloudflare-compat.md` claims
/// these outright; nothing had run the suite. No bindings upstream.
#[test]
fn workerd_encoding_streams_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("encoding-streams-test.js"));
    check_suite(&results, ENCODING_STREAMS_KNOWN_FAILURES);
}

const ENCODING_STREAMS_KNOWN_FAILURES: &[&str] = &[];

/// The last two WebCrypto sources `PORT-CHECKLIST.md:642` named and nobody
/// ported. Neither `.wd-test` binds anything, so both run as vendored.
#[test]
fn workerd_crypto_extras_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("crypto-extras-test.js"));
    check_suite(&results, CRYPTO_EXTRAS_KNOWN_FAILURES);
}

/// All 9 groups pass; see `crypto-extras-cases.md`.
const CRYPTO_EXTRAS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_crypto_streams_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("crypto-streams-test.js"));
    check_suite(&results, CRYPTO_STREAMS_KNOWN_FAILURES);
}

const CRYPTO_STREAMS_KNOWN_FAILURES: &[&str] = &[];

/// Named in `PORT-CHECKLIST.md:642` as a WebCrypto source and never ported,
/// which is why the asymmetric gap it covers stayed invisible for so long.
/// Vendored once celld had asymmetric keys to test.
#[test]
fn workerd_crypto_impl_asymmetric_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("crypto-impl-asymmetric-test.js"));
    check_suite(&results, CRYPTO_ASYMMETRIC_KNOWN_FAILURES);
}

const CRYPTO_ASYMMETRIC_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_crypto_keys_suite_runs_through_raw_v8() {
    let results = run_suite_with(
        include_str!("crypto-keys-test.js"),
        SuiteBindings {
            env_json: crypto_key_fixture_bindings(),
            ..Default::default()
        },
    );
    check_suite(&results, CRYPTO_KEYS_KNOWN_FAILURES);
}

/// 27 of 33 groups pass, up from 6. The 6 that remain:
///
/// - **Diffie-Hellman, 4 entries** — `create_public_key`,
///   `create_private_key_test_generic`, both `generate_dh_*`. celld carries no
///   DH implementation; deno writes its own over `num-bigint`, so this is
///   real work rather than a dependency.
/// - **`toCryptoKey()` divergence, 2 entries** — `private_key_tocryptokey`
///   and `public_key_tocryptokey` assert it *throws*, which workerd still
///   does; its own TODO says the conversion "currently does not work". celld
///   implements it. **Deliberate:** celld is more capable here, the mismatch
///   fails loudly on Cloudflare rather than silently, and Cloudflare intends
///   to implement it. Removing working code to match a TODO is the worse
///   trade.
///
/// An earlier version of this comment claimed every group failed only because
/// the upstream PEM fixtures were missing. That was wrong, and vendoring them
/// is what proved it. **A ledger entry is a claim about code nobody ran.**
/// See `crypto-keys-cases.md`.
const CRYPTO_KEYS_KNOWN_FAILURES: &[&str] = &[
    "create_private_key_test_generic",
    "private_key_tocryptokey",
    "create_public_key",
    "public_key_tocryptokey",
    "generate_dh_key_pair_prime_size_cap",
    "generate_dh_key_pair_by_length",
];

#[test]
fn workerd_streams_nodejs_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("streams-nodejs-test.js"));
    check_suite(&results, STREAMS_NODEJS_KNOWN_FAILURES);
}

/// See `streams-nodejs-cases.md`.
const STREAMS_NODEJS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_streams_v24_nodejs_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("streams-v24-nodejs-test.js"));
    check_suite(&results, STREAMS_V24_NODEJS_KNOWN_FAILURES);
}

/// See `streams-v24-nodejs-cases.md`.
const STREAMS_V24_NODEJS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_streams_js_suite_runs_through_raw_v8() {
    let results = run_suite(include_str!("streams-js-test.js"));
    check_suite(&results, STREAMS_JS_KNOWN_FAILURES);
}

/// All 59 groups pass. The last cluster was default-stream details:
/// `values()`, TypeError on an invalid `highWaterMark`, sync start()
/// throws, `ByteLengthQueuingStrategy.size(undefined)`, sync pull for a
/// start-less source, and a tee() rebuilt on Workerd's cancel semantics
/// (with byte-stream branches). See `streams-cases.md`.
const STREAMS_JS_KNOWN_FAILURES: &[&str] = &[];

#[test]
fn workerd_request_signal_suite_runs_through_raw_v8() {
    // Mirrors request-signal-enabled.wd-test: an AbortTracker Durable Object
    // plus Server/OtherServer bound as service bindings with entrypoints, and
    // defaultExport bound to the module's own default handler. All targets are
    // the suite itself, so they exercise the same-script path.
    let results = run_suite_with(
        include_str!("request-signal-enabled.js"),
        SuiteBindings {
            do_classes: vec!["AbortTracker".to_string()],
            do_bindings: vec![
                ("AbortTracker".to_string(), "AbortTracker".to_string()),
            ],
            services: vec![
                ("Server".to_string(), SUITE_SCRIPT.to_string(),
                    Some("Server".to_string())),
                ("OtherServer".to_string(), SUITE_SCRIPT.to_string(),
                    Some("OtherServer".to_string())),
                ("defaultExport".to_string(), SUITE_SCRIPT.to_string(), None),
            ],
            do_instances: vec![
                ("AbortTracker".to_string(), "AbortTracker".to_string()),
            ],
            ..Default::default()
        },
    );
    check_suite(&results, REQUEST_SIGNAL_KNOWN_FAILURES);
}

#[test]
fn workerd_js_rpc_flag_suite_runs_through_raw_v8() {
    // Mirrors js-rpc-flag.wd-test: the js_rpc and fetcher_has_get_put_delete
    // compat flags, with `ns` bound to DurableObjectExample — a class that
    // deliberately does not extend DurableObject. RPC still dispatches, and
    // the stub keeps the deprecated `get()` HTTP helper, which shadows RPC.
    // See `js-rpc-flag-cases.md`.
    let results = run_suite_with(
        include_str!("js-rpc-flag-test.js"),
        SuiteBindings {
            do_classes: vec!["DurableObjectExample".to_string()],
            do_bindings: vec![
                ("ns".to_string(), "DurableObjectExample".to_string()),
            ],
            do_instances: vec![("ns".to_string(), "foo".to_string())],
            compat: crate::js::Compat {
                delete_all_deletes_alarm: false,
                js_rpc: true,
                fetcher_get_put_delete: true,
                        websocket_standard_binary_type: false,
        },
            ..Default::default()
        },
    );
    check_suite(&results, &[]);
}

#[test]
fn workerd_js_rpc_suite_runs_through_raw_v8() {
    // Mirrors js-rpc-test.wd-test: every service targets the suite itself
    // (self = the nonClass object entrypoint, MyService/MyServiceProxy/
    // GreeterFactory = class entrypoints, defaultExport = the module's
    // default), MyActor and ActorNoExtends are DO namespaces, twelve is a
    // json binding. Named DO instances get pre-opened databases; groups
    // using newUniqueId() are ledgered. See `js-rpc-cases.md`.
    let _guard = shared_do_class_guard(); // MyActor is also stub-storage's
    let actor = |name: &str| ("MyActor".to_string(), name.to_string());
    let results = run_suite_with(
        include_str!("js-rpc-test.js"),
        SuiteBindings {
            do_classes: vec![
                "MyActor".to_string(),
                "ActorNoExtends".to_string(),
            ],
            do_bindings: vec![
                ("MyActor".to_string(), "MyActor".to_string()),
                ("ActorNoExtends".to_string(), "ActorNoExtends".to_string()),
            ],
            services: vec![
                ("self".to_string(), SUITE_SCRIPT.to_string(),
                    Some("nonClass".to_string())),
                ("MyService".to_string(), SUITE_SCRIPT.to_string(),
                    Some("MyService".to_string())),
                ("MyServiceProxy".to_string(), SUITE_SCRIPT.to_string(),
                    Some("MyServiceProxy".to_string())),
                ("GreeterFactory".to_string(), SUITE_SCRIPT.to_string(),
                    Some("GreeterFactory".to_string())),
                ("defaultExport".to_string(), SUITE_SCRIPT.to_string(), None),
            ],
            do_instances: vec![
                actor("foo"),
                actor("send-durable-object-stub"),
                actor("receive-durable-object-stub"),
                actor("promise-pipeline-durable-object-stub"),
                actor("promise-pipeline-durable-object-stub-wrapped"),
                actor("promise-pipeline-proxy-durable-object-stub"),
                actor("promise-pipeline-proxy-durable-object-stub-wrapped"),
                ("ActorNoExtends".to_string(), "foo".to_string()),
            ],
            env_json: vec![("twelve".to_string(), "12".to_string())],
            ..Default::default()
        },
    );
    check_suite(&results, JS_RPC_KNOWN_FAILURES);
}

/// 26/29 groups pass. What an application loses:
///
/// - `portAbortCall` — two separate faults stacked, ledgered together
///   because the first hides the second.
///
///   The visible one is ours and predates the turn model: `stub.ping()`
///   answers a node over a *local* value session, so calling it walks the
///   resolved value and throws `TypeError: The RPC value is not callable`.
///   Workerd pipelines the same call to the peer, where the broken actor
///   rejects it with the actor's own error. `assert.rejects` calls a
///   callable before it awaits a thenable — correctly, and Node does the
///   same — and every RPC node is a Proxy over a function, so it takes that
///   path. The node must stay callable: `proxiedRpcTarget` does
///   `env.MyService.identity(...)()` and depends on it.
///
///   Behind it: a call issued in the same tick as a throwing
///   `blockConcurrencyWhile` resolves where it should reject.
///
///   Three explanations for that have been tested against the live binary
///   and **all three are wrong** — recorded so nobody spends another
///   afternoon on them. Cell delivery *is* ordered: two calls issued
///   back-to-back on one stub arrive in that order, twelve runs out of
///   twelve. The input gate *does* hold: a call issued after one entering a
///   critical section observes its writes rather than racing them. And a
///   *throwing* critical section *does* break the actor and reject the call
///   queued behind it, with the block's own error. All three are now pinned
///   by `cellEventOrderingSurvivesConcurrency` in `runtime_modes.ts`.
///
///   A fourth explanation was tried and is also wrong, but it found a real
///   bug on the way: a call *queued on the cell's input gate* when a
///   critical section failed used to be released to run against the reset
///   cell instead of refused. That is fixed — the failure now rides with
///   the gate release and its waiters are refused with it — and
///   `cellEventOrderingSurvivesConcurrency` pins it. `portAbortCall` did
///   not move, which is the useful part of the result: the RPC stub call
///   never queues on the cell's gate, so whatever refuses it is not that
///   mechanism.
///
///   What is left, and now by elimination rather than by guess: `stub` here
///   is an `RpcTarget` the actor returned, not the actor itself, and a stub
///   held over a broken actor is what fails to reject.
///
///
/// - `connectBinding` — it cannot open a `connect()` TCP socket through a
///   service binding.
/// - `namedServiceBinding` — the awaitable-property and pipelined-path
///   surface all passes. It fails where Workerd *refuses* to serialize a
///   non-RpcTarget class instance or a null-prototype object: V8 clones both
///   as plain objects, so celld sends a degraded value where Cloudflare
///   throws. That is the one entry here that fails quietly, and it is the
///   reason to keep it visible. Hung-call detection for `neverReturn` sits
///   behind those asserts, unreached.
///
/// See `js-rpc-cases.md` for the per-failure ledger.
const JS_RPC_KNOWN_FAILURES: &[&str] =
    &["connectBinding", "namedServiceBinding", "portAbortCall"];

#[test]
fn workerd_stub_storage_suite_runs_through_raw_v8() {
    // Mirrors stub-storage-test.wd-test: MyActor is the only configured
    // Durable Object namespace; Greeter/MyFacet/UsePropsTest are reached
    // through ctx.exports only. Both upstream groups die at Cells'
    // missing facet surface — `ctx.exports.MyFacet` (an unconfigured DO
    // class as a first-class DurableObjectClass value) and `ctx.facets`
    // — so they are ledgered. The reachable halves are asserted by
    // `stored_stubs_round_trip_through_do_kv` below and the
    // isolate-restart case in the actor-sqlite harness. See
    // `stub-storage-cases.md`.
    let _guard = shared_do_class_guard(); // MyActor is also js-rpc-test's
    let results = run_suite_with(
        include_str!("stub-storage-test.js"),
        SuiteBindings {
            do_classes: vec!["MyActor".to_string()],
            do_bindings: vec![
                ("MyActor".to_string(), "MyActor".to_string()),
            ],
            do_instances: vec![
                ("MyActor".to_string(), "foo".to_string()),
                ("MyActor".to_string(), "bar".to_string()),
            ],
            compat: crate::js::Compat {
                delete_all_deletes_alarm: false,
                js_rpc: true,
                fetcher_get_put_delete: false,
                        websocket_standard_binary_type: false,
        },
            ..Default::default()
        },
    );
    check_suite(&results, STUB_STORAGE_KNOWN_FAILURES);
}

/// Both groups fail on facets, which celld does not implement: an
/// application cannot create a facet, `ctx.facets` is undefined, and
/// `ctx.exports` yields no stub for a Durable Object class the configuration
/// does not declare. All three fail loudly, and `cloudflare-compat.md` says
/// so under Facets. `storeServiceBinding` stores a Greeter service stub and
/// uses it — that half works and is asserted by
/// `stored_stubs_round_trip_through_do_kv` below — before reaching
/// `ctx.exports.MyFacet`; `bindingsInProps` reaches it on its first line.
/// See `stub-storage-cases.md`.
const STUB_STORAGE_KNOWN_FAILURES: &[&str] =
    &["storeServiceBinding", "bindingsInProps"];

/// stub-storage-test slice: the facet-free halves of the upstream
/// groups, plus Cells' storage-durability rule. A `ctx.exports` service
/// stub (with props) stored in DO KV revives on every read surface —
/// async get, multi-get, list, sync kv get, and the sync kv iterator —
/// and stubs nested in `ctx.props` survive an RPC hop before being
/// stored. A transient handle (an RpcTarget stub) is refused with a
/// DataCloneError: its entry id dies with the isolate, and persisting
/// it would revive garbage after a restart.
#[test]
fn stored_stubs_round_trip_through_do_kv() {
    let suite = r#"
      import { strictEqual, rejects, match } from 'node:assert';
      import {
        WorkerEntrypoint,
        DurableObject,
        RpcTarget,
      } from 'cloudflare:workers';
      export class StubStoreActor extends DurableObject {
        async get(name) { return await this.ctx.storage.get(name); }
        async put(name, value) { await this.ctx.storage.put(name, value); }
        async readEverywhere(name) {
          const single = await this.ctx.storage.get(name);
          const many =
            (await this.ctx.storage.get([name, 'absent'])).get(name);
          const listed =
            (await this.ctx.storage.list({ prefix: name })).get(name);
          const sync = this.ctx.storage.kv.get(name);
          let iterated;
          for (const [key, value] of
               this.ctx.storage.kv.list({ prefix: name }))
            if (key === name) iterated = value;
          return [single, many, listed, sync, iterated];
        }
      }
      export class Greeter extends WorkerEntrypoint {
        async greet(name) {
          return `${this.ctx.props.greeting}, ${name}!`;
        }
      }
      export class UsePropsTest extends WorkerEntrypoint {
        async run() {
          const id = this.ctx.exports.StubStoreActor.idFromName('bar');
          const stub = this.ctx.exports.StubStoreActor.get(id);
          await stub.put('foo', this.ctx.props.Greeter);
          const greeter = await stub.get('foo');
          strictEqual(await greeter.greet('Alice'), 'Yo, Alice!');
        }
      }
      export const storeServiceBinding = {
        async test(controller, env, ctx) {
          const id = ctx.exports.StubStoreActor.idFromName('foo');
          const stub = ctx.exports.StubStoreActor.get(id);
          await stub.put(
            'foo', ctx.exports.Greeter({ props: { greeting: 'Yo' } }));
          const revived = await stub.readEverywhere('foo');
          strictEqual(revived.length, 5);
          for (const greeter of revived)
            strictEqual(await greeter.greet('Alice'), 'Yo, Alice!');
        },
      };
      export const bindingsInProps = {
        async test(controller, env, ctx) {
          const stub = ctx.exports.UsePropsTest({
            props: {
              Greeter: ctx.exports.Greeter({ props: { greeting: 'Yo' } }),
            },
          });
          // Send the stub over RPC so the props are encoded as nested
          // markers and revived on the far side.
          await ctx.exports.bindingsInProps.run(stub);
        },
        async run(stub) { await stub.run(); },
      };
      export const transientStubsRejected = {
        async test(controller, env, ctx) {
          class Counter extends RpcTarget { value() { return 1; } }
          const id = ctx.exports.StubStoreActor.idFromName('reject');
          const stub = ctx.exports.StubStoreActor.get(id);
          await rejects(stub.put('bad', new Counter()), (error) => {
            strictEqual(error.name, 'DataCloneError');
            match(error.message, /durable identity/);
            return true;
          });
          strictEqual(await stub.get('bad'), undefined);
        },
      };
    "#;
    let results = run_suite_with(
        suite,
        SuiteBindings {
            do_classes: vec!["StubStoreActor".to_string()],
            do_bindings: vec![
                ("StubStoreActor".to_string(), "StubStoreActor".to_string()),
            ],
            do_instances: vec![
                ("StubStoreActor".to_string(), "foo".to_string()),
                ("StubStoreActor".to_string(), "bar".to_string()),
                ("StubStoreActor".to_string(), "reject".to_string()),
            ],
            compat: crate::js::Compat {
                delete_all_deletes_alarm: false,
                js_rpc: true,
                fetcher_get_put_delete: false,
                        websocket_standard_binary_type: false,
        },
            ..Default::default()
        },
    );
    check_suite(&results, &[]);
}

/// The other half of js-rpc-flag, which the upstream suite leaves to
/// js-rpc-test: without the js_rpc flag, RPC on a class that does not extend
/// `DurableObject` is refused with Workerd's canonical TypeError
/// (worker-rpc.c++ getTargetInfo()), while fetch() on that class still works.
/// A class that does extend accepts RPC — including a user-defined `get()`
/// method, which under fetcher_no_get_put_delete (the default here) is
/// RPC-dispatched rather than shadowed by the deprecated HTTP helper.
#[test]
fn js_rpc_off_requires_the_durable_object_base_class() {
    let suite = r#"
      import { match, rejects, strictEqual } from 'node:assert';
      import { DurableObject } from 'cloudflare:workers';
      export class PlainDO {
        foo() { return 123; }
        fetch(req) { return new Response('http ' + req.method); }
      }
      export class ExtendingDO extends DurableObject {
        foo() { return 456; }
        get(url) { return 'rpc get ' + url; }
      }
      export const flagOff = {
        async test(ctrl, env) {
          const plain = env.plain.get(env.plain.idFromName('a'));
          await rejects(plain.foo(), (error) => {
            match(
              String(error),
              /does not support RPC.*`extends DurableObject`/s,
            );
            return true;
          });
          // The gate is RPC-only: HTTP dispatch to the same class works.
          strictEqual(
            await (await plain.fetch('http://plain/')).text(),
            'http GET',
          );
          const ext = env.ext.get(env.ext.idFromName('b'));
          strictEqual(await ext.foo(), 456);
          strictEqual(await ext.get('http://x'), 'rpc get http://x');
        },
      };
    "#;
    let results = run_suite_with(
        suite,
        SuiteBindings {
            do_classes: vec![
                "PlainDO".to_string(),
                "ExtendingDO".to_string(),
            ],
            do_bindings: vec![
                ("plain".to_string(), "PlainDO".to_string()),
                ("ext".to_string(), "ExtendingDO".to_string()),
            ],
            do_instances: vec![
                ("plain".to_string(), "a".to_string()),
                ("ext".to_string(), "b".to_string()),
            ],
            ..Default::default()
        },
    );
    check_suite(&results, &[]);
}

/// All groups pass: Request serialization over RPC omits the signal (the
/// receiver revives a fresh non-aborted one) via the host-type envelope
/// markers. See `request-signal-cases.md`.
const REQUEST_SIGNAL_KNOWN_FAILURES: &[&str] = &[];

/// `urlConstructorTests` runs the whole WPT URL constructor corpus as one
/// group and stops at the first mismatch, so its status reports nothing about
/// how much of the corpus passes. Measured by accumulating instead of
/// throwing: **497 cases, 23 failing.**
///
/// All 23 are `file:` URLs — Windows drive letters (`C|/` against base
/// `file://host/dir/file` should keep the host), backslash path separators,
/// and `file://host//` normalization. They are parser-level, in the Rust `url`
/// crate rather than the JS layer, and a server-side Workers runtime resolves
/// no `file:` URLs, so an application cannot reach any of them. Nothing
/// outside that scheme fails.
///
/// Re-measure before trusting this count: replace the group's `cases.forEach`
/// assertion body with one that collects failures and throws a summary. That
/// is how the `blob:` origin case was found — it was the only non-`file:`
/// failure and is now fixed. See `url-cases.md`.
const URL_KNOWN_FAILURES: &[&str] = &["urlConstructorTests"];

/// All 19 groups pass since the WHATWG legacy decoders landed
/// (encoding_rs host ops behind the pure-JS utf-8/utf-16 fast path).
/// See `encoding-cases.md`.
const ENCODING_KNOWN_FAILURES: &[&str] = &[];

/// Performance probe for the Worker Loader (wiki/designs/worker-loader.md).
/// `#[ignore]`d — run explicitly:
/// `cargo test -p celld worker_loader_perf_probe -- --ignored --nocapture`.
/// Measures the dominant per-load cost (fresh isolate + harness install +
/// module compile), a warm fetch on an already-loaded worker, and the full
/// thread-per-load cold path that env.loader.load() + first fetch pays.
#[test]
#[ignore]
fn worker_loader_perf_probe() {
    use std::time::Instant;
    init_engine_for_tests();
    asyncrt::init();
    let src = "export default { async fetch() { return new Response('x'); } };";
    let make = || {
        std::sync::Arc::new(crate::js::WorkerConfig::new(
            crate::js::WorkerConfigOptions {
                src: src.to_string(),
                script_name: "probe".to_string(),
                do_classes: Vec::new(),
                bindings: Vec::new(),
                r2_bindings: Vec::new(),
                ai_binding: None,
                vars: Vec::new(),
                node: "probe-node".to_string(),
                text: Vec::new(),
                compat: crate::js::Compat::default(),
            },
        ))
    };
    drop(Worker::load_config(make(), &[]).expect("warm load"));

    let n = 50;
    let t = Instant::now();
    for _ in 0..n {
        drop(Worker::load_config(make(), &[]).expect("load"));
    }
    let cold_load = t.elapsed() / n;

    let mut w = Worker::load_config(make(), &[]).expect("load");
    let t = Instant::now();
    for _ in 0..n {
        let (tx, _rx) = tokio::sync::oneshot::channel();
        w.fetch_and_reply("http://x/", "GET", &[], &[], tx).expect("fetch");
    }
    let warm_fetch = t.elapsed() / n;
    drop(w);

    let m = 20;
    let t = Instant::now();
    for _ in 0..m {
        let config = make();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            asyncrt::init();
            let mut w = Worker::load_config(config, &[]).expect("load");
            let (tx, _rx) = tokio::sync::oneshot::channel();
            let _ = w.fetch_and_reply("http://x/", "GET", &[], &[], tx);
            let _ = done_tx.send(());
        });
        done_rx.recv().unwrap();
    }
    let cold_path = t.elapsed() / m;

    println!(
        "LOADER PERF: cold load_config/isolate = {cold_load:?}, warm fetch = \
         {warm_fetch:?}, thread-per-load cold path (spawn+load+fetch) = \
         {cold_path:?}",
    );
}



/// celld's own asymmetric key coverage. The vendored `crypto-keys-test.js`
/// above cannot reach this surface — its groups read PEM fixtures bound onto
/// `env` by a `.wd-test` that is not vendored — so every group there stays
/// ledgered while `createPublicKey`/`createPrivateKey` are demonstrably
/// working. This suite carries its own throwaway keys instead, and covers
/// what an application actually does: import a PEM, derive a public key from
/// a private one, round-trip through JWK, and hand the result to Web Crypto.
#[test]
fn node_crypto_asymmetric_keys_import_and_export() {
    // DSA and X25519 read the same vendored fixtures the upstream suite uses.
    let results = run_suite_with(
        include_str!("node-crypto-keys.js"),
        SuiteBindings {
            env_json: crypto_key_fixture_bindings(),
            ..Default::default()
        },
    );
    check_suite(&results, &[]);
}


