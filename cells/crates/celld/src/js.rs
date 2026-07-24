//! The JS engine: rusty_v8 directly. One isolate per cell.
//!
//! This slice runs actual Durable Objects: the worker's default-export `fetch`
//! receives an `env` whose bindings are DO namespaces; `env.NS.get(id).fetch()`
//! instantiates the exported DO class (once per id) with a `state` whose
//! `storage` is backed by the cell's SQLite (crate::storage). DO storage is
//! async in JS, synchronous underneath — the ops are sync Rust, wrapped in
//! `async` by the JS harness.
use crate::asyncrt;
use crate::storage;
use anyhow::{anyhow, Result};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

/// The pending exception text from a TryCatch scope (a macro so it needs no
/// bound on the crate-private scope traits).
macro_rules! exc {
    ($tc:expr) => {
        $tc.exception()
            .map(|e| e.to_rust_string_lossy(&*$tc))
            .unwrap_or_else(|| "<none>".into())
    };
}

/// A cross-node dispatch: the isolate hit `env.NS.get(id)` for a cell this node
/// does not own. The op hands this to the tokio runtime, which resolves the
/// owner and HTTP-proxies the fetch, replying on `reply` (an async oneshot the
/// async-op future awaits — the JS thread is never blocked).
pub struct DoCallReq {
    pub scope: String,
    pub url: String,
    pub method: String,
    pub body: String,
    pub reply: tokio::sync::oneshot::Sender<Result<(u16, String)>>,
}
static DO_CALL_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<DoCallReq>> = OnceLock::new();
pub fn set_do_call_tx(tx: tokio::sync::mpsc::UnboundedSender<DoCallReq>) { let _ = DO_CALL_TX.set(tx); }

/// Outbound WebSocket traffic from a DO's `ws.send`/`ws.close`. The host holds
/// the socket in a task decoupled from the isolate (so the cell can hibernate
/// while the socket lives); `ws.send` routes here by wsId.
pub enum WsOut { Text(String), Close }
static WS_OUT: OnceLock<std::sync::Mutex<HashMap<u64, tokio::sync::mpsc::UnboundedSender<WsOut>>>> =
    OnceLock::new();
fn ws_out() -> &'static std::sync::Mutex<HashMap<u64, tokio::sync::mpsc::UnboundedSender<WsOut>>> {
    WS_OUT.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
pub fn ws_register(id: u64, tx: tokio::sync::mpsc::UnboundedSender<WsOut>) {
    ws_out().lock().unwrap().insert(id, tx);
}
pub fn ws_unregister(id: u64) { ws_out().lock().unwrap().remove(&id); }
fn ws_emit(id: u64, out: WsOut) {
    if let Some(tx) = ws_out().lock().unwrap().get(&id) { let _ = tx.send(out); }
}

/// Last-touch per cell (any storage op or dispatch), read by the eviction
/// sweep. A resident cell idle past the threshold is hibernated.
static LAST_USE: OnceLock<std::sync::Mutex<HashMap<String, Instant>>> =
    OnceLock::new();
fn last_use() -> &'static std::sync::Mutex<HashMap<String, Instant>> {
    LAST_USE.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
pub fn touch(scope: &str) {
    last_use().lock().unwrap().insert(scope.to_string(), Instant::now());
}
pub fn idle_secs(scope: &str) -> Option<u64> {
    last_use().lock().unwrap().get(scope).map(|t| t.elapsed().as_secs())
}

thread_local! {
    // JS promise resolvers awaiting an async op, keyed by the op's id.
    static PROMISES: RefCell<HashMap<u64, v8::Global<v8::PromiseResolver>>> =
        RefCell::new(HashMap::new());
    // One outbound HTTP client per JS thread — building it per fetch rebuilds
    // the TLS stack every call (async-op-hazards.md).
    static HTTP: reqwest::Client = reqwest::Client::new();
}
fn promise_store(id: u64, r: v8::Global<v8::PromiseResolver>) {
    PROMISES.with(|p| { p.borrow_mut().insert(id, r); });
}

/// Resolve or reject op `id`'s promise with its outcome.
fn resolve_res(tc: &mut v8::PinScope, id: u64, res: Result<String, String>) {
    let g = match PROMISES.with(|p| p.borrow_mut().remove(&id)) { Some(g) => g, None => return };
    let r = v8::Local::new(tc, g);
    match res {
        Ok(v) => { let s = v8::String::new(tc, &v).unwrap(); r.resolve(tc, s.into()); }
        Err(e) => { let s = v8::String::new(tc, &e).unwrap(); let ex = v8::Exception::error(tc, s); r.reject(tc, ex); }
    }
}

const HANDLER_BUDGET: Duration = Duration::from_secs(30);

/// Drive until `promise` settles. `run_loop` OWNS the region — a `JoinSet` of
/// the ops spawned during this handler. Every exit path drops it, aborting any
/// still-pending op, then purges their resolvers: no task outlives the request,
/// no bookkeeping leaks (wiki/async-op-hazards.md). A panicked/aborted op
/// surfaces as a `JoinError` → the promise rejects, never hangs.
fn run_loop<'s>(tc: &mut v8::PinScope<'s, '_>, promise: v8::Local<v8::Promise>)
    -> Result<v8::Local<'s, v8::Value>>
{
    let mut region: JoinSet<(u64, Result<String, String>)> = JoinSet::new();
    let mut idmap: HashMap<tokio::task::Id, u64> = HashMap::new();
    let started = Instant::now();
    let result = loop {
        for (id, fut) in asyncrt::drain_spawns() {
            let h = region.spawn_on(async move { (id, fut.await) }, &asyncrt::handle());
            idmap.insert(h.id(), id);
        }
        tc.perform_microtask_checkpoint(); // fire .then chains; they may enqueue ops
        for (id, fut) in asyncrt::drain_spawns() {
            let h = region.spawn_on(async move { (id, fut.await) }, &asyncrt::handle());
            idmap.insert(h.id(), id);
        }
        match promise.state() {
            v8::PromiseState::Fulfilled => break Ok(promise.result(tc)),
            v8::PromiseState::Rejected => break Err(anyhow!("rejected: {}", reject_reason(tc, promise))),
            v8::PromiseState::Pending => {}
        }
        if region.is_empty() {
            break Err(anyhow!("handler stalled: awaited work with no pending op"));
        }
        let elapsed = started.elapsed();
        if elapsed >= HANDLER_BUDGET {
            break Err(anyhow!("handler exceeded {}s budget", HANDLER_BUDGET.as_secs()));
        }
        // block until one op completes (or the remaining budget elapses). The
        // timeout must be built INSIDE the runtime context, hence the async {}.
        let joined = asyncrt::block_on(async {
            tokio::time::timeout(HANDLER_BUDGET - elapsed, region.join_next_with_id()).await
        });
        match joined {
            Ok(Some(Ok((tid, (id, res))))) => { idmap.remove(&tid); resolve_res(tc, id, res); }
            Ok(Some(Err(je))) => { // op panicked/aborted → reject its promise
                if let Some(id) = idmap.remove(&je.id()) { resolve_res(tc, id, Err("op aborted".into())); }
            }
            Ok(None) => {}          // region drained concurrently; loop re-checks
            Err(_) => break Err(anyhow!("handler exceeded {}s budget", HANDLER_BUDGET.as_secs())),
        }
    };
    // region close: `region` drops here (aborts survivors); purge resolvers for
    // anything still pending or enqueued-but-unspawned so PROMISES can't leak.
    for id in idmap.values() { PROMISES.with(|p| { p.borrow_mut().remove(id); }); }
    for (id, _) in asyncrt::drain_spawns() { PROMISES.with(|p| { p.borrow_mut().remove(&id); }); }
    result
}

/// The rejection reason of a settled-rejected promise, with a little stack.
fn reject_reason(tc: &mut v8::PinScope, p: v8::Local<v8::Promise>) -> String {
    let r = p.result(tc);
    let msg = r.to_rust_string_lossy(tc);
    let stk = r.to_object(tc)
        .and_then(|o| { let k = v8::String::new(tc, "stack")?; o.get(tc, k.into()) })
        .map(|s| s.to_rust_string_lossy(tc)).unwrap_or_default();
    let tail = stk.lines().skip(1).take(3).map(|l| l.trim()).collect::<Vec<_>>().join(" <- ");
    if tail.is_empty() { msg } else { format!("{msg} [{tail}]") }
}

pub struct Engine;
impl Engine {
    pub fn init() {
        // Load FULL, 16-byte-aligned ICU data (matching v8-150's ICU 77) before
        // V8 init — the rusty_v8 prebuilt ships a reduced ICU that lacks regex
        // property-of-strings tables (e.g. /\p{RGI_Emoji}/v) real bundles use.
        if let Err(e) = v8::icu::set_common_data_77(deno_core_icudata::ICU_DATA) {
            tracing::warn!(code = e, "ICU set_common_data_77 failed");
        }
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
    }
}

pub struct Worker {
    isolate: v8::OwnedIsolate,
    context: v8::Global<v8::Context>,
    fetch: v8::Global<v8::Function>,
}

impl Worker {
    /// Compile the worker module, wire the DO harness, and extract the entry
    /// `fetch`. `do_classes` come from the manifest; `bindings` maps a binding
    /// name to a DO class name (from wrangler metadata).
    pub fn load(src: &str, do_classes: &[String], bindings: &[(String, String)],
                owned: &[String], node: &str, text: &[(String, String)]) -> Result<Worker> {
        let mut isolate = v8::Isolate::new(Default::default());
        let (context, fetch) = {
            v8::scope!(let hs, &mut isolate);
            let context = v8::Context::new(hs, Default::default());
            let cs = &mut v8::ContextScope::new(hs, context);
            let tc = std::pin::pin!(v8::TryCatch::new(cs));
            let scope = &mut tc.init();

            install_ops(scope, context);
            install_prelude(scope)?;   // lifted deno3 Web APIs
            install_harness(scope)?;   // DO object model + minimal Response

            let module = match compile_module(scope, "worker.js", src) {
                Some(m) => m,
                None => return Err(anyhow!("compile: {}", exc!(scope))),
            };
            register_stubs(scope, src, text); // cloudflare:*/node:* + text modules
            module.instantiate_module(scope, resolve_external)
                .ok_or_else(|| anyhow!("instantiate: {}", exc!(scope)))?;
            let ev = module.evaluate(scope).ok_or_else(|| anyhow!("evaluate: {}", exc!(scope)))?;
            if let Ok(p) = ev.try_cast::<v8::Promise>() {
                if p.state() == v8::PromiseState::Rejected {
                    let r = p.result(scope);
                    let stk = r.to_object(scope)
                        .and_then(|o| { let k = v8::String::new(scope, "stack")?; o.get(scope, k.into()) })
                        .map(|s| s.to_rust_string_lossy(scope)).unwrap_or_default();
                    return Err(anyhow!("top-level rejected: {} | {}",
                        r.to_rust_string_lossy(scope), stk.lines().take(4).collect::<Vec<_>>().join(" <- ")));
                }
            }

            let ns = module.get_module_namespace().to_object(scope).ok_or_else(|| anyhow!("ns"))?;

            // register each exported DO class into the harness registry
            for cn in do_classes {
                let key = v8::String::new(scope, cn).unwrap();
                let cls = ns.get(scope, key.into())
                    .ok_or_else(|| anyhow!("DO class {cn} not exported"))?;
                register_class(scope, cn, cls)?;
            }
            // build env from bindings and stash it in the harness
            build_env(scope, bindings)?;
            // tell the harness which cells are local (route the rest cross-node)
            inject_routing(scope, owned, node)?;

            // entry fetch
            let dk = v8::String::new(scope, "default").unwrap();
            let default = ns.get(scope, dk.into()).ok_or_else(|| anyhow!("no default export"))?
                .to_object(scope).ok_or_else(|| anyhow!("default not object"))?;
            let fk = v8::String::new(scope, "fetch").unwrap();
            let f: v8::Local<v8::Function> = default.get(scope, fk.into())
                .ok_or_else(|| anyhow!("no fetch"))?.try_into().map_err(|_| anyhow!("fetch not fn"))?;

            (v8::Global::new(scope, context), v8::Global::new(scope, f))
        };
        Ok(Worker { isolate, context, fetch })
    }

    /// Fire the DO's alarm() handler for `scope`. Returns Ok on success, Err if
    /// the handler threw (caller retries per the at-least-once contract).
    pub fn fire_alarm(&mut self, scope: &str, retry: i64) -> Result<()> {
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let global = context.global(tc);
        let key = v8::String::new(tc, "__fireAlarm").unwrap();
        let f: v8::Local<v8::Function> = global.get(tc, key.into())
            .ok_or_else(|| anyhow!("no __fireAlarm"))?.try_into().map_err(|_| anyhow!("not fn"))?;
        let sc = v8::String::new(tc, scope).unwrap();
        let rc = v8::Number::new(tc, retry as f64);
        let recv = v8::undefined(tc).into();
        let ret = f.call(tc, recv, &[sc.into(), rc.into()]).ok_or_else(|| anyhow!("alarm threw: {}", exc!(tc)))?;
        if let Ok(p) = ret.try_cast::<v8::Promise>() { run_loop(tc, p)?; }
        Ok(())
    }

    /// Run a specific DO instance's fetch, addressed by its scope — the target
    /// of a cross-node proxy hop. Bypasses the Worker's default export (which
    /// would re-route). Called on the owner node via the `/__do/<scope>` endpoint.
    pub fn dispatch_to(&mut self, scope: &str, url: &str, method: &str, body: &str) -> Result<(u16, String)> {
        touch(scope); // host guarantees residency before dispatching here
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let global = context.global(tc);
        let key = v8::String::new(tc, "__dispatchTo").unwrap();
        let f: v8::Local<v8::Function> = global.get(tc, key.into())
            .ok_or_else(|| anyhow!("no __dispatchTo"))?.try_into().map_err(|_| anyhow!("not fn"))?;
        let sc = v8::String::new(tc, scope).unwrap();
        let u = v8::String::new(tc, url).unwrap();
        let m = v8::String::new(tc, method).unwrap();
        let b = v8::String::new(tc, body).unwrap();
        let recv = v8::undefined(tc).into();
        let ret = f.call(tc, recv, &[sc.into(), u.into(), m.into(), b.into()])
            .ok_or_else(|| anyhow!("dispatchTo threw: {}", exc!(tc)))?;
        let ret = if let Ok(p) = ret.try_cast::<v8::Promise>() { run_loop(tc, p)? } else { ret };
        read_response(tc, ret)
    }

    /// Deliver a WebSocket message to the cell's DO (`webSocketMessage`). The
    /// socket lives in the host; `ws.send` inside the handler routes back out by
    /// wsId. The isolate may have been hibernated between messages — the host
    /// re-activates before calling this.
    pub fn dispatch_ws(&mut self, scope: &str, ws_id: u64, msg: &str) -> Result<()> {
        touch(scope);
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let global = context.global(tc);
        let key = v8::String::new(tc, "__wsMessage").unwrap();
        let f: v8::Local<v8::Function> = global.get(tc, key.into())
            .ok_or_else(|| anyhow!("no __wsMessage"))?.try_into().map_err(|_| anyhow!("not fn"))?;
        let sc = v8::String::new(tc, scope).unwrap();
        let id = v8::Number::new(tc, ws_id as f64);
        let m = v8::String::new(tc, msg).unwrap();
        let recv = v8::undefined(tc).into();
        let ret = f.call(tc, recv, &[sc.into(), id.into(), m.into()])
            .ok_or_else(|| anyhow!("wsMessage threw: {}", exc!(tc)))?;
        if let Ok(p) = ret.try_cast::<v8::Promise>() { run_loop(tc, p)?; }
        Ok(())
    }

    pub fn fetch(&mut self, url: &str, method: &str, body: &str) -> Result<(u16, String)> {
        let context_g = self.context.clone();
        let fetch = self.fetch.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();

        let req = make_request(tc, url, method, body);
        // env comes from the harness (globalThis.__cell.env)
        let env = harness_env(tc)?;
        let recv = v8::undefined(tc).into();
        let f = v8::Local::new(tc, fetch);
        let ret = f.call(tc, recv, &[req, env]).ok_or_else(|| anyhow!("fetch threw: {}", exc!(tc)))?;
        let ret = if let Ok(p) = ret.try_cast::<v8::Promise>() { run_loop(tc, p)? } else { ret };
        read_response(tc, ret)
    }
}

// ---- native ops exposed to JS ----

fn install_ops(scope: &mut v8::PinScope, context: v8::Local<v8::Context>) {
    let global = context.global(scope);
    // register each op explicitly (no closure captures `scope`)
    let f = v8::Function::new(scope, op_ws_send).unwrap();
    let k = v8::String::new(scope, "__ws_send").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_ws_close).unwrap();
    let k = v8::String::new(scope, "__ws_close").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_storage_get).unwrap();
    let k = v8::String::new(scope, "__storage_get").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_sql_exec).unwrap();
    let k = v8::String::new(scope, "__sql_exec").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_log).unwrap();
    let k = v8::String::new(scope, "__log").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_storage_put).unwrap();
    let k = v8::String::new(scope, "__storage_put").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_storage_delete).unwrap();
    let k = v8::String::new(scope, "__storage_delete").unwrap();
    global.set(scope, k.into(), f.into());
    // Web-API native ops the lifted deno3 prelude needs.
    let f = v8::Function::new(scope, op_url_parse).unwrap();
    let k = v8::String::new(scope, "$$urlParse").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_atob).unwrap();
    let k = v8::String::new(scope, "$$atob").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_btoa).unwrap();
    let k = v8::String::new(scope, "$$btoa").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_alarm_set).unwrap();
    let k = v8::String::new(scope, "__alarm_set").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_alarm_get).unwrap();
    let k = v8::String::new(scope, "__alarm_get").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_alarm_delete).unwrap();
    let k = v8::String::new(scope, "__alarm_delete").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_do_call).unwrap();
    let k = v8::String::new(scope, "__do_call").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_fetch).unwrap();
    let k = v8::String::new(scope, "__op_fetch").unwrap();
    global.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, op_timer).unwrap();
    let k = v8::String::new(scope, "__op_timer").unwrap();
    global.set(scope, k.into(), f.into());
}

/// Create a JS promise for an async op `id` and return it to JS.
fn promise_for<'s>(scope: &mut v8::PinScope<'s, '_>, id: u64) -> v8::Local<'s, v8::Value> {
    let resolver = v8::PromiseResolver::new(scope).unwrap();
    let promise = resolver.get_promise(scope);
    promise_store(id, v8::Global::new(scope, resolver));
    promise.into()
}

/// Async cross-node dispatch: hand the fetch to the tokio proxy task and await
/// its reply off-thread — the JS thread is never blocked. Resolves to a JSON
/// `{status, body}` string the harness turns back into a Response.
fn op_do_call(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let url = args.get(1).to_rust_string_lossy(scope);
    let method = args.get(2).to_rust_string_lossy(scope);
    let body = args.get(3).to_rust_string_lossy(scope);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = DO_CALL_TX.get().map(|t| t.send(DoCallReq { scope: cell, url, method, body, reply: tx }).is_ok())
        .unwrap_or(false);
    let id = asyncrt::enqueue(async move {
        if !sent { return Err("no proxy channel".into()); }
        match rx.await {
            Ok(Ok((status, body))) => Ok(serde_json::json!({ "status": status, "body": body }).to_string()),
            Ok(Err(e)) => Err(format!("{e}")),
            Err(e) => Err(format!("proxy dropped: {e}")),
        }
    });
    let p = promise_for(scope, id);
    rv.set(p);
}

/// Outbound `fetch` — the op behind the harness's `fetch()`. Resolves to a JSON
/// `{status, body}` string. Headers/streaming are the next layer; this covers
/// the common DO case of calling an external API (e.g. an LLM).
fn op_fetch(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let method = args.get(0).to_rust_string_lossy(scope);
    let url = args.get(1).to_rust_string_lossy(scope);
    let b = args.get(2);
    let body = if b.is_undefined() || b.is_null() { None } else { Some(b.to_rust_string_lossy(scope)) };
    let client = HTTP.with(|c| c.clone());
    let id = asyncrt::enqueue(async move {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
        // a timeout bounds a black-hole host: the future settles (Err) instead
        // of parking run_loop forever — the hang the Drop guard can't catch.
        let mut rb = client.request(m, &url).timeout(std::time::Duration::from_secs(30));
        if let Some(b) = body { rb = rb.body(b); }
        match rb.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                Ok(serde_json::json!({ "status": status, "body": text }).to_string())
            }
            Err(e) => Err(format!("fetch: {e}")),
        }
    });
    let p = promise_for(scope, id);
    rv.set(p);
}

/// Timer op behind `setTimeout`: a promise resolving after `ms`.
fn op_timer(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let ms = args.get(0).number_value(scope).unwrap_or(0.0).max(0.0) as u64;
    let id = asyncrt::enqueue(async move {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        Ok(String::new())
    });
    let p = promise_for(scope, id);
    rv.set(p);
}

fn op_ws_send(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).to_integer(scope).map(|n| n.value() as u64).unwrap_or(0);
    let data = args.get(1).to_rust_string_lossy(scope);
    ws_emit(id, WsOut::Text(data));
}
fn op_ws_close(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).to_integer(scope).map(|n| n.value() as u64).unwrap_or(0);
    ws_emit(id, WsOut::Close);
}
fn op_storage_get(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let scope_s = args.get(0).to_rust_string_lossy(scope);
    let key = args.get(1).to_rust_string_lossy(scope);
    touch(&scope_s);
    match storage::get(&scope_s, &key) {
        Some(v) => rv.set(v8::String::new(scope, &v).unwrap().into()),
        None => rv.set(v8::undefined(scope).into()),
    }
}
fn op_storage_put(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let k = args.get(1).to_rust_string_lossy(scope);
    let v = args.get(2).to_rust_string_lossy(scope);
    touch(&s);
    storage::put(&s, &k, &v);
}
fn op_log(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let msg: Vec<String> = (0..args.length())
        .map(|i| args.get(i).to_rust_string_lossy(scope)).collect();
    tracing::info!(target: "cell_console", "{}", msg.join(" "));
}
/// `ctx.storage.sql.exec(query, ...binds)` — args: scope, query, binds(JSON).
/// Returns a JSON `{columns, rows}` (or `{error}`) the harness wraps as a cursor.
fn op_sql_exec(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let sc = args.get(0).to_rust_string_lossy(scope);
    let query = args.get(1).to_rust_string_lossy(scope);
    let binds: Vec<serde_json::Value> =
        serde_json::from_str(&args.get(2).to_rust_string_lossy(scope)).unwrap_or_default();
    touch(&sc);
    let out = match storage::sql_exec(&sc, &query, &binds) {
        Ok((columns, rows)) => serde_json::json!({ "columns": columns, "rows": rows }),
        Err(e) => serde_json::json!({ "error": e }),
    };
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}
fn op_storage_delete(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let k = args.get(1).to_rust_string_lossy(scope);
    touch(&s);
    storage::delete(&s, &k);
}

/// $$urlParse(input, base?) -> {protocol,username,password,host,port,pathname,search,hash,href}
/// Backed by the WHATWG-conformant `url` crate.
fn op_url_parse(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let input = args.get(0).to_rust_string_lossy(scope);
    let base = args.get(1);
    let parsed = if base.is_undefined() {
        url::Url::parse(&input)
    } else {
        url::Url::options().base_url(url::Url::parse(&base.to_rust_string_lossy(scope)).ok().as_ref())
            .parse(&input)
    };
    let u = match parsed {
        Ok(u) => u,
        Err(e) => {
            let msg = v8::String::new(scope, &format!("Invalid URL: {e}")).unwrap();
            let exc = v8::Exception::type_error(scope, msg);
            scope.throw_exception(exc);
            return;
        }
    };
    let o = v8::Object::new(scope);
    let set = |k: &str, v: &str| {
        let key = v8::String::new(scope, k).unwrap();
        let val = v8::String::new(scope, v).unwrap();
        o.set(scope, key.into(), val.into());
    };
    set("protocol", u.scheme());
    set("username", u.username());
    set("password", u.password().unwrap_or(""));
    set("host", u.host_str().unwrap_or(""));
    set("port", &u.port().map(|p| p.to_string()).unwrap_or_default());
    set("pathname", u.path());
    set("search", u.query().unwrap_or(""));
    set("hash", u.fragment().unwrap_or(""));
    set("href", u.as_str());
    rv.set(o.into());
}

fn op_atob(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    use base64::Engine;
    let input = args.get(0).to_rust_string_lossy(scope);
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    match base64::engine::general_purpose::STANDARD.decode(cleaned) {
        Ok(bytes) => {
            // atob returns a binary string (latin1)
            let s: String = bytes.iter().map(|&b| b as char).collect();
            rv.set(v8::String::new(scope, &s).unwrap().into());
        }
        Err(_) => {
            let msg = v8::String::new(scope, "Invalid base64").unwrap();
            let exc = v8::Exception::error(scope, msg);
            scope.throw_exception(exc);
        }
    }
}

fn op_alarm_set(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let at = args.get(1).number_value(scope).unwrap_or(0.0) as i64;
    storage::set_alarm(&s, at);
}
fn op_alarm_get(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let s = args.get(0).to_rust_string_lossy(scope);
    match storage::get_alarm(&s) {
        Some(at) => rv.set(v8::Number::new(scope, at as f64).into()),
        None => rv.set(v8::null(scope).into()),
    }
}
fn op_alarm_delete(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let s = args.get(0).to_rust_string_lossy(scope);
    storage::delete_alarm(&s);
}

fn op_btoa(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    use base64::Engine;
    let input = args.get(0).to_rust_string_lossy(scope);
    let bytes: Vec<u8> = input.chars().map(|c| c as u8).collect();
    let s = base64::engine::general_purpose::STANDARD.encode(bytes);
    rv.set(v8::String::new(scope, &s).unwrap().into());
}

// ---- the JS harness: Web API + the DO object model ----

/// The WPT-conformant Web APIs lifted from deno3 (ry's own runtime): TextEncoder,
/// URL/URLSearchParams, atob/btoa, Headers. Run once per isolate before the
/// worker. Full streaming Response/Request bodies are the next layer (they need
/// the async op runtime).
fn install_prelude(scope: &mut v8::PinScope) -> Result<()> {
    const PRELUDE: &[(&str, &str)] = &[
        ("text_encoding.js", include_str!("../prelude/text_encoding.js")),
        ("url_search_params.js", include_str!("../prelude/url_search_params.js")),
        ("url.js", include_str!("../prelude/url.js")),
        ("atob_btoa.js", include_str!("../prelude/atob_btoa.js")),
        ("headers.js", include_str!("../prelude/headers.js")),
    ];
    for (name, src) in PRELUDE {
        let code = v8::String::new(scope, src).unwrap();
        let s = v8::Script::compile(scope, code, None)
            .ok_or_else(|| anyhow!("prelude compile {name}"))?;
        s.run(scope).ok_or_else(|| anyhow!("prelude run {name}"))?;
    }
    Ok(())
}

fn install_harness(scope: &mut v8::PinScope) -> Result<()> {
    let boot = r#"
      globalThis.Response = class Response {
        constructor(body, init) {
          this._body = body == null ? "" : String(body);
          this.status = (init && init.status) || 200;
          this.headers = (init && init.headers) || {};
        }
        async text() { return this._body; }
        async json() { return JSON.parse(this._body); }
      };
      globalThis.Request = class Request {
        constructor(url, method, body, headers) {
          this.url = url; this.method = method || "GET"; this._body = body || "";
          const h = headers || {};
          this.headers = {
            get: (k) => h[String(k).toLowerCase()] ?? null,
            has: (k) => String(k).toLowerCase() in h,
            entries: () => Object.entries(h), forEach(f) { for (const [k, v] of Object.entries(h)) f(v, k); },
          };
        }
        async text() { return this._body; }
        async json() { return JSON.parse(this._body); }
        clone() { return new Request(this.url, this.method, this._body); }
      };
      globalThis.__makeRequest = (url, method, body) => new Request(url, method, body);
      const __fmt = (a) => a.map((x) => {
        if (typeof x === "string") return x;
        try { return JSON.stringify(x); } catch { return String(x); }
      }).join(" ");
      globalThis.console = {
        log: (...a) => __log(__fmt(a)), info: (...a) => __log(__fmt(a)),
        error: (...a) => __log("ERROR " + __fmt(a)), warn: (...a) => __log("WARN " + __fmt(a)),
        debug() {}, trace() {}, group() {}, groupEnd() {}, table() {},
      };

      // async-op shims: outbound fetch + timers, driven by the host event loop.
      globalThis.fetch = async (url, init) => {
        const method = (init && init.method) || "GET";
        const body = init && init.body != null ? String(init.body) : undefined;
        const r = JSON.parse(await __op_fetch(method, String(url), body));
        return new Response(r.body, { status: r.status });
      };
      globalThis.setTimeout = (cb, ms, ...a) => { __op_timer(ms | 0).then(() => cb(...a)); return 0; };
      globalThis.clearTimeout = () => {};
      globalThis.setInterval = () => 0;   // unsupported across hibernation; no-op
      globalThis.clearInterval = () => {};

      // A `SqlStorageCursor` over one exec's result (Cloudflare DO SQL API).
      class SqlCursor {
        constructor(res) {
          if (res.error) throw new Error("SQL error: " + res.error);
          this.columns = res.columns; this._rows = res.rows;
          this.rowsRead = res.rows.length; this.rowsWritten = 0;
        }
        _obj(r) { const o = {}; for (let i = 0; i < this.columns.length; i++) o[this.columns[i]] = r[i]; return o; }
        toArray() { return this._rows.map((r) => this._obj(r)); }
        one() {
          if (this._rows.length !== 1) throw new Error("exec expected one row, got " + this._rows.length);
          return this._obj(this._rows[0]);
        }
        *raw() { for (const r of this._rows) yield r; }
        get columnNames() { return this.columns; }
        next() { const v = this._rows.shift(); return v ? { done: false, value: this._obj(v) } : { done: true }; }
        [Symbol.iterator]() { return this.toArray()[Symbol.iterator](); }
      }
      class SqlStorage {
        constructor(scope) { this._scope = scope; }
        exec(query, ...binds) {
          return new SqlCursor(JSON.parse(__sql_exec(this._scope, query, JSON.stringify(binds))));
        }
        get databaseSize() { return 0; }
      }
      class DurableObjectStorage {
        constructor(scope) { this._scope = scope; this.sql = new SqlStorage(scope); }
        async get(k) { const v = __storage_get(this._scope, k); return v === undefined ? undefined : JSON.parse(v); }
        async put(k, val) { __storage_put(this._scope, k, JSON.stringify(val)); }
        async delete(k) { __storage_delete(this._scope, k); }
        async setAlarm(t) { __alarm_set(this._scope, t instanceof Date ? t.getTime() : Number(t)); }
        async getAlarm() { const v = __alarm_get(this._scope); return v === null ? null : v; }
        async deleteAlarm() { __alarm_delete(this._scope); }
        transactionSync(f) { return f(); }
        async transaction(f) { return await f(this); }
      }
      class DurableObjectId {
        constructor(name) { this._name = name; }
        toString() { return this._name; }
      }
      class DurableObjectState {
        constructor(scope) {
          this.storage = new DurableObjectStorage(scope);
          const name = scope.includes(":") ? scope.slice(scope.indexOf(":") + 1) : scope;
          this.id = { name, toString: () => scope, equals: (o) => String(o) === scope };
        }
        blockConcurrencyWhile(f) { return f(); }
      }
      function _instance(scope) {
        let inst = __cell.instances[scope];
        if (!inst) {
          const className = scope.split(":")[0];
          const cls = __cell.classes[className];
          if (!cls) throw new Error("no DO class " + className);
          inst = new cls(new DurableObjectState(scope), __cell.env);
          __cell.instances[scope] = inst;
        }
        return inst;
      }
      function makeNamespace(className) {
        return {
          idFromName(name) { return new DurableObjectId(className + ":" + name); },
          idFromString(s) { return new DurableObjectId(s); },
          newUniqueId() { return new DurableObjectId(className + ":" + Math.random().toString(36).slice(2)); },
          get(id) {
            const scope = id.toString();
            // Every DO call routes through the host, which activates + runs the
            // cell in ITS OWN isolate (local) or proxies to the owning peer.
            // The Worker isolate never runs DO code — no reentrancy, so the
            // call is a normal await (no throw-retry). See main.rs router.
            return { fetch: async (req) => {
              const r = JSON.parse(await __do_call(scope, req.url, req.method || "GET", req._body || ""));
              return new Response(r.body, { status: r.status });
            }};
          }
        };
      }
      // called on the owner node by the /__do/<scope> endpoint: run one object.
      // Returns the Response; Rust's read_response unwraps it (don't double-wrap).
      globalThis.__dispatchTo = async (scope, url, method, body) => {
        const inst = _instance(scope);
        return await inst.fetch(__makeRequest(url, method, body));
      };
      // WebSocket: the host holds the socket; these deliver events into the DO.
      // `ws` is a lightweight stub whose send/close route back to the host task
      // by wsId — so the isolate can be hibernated between messages.
      globalThis.__wsStub = (wsId) => ({
        send: (d) => __ws_send(wsId, typeof d === "string" ? d : JSON.stringify(d)),
        close: () => __ws_close(wsId),
      });
      globalThis.__wsMessage = async (scope, wsId, msg) => {
        const inst = _instance(scope);
        if (typeof inst.webSocketMessage === "function")
          await inst.webSocketMessage(__wsStub(wsId), msg);
      };
      globalThis.__wsClosed = async (scope, wsId) => {
        const inst = _instance(scope);
        if (typeof inst.webSocketClose === "function")
          await inst.webSocketClose(__wsStub(wsId), 1000, "", true);
      };
      // called by celld's scheduler when an alarm is due. Returns a promise.
      globalThis.__fireAlarm = async (scope, retryCount) => {
        const inst = _instance(scope);
        if (typeof inst.alarm !== "function") return;
        await inst.alarm({ retryCount, isRetry: retryCount > 0 });
      };
      globalThis.__cell = { classes: {}, instances: {}, env: {}, owned: {}, node: "", makeNamespace };
      // `cloudflare:workers` module surface. The DO base class sets ctx/env the
      // way `class X extends DurableObject` expects; env aliases the cell env.
      globalThis.__cf = {
        DurableObject: class DurableObject {
          constructor(ctx, env) { this.ctx = ctx; this.env = env; }
        },
        RpcTarget: class RpcTarget {},
        exports: {},
        get env() { return globalThis.__cell.env; },
      };
      // Pass-through proxy standing in for unsupported node:* builtins: callable,
      // constructable, and every property returns itself — so bundle evaluation
      // never crashes on a builtin the fetch path doesn't actually exercise.
      globalThis.__nodeStub = new Proxy(function () {}, {
        get: (_t, p) => {
          // coerce cleanly in string/number contexts so evaluation never throws
          if (p === Symbol.toPrimitive || p === "toString" || p === "valueOf") return () => "";
          if (p === Symbol.toStringTag) return "NodeStub";
          if (p === Symbol.iterator) return function* () {};
          return globalThis.__nodeStub;
        },
        apply: () => globalThis.__nodeStub,
        construct: () => globalThis.__nodeStub,
      });
      // Web API globals a real bundle references at module scope but that the
      // prelude doesn't provide. Stub as empty classes (guarded so we never
      // clobber a real prelude implementation). Enough to LOAD; runtime use of
      // an unimplemented one is a separate gap.
      for (const n of ["WebSocket", "EventTarget", "Event", "MessageEvent",
        "CloseEvent", "ErrorEvent", "EventSource", "MessageChannel",
        "MessagePort", "BroadcastChannel", "CompressionStream",
        "DecompressionStream", "SubtleCrypto", "TransformStream",
        "ReadableStream", "WritableStream", "ReadableStreamDefaultReader",
        "ReadableStreamBYOBReader", "WritableStreamDefaultWriter",
        "ByteLengthQueuingStrategy", "CountQueuingStrategy",
        "TextEncoderStream", "TextDecoderStream", "FileReader"]) {
        if (!globalThis[n]) globalThis[n] = class {};
      }
      if (!globalThis.WebSocketPair)
        globalThis.WebSocketPair = function () { return { 0: new WebSocket(), 1: new WebSocket() }; };
      if (!globalThis.performance)
        globalThis.performance = { now: () => Date.now(), timeOrigin: 0, mark() {}, measure() {} };
      if (!globalThis.navigator) globalThis.navigator = { userAgent: "Cloudflare-Workers" };
      if (!globalThis.queueMicrotask)
        globalThis.queueMicrotask = (f) => Promise.resolve().then(f);
      if (!globalThis.crypto) globalThis.crypto = globalThis.__nodeStub;
      if (!globalThis.process) globalThis.process = {
        env: {}, platform: "linux", arch: "x64", version: "v20.0.0",
        versions: { node: "20.0.0" }, argv: [], cwd: () => "/",
        nextTick: (f, ...a) => queueMicrotask(() => f(...a)),
        on() {}, once() {}, off() {}, emit() {}, exit() {}, hrtime: () => [0, 0],
      };
      if (!globalThis.global) globalThis.global = globalThis;
      // fs stub that behaves like a no-filesystem env: reads throw ENOENT and
      // existsSync is false, so the common `try { readFileSync } catch (ENOENT)`
      // fallbacks in real deps (e.g. pi-agent config) take their default path.
      const __enoent = () => { const e = new Error("ENOENT: no filesystem"); e.code = "ENOENT"; throw e; };
      globalThis.__fs = new Proxy({}, { get: (_t, p) => {
        if (p === "existsSync") return () => false;
        if (["readFileSync", "readdirSync", "statSync", "lstatSync", "realpathSync", "readlinkSync"].includes(p)) return __enoent;
        return globalThis.__nodeStub;
      }});
      globalThis.__readResponse = (r) => (r instanceof Response) ? { status: r.status, body: r._body } : { status: 200, body: String(r) };
    "#;
    let code = v8::String::new(scope, boot).unwrap();
    let s = v8::Script::compile(scope, code, None).ok_or_else(|| anyhow!("boot compile"))?;
    s.run(scope).ok_or_else(|| anyhow!("boot run"))?;
    Ok(())
}

fn register_class(scope: &mut v8::PinScope, name: &str, cls: v8::Local<v8::Value>) -> Result<()> {
    let ctx = scope.get_current_context();
    let global = ctx.global(scope);
    let ck = v8::String::new(scope, "__cell").unwrap();
    let cell = global.get(scope, ck.into()).unwrap().to_object(scope).unwrap();
    let clk = v8::String::new(scope, "classes").unwrap();
    let classes = cell.get(scope, clk.into()).unwrap().to_object(scope).unwrap();
    let nk = v8::String::new(scope, name).unwrap();
    classes.set(scope, nk.into(), cls);
    Ok(())
}

fn build_env(scope: &mut v8::PinScope, bindings: &[(String, String)]) -> Result<()> {
    // call the harness: for each binding, env[bindingName] = makeNamespace(className)
    let src = {
        let mut lines = String::from("(() => { const e = __cell.env;\n");
        for (bname, cname) in bindings {
            lines.push_str(&format!("e[{:?}] = __cell.makeNamespace({:?});\n", bname, cname));
        }
        lines.push_str("})();");
        lines
    };
    let code = v8::String::new(scope, &src).unwrap();
    let s = v8::Script::compile(scope, code, None).ok_or_else(|| anyhow!("env compile"))?;
    s.run(scope).ok_or_else(|| anyhow!("env run"))?;
    Ok(())
}

/// Mark which cell scopes are local to this node and record the node id. Every
/// other scope routes cross-node via `__do_call`.
fn inject_routing(scope: &mut v8::PinScope, owned: &[String], node: &str) -> Result<()> {
    let mut src = format!("(() => {{ __cell.node = {node:?};\n");
    for s in owned {
        src.push_str(&format!("__cell.owned[{s:?}] = true;\n"));
    }
    src.push_str("})();");
    let code = v8::String::new(scope, &src).unwrap();
    let s = v8::Script::compile(scope, code, None).ok_or_else(|| anyhow!("routing compile"))?;
    s.run(scope).ok_or_else(|| anyhow!("routing run"))?;
    Ok(())
}

fn harness_env<'s>(scope: &mut v8::PinScope<'s, '_>) -> Result<v8::Local<'s, v8::Value>> {
    let ctx = scope.get_current_context();
    let global = ctx.global(scope);
    let ck = v8::String::new(scope, "__cell").unwrap();
    let cell = global.get(scope, ck.into()).unwrap().to_object(scope).unwrap();
    let ek = v8::String::new(scope, "env").unwrap();
    Ok(cell.get(scope, ek.into()).unwrap())
}

// ---- module compilation + request/response marshalling ----

fn compile_module<'s>(scope: &mut v8::PinScope<'s, '_>, name: &str, src: &str) -> Option<v8::Local<'s, v8::Module>> {
    let name = v8::String::new(scope, name)?;
    let source = v8::String::new(scope, src)?;
    let origin = v8::ScriptOrigin::new(scope, name.into(), 0, 0, false, 0, None, false, false, true, None);
    let mut src = v8::script_compiler::Source::new(source, Some(&origin));
    v8::script_compiler::compile_module(scope, &mut src)
}

thread_local! {
    // specifier -> pre-compiled stub module, consulted by `resolve_external`
    // while V8 statically links a real worker bundle's imports.
    static MODREG: RefCell<HashMap<String, v8::Global<v8::Module>>> =
        RefCell::new(HashMap::new());
}

/// Scan a bundle for its external (`cloudflare:*` / `node:*`) imports and the
/// named/default bindings pulled from each. V8 static-links these, so a stub
/// must provide exactly these names; namespace imports (`* as x`) need none.
/// Is `spec` an external builtin (`node:*`, `cloudflare:*`, or a bare node
/// builtin)? esbuild bundles every npm dep inline and leaves only builtins
/// external, so a remaining bare specifier is a node builtin.
fn is_external(spec: &str) -> bool {
    const BARE: &[&str] = &["path", "os", "fs", "fs/promises", "crypto", "stream",
        "util", "util/types", "assert", "module", "process", "tty", "url", "v8",
        "constants", "buffer", "events", "zlib", "child_process", "http", "https",
        "http2", "net", "tls", "dns", "readline", "string_decoder", "querystring",
        "async_hooks", "perf_hooks", "worker_threads", "vm", "diagnostics_channel",
        "timers", "inspector", "dgram", "cluster", "punycode", "sqlite"];
    if spec.starts_with("node:") || spec.starts_with("cloudflare:") { return true; }
    // bare builtin, or a builtin submodule like `stream/promises`
    BARE.contains(&spec) || BARE.contains(&spec.split('/').next().unwrap_or(""))
}

fn scan_external_imports(src: &str)
    -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>>
{
    let re = regex::Regex::new(
        r#"import\s+([^;]*?)\s*from\s*["']([^"']+)["']"#).unwrap();
    let braces = regex::Regex::new(r"\{([^}]*)\}").unwrap();
    let mut map: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        Default::default();
    for cap in re.captures_iter(src) {
        if !is_external(&cap[2]) { continue; }
        let clause = cap[1].trim();
        let set = map.entry(cap[2].to_string()).or_default();
        if let Some(b) = braces.captures(clause) {
            for part in b[1].split(',') {
                let name = part.trim().split_whitespace().next().unwrap_or("");
                if !name.is_empty() { set.insert(name.to_string()); }
            }
        }
        let head = clause.split(['{', '*']).next().unwrap_or("")
            .trim().trim_end_matches(',').trim();
        if !head.is_empty() { set.insert("default".into()); } // default import
    }
    map
}

/// A stub ES module for `spec`. `cloudflare:workers` binds the real DO base
/// class from the harness; every other builtin routes to a pass-through proxy
/// so evaluation never crashes on an unsupported node/cf API.
fn stub_source(spec: &str, names: &std::collections::BTreeSet<String>) -> String {
    let cf = spec == "cloudflare:workers";
    let fs = matches!(spec, "fs" | "node:fs" | "fs/promises" | "node:fs/promises");
    let base = if cf { "globalThis.__cf" } else if fs { "globalThis.__fs" } else { "globalThis.__nodeStub" };
    let mut out = String::new();
    for n in names {
        if n == "default" {
            out.push_str(&format!("export default {base};\n"));
        } else if cf && matches!(n.as_str(), "DurableObject" | "RpcTarget" | "env" | "exports") {
            out.push_str(&format!("export const {n} = globalThis.__cf.{n};\n"));
        } else if cf || fs {
            out.push_str(&format!("export const {n} = {base}.{n};\n"));
        } else {
            out.push_str(&format!("export const {n} = globalThis.__nodeStub;\n"));
        }
    }
    out
}

/// Compile one stub module per external specifier into MODREG. Run before
/// instantiating a real bundle; `resolve_external` then serves them.
fn register_stubs(scope: &mut v8::PinScope, src: &str, text: &[(String, String)]) {
    MODREG.with(|r| r.borrow_mut().clear());
    let mut reg = |spec: String, source: String, scope: &mut v8::PinScope| {
        if let Some(m) = compile_module(scope, &spec, &source) {
            MODREG.with(|r| r.borrow_mut().insert(spec, v8::Global::new(scope, m)));
        } else { tracing::warn!(%spec, "module stub failed to compile"); }
    };
    for (spec, names) in scan_external_imports(src) {
        let s = stub_source(&spec, &names);
        reg(spec, s, scope);
    }
    // sibling text modules (wrangler Text rule: `import md from './x.md'`)
    for (spec, content) in text {
        let s = format!("export default {};", serde_json::to_string(content).unwrap());
        reg(spec.clone(), s, scope);
    }
    tracing::info!(mods = MODREG.with(|r| r.borrow().len()), "registered import stubs + text modules");
}

/// Module resolve callback: serve a registered stub for `cloudflare:*`/`node:*`.
/// celld bundles are single-file, so anything else is genuinely unresolvable.
fn resolve_external<'s>(
    context: v8::Local<'s, v8::Context>,
    specifier: v8::Local<'s, v8::String>,
    _a: v8::Local<'s, v8::FixedArray>,
    _r: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Module>> {
    v8::callback_scope!(unsafe scope, context);
    let spec = specifier.to_rust_string_lossy(scope);
    let m = MODREG.with(|r| r.borrow().get(&spec).map(|g| v8::Local::new(scope, g)));
    if m.is_none() { tracing::warn!(%spec, "resolve: no stub for specifier"); }
    m
}

fn make_request<'s>(tc: &mut v8::PinScope<'s, '_>, url: &str, method: &str, body: &str)
    -> v8::Local<'s, v8::Value>
{
    let g = tc.get_current_context().global(tc);
    let k = v8::String::new(tc, "__makeRequest").unwrap();
    let f: v8::Local<v8::Function> = g.get(tc, k.into()).unwrap().try_into().unwrap();
    let u = v8::String::new(tc, url).unwrap();
    let m = v8::String::new(tc, method).unwrap();
    let b = v8::String::new(tc, body).unwrap();
    let recv = v8::undefined(tc).into();
    f.call(tc, recv, &[u.into(), m.into(), b.into()]).unwrap()
}

fn read_response(scope: &mut v8::PinScope, ret: v8::Local<v8::Value>) -> Result<(u16, String)> {
    let ctx = scope.get_current_context();
    let global = ctx.global(scope);
    let key = v8::String::new(scope, "__readResponse").unwrap();
    let f: v8::Local<v8::Function> = global.get(scope, key.into())
        .ok_or_else(|| anyhow!("no __readResponse"))?.try_into().map_err(|_| anyhow!("not fn"))?;
    let recv = v8::undefined(scope).into();
    let out = f.call(scope, recv, &[ret]).ok_or_else(|| anyhow!("readResponse threw"))?
        .to_object(scope).ok_or_else(|| anyhow!("not object"))?;
    let sk = v8::String::new(scope, "status").unwrap();
    let bk = v8::String::new(scope, "body").unwrap();
    let status = out.get(scope, sk.into()).and_then(|v| v.uint32_value(scope)).unwrap_or(200) as u16;
    let body = out.get(scope, bk.into()).map(|v| v.to_rust_string_lossy(scope)).unwrap_or_default();
    Ok((status, body))
}

