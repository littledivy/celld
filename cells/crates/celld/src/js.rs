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
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use v8::{ValueDeserializerHelper, ValueSerializerHelper};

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
    pub request_id: Option<RequestId>,
    pub cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    pub scope: String,
    pub name: Option<String>,
    pub url: String,
    pub method: String,
    pub body: String,
    pub headers: Vec<(String, String)>,
    pub reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
}
static DO_CALL_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<DoCallReq>> = OnceLock::new();

/// A service-binding call: `env.NAME.fetch()`. Unlike a Durable Object call
/// there is no identity to resolve — any isolate running `script` will do — so
/// the runtime hands this straight to that script's worker pool.
pub struct SvcCallReq {
    /// Fires when the caller's request signal aborts, so the router stops
    /// waiting on the target instead of leaving the call outstanding.
    pub cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    pub script: String,
    pub url: String,
    pub method: String,
    pub body: String,
    pub headers: Vec<(String, String)>,
    pub reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
}
static SVC_CALL_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<SvcCallReq>> =
    OnceLock::new();

/// A Worker assets-binding call. The script name selects the immutable asset
/// index loaded for that Worker; unlike ingress this never falls back into the
/// Worker and therefore cannot recurse.
pub struct AssetCallReq {
    pub script: String,
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
}
static ASSET_CALL_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<AssetCallReq>> = OnceLock::new();

/// An RPC call on a named `WorkerEntrypoint` of another script. Arguments and
/// the result cross as V8 structured-clone bytes.
pub struct SvcRpcReq {
    pub script: String,
    pub entrypoint: String,
    pub method: String,
    pub args: Vec<u8>,
    pub reply: tokio::sync::oneshot::Sender<Result<Vec<u8>>>,
}
static SVC_RPC_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<SvcRpcReq>> =
    OnceLock::new();
pub fn set_svc_rpc_tx(tx: tokio::sync::mpsc::UnboundedSender<SvcRpcReq>) {
    let _ = SVC_RPC_TX.set(tx);
}
pub fn set_svc_call_tx(tx: tokio::sync::mpsc::UnboundedSender<SvcCallReq>) {
    let _ = SVC_CALL_TX.set(tx);
}
pub fn set_asset_call_tx(tx: tokio::sync::mpsc::UnboundedSender<AssetCallReq>) {
    let _ = ASSET_CALL_TX.set(tx);
}
pub fn set_do_call_tx(tx: tokio::sync::mpsc::UnboundedSender<DoCallReq>) { let _ = DO_CALL_TX.set(tx); }

pub type RequestId = u128;

/// Allocate an id for an ingress or service-binding request so it can be
/// aborted mid-flight.
pub fn next_request_id() -> RequestId { next_do_request_id() }

static NEXT_DO_REQUEST_ID: AtomicU64 = AtomicU64::new(1);
static DO_REQUEST_PROCESS_PREFIX: OnceLock<u64> = OnceLock::new();
static DO_CALL_CANCELS:
    OnceLock<std::sync::Mutex<HashMap<RequestId, tokio::sync::oneshot::Sender<()>>>> =
    OnceLock::new();
fn do_call_cancels(
) -> &'static std::sync::Mutex<HashMap<RequestId, tokio::sync::oneshot::Sender<()>>> {
    DO_CALL_CANCELS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn next_do_request_id() -> RequestId {
    let prefix = *DO_REQUEST_PROCESS_PREFIX.get_or_init(|| {
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes).expect("OS random source unavailable");
        u64::from_ne_bytes(bytes)
    });
    let sequence = NEXT_DO_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    (u128::from(prefix) << 64) | u128::from(sequence)
}

pub fn request_id_string(request_id: RequestId) -> String {
    format!("{request_id:032x}")
}

pub fn parse_request_id(value: &str) -> Option<RequestId> {
    u128::from_str_radix(value, 16).ok()
}

struct DoCallCancelGuard(RequestId);

impl Drop for DoCallCancelGuard {
    fn drop(&mut self) {
        do_call_cancels().lock().unwrap().remove(&self.0);
    }
}

/// An RPC payload crossing the host boundary. JS stubs marshal by V8
/// structured clone (`V8`); the legacy cross-node JSON envelope and the test
/// harness use `Json`. `__dispatchRpc` answers in the flavor it was asked in.
pub enum RpcData {
    Json(String),
    V8(Vec<u8>),
}

/// A native Durable Object RPC call (`stub.someMethod(...args)`).
/// Routing/activation is identical to fetch calls.
pub struct RpcCallReq {
    pub scope: String,
    pub name: Option<String>,
    pub method: String,
    pub args: RpcData,
    pub reply: tokio::sync::oneshot::Sender<Result<RpcData>>,
}
static RPC_CALL_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<RpcCallReq>> = OnceLock::new();
pub fn set_rpc_call_tx(tx: tokio::sync::mpsc::UnboundedSender<RpcCallReq>) { let _ = RPC_CALL_TX.set(tx); }

static NEXT_TIMER_ID: AtomicU64 = AtomicU64::new(1);
static TIMER_CANCELS: OnceLock<std::sync::Mutex<HashMap<u64, tokio::sync::oneshot::Sender<()>>>> =
    OnceLock::new();
fn timer_cancels() -> &'static std::sync::Mutex<HashMap<u64, tokio::sync::oneshot::Sender<()>>> {
    TIMER_CANCELS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
static NEXT_HTTP_STREAM_ID: AtomicU64 = AtomicU64::new(1);
enum HttpStreamSource {
    Response(reqwest::Response),
    Receiver(tokio::sync::mpsc::Receiver<Result<Vec<u8>, String>>),
}
struct HttpStreamEntry {
    created: Instant,
    source: Option<HttpStreamSource>,
    cancelled: tokio::sync::watch::Sender<bool>,
}
static HTTP_STREAMS: OnceLock<std::sync::Mutex<HashMap<u64, HttpStreamEntry>>> =
    OnceLock::new();
fn http_streams() -> &'static std::sync::Mutex<HashMap<u64, HttpStreamEntry>> {
    HTTP_STREAMS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
fn register_http_stream(stream_id: u64, source: HttpStreamSource) {
    let (cancelled, _) = tokio::sync::watch::channel(false);
    let mut streams = http_streams().lock().unwrap();
    streams.retain(|_, stream| stream.created.elapsed() < Duration::from_secs(60));
    streams.insert(
        stream_id,
        HttpStreamEntry {
            created: Instant::now(),
            source: Some(source),
            cancelled,
        },
    );
}
struct ResponseStreamWriter {
    created: Instant,
    writer: tokio::sync::mpsc::Sender<Result<Vec<u8>, String>>,
    finished: tokio::sync::watch::Sender<bool>,
}
static RESPONSE_STREAM_WRITERS:
    OnceLock<std::sync::Mutex<HashMap<u64, ResponseStreamWriter>>> = OnceLock::new();
fn response_stream_writers(
) -> &'static std::sync::Mutex<HashMap<u64, ResponseStreamWriter>> {
    RESPONSE_STREAM_WRITERS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

pub type HttpChunkReceiver = tokio::sync::mpsc::Receiver<Result<Vec<u8>, String>>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WsTarget {
    pub id: u64,
    pub scope: String,
}

/// Encode a cell/service response for the JS side. A text body crosses as a
/// JS string (cheap, lossless), binary as a byte array, and a streaming body
/// by id — serializing a Vec<u8> as a JSON number array is the dominant cost
/// for real DO responses. `ws_target` is carried only by the DO path.
fn encode_http_response(mut response: HttpResponse, ws_target: bool) -> String {
    let mut obj = serde_json::json!({
        "status": response.status,
        "headers": response.headers,
    });
    if ws_target {
        obj["wsTarget"] = serde_json::json!(response.ws);
    }
    if let Some(stream) = response.stream.take() {
        let stream_id = NEXT_HTTP_STREAM_ID.fetch_add(1, Ordering::Relaxed);
        register_http_stream(stream_id, HttpStreamSource::Receiver(stream));
        obj["streamId"] = serde_json::json!(stream_id);
    } else {
        match std::str::from_utf8(&response.body) {
            Ok(text) => obj["body"] = serde_json::Value::String(text.into()),
            Err(_) => obj["bodyBytes"] = serde_json::json!(response.body),
        }
    }
    obj.to_string()
}

pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
    /// A final Worker response that directly forwards an outbound fetch body.
    /// Main hands this reqwest stream to Axum without materializing it.
    pub stream: Option<HttpChunkReceiver>,
    pub headers: Vec<(String, String)>,
    pub ws: Option<WsTarget>,
}

/// Jobs accepted by one resident cell isolate. While a handler awaits an
/// outbound operation, the isolate may service another event, matching the
/// Durable Objects event-loop semantics and allowing RPC call-backs (A→B→A).
pub enum CellJob {
    Fetch {
        request_id: Option<RequestId>,
        scope: String,
        name: Option<String>,
        url: String,
        method: String,
        body: String,
        headers: Vec<(String, String)>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    },
    /// Run the worker's `export default fetch` INSIDE this cell isolate. When
    /// the worker routes `env.NS.get(id)` to a scope this isolate owns, the DO
    /// call resolves in-isolate, avoiding the `__do_call` host round trip.
    WorkerFetch {
        request_id: RequestId,
        url: String,
        method: String,
        body: String,
        headers: Vec<(String, String)>,
        /// Keeps the landing cell unavailable to another top-level Worker
        /// request until this event, including post-response work, is done.
        inline_activity: crate::CellActivityGuard,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    },
    Rpc {
        scope: String,
        name: Option<String>,
        method: String,
        args: RpcData,
        reply: tokio::sync::oneshot::Sender<Result<RpcData>>,
    },
    WsMessage {
        scope: String,
        ws_id: u64,
        msg: String,
        reply: tokio::sync::oneshot::Sender<Result<()>>,
    },
    WsClosed {
        scope: String,
        ws_id: u64,
        code: u16,
        reason: String,
        was_clean: bool,
        reply: tokio::sync::oneshot::Sender<Result<()>>,
    },
    AbortFetch {
        request_id: RequestId,
    },
    Shutdown,
}

/// Outbound WebSocket traffic from a DO's `ws.send`/`ws.close`. The host holds
/// the socket in a task decoupled from the isolate (so the cell can hibernate
/// while the socket lives); `ws.send` routes here by wsId.
pub enum WsOut { Text(String), Close(u16, String) }
static WS_OUT: OnceLock<std::sync::Mutex<HashMap<u64, tokio::sync::mpsc::UnboundedSender<WsOut>>>> =
    OnceLock::new();
struct WsMeta {
    scope: String,
    hibernatable: bool,
    tags: Vec<String>,
    attachment: Option<String>,
    pending: Vec<WsOut>,
}
static WS_META: OnceLock<std::sync::Mutex<HashMap<u64, WsMeta>>> = OnceLock::new();
static REGULAR_WS_COUNTS: OnceLock<std::sync::Mutex<HashMap<String, usize>>> = OnceLock::new();
static NEXT_WS_ID: AtomicU64 = AtomicU64::new(1);
fn ws_out() -> &'static std::sync::Mutex<HashMap<u64, tokio::sync::mpsc::UnboundedSender<WsOut>>> {
    WS_OUT.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
fn ws_meta() -> &'static std::sync::Mutex<HashMap<u64, WsMeta>> {
    WS_META.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
fn regular_ws_counts() -> &'static std::sync::Mutex<HashMap<String, usize>> {
    REGULAR_WS_COUNTS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
fn increment_regular_ws(scope: &str) {
    *regular_ws_counts()
        .lock()
        .unwrap()
        .entry(scope.to_string())
        .or_default() += 1;
}
fn decrement_regular_ws(scope: &str) {
    let mut counts = regular_ws_counts().lock().unwrap();
    let Some(count) = counts.get_mut(scope) else { return };
    *count = count.saturating_sub(1);
    if *count == 0 {
        counts.remove(scope);
    }
}
pub fn has_regular_websocket(scope: &str) -> bool {
    regular_ws_counts()
        .lock()
        .unwrap()
        .get(scope)
        .is_some_and(|count| *count > 0)
}
pub fn ws_next_id() -> u64 { NEXT_WS_ID.fetch_add(1, Ordering::Relaxed) }
pub fn ws_register(id: u64, tx: tokio::sync::mpsc::UnboundedSender<WsOut>) {
    if let Some(meta) = ws_meta().lock().unwrap().get_mut(&id) {
        for pending in meta.pending.drain(..) { let _ = tx.send(pending); }
    }
    ws_out().lock().unwrap().insert(id, tx);
}
pub fn ws_unregister(id: u64) {
    ws_out().lock().unwrap().remove(&id);
    let meta = ws_meta().lock().unwrap().remove(&id);
    if let Some(meta) = meta.filter(|meta| !meta.hibernatable) {
        decrement_regular_ws(&meta.scope);
    }
}
fn ws_emit(id: u64, out: WsOut) {
    if let Some(tx) = ws_out().lock().unwrap().get(&id) {
        tracing::debug!(ws_id = id, "queued outbound WebSocket frame");
        let _ = tx.send(out);
    } else if let Some(meta) = ws_meta().lock().unwrap().get_mut(&id) {
        tracing::debug!(ws_id = id, "buffered pre-upgrade WebSocket frame");
        meta.pending.push(out);
    }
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
    static HTTP_MANUAL: reqwest::Client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none()).build().unwrap();
    static DO_ID_KEYS: RefCell<HashMap<String, [u8; 32]>> = RefCell::new(HashMap::new());
    static CANCELLED_REQUESTS: RefCell<HashSet<RequestId>> = RefCell::new(HashSet::new());
}
fn promise_store(id: u64, r: v8::Global<v8::PromiseResolver>) {
    PROMISES.with(|p| { p.borrow_mut().insert(id, r); });
}

/// Resolve or reject op `id`'s promise with its outcome.
fn resolve_res(tc: &mut v8::PinScope, id: u64, res: Result<asyncrt::OpOut, String>) {
    let g = match PROMISES.with(|p| p.borrow_mut().remove(&id)) { Some(g) => g, None => return };
    let r = v8::Local::new(tc, g);
    match res {
        Ok(asyncrt::OpOut::Str(v)) => { let s = v8::String::new(tc, &v).unwrap(); r.resolve(tc, s.into()); }
        Ok(asyncrt::OpOut::Bytes(b)) => { let v = bytes_value(tc, b); r.resolve(tc, v); }
        Err(e) => { let s = v8::String::new(tc, &e).unwrap(); let ex = v8::Exception::error(tc, s); r.reject(tc, ex); }
    }
}

/// Move `bytes` into a `Uint8Array` without copying.
fn bytes_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    bytes: Vec<u8>,
) -> v8::Local<'s, v8::Value> {
    let len = bytes.len();
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    v8::Uint8Array::new(scope, buffer, 0, len).unwrap().into()
}

fn handler_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| Duration::from_secs(
        std::env::var("CELLS_HANDLER_BUDGET_S").ok()
            .and_then(|value| value.parse().ok()).filter(|seconds| *seconds > 0)
            .unwrap_or(300),
    ))
}

/// Aborts raised on another thread — an HTTP or service-binding caller
/// disconnecting while the target runs in a worker pool. Durable Object aborts
/// also arrive as a reentrant `CellJob::AbortFetch` when a cell thread can
/// service its own channel; a pool worker is blocked inside its handler, so
/// the abort has to be visible from wherever the loop happens to be.
///
/// The counter keeps the common path to one relaxed atomic load per loop turn:
/// with nothing pending, the mutex is never taken.
static PENDING_ABORTS: OnceLock<std::sync::Mutex<std::collections::HashSet<RequestId>>> =
    OnceLock::new();
static PENDING_ABORT_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn pending_aborts() -> &'static std::sync::Mutex<std::collections::HashSet<RequestId>> {
    PENDING_ABORTS.get_or_init(Default::default)
}

/// Mark an in-flight request cancelled from any thread.
pub fn abort_request(request_id: RequestId) {
    if pending_aborts().lock().unwrap().insert(request_id) {
        PENDING_ABORT_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

fn clear_request_cancellation(request_id: RequestId) {
    let _ = take_pending_abort(request_id);
}

fn take_pending_abort(request_id: RequestId) -> bool {
    if PENDING_ABORT_COUNT.load(Ordering::Relaxed) == 0 {
        return false;
    }
    if pending_aborts().lock().unwrap().remove(&request_id) {
        PENDING_ABORT_COUNT.fetch_sub(1, Ordering::Relaxed);
        return true;
    }
    false
}

fn take_request_cancellation(request_id: Option<RequestId>) -> bool {
    request_id.is_some_and(|request_id| {
        CANCELLED_REQUESTS.with(|requests| requests.borrow_mut().remove(&request_id))
            || take_pending_abort(request_id)
    })
}

enum RunLoopOutcome<T> {
    Complete(T),
    RequestCancelled,
}

/// Drive a promise and apply `on_fulfilled` as soon as it settles. The callback
/// may return a composite waitUntil promise after publishing its response.
/// Top-level fetches retain only registered waitUntil work; Durable Object
/// events additionally drain I/O started by the handler because libraries
/// commonly launch that work from synchronous callbacks.
///
/// Every exit path drops the region and purges unresolved host promises. A
/// panicked/aborted op is rejected into JS rather than hanging the isolate.
fn run_loop_then<'s, T, F>(
    tc: &mut v8::PinScope<'s, '_>,
    promise: v8::Local<v8::Promise>,
    cell_rx: Option<&std::sync::mpsc::Receiver<CellJob>>,
    actor_scope: Option<&str>,
    request_id: Option<RequestId>,
    drain_spawned_ops: bool,
    on_fulfilled: F,
) -> Result<RunLoopOutcome<T>>
where
    F: FnOnce(
        &mut v8::PinScope<'s, '_>,
        v8::Local<'s, v8::Value>,
    ) -> Result<(T, Option<v8::Local<'s, v8::Promise>>)>,
{
    let mut region: JoinSet<(u64, Result<asyncrt::OpOut, String>)> =
        JoinSet::new();
    let mut idmap: HashMap<tokio::task::Id, u64> = HashMap::new();
    let started = Instant::now();
    let budget = handler_budget();
    let mut on_fulfilled = Some(on_fulfilled);
    let mut output = None;
    let mut background = None;
    let mut request_cancelled = false;
    // Unknown until the handler first suspends. Cache the deadline so an actor
    // with pending async I/O does not query SQLite on every 10 ms input-gate
    // wakeup. Reentrant events invalidate it because they may change the alarm.
    let mut next_alarm_at: Option<Option<i64>> = None;
    let result = loop {
        let mut published_this_turn = false;
        if !request_cancelled && take_request_cancellation(request_id) {
            request_cancelled = true;
            if let Some(id) = request_id {
                let _ = abort_incoming_request(tc, id);
            }
            background = end_event_context(tc)?;
        }
        for (id, fut) in asyncrt::drain_spawns() {
            let h = region.spawn_on(async move { (id, fut.await) }, &asyncrt::op_handle());
            idmap.insert(h.id(), id);
        }
        tc.perform_microtask_checkpoint(); // fire .then chains; they may enqueue ops
        if let Some(error) = take_execution_termination(tc) {
            break Err(error);
        }
        for (id, fut) in asyncrt::drain_spawns() {
            let h = region.spawn_on(async move { (id, fut.await) }, &asyncrt::op_handle());
            idmap.insert(h.id(), id);
        }
        if !request_cancelled && output.is_none() {
            match promise.state() {
                v8::PromiseState::Fulfilled => {
                    let callback = on_fulfilled.take().expect("handler callback used once");
                    let (value, wait_until) = callback(tc, promise.result(tc))?;
                    published_this_turn = wait_until.is_some();
                    output = Some(value);
                    background = wait_until;
                }
                v8::PromiseState::Rejected =>
                    break Err(anyhow!("rejected: {}", reject_reason(tc, promise))),
                v8::PromiseState::Pending => {}
            }
        }
        // Reentrant jobs are serviced before AND after the response publishes:
        // post-response waitUntil work may call back into this cell (A→A), and
        // a pending job would otherwise stall until the handler budget.
        if let Some(rx) = cell_rx {
            let mut serviced_event = false;
            while service_reentrant(tc, rx)? {
                serviced_event = true;
                // Adopt ops the job just enqueued (an AbortFetch's abort
                // listener registering waitUntil work, say) BEFORE the next
                // job runs: a reentrant dispatch drains the shared spawn
                // queue into its own region and aborts the survivors on
                // exit, so an op left queued here would be silently killed
                // and its promise purged — this event then waits on it
                // forever.
                for (id, fut) in asyncrt::drain_spawns() {
                    let h = region
                        .spawn_on(async move { (id, fut.await) }, &asyncrt::op_handle());
                    idmap.insert(h.id(), id);
                }
            }
            if output.is_none()
                && !request_cancelled
                && take_request_cancellation(request_id)
            {
                request_cancelled = true;
                if let Some(id) = request_id {
                    let _ = abort_incoming_request(tc, id);
                }
                background = end_event_context(tc)?;
            }
            if serviced_event {
                next_alarm_at = None;
            }
            tc.perform_microtask_checkpoint();
            if let Some(error) = take_execution_termination(tc) {
                break Err(error);
            }
            if !request_cancelled && output.is_none() {
                match promise.state() {
                    v8::PromiseState::Fulfilled => {
                        let callback = on_fulfilled.take().expect("handler callback used once");
                        let (value, wait_until) = callback(tc, promise.result(tc))?;
                        published_this_turn = wait_until.is_some();
                        output = Some(value);
                        background = wait_until;
                    }
                    v8::PromiseState::Rejected =>
                        break Err(anyhow!("rejected: {}", reject_reason(tc, promise))),
                    v8::PromiseState::Pending => {}
                }
            }
        }
        // Response marshalling can start a bounded JS-to-host body pump and
        // register it with waitUntil. Drive the pump once and move its native
        // ops into this event region before checking whether the region is
        // empty. Pending handlers pay only the branch above.
        if published_this_turn {
            tc.perform_microtask_checkpoint();
            if let Some(error) = take_execution_termination(tc) {
                break Err(error);
            }
            for (id, fut) in asyncrt::drain_spawns() {
                let h = region.spawn_on(async move { (id, fut.await) }, &asyncrt::op_handle());
                idmap.insert(h.id(), id);
            }
        }
        if request_cancelled || output.is_some() {
            let event_done = match background {
                None => true,
                Some(wait_until) => match wait_until.state() {
                    v8::PromiseState::Fulfilled => true,
                    v8::PromiseState::Rejected => {
                        tracing::warn!(
                            error = %reject_reason(tc, wait_until),
                            "waitUntil aggregate rejected",
                        );
                        true
                    }
                    v8::PromiseState::Pending => false,
                },
            };
            if event_done && (request_cancelled || !drain_spawned_ops || region.is_empty()) {
                if request_cancelled {
                    break Ok(RunLoopOutcome::RequestCancelled);
                }
                break Ok(RunLoopOutcome::Complete(output.take().unwrap()));
            }
        }
        if !request_cancelled && output.is_none() {
            if let Some(scope) = actor_scope {
                let alarm_at = *next_alarm_at
                    .get_or_insert_with(|| storage::get_alarm(scope));
                if alarm_at.is_some_and(|alarm_at| alarm_at <= unix_now_ms()) {
                    service_due_alarm(tc, scope, cell_rx.expect("actor events have a receiver"))?;
                    next_alarm_at = None;
                    continue;
                }
            }
        }
        if region.is_empty() {
            if request_cancelled {
                tracing::warn!("request-cancellation waitUntil stalled with no pending op");
                break Ok(RunLoopOutcome::RequestCancelled);
            }
            if output.is_none() {
                if let (Some(rx), Some(Some(alarm_at))) = (cell_rx, next_alarm_at) {
                    let elapsed = started.elapsed();
                    if elapsed >= budget {
                        break Err(anyhow!("handler exceeded {}s budget", budget.as_secs()));
                    }
                    let until_alarm = Duration::from_millis(
                        alarm_at.saturating_sub(unix_now_ms()).max(0) as u64,
                    );
                    let wait = (budget - elapsed).min(until_alarm);
                    match rx.recv_timeout(wait) {
                        Ok(job) => {
                            if !handle_reentrant_job(tc, rx, job)? {
                                break Err(anyhow!("cell shutting down"));
                            }
                            next_alarm_at = None;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            break Err(anyhow!("cell channel disconnected"));
                        }
                    }
                    continue;
                }
            }
            break match output.take() {
                Some(_) => Err(anyhow!("waitUntil stalled with no pending op")),
                None => Err(anyhow!("handler stalled: awaited work with no pending op")),
            };
        }
        let elapsed = started.elapsed();
        if elapsed >= budget {
            if request_cancelled {
                tracing::warn!("request-cancellation waitUntil exceeded handler budget");
                break Ok(RunLoopOutcome::RequestCancelled);
            }
            break Err(anyhow!("handler exceeded {}s budget", budget.as_secs()));
        }
        // block until one op completes (or the remaining budget elapses). The
        // timeout must be built INSIDE the runtime context, hence the async {}.
        let remaining = budget - elapsed;
        // An abortable ingress or service-binding request has to notice a
        // cancellation raised on another thread, so its wait is bounded the
        // same way an actor's is. Non-abortable internal fetches retain the
        // uncapped wait.
        let mut wait = if cell_rx.is_some() || request_id.is_some() {
            remaining.min(Duration::from_millis(10))
        } else {
            remaining
        };
        if let Some(Some(alarm_at)) = next_alarm_at {
            wait = wait.min(Duration::from_millis(
                alarm_at.saturating_sub(unix_now_ms()).max(0) as u64,
            ));
        }
        let joined = asyncrt::block_on(async {
            tokio::time::timeout(wait, region.join_next_with_id()).await
        });
        match joined {
            Ok(Some(Ok((tid, (id, res))))) => {
                idmap.remove(&tid);
                resolve_res(tc, id, res);
                next_alarm_at = None;
            }
            Ok(Some(Err(je))) => { // op panicked/aborted → reject its promise
                if let Some(id) = idmap.remove(&je.id()) {
                    resolve_res(tc, id, Err("op aborted".into()));
                    next_alarm_at = None;
                }
            }
            Ok(None) => {}          // region drained concurrently; loop re-checks
            Err(_) if cell_rx.is_some() || request_id.is_some() => continue,
            Err(_) => break Err(anyhow!("handler exceeded {}s budget", budget.as_secs())),
        }
    };
    // region close: `region` drops here (aborts survivors); purge resolvers for
    // anything still pending or enqueued-but-unspawned so PROMISES can't leak.
    for id in idmap.values() { PROMISES.with(|p| { p.borrow_mut().remove(id); }); }
    for (id, _) in asyncrt::drain_spawns() { PROMISES.with(|p| { p.borrow_mut().remove(&id); }); }
    result
}

fn run_loop<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    promise: v8::Local<v8::Promise>,
    cell_rx: Option<&std::sync::mpsc::Receiver<CellJob>>,
) -> Result<v8::Local<'s, v8::Value>> {
    match run_loop_then(tc, promise, cell_rx, None, None, false, |_tc, value| {
        Ok((value, None))
    })? {
        RunLoopOutcome::Complete(value) => Ok(value),
        RunLoopOutcome::RequestCancelled => Err(anyhow!("The client has disconnected")),
    }
}

/// Result of a cooperative dispatch step: a settled response, or a still-pending
/// handler promise the caller must keep driving.
pub enum Dispatch {
    Done(HttpResponse),
    Pending(v8::Global<v8::Promise>),
}

/// Drain microtasks and read the handler promise's state: settled → `Done`
/// (closing the event context), pending → `Pending` (a `Global` that survives
/// the caller's await). No blocking.
fn settle(tc: &mut v8::PinScope, promise: v8::Local<v8::Promise>) -> Result<Dispatch> {
    tc.perform_microtask_checkpoint();
    if let Some(error) = take_execution_termination(tc) {
        let _ = end_event_context(tc);
        return Err(error);
    }
    match promise.state() {
        v8::PromiseState::Fulfilled => {
            let _wait_until = end_event_context(tc)?;
            Ok(Dispatch::Done(read_response(tc, promise.result(tc), None)?))
        }
        v8::PromiseState::Rejected => {
            let reason = reject_reason(tc, promise);
            let _ = end_event_context(tc);
            Err(anyhow!("handler rejected: {reason}"))
        }
        v8::PromiseState::Pending => Ok(Dispatch::Pending(v8::Global::new(tc, promise))),
    }
}

fn resolved_promise<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    value: v8::Local<'s, v8::Value>,
) -> Result<v8::Local<'s, v8::Promise>> {
    let resolver = v8::PromiseResolver::new(tc)
        .ok_or_else(|| anyhow!("could not create event promise"))?;
    resolver.resolve(tc, value);
    Ok(resolver.get_promise(tc))
}

/// Publish a fetch response when the handler settles, then keep driving the
/// event region so waitUntil work can complete without delaying headers or a
/// streaming body.
fn complete_fetch_event<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    ret: v8::Local<'s, v8::Value>,
    cell_rx: Option<&std::sync::mpsc::Receiver<CellJob>>,
    critical_scope: Option<&str>,
    request_id: Option<RequestId>,
    reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
) {
    let promise = match ret.try_cast::<v8::Promise>() {
        Ok(promise) => Ok(promise),
        Err(_) => resolved_promise(tc, ret),
    };
    let mut reply = Some(reply);
    let result = promise.and_then(|promise| {
        run_loop_then(tc, promise, cell_rx, critical_scope, request_id, false, |tc, value| {
            if let Some(error) =
                critical_scope.and_then(storage::sql_critical_error)
            {
                return Err(anyhow!(error));
            }
            let response = read_response(tc, value, cell_rx)?;
            let wait_until = end_event_context(tc)?;
            if let Some(reply) = reply.take() {
                let _ = reply.send(Ok(response));
            }
            Ok(((), wait_until))
        })
    });
    let result = match critical_scope.and_then(storage::sql_critical_error) {
        Some(error) => Err(anyhow!(error)),
        None => result,
    };
    match result {
        Ok(RunLoopOutcome::Complete(())) => {}
        Ok(RunLoopOutcome::RequestCancelled) => {
            if let Some(reply) = reply.take() {
                let _ = reply.send(Err(anyhow!("The client has disconnected")));
            }
        }
        Err(error) => {
            let _ = end_event_context(tc);
            if let Some(reply) = reply.take() {
                let _ = reply.send(Err(error));
            } else {
                tracing::warn!(%error, "post-response event work failed");
            }
        }
    }
}

fn run_event_value<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    ret: v8::Local<'s, v8::Value>,
    cell_rx: Option<&std::sync::mpsc::Receiver<CellJob>>,
    actor_scope: Option<&str>,
    request_id: Option<RequestId>,
) -> Result<v8::Local<'s, v8::Value>> {
    let promise = match ret.try_cast::<v8::Promise>() {
        Ok(promise) => promise,
        Err(_) => resolved_promise(tc, ret)?,
    };
    let result = run_loop_then(
        tc,
        promise,
        cell_rx,
        actor_scope,
        request_id,
        true,
        |tc, value| {
        Ok((value, end_event_context(tc)?))
        },
    );
    match result {
        Ok(RunLoopOutcome::Complete(value)) => Ok(value),
        Ok(RunLoopOutcome::RequestCancelled) =>
            Err(anyhow!("The client has disconnected")),
        Err(error) => {
            let _ = end_event_context(tc);
            Err(error)
        }
    }
}

fn handle_reentrant_job(
    tc: &mut v8::PinScope,
    rx: &std::sync::mpsc::Receiver<CellJob>,
    job: CellJob,
) -> Result<bool> {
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
            let result = register_actor_name(tc, &scope, name.as_deref())
                .and_then(|()| {
                    call_dispatch_to(
                        tc,
                        &scope,
                        &url,
                        &method,
                        &body,
                        &headers,
                        rx,
                        request_id,
                    )
                });
            let _ = reply.send(result);
        }
        CellJob::Rpc { scope, name, method, args, reply } => {
            let result = register_actor_name(tc, &scope, name.as_deref())
                .and_then(|()| call_dispatch_rpc(tc, &scope, &method, args, rx));
            let _ = reply.send(result);
        }
        CellJob::WsMessage { scope, ws_id, msg, reply } => {
            let result = call_dispatch_ws(tc, &scope, ws_id, &msg, rx);
            let _ = reply.send(result);
        }
        CellJob::WsClosed {
            scope,
            ws_id,
            code,
            reason,
            was_clean,
            reply,
        } => {
            let result =
                call_dispatch_ws_closed(tc, &scope, ws_id, code, &reason, was_clean, rx);
            let _ = reply.send(result);
        }
        // Reentrant worker-fetch does not arise for sync handlers (resolves in
        // microtasks without an await). The prototype's inline-worker flow never
        // re-enters here; a real async worker under the flag would need the
        // non-reentrant path. Reply so the caller never hangs.
        CellJob::WorkerFetch { reply, .. } => {
            let _ = reply.send(Err(anyhow!("reentrant worker-fetch unsupported")));
        }
        CellJob::AbortFetch { request_id } => {
            match abort_incoming_request(tc, request_id) {
                Ok(true) => {
                    CANCELLED_REQUESTS.with(|requests| {
                        requests.borrow_mut().insert(request_id);
                    });
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%error, request_id, "incoming request abort listener failed");
                }
            }
        }
        CellJob::Shutdown => return Ok(false),
    }
    Ok(true)
}

fn abort_incoming_request(tc: &mut v8::PinScope, request_id: RequestId) -> Result<bool> {
    let global = tc.get_current_context().global(tc);
    let key = v8::String::new(tc, "__abortIncomingRequest").unwrap();
    let function: v8::Local<v8::Function> = global
        .get(tc, key.into())
        .ok_or_else(|| anyhow!("no __abortIncomingRequest"))?
        .try_into()
        .map_err(|_| anyhow!("__abortIncomingRequest is not a function"))?;
    let request_id = v8::String::new(tc, &request_id_string(request_id)).unwrap();
    let recv = v8::undefined(tc).into();
    let result = function
        .call(tc, recv, &[request_id.into()])
        .ok_or_else(|| anyhow!("__abortIncomingRequest threw"))?;
    Ok(result.boolean_value(tc))
}

fn service_reentrant(tc: &mut v8::PinScope,
                     rx: &std::sync::mpsc::Receiver<CellJob>) -> Result<bool> {
    let job = match rx.try_recv() {
        Ok(job) => job,
        Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(false),
        Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(false),
    };
    handle_reentrant_job(tc, rx, job)
}

fn unix_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn call_fire_alarm(
    tc: &mut v8::PinScope,
    scope: &str,
    scheduled_time: i64,
    retry: i64,
    rx: &std::sync::mpsc::Receiver<CellJob>,
) -> std::result::Result<(), AlarmRunError> {
    let context = tc.get_current_context();
    let global = context.global(tc);
    let key = v8::String::new(tc, "__fireAlarm").unwrap();
    let function: v8::Local<v8::Function> = global
        .get(tc, key.into())
        .ok_or_else(|| AlarmRunError::infrastructure(anyhow!("no __fireAlarm")))?
        .try_into()
        .map_err(|_| AlarmRunError::infrastructure(anyhow!("__fireAlarm is not a function")))?;
    let scope = v8::String::new(tc, scope).unwrap();
    let scheduled_time = v8::Number::new(tc, scheduled_time as f64);
    let retry = v8::Number::new(tc, retry as f64);
    let recv = v8::undefined(tc).into();
    begin_event_context(tc).map_err(AlarmRunError::infrastructure)?;
    let Some(ret) = function.call(
        tc,
        recv,
        &[scope.into(), scheduled_time.into(), retry.into()],
    ) else {
        let _ = end_event_context(tc);
        return Err(AlarmRunError::user(anyhow!("alarm threw")));
    };
    run_event_value(tc, ret, Some(rx), None, None)
        .map_err(AlarmRunError::user)?;
    Ok(())
}

fn service_due_alarm(
    tc: &mut v8::PinScope,
    scope: &str,
    rx: &std::sync::mpsc::Receiver<CellJob>,
) -> Result<()> {
    let now = unix_now_ms();
    let Some((scheduled_time, retry)) = storage::due_alarm_entry(scope, now) else {
        return Ok(());
    };
    storage::begin_alarm_handler(scope, scheduled_time);
    match call_fire_alarm(tc, scope, scheduled_time, retry, rx) {
        Ok(()) => {
            storage::finish_alarm_handler(scope, true, now);
            tracing::info!(cell = %scope, scheduled_time, "alarm fired reentrantly");
        }
        Err(error) => {
            let counts_against_limit = error.counts_against_limit();
            storage::finish_alarm_handler_with_retry_policy(
                scope,
                false,
                now,
                counts_against_limit,
            );
            tracing::warn!(
                %error,
                cell = %scope,
                scheduled_time,
                counts_against_limit,
                "reentrant alarm failed; backing off",
            );
        }
    }
    Ok(())
}

fn call_dispatch_to(tc: &mut v8::PinScope, scope: &str, url: &str, method: &str, body: &str,
                    headers: &[(String, String)],
                    rx: &std::sync::mpsc::Receiver<CellJob>,
                    request_id: Option<RequestId>) -> Result<HttpResponse> {
    let context = tc.get_current_context();
    let global = context.global(tc);
    let key = v8::String::new(tc, "__dispatchTo").unwrap();
    let f: v8::Local<v8::Function> = global.get(tc, key.into())
        .ok_or_else(|| anyhow!("no __dispatchTo"))?.try_into().map_err(|_| anyhow!("not fn"))?;
    let sc = v8::String::new(tc, scope).unwrap();
    let u = v8::String::new(tc, url).unwrap();
    let m = v8::String::new(tc, method).unwrap();
    let b = v8::String::new(tc, body).unwrap();
    let h = v8::String::new(tc, &serde_json::to_string(headers)?).unwrap();
    let request_id_value: v8::Local<v8::Value> = match request_id {
        Some(request_id) => v8::String::new(tc, &request_id_string(request_id)).unwrap().into(),
        None => v8::null(tc).into(),
    };
    let recv = v8::undefined(tc).into();
    begin_event_context(tc)?;
    let Some(ret) = f.call(
        tc,
        recv,
        &[sc.into(), u.into(), m.into(), b.into(), h.into(), request_id_value],
    ) else {
        let _ = end_event_context(tc);
        return Err(anyhow!("dispatchTo threw"));
    };
    let ret = run_event_value(tc, ret, Some(rx), Some(scope), request_id);
    if let Some(error) = storage::sql_critical_error(scope) {
        return Err(anyhow!(error));
    }
    let ret = ret?;
    read_response(tc, ret, Some(rx))
}

/// An `RpcData` payload as the JS argument `__dispatchRpc` expects: a string
/// for the JSON flavor, a `Uint8Array` for structured clone.
fn rpc_data_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    data: RpcData,
) -> v8::Local<'s, v8::Value> {
    match data {
        RpcData::Json(json) => v8::String::new(scope, &json).unwrap().into(),
        RpcData::V8(bytes) => bytes_value(scope, bytes),
    }
}

/// The inverse: `__dispatchRpc` answers in the flavor it was asked in.
fn rpc_data_ret(
    scope: &mut v8::PinScope,
    ret: v8::Local<v8::Value>,
) -> RpcData {
    match view_bytes(ret) {
        Some(bytes) => RpcData::V8(bytes),
        None => RpcData::Json(ret.to_rust_string_lossy(scope)),
    }
}

fn call_dispatch_rpc(tc: &mut v8::PinScope, scope: &str, method: &str,
                     args: RpcData,
                     rx: &std::sync::mpsc::Receiver<CellJob>) -> Result<RpcData> {
    let context = tc.get_current_context();
    let global = context.global(tc);
    let key = v8::String::new(tc, "__dispatchRpc").unwrap();
    let f: v8::Local<v8::Function> = global.get(tc, key.into())
        .ok_or_else(|| anyhow!("no __dispatchRpc"))?.try_into().map_err(|_| anyhow!("not fn"))?;
    let sc = v8::String::new(tc, scope).unwrap();
    let method = v8::String::new(tc, method).unwrap();
    let args = rpc_data_value(tc, args);
    let recv = v8::undefined(tc).into();
    begin_event_context(tc)?;
    let Some(ret) = f.call(tc, recv, &[sc.into(), method.into(), args]) else {
        let _ = end_event_context(tc);
        return Err(anyhow!("dispatchRpc threw"));
    };
    let ret = run_event_value(tc, ret, Some(rx), Some(scope), None);
    if let Some(error) = storage::sql_critical_error(scope) {
        return Err(anyhow!(error));
    }
    let ret = ret?;
    Ok(rpc_data_ret(tc, ret))
}

fn call_dispatch_ws(tc: &mut v8::PinScope, scope: &str, ws_id: u64, msg: &str,
                    rx: &std::sync::mpsc::Receiver<CellJob>) -> Result<()> {
    let context = tc.get_current_context();
    let global = context.global(tc);
    let key = v8::String::new(tc, "__wsMessage").unwrap();
    let f: v8::Local<v8::Function> = global.get(tc, key.into())
        .ok_or_else(|| anyhow!("no __wsMessage"))?.try_into().map_err(|_| anyhow!("not fn"))?;
    let sc = v8::String::new(tc, scope).unwrap();
    let id = v8::Number::new(tc, ws_id as f64);
    let msg = v8::String::new(tc, msg).unwrap();
    let recv = v8::undefined(tc).into();
    begin_event_context(tc)?;
    let Some(ret) = f.call(tc, recv, &[sc.into(), id.into(), msg.into()]) else {
        let _ = end_event_context(tc);
        return Err(anyhow!("wsMessage threw"));
    };
    let result = run_event_value(tc, ret, Some(rx), Some(scope), None);
    if let Some(error) = storage::sql_critical_error(scope) {
        return Err(anyhow!(error));
    }
    result?;
    Ok(())
}

fn call_dispatch_ws_closed(tc: &mut v8::PinScope, scope: &str, ws_id: u64,
                           code: u16, reason: &str, was_clean: bool,
                           rx: &std::sync::mpsc::Receiver<CellJob>) -> Result<()> {
    let context = tc.get_current_context();
    let global = context.global(tc);
    let key = v8::String::new(tc, "__wsClosed").unwrap();
    let f: v8::Local<v8::Function> = global.get(tc, key.into())
        .ok_or_else(|| anyhow!("no __wsClosed"))?.try_into().map_err(|_| anyhow!("not fn"))?;
    let sc = v8::String::new(tc, scope).unwrap();
    let id = v8::Number::new(tc, ws_id as f64);
    let code = v8::Number::new(tc, f64::from(code));
    let reason = v8::String::new(tc, reason).unwrap();
    let was_clean = v8::Boolean::new(tc, was_clean);
    let recv = v8::undefined(tc).into();
    begin_event_context(tc)?;
    let Some(ret) = f.call(
        tc,
        recv,
        &[
            sc.into(),
            id.into(),
            code.into(),
            reason.into(),
            was_clean.into(),
        ],
    ) else {
        let _ = end_event_context(tc);
        return Err(anyhow!("wsClosed threw"));
    };
    let result = run_event_value(tc, ret, Some(rx), Some(scope), None);
    if let Some(error) = storage::sql_critical_error(scope) {
        return Err(anyhow!(error));
    }
    result?;
    Ok(())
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

/// Per-worker compatibility switches, derived from the manifest's
/// compatibility date and flags (Workerd compatibility-date.capnp). `Default`
/// is every switch off; production derives real values in `main`.
#[derive(Clone, Copy, Default)]
pub struct Compat {
    pub delete_all_deletes_alarm: bool,
    /// `js_rpc`: RPC on a Durable Object class that does not extend
    /// `DurableObject` (Workerd worker-rpc.c++ getTargetInfo()).
    pub js_rpc: bool,
    /// `fetcher_has_get_put_delete` (off = `fetcher_no_get_put_delete`,
    /// default on for dates >= 2024-03-26): the deprecated `get()`/`put()`/
    /// `delete()` HTTP helpers on stubs (Workerd http.c++ Fetcher).
    pub fetcher_get_put_delete: bool,
}

pub struct WorkerConfig {
    src: String,
    script_name: String,
    do_classes: Vec<String>,
    bindings: Vec<(String, String)>,
    r2_bindings: Vec<String>,
    ai_binding: Option<String>,
    vars: Vec<(String, String)>,
    node: String,
    text: Vec<(String, String)>,
    compat: Compat,
    /// `[[services]]`: (binding name, target script, optional entrypoint).
    /// The target runs in this process; see [[service-bindings]].
    services: Vec<(String, String, Option<String>)>,
    asset_binding: Option<String>,
}

impl WorkerConfig {
    pub fn new(
        src: String,
        script_name: String,
        do_classes: Vec<String>,
        bindings: Vec<(String, String)>,
        r2_bindings: Vec<String>,
        ai_binding: Option<String>,
        vars: Vec<(String, String)>,
        node: String,
        text: Vec<(String, String)>,
        compat: Compat,
    ) -> Self {
        Self {
            src,
            script_name,
            do_classes,
            bindings,
            r2_bindings,
            ai_binding,
            vars,
            node,
            text,
            compat,
            services: Vec::new(),
            asset_binding: None,
        }
    }

    /// Declare the service bindings this Worker may call.
    pub fn with_services(
        mut self,
        services: Vec<(String, String, Option<String>)>,
    ) -> Self {
        self.services = services;
        self
    }

    pub fn with_asset_binding(mut self, binding: Option<String>) -> Self {
        self.asset_binding = binding;
        self
    }

    pub fn script_name(&self) -> &str { &self.script_name }

    pub fn services(&self) -> &[(String, String, Option<String>)] {
        &self.services
    }
}

pub struct Worker {
    inner: Option<WorkerIsolate>,
    config: Arc<WorkerConfig>,
    owned: Arc<[String]>,
}

pub struct WorkerIsolate {
    isolate: v8::OwnedIsolate,
    context: v8::Global<v8::Context>,
    fetch: v8::Global<v8::Function>,
    original_heap_limit: usize,
    runtime_state: Arc<ActorRuntimeState>,
}

impl std::ops::Deref for Worker {
    type Target = WorkerIsolate;

    fn deref(&self) -> &Self::Target {
        self.inner.as_ref().expect("Worker isolate unavailable")
    }
}

impl std::ops::DerefMut for Worker {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.inner.as_mut().expect("Worker isolate unavailable")
    }
}

const DEFAULT_V8_HEAP_LIMIT_BYTES: usize = 128 * 1024 * 1024;
const V8_HEAP_EMERGENCY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct HeapLimitState {
    excessively_exceeded: AtomicBool,
}

type SerializedPut = (String, Vec<u8>);
type PendingPuts = HashMap<String, Vec<SerializedPut>>;

#[derive(Default)]
struct ActorRuntimeState {
    termination: std::sync::Mutex<Option<ExecutionTermination>>,
    pending_puts: std::sync::Mutex<PendingPuts>,
    worker_exit_requested: AtomicBool,
}

struct ExecutionTermination {
    error: String,
    actor_scope: Option<String>,
}

fn finish_terminated_actor_event(scope: &mut v8::PinScope, actor_scope: &str) {
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "__endTerminatedActorEvent").unwrap();
    let Some(value) = global.get(scope, key.into()) else {
        return;
    };
    let Ok(function) = v8::Local::<v8::Function>::try_from(value) else {
        return;
    };
    let actor_scope = v8::String::new(scope, actor_scope).unwrap();
    let recv = v8::undefined(scope).into();
    let _ = function.call(scope, recv, &[actor_scope.into()]);
}

fn take_execution_termination(scope: &mut v8::PinScope) -> Option<anyhow::Error> {
    let state = scope.get_slot::<Arc<ActorRuntimeState>>().cloned();
    let termination = state
        .and_then(|state| state.termination.lock().ok()?.take());
    let is_terminating = scope.is_execution_terminating();
    if termination.is_some() || is_terminating {
        scope.cancel_terminate_execution();
    }
    if let Some(termination) = termination {
        if let Some(actor_scope) = termination.actor_scope {
            finish_terminated_actor_event(scope, &actor_scope);
        }
        return Some(anyhow!(termination.error));
    }
    is_terminating.then(|| anyhow!("JavaScript execution was terminated"))
}

extern "C" fn near_heap_limit(
    data: *mut std::ffi::c_void,
    current_heap_limit: usize,
    _initial_heap_limit: usize,
) -> usize {
    // SAFETY: `data` points into the Arc stored in the isolate slot. Worker::drop
    // removes this callback before the isolate (and its slots) are destroyed.
    let state = unsafe { &*(data as *const HeapLimitState) };
    state.excessively_exceeded.store(true, Ordering::Relaxed);
    // V8 fatally aborts the process if a near-limit callback does not extend
    // the limit. This reserve lets JS observe condemnation and unwind.
    current_heap_limit.saturating_add(V8_HEAP_EMERGENCY_BYTES)
}

fn v8_heap_limit_bytes() -> usize {
    std::env::var("CELLS_V8_HEAP_LIMIT_MB")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .and_then(|megabytes| megabytes.checked_mul(1024 * 1024))
        .filter(|bytes| *bytes > 0)
        .unwrap_or(DEFAULT_V8_HEAP_LIMIT_BYTES)
}

impl Drop for WorkerIsolate {
    fn drop(&mut self) {
        self.isolate
            .remove_near_heap_limit_callback(near_heap_limit, self.original_heap_limit);
    }
}

#[derive(Debug)]
pub struct AlarmRunError {
    source: anyhow::Error,
    counts_against_limit: bool,
}

impl AlarmRunError {
    fn infrastructure(source: anyhow::Error) -> Self {
        Self {
            source,
            counts_against_limit: false,
        }
    }

    fn user(source: anyhow::Error) -> Self {
        Self {
            source,
            counts_against_limit: true,
        }
    }

    pub fn counts_against_limit(&self) -> bool {
        self.counts_against_limit
    }
}

impl std::fmt::Display for AlarmRunError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.source.fmt(formatter)
    }
}

impl std::error::Error for AlarmRunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.source()
    }
}

impl Worker {
    /// Compile the worker module, wire the DO harness, and extract the entry
    /// `fetch`. `do_classes` come from the manifest; `bindings` maps a binding
    /// name to a DO class name (from wrangler metadata).
    pub fn load(src: &str, script_name: &str, do_classes: &[String],
                bindings: &[(String, String)],
                r2_bindings: &[String], ai_binding: Option<&str>,
                vars: &[(String, String)], owned: &[String], node: &str,
                text: &[(String, String)], compat: Compat) -> Result<Worker> {
        let config = Arc::new(WorkerConfig::new(
            src.to_string(),
            script_name.to_string(),
            do_classes.to_vec(),
            bindings.to_vec(),
            r2_bindings.to_vec(),
            ai_binding.map(str::to_string),
            vars.to_vec(),
            node.to_string(),
            text.to_vec(),
            compat,
        ));
        Self::load_config(config, owned)
    }

    pub fn load_config(config: Arc<WorkerConfig>, owned: &[String]) -> Result<Worker> {
        Self::load_config_owned(config, Arc::from(owned.to_vec()))
    }

    fn load_config_owned(
        config: Arc<WorkerConfig>,
        owned: Arc<[String]>,
    ) -> Result<Worker> {
        let src = config.src.as_str();
        let script_name = config.script_name.as_str();
        let do_classes = config.do_classes.as_slice();
        let bindings = config.bindings.as_slice();
        let r2_bindings = config.r2_bindings.as_slice();
        let ai_binding = config.ai_binding.as_deref();
        let vars = config.vars.as_slice();
        let node = config.node.as_str();
        let text = config.text.as_slice();
        let compat = config.compat;
        let params = v8::CreateParams::default().heap_limits(0, v8_heap_limit_bytes());
        let mut isolate = v8::Isolate::new(params);
        // Dynamic `import()` of builtin specifiers; per-import()-call only.
        isolate.set_host_import_module_dynamically_callback(
            host_import_module_dynamically);
        let original_heap_limit = isolate.get_heap_statistics().heap_size_limit();
        let heap_limit_state = Arc::new(HeapLimitState::default());
        let runtime_state = Arc::new(ActorRuntimeState::default());
        let heap_limit_state_ptr =
            Arc::as_ptr(&heap_limit_state) as *mut HeapLimitState as *mut std::ffi::c_void;
        isolate.set_slot(heap_limit_state);
        isolate.set_slot(runtime_state.clone());
        isolate.add_near_heap_limit_callback(near_heap_limit, heap_limit_state_ptr);
        let (context, fetch) = {
            v8::scope!(let hs, &mut isolate);
            let context = v8::Context::new(hs, Default::default());
            let cs = &mut v8::ContextScope::new(hs, context);
            let tc = std::pin::pin!(v8::TryCatch::new(cs));
            let scope = &mut tc.init();

            install_ops(scope, context);
            install_prelude(scope)?;   // lifted deno3 Web APIs
            install_harness(scope)?;   // DO object model + minimal Response
            install_lazy_globals(scope)?;
            // A global, so it must exist before the module evaluates: bundles
            // read Cloudflare.compatibilityFlags at module scope.
            inject_compatibility_flags(scope, compat)?;
            inject_storage_compatibility(scope, compat)?;

            let module = match compile_module(scope, "worker.js", src) {
                Some(m) => m,
                None => return Err(anyhow!("compile: {}", exc!(scope))),
            };
            register_stubs(scope, src, text); // cloudflare:*/node:* + text modules
            module.instantiate_module(scope, resolve_external)
                .ok_or_else(|| anyhow!("instantiate: {}", exc!(scope)))?;
            let ev = match module.evaluate(scope) {
                Some(value) => value,
                None => {
                    if let Some(error) = take_execution_termination(scope) {
                        return Err(error);
                    }
                    return Err(anyhow!("evaluate: {}", exc!(scope)));
                }
            };
            if let Some(error) = take_execution_termination(scope) {
                return Err(error);
            }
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
            inject_namespace_keys(scope, script_name, do_classes)?;
            populate_cf_exports(scope, ns, do_classes)?;
            register_entrypoints(scope, ns)?;
            // build env from bindings and stash it in the harness
            build_env(
                scope,
                script_name,
                bindings,
                r2_bindings,
                ai_binding,
                vars,
                &config.services,
                config.asset_binding.as_deref(),
            )?;
            // tell the harness which cells are local (route the rest cross-node)
            inject_routing(scope, owned.as_ref(), node)?;

            // entry fetch
            let dk = v8::String::new(scope, "default").unwrap();
            let default = ns.get(scope, dk.into()).ok_or_else(|| anyhow!("no default export"))?
                .to_object(scope).ok_or_else(|| anyhow!("default not object"))?;
            let fk = v8::String::new(scope, "fetch").unwrap();
            let f: v8::Local<v8::Function> = default.get(scope, fk.into())
                .ok_or_else(|| anyhow!("no fetch"))?.try_into().map_err(|_| anyhow!("fetch not fn"))?;

            // Lets a self-targeted service binding invoke the handler in
            // this isolate instead of crossing to a pool thread.
            {
                let cell_key = v8::String::new(scope, "__cell").unwrap();
                if let Some(cell) = context
                    .global(scope)
                    .get(scope, cell_key.into())
                    .and_then(|value| value.to_object(scope))
                {
                    let key = v8::String::new(scope, "selfFetch").unwrap();
                    cell.set(scope, key.into(), f.into());
                    // Optional scheduled handler, reached by a self-targeted
                    // service binding's scheduled().
                    let sk = v8::String::new(scope, "scheduled").unwrap();
                    if let Some(handler) = default.get(scope, sk.into()) {
                        if handler.is_function() {
                            let key_ =
                                v8::String::new(scope, "selfScheduled")
                                    .unwrap();
                            cell.set(scope, key_.into(), handler);
                        }
                    }
                }
            }
            (v8::Global::new(scope, context), v8::Global::new(scope, f))
        };
        Ok(Worker {
            inner: Some(WorkerIsolate {
                isolate,
                context,
                fetch,
                original_heap_limit,
                runtime_state,
            }),
            config,
            owned,
        })
    }

    fn reload_after_process_exit(&mut self) -> Result<()> {
        if !self
            .runtime_state
            .worker_exit_requested
            .load(Ordering::Relaxed)
        {
            return Ok(());
        }
        let config = self.config.clone();
        let owned = self.owned.clone();
        drop(self.inner.take());
        let replacement = Self::load_config_owned(config, owned)
            .map_err(|error| anyhow!("reload after process.exit: {error:#}"))?;
        self.inner = replacement.inner;
        Ok(())
    }

    /// Restore an idFromName() actor's human-readable identity before its
    /// constructor runs. The host calls this on activation and before a named
    /// request is dispatched.
    pub fn set_id_name(&mut self, scope: &str, name: &str) -> Result<()> {
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        register_actor_name(&mut tc.init(), scope, Some(name))
    }

    /// Fire the DO's alarm() handler for `scope`. Returns Ok on success, Err if
    /// the handler threw (caller retries per the at-least-once contract).
    pub fn fire_alarm(&mut self, scope: &str, retry: i64,
                      rx: &std::sync::mpsc::Receiver<CellJob>)
                      -> std::result::Result<(), AlarmRunError> {
        let scheduled_time = storage::active_alarm_scheduled_time(scope)
            .ok_or_else(|| {
                AlarmRunError::infrastructure(anyhow!(
                    "alarm handler started without a scheduled alarm",
                ))
            })?;
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let result = call_fire_alarm(&mut tc.init(), scope, scheduled_time, retry, rx);
        if let Some(error) = storage::sql_critical_error(scope) {
            return Err(AlarmRunError::user(anyhow!(error)));
        }
        result
    }

    /// Run a specific DO instance's fetch, addressed by its scope — the target
    /// of a cross-node proxy hop. Bypasses the Worker's default export (which
    /// would re-route). Called on the owner node via the `/__do/<scope>` endpoint.
    pub fn dispatch_to_and_reply(
        &mut self,
        scope: &str,
        url: &str,
        method: &str,
        body: &str,
        headers: &[(String, String)],
        rx: &std::sync::mpsc::Receiver<CellJob>,
        request_id: Option<RequestId>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    ) {
        touch(scope); // host guarantees residency before dispatching here
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let global = context.global(tc);
        let key = v8::String::new(tc, "__dispatchTo").unwrap();
        let f: v8::Local<v8::Function> = match global.get(tc, key.into())
            .ok_or_else(|| anyhow!("no __dispatchTo"))
            .and_then(|value| value.try_into().map_err(|_| anyhow!("not fn")))
        {
            Ok(f) => f,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let sc = v8::String::new(tc, scope).unwrap();
        let u = v8::String::new(tc, url).unwrap();
        let m = v8::String::new(tc, method).unwrap();
        let b = v8::String::new(tc, body).unwrap();
        let headers = match serde_json::to_string(headers) {
            Ok(headers) => v8::String::new(tc, &headers).unwrap(),
            Err(error) => {
                let _ = reply.send(Err(error.into()));
                return;
            }
        };
        let request_id_value: v8::Local<v8::Value> = match request_id {
            Some(request_id) => v8::String::new(tc, &request_id_string(request_id)).unwrap().into(),
            None => v8::null(tc).into(),
        };
        let recv = v8::undefined(tc).into();
        if let Err(error) = begin_event_context(tc) {
            let _ = reply.send(Err(error));
            return;
        }
        let Some(ret) = f.call(
            tc,
            recv,
            &[
                sc.into(),
                u.into(),
                m.into(),
                b.into(),
                headers.into(),
                request_id_value,
            ],
        ) else {
            let _ = end_event_context(tc);
            let _ = reply.send(Err(anyhow!("dispatchTo threw: {}", exc!(tc))));
            return;
        };
        complete_fetch_event(tc, ret, Some(rx), Some(scope), request_id, reply);
    }

    /// Invoke one public method on a DO instance (Cloudflare native RPC),
    /// with arguments and result in either `RpcData` flavor.
    pub fn dispatch_rpc_data(&mut self, scope: &str, method: &str,
                             args: RpcData,
                             rx: &std::sync::mpsc::Receiver<CellJob>)
                             -> Result<RpcData> {
        touch(scope);
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let global = context.global(tc);
        let key = v8::String::new(tc, "__dispatchRpc").unwrap();
        let f: v8::Local<v8::Function> = global.get(tc, key.into())
            .ok_or_else(|| anyhow!("no __dispatchRpc"))?.try_into().map_err(|_| anyhow!("not fn"))?;
        let sc = v8::String::new(tc, scope).unwrap();
        let method = v8::String::new(tc, method).unwrap();
        let args = rpc_data_value(tc, args);
        let recv = v8::undefined(tc).into();
        begin_event_context(tc)?;
        let Some(ret) = f.call(tc, recv, &[sc.into(), method.into(), args]) else {
            let _ = end_event_context(tc);
            return Err(anyhow!("dispatchRpc threw: {}", exc!(tc)));
        };
        let ret = run_event_value(tc, ret, Some(rx), Some(scope), None);
        if let Some(error) = storage::sql_critical_error(scope) {
            return Err(anyhow!(error));
        }
        let ret = ret?;
        Ok(rpc_data_ret(tc, ret))
    }

    /// JSON-flavored `dispatch_rpc_data`, the test harness's entry point.
    pub fn dispatch_rpc(&mut self, scope: &str, method: &str, args: &str,
                        rx: &std::sync::mpsc::Receiver<CellJob>) -> Result<String> {
        let args = RpcData::Json(args.into());
        match self.dispatch_rpc_data(scope, method, args, rx)? {
            RpcData::Json(json) => Ok(json),
            RpcData::V8(_) => Err(anyhow!("JSON RPC answered bytes")),
        }
    }

    /// Invoke `method` on the named `WorkerEntrypoint`. The service-binding
    /// counterpart of `dispatch_rpc_data`: no actor scope, so no cell
    /// receiver and no SQL critical-error check. Arguments and result are V8
    /// structured-clone bytes.
    pub fn dispatch_entrypoint_rpc(
        &mut self,
        entrypoint: &str,
        method: &str,
        args: Vec<u8>,
    ) -> Result<Vec<u8>> {
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let global = context.global(tc);
        let key = v8::String::new(tc, "__dispatchEntrypointRpc").unwrap();
        let f: v8::Local<v8::Function> = global
            .get(tc, key.into())
            .ok_or_else(|| anyhow!("no __dispatchEntrypointRpc"))?
            .try_into()
            .map_err(|_| anyhow!("not fn"))?;
        let entrypoint = v8::String::new(tc, entrypoint).unwrap();
        let method = v8::String::new(tc, method).unwrap();
        let args = bytes_value(tc, args);
        let recv = v8::undefined(tc).into();
        begin_event_context(tc)?;
        let Some(ret) = f.call(
            tc,
            recv,
            &[entrypoint.into(), method.into(), args],
        ) else {
            let _ = end_event_context(tc);
            return Err(anyhow!("entrypoint RPC threw: {}", exc!(tc)));
        };
        let ret = run_event_value(tc, ret, None, None, None)?;
        view_bytes(ret)
            .ok_or_else(|| anyhow!("entrypoint RPC answered non-bytes"))
    }

    /// Deliver a WebSocket message to the cell's DO (`webSocketMessage`). The
    /// socket lives in the host; `ws.send` inside the handler routes back out by
    /// wsId. The isolate may have been hibernated between messages — the host
    /// re-activates before calling this.
    pub fn dispatch_ws(&mut self, scope: &str, ws_id: u64, msg: &str,
                       rx: &std::sync::mpsc::Receiver<CellJob>) -> Result<()> {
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
        begin_event_context(tc)?;
        let Some(ret) = f.call(tc, recv, &[sc.into(), id.into(), m.into()]) else {
            let _ = end_event_context(tc);
            return Err(anyhow!("wsMessage threw: {}", exc!(tc)));
        };
        let result = run_event_value(tc, ret, Some(rx), Some(scope), None);
        if let Some(error) = storage::sql_critical_error(scope) {
            return Err(anyhow!(error));
        }
        result?;
        Ok(())
    }

    pub fn dispatch_ws_closed(&mut self, scope: &str, ws_id: u64,
                              code: u16, reason: &str, was_clean: bool,
                              rx: &std::sync::mpsc::Receiver<CellJob>) -> Result<()> {
        touch(scope);
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let global = context.global(tc);
        let key = v8::String::new(tc, "__wsClosed").unwrap();
        let f: v8::Local<v8::Function> = global.get(tc, key.into())
            .ok_or_else(|| anyhow!("no __wsClosed"))?.try_into().map_err(|_| anyhow!("not fn"))?;
        let sc = v8::String::new(tc, scope).unwrap();
        let id = v8::Number::new(tc, ws_id as f64);
        let code = v8::Number::new(tc, f64::from(code));
        let reason = v8::String::new(tc, reason).unwrap();
        let was_clean = v8::Boolean::new(tc, was_clean);
        let recv = v8::undefined(tc).into();
        begin_event_context(tc)?;
        let Some(ret) = f.call(
            tc,
            recv,
            &[
                sc.into(),
                id.into(),
                code.into(),
                reason.into(),
                was_clean.into(),
            ],
        ) else {
            let _ = end_event_context(tc);
            return Err(anyhow!("wsClosed threw: {}", exc!(tc)));
        };
        let result = run_event_value(tc, ret, Some(rx), Some(scope), None);
        if let Some(error) = storage::sql_critical_error(scope) {
            return Err(anyhow!(error));
        }
        result?;
        Ok(())
    }

    pub fn fetch_and_reply(
        &mut self,
        url: &str,
        method: &str,
        body: &str,
        headers: &[(String, String)],
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    ) -> Result<()> {
        self.fetch_and_reply_id(url, method, body, headers, None, reply)
    }

    /// As `fetch_and_reply`, but the request's signal is registered under
    /// `request_id` so an HTTP or service-binding caller that disconnects
    /// reaches the target's `request.signal` mid-flight.
    pub fn fetch_and_reply_id(
        &mut self,
        url: &str,
        method: &str,
        body: &str,
        headers: &[(String, String)],
        request_id: Option<RequestId>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    ) -> Result<()> {
        self.fetch_and_reply_inner(url, method, body, headers, request_id, reply);
        self.reload_after_process_exit()
    }

    fn fetch_and_reply_inner(
        &mut self,
        url: &str,
        method: &str,
        body: &str,
        headers: &[(String, String)],
        request_id: Option<RequestId>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    ) {
        let context_g = self.context.clone();
        let fetch = self.fetch.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();

        let built = match request_id {
            Some(_) => make_incoming_request(tc, url, method, body, headers),
            None => make_request(tc, url, method, body, headers),
        };
        let req = match built {
            Ok(req) => req,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        // env comes from the harness (globalThis.__cell.env)
        let env = match harness_env(tc) {
            Ok(env) => env,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let recv = v8::undefined(tc).into();
        let f = v8::Local::new(tc, fetch);
        let execution_ctx = match begin_event_context(tc) {
            Ok(execution_ctx) => execution_ctx,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let Some(ret) = f.call(tc, recv, &[req, env, execution_ctx]) else {
            let error = take_execution_termination(tc)
                .unwrap_or_else(|| anyhow!("fetch threw: {}", exc!(tc)));
            let _ = end_event_context(tc);
            let _ = reply.send(Err(error));
            return;
        };
        let active_request_id = match request_id {
            Some(request_id)
                if ret
                    .try_cast::<v8::Promise>()
                    .is_ok_and(|promise| promise.state() == v8::PromiseState::Pending) =>
            {
                if let Err(error) = register_incoming_request(tc, request_id, req) {
                    clear_request_cancellation(request_id);
                    let _ = end_event_context(tc);
                    let _ = reply.send(Err(error));
                    return;
                }
                Some(request_id)
            }
            Some(request_id) => {
                clear_request_cancellation(request_id);
                None
            }
            None => None,
        };
        complete_fetch_event(tc, ret, None, None, active_request_id, reply);
        if let Some(request_id) = active_request_id {
            finish_incoming_request(tc, request_id);
        }
    }

    /// Cooperative dispatch: start the worker `fetch` and hand control back
    /// WITHOUT blocking. `fetch_begin` runs the handler and settles synchronously
    /// resolved promises (the hot path — hello, sync-storage DOs — returns
    /// `Done` with no await, no op spawn). If the handler awaited real async work
    /// it returns `Pending(promise)`; the caller drives ops on its own runtime
    /// and feeds each completion to `fetch_pump` until it settles. No `block_on`
    /// on the event loop. Callers MUST serialize per isolate (the input gate) so
    /// the per-thread op queue isn't shared between concurrent requests.
    pub fn fetch_begin(
        &mut self, url: &str, method: &str, body: &str, headers: &[(String, String)],
    ) -> Result<Dispatch> {
        let result = self.fetch_begin_inner(url, method, body, headers);
        if !matches!(&result, Ok(Dispatch::Pending(_))) {
            self.reload_after_process_exit()?;
        }
        result
    }

    fn fetch_begin_inner(
        &mut self, url: &str, method: &str, body: &str, headers: &[(String, String)],
    ) -> Result<Dispatch> {
        let context_g = self.context.clone();
        let fetch = self.fetch.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let req = make_request(tc, url, method, body, headers)?;
        let env = harness_env(tc)?;
        let recv = v8::undefined(tc).into();
        let f = v8::Local::new(tc, fetch);
        let ectx = begin_event_context(tc)?;
        let Some(ret) = f.call(tc, recv, &[req, env, ectx]) else {
            let error = take_execution_termination(tc)
                .unwrap_or_else(|| anyhow!("fetch threw: {}", exc!(tc)));
            let _ = end_event_context(tc);
            return Err(error);
        };
        let promise = match ret.try_cast::<v8::Promise>() {
            Ok(promise) => promise,
            Err(_) => resolved_promise(tc, ret)?,
        };
        settle(tc, promise)
    }

    /// Resolve one completed op into the isolate and re-check the handler promise.
    pub fn fetch_pump(
        &mut self, promise_g: &v8::Global<v8::Promise>, id: u64,
        res: Result<asyncrt::OpOut, String>,
    ) -> Result<Dispatch> {
        let result = self.fetch_pump_inner(promise_g, id, res);
        if !matches!(&result, Ok(Dispatch::Pending(_))) {
            self.reload_after_process_exit()?;
        }
        result
    }

    fn fetch_pump_inner(
        &mut self, promise_g: &v8::Global<v8::Promise>, id: u64,
        res: Result<asyncrt::OpOut, String>,
    ) -> Result<Dispatch> {
        let context_g = self.context.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        resolve_res(tc, id, res);
        let promise = v8::Local::new(tc, promise_g);
        settle(tc, promise)
    }

    /// Run the worker `fetch` in a CELL isolate, pumping this cell's job
    /// receiver so an in-isolate `env.NS.get(ownScope).fetch()` resolves without
    /// a host hop. Identical to `fetch_and_reply` except the event loop is
    /// driven with `Some(rx)`.
    pub fn worker_fetch_and_reply(
        &mut self,
        url: &str,
        method: &str,
        body: &str,
        headers: &[(String, String)],
        rx: &std::sync::mpsc::Receiver<CellJob>,
        request_id: Option<RequestId>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    ) -> Result<()> {
        self.worker_fetch_and_reply_inner(url, method, body, headers, rx, request_id, reply);
        self.reload_after_process_exit()
    }

    fn worker_fetch_and_reply_inner(
        &mut self,
        url: &str,
        method: &str,
        body: &str,
        headers: &[(String, String)],
        rx: &std::sync::mpsc::Receiver<CellJob>,
        request_id: Option<RequestId>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    ) {
        let context_g = self.context.clone();
        let fetch = self.fetch.clone();
        v8::scope!(let hs, &mut self.isolate);
        let context = v8::Local::new(hs, context_g);
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();
        let built = match request_id {
            Some(_) => make_incoming_request(tc, url, method, body, headers),
            None => make_request(tc, url, method, body, headers),
        };
        let req = match built {
            Ok(req) => req,
            Err(error) => { let _ = reply.send(Err(error)); return; }
        };
        let env = match harness_env(tc) {
            Ok(env) => env,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let recv = v8::undefined(tc).into();
        let f = v8::Local::new(tc, fetch);
        let execution_ctx = match begin_event_context(tc) {
            Ok(execution_ctx) => execution_ctx,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let Some(ret) = f.call(tc, recv, &[req, env, execution_ctx]) else {
            let error = take_execution_termination(tc)
                .unwrap_or_else(|| anyhow!("fetch threw: {}", exc!(tc)));
            let _ = end_event_context(tc);
            let _ = reply.send(Err(error));
            return;
        };
        let active_request_id = match request_id {
            Some(request_id)
                if ret
                    .try_cast::<v8::Promise>()
                    .is_ok_and(|promise| promise.state() == v8::PromiseState::Pending) =>
            {
                if let Err(error) = register_incoming_request(tc, request_id, req) {
                    clear_request_cancellation(request_id);
                    let _ = end_event_context(tc);
                    let _ = reply.send(Err(error));
                    return;
                }
                Some(request_id)
            }
            Some(request_id) => {
                clear_request_cancellation(request_id);
                None
            }
            None => None,
        };
        complete_fetch_event(tc, ret, Some(rx), None, active_request_id, reply);
        if let Some(request_id) = active_request_id {
            finish_incoming_request(tc, request_id);
        }
    }
}

// ---- native ops exposed to JS ----

/// Host ops, defined non-enumerable. They are runtime internals: a bundle
/// walking `globalThis` must not find them, let alone `new` one — `for (const
/// k in globalThis) new globalThis[k]()` used to reach `__actor_abort` and
/// kill the actor.
macro_rules! ops {
    ($scope:expr, $global:expr, $($name:literal => $op:path),* $(,)?) => {
        $({
            let f = v8::Function::new($scope, $op).unwrap();
            let k = v8::String::new($scope, $name).unwrap();
            $global.define_own_property(
                $scope, k.into(), f.into(), v8::PropertyAttribute::DONT_ENUM);
        })*
    };
}

fn install_ops(scope: &mut v8::PinScope, context: v8::Local<v8::Context>) {
    let global = context.global(scope);
    ops! { scope, global,
        "__heap_limit_excessively_exceeded" =>
            op_heap_limit_excessively_exceeded,
        "__ws_send" => op_ws_send,
        "__ws_close" => op_ws_close,
        "__ws_alloc" => op_ws_alloc,
        "__ws_accept" => op_ws_accept,
        "__ws_accept_regular" => op_ws_accept_regular,
        "__ws_list" => op_ws_list,
        "__ws_attachment_set" => op_ws_attachment_set,
        "__storage_get" => op_storage_get,
        "__storage_get_many" => op_storage_get_many,
        "__sql_exec" => op_sql_exec,
        "__sql_ingest" => op_sql_ingest,
        "__sql_cursor_start" => op_sql_cursor_start,
        "__sql_cursor_next" => op_sql_cursor_next,
        "__sql_cursor_close" => op_sql_cursor_close,
        "__sql_database_size" => op_sql_database_size,
        "__storage_transaction_control" => op_storage_transaction_control,
        "__log" => op_log,
        "__storage_put" => op_storage_put,
        "__storage_put_many" => op_storage_put_many,
        "__storage_queue_put" => op_storage_queue_put,
        "__storage_queue_put_many" => op_storage_queue_put_many,
        "__storage_put_serialized" => op_storage_put_serialized,
        "__storage_queue_put_serialized" => op_storage_queue_put_serialized,
        "__storage_flush_pending_puts" => op_storage_flush_pending_puts,
        "__storage_cancel_pending_puts" => op_storage_cancel_pending_puts,
        "__actor_abort" => op_actor_abort,
        "__process_exit" => op_process_exit,
        "__storage_delete" => op_storage_delete,
        "__storage_delete_many" => op_storage_delete_many,
        "__storage_list" => op_storage_list,
        "__storage_sync_list_start" => op_storage_sync_list_start,
        "__storage_sync_list_next" => op_storage_sync_list_next,
        "__storage_delete_all" => op_storage_delete_all,
        "$$urlParse" => op_url_parse,
        "$$urlPatternParse" => op_urlpattern_parse,
        "$$urlPatternMatchInput" => op_urlpattern_match_input,
        "$$atob" => op_atob,
        "$$btoa" => op_btoa,
        "$$textDecoderLabel" => op_text_decoder_label,
        "$$textDecoderNew" => op_text_decoder_new,
        "$$textDecoderDecode" => op_text_decoder_decode,
        "$$textDecoderFree" => op_text_decoder_free,
        "__alarm_set" => op_alarm_set,
        "__alarm_get" => op_alarm_get,
        "__alarm_delete" => op_alarm_delete,
        "__do_call" => op_do_call,
        "__svc_call" => op_svc_call,
        "__svc_call_cancellable" => op_svc_call_cancellable,
        "__svc_rpc" => op_svc_rpc,
        "__do_call_cancellable" => op_do_call_cancellable,
        "__do_call_cancel" => op_do_call_cancel,
        "__do_id" => op_do_id,
        "__rpc_call" => op_rpc_call,
        "__sc_encode" => op_sc_encode,
        "__sc_decode" => op_sc_decode,
        "__op_fetch" => op_fetch,
        "__asset_fetch" => op_asset_fetch,
        "__http_stream_read" => op_http_stream_read,
        "__http_stream_cancel" => op_http_stream_cancel,
        "__http_stream_tee" => op_http_stream_tee,
        "__response_stream_create" => op_response_stream_create,
        "__response_stream_write" => op_response_stream_write,
        "__response_stream_closed" => op_response_stream_closed,
        "__response_stream_close" => op_response_stream_close,
        "__op_timer" => op_timer,
        "__timer_alloc" => op_timer_alloc,
        "__timer_cancel" => op_timer_cancel,
        "__crypto_operation" => op_crypto_operation,
        "$$randomValues" => op_webcrypto_random,
        "$$digest" => op_webcrypto_digest,
        "$$hmacSign" => op_webcrypto_hmac_sign,
        "$$hmacVerify" => op_webcrypto_hmac_verify,
        "$$aesEncrypt" => op_webcrypto_aes_encrypt,
        "$$aesDecrypt" => op_webcrypto_aes_decrypt,
        "$$pbkdf2" => op_node_pbkdf2,
        "$$hkdf" => op_node_hkdf,
        "__als_get" => op_als_get,
        "__als_set" => op_als_set,
        "__util_type_flags" => op_util_type_flags,
        "__util_constructor_name" => op_util_constructor_name,
        "__util_proxy_details" => op_util_proxy_details,
        "__util_promise_details" => op_util_promise_details,
        "__util_preview_entries" => op_util_preview_entries,
        "__builtin_module" => op_builtin_module,
        "__zlib" => op_zlib,
        "__zlib_stream_new" => op_zlib_stream_new,
        "__zlib_stream_push" => op_zlib_stream_push,
        "__zlib_stream_end" => op_zlib_stream_end,
        "__zlib_stream_drop" => op_zlib_stream_drop,
        "__asset_get" => op_asset_get,
    }
    #[cfg(all(test, feature = "private-tests"))]
    ops! { scope, global,
        "__test_gc" => op_test_gc,
        "__test_set_heap_limit_excessively_exceeded" =>
            op_test_set_heap_limit_excessively_exceeded,
        "__sql_set_max_page_count_for_test" =>
            op_sql_set_max_page_count_for_test,
        "__sql_set_write_fault_for_test" => op_sql_set_write_fault_for_test,
        "__sql_set_cache_size_for_test" => op_sql_set_cache_size_for_test,
        "__sql_set_interrupt_fault_for_test" =>
            op_sql_set_interrupt_fault_for_test,
        "__sql_register_nomem_function_for_test" =>
            op_sql_register_nomem_function_for_test,
    }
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
/// `{status, body, headers}` string the harness turns back into a Response.
/// `__svc_rpc(script, entrypoint, method, argsSc)` -> Promise<Uint8Array>;
/// arguments and result are V8 structured-clone bytes.
fn op_svc_rpc(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let script = args.get(0).to_rust_string_lossy(scope);
    let entrypoint = args.get(1).to_rust_string_lossy(scope);
    let method = args.get(2).to_rust_string_lossy(scope);
    let call_args = view_bytes(args.get(3)).unwrap_or_default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = SVC_RPC_TX
        .get()
        .map(|t| {
            t.send(SvcRpcReq {
                script,
                entrypoint,
                method,
                args: call_args,
                reply: tx,
            })
            .is_ok()
        })
        .unwrap_or(false);
    let id = asyncrt::enqueue(async move {
        if !sent {
            return Err("no service binding channel".into());
        }
        match rx.await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(error)) => Err(format!("{error}")),
            Err(error) => Err(format!("service dropped: {error}")),
        }
    });
    rv.set(promise_for(scope, id));
}

/// `__svc_call(script, url, method, body, headersJson)` -> Promise<json>.
/// The service-binding equivalent of `__do_call`: no scope to resolve and no
/// cancellation token, just a handoff to the target script's pool.
fn op_svc_call(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    op_svc_call_impl(scope, args, &mut rv, false);
}

fn op_svc_call_cancellable(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    op_svc_call_impl(scope, args, &mut rv, true);
}

fn op_svc_call_impl(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: &mut v8::ReturnValue<v8::Value>,
    cancellable: bool,
) {
    let script = args.get(0).to_rust_string_lossy(scope);
    let url = args.get(1).to_rust_string_lossy(scope);
    let method = args.get(2).to_rust_string_lossy(scope);
    let body = args.get(3).to_rust_string_lossy(scope);
    let headers = serde_json::from_str(&args.get(4).to_rust_string_lossy(scope))
        .unwrap_or_default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    // Shares the Durable Object cancel registry, so `__do_call_cancel` works
    // unchanged for a service call.
    let (request_id, cancel, cancel_guard) = if cancellable {
        let request_id = next_do_request_id();
        let (cancel_sender, cancel_receiver) = tokio::sync::oneshot::channel();
        do_call_cancels()
            .lock()
            .unwrap()
            .insert(request_id, cancel_sender);
        (
            Some(request_id),
            Some(cancel_receiver),
            Some(DoCallCancelGuard(request_id)),
        )
    } else {
        (None, None, None)
    };
    let sent = SVC_CALL_TX
        .get()
        .map(|t| {
            t.send(SvcCallReq {
                cancel,
                script,
                url,
                method,
                body,
                headers,
                reply: tx,
            })
            .is_ok()
        })
        .unwrap_or(false);
    let id = asyncrt::enqueue(async move {
        let _cancel_guard = cancel_guard;
        if !sent {
            return Err("no service binding channel".into());
        }
        match rx.await {
            Ok(Ok(response)) => Ok(encode_http_response(response, false)),
            Ok(Err(error)) => Err(format!("{error}")),
            Err(error) => Err(format!("service dropped: {error}")),
        }
    });
    let promise = promise_for(scope, id);
    if let Some(request_id) = request_id {
        if let Some(object) = promise.to_object(scope) {
            let key = v8::String::new(scope, "__celldCancelId").unwrap();
            let value = v8::String::new(scope, &request_id.to_string()).unwrap();
            object.set(scope, key.into(), value.into());
        }
    }
    rv.set(promise);
}

fn op_do_call(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    op_do_call_impl(scope, args, &mut rv, false);
}

fn op_do_call_cancellable(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    op_do_call_impl(scope, args, &mut rv, true);
}

fn op_do_call_impl(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: &mut v8::ReturnValue<v8::Value>,
    cancellable: bool,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let name_value = args.get(1);
    let name = (!name_value.is_null_or_undefined())
        .then(|| name_value.to_rust_string_lossy(scope));
    let url = args.get(2).to_rust_string_lossy(scope);
    let method = args.get(3).to_rust_string_lossy(scope);
    let body = args.get(4).to_rust_string_lossy(scope);
    let headers = serde_json::from_str(&args.get(5).to_rust_string_lossy(scope))
        .unwrap_or_default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (request_id, cancel, cancel_guard) = if cancellable {
        let request_id = next_do_request_id();
        let (cancel_sender, cancel_receiver) = tokio::sync::oneshot::channel();
        do_call_cancels()
            .lock()
            .unwrap()
            .insert(request_id, cancel_sender);
        (
            Some(request_id),
            Some(cancel_receiver),
            Some(DoCallCancelGuard(request_id)),
        )
    } else {
        (None, None, None)
    };
    let sent = DO_CALL_TX.get().map(|t| t.send(DoCallReq {
        request_id,
        cancel,
        scope: cell,
        name,
        url,
        method,
        body,
        headers,
        reply: tx,
    }).is_ok())
        .unwrap_or(false);
    let id = asyncrt::enqueue(async move {
        let _cancel_guard = cancel_guard;
        if !sent { return Err("no proxy channel".into()); }
        match rx.await {
            Ok(Ok(response)) => Ok(encode_http_response(response, true)),
            Ok(Err(e)) => Err(format!("{e}")),
            Err(e) => Err(format!("proxy dropped: {e}")),
        }
    });
    let p = promise_for(scope, id);
    if let Some(request_id) = request_id {
        if let Some(promise) = p.to_object(scope) {
            let key = v8::String::new(scope, "__celldCancelId").unwrap();
            let request_id = v8::String::new(scope, &request_id_string(request_id)).unwrap();
            promise.set(scope, key.into(), request_id.into());
        }
    }
    rv.set(p);
}

fn op_do_call_cancel(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let request_id = args.get(0).to_rust_string_lossy(scope);
    let Some(request_id) = parse_request_id(&request_id) else {
        return;
    };
    if let Some(cancel) = do_call_cancels()
        .lock()
        .unwrap()
        .remove(&request_id)
    {
        let _ = cancel.send(());
    }
}

/// `__rpc_call(scope, name, method, argsSc)` -> Promise<Uint8Array>;
/// arguments and result are V8 structured-clone bytes.
fn op_rpc_call(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let name_value = args.get(1);
    let name = (!name_value.is_null_or_undefined())
        .then(|| name_value.to_rust_string_lossy(scope));
    let method = args.get(2).to_rust_string_lossy(scope);
    let args = RpcData::V8(view_bytes(args.get(3)).unwrap_or_default());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = RPC_CALL_TX.get().map(|t| t.send(RpcCallReq {
        scope: cell, name, method, args, reply: tx,
    }).is_ok()).unwrap_or(false);
    let id = asyncrt::enqueue(async move {
        if !sent { return Err("no RPC channel".into()); }
        match rx.await {
            Ok(Ok(RpcData::V8(bytes))) => Ok(bytes),
            Ok(Ok(RpcData::Json(_))) => {
                Err("RPC answered JSON to a structured-clone call".into())
            }
            Ok(Err(e)) => Err(format!("{e}")),
            Err(e) => Err(format!("RPC proxy dropped: {e}")),
        }
    });
    let p = promise_for(scope, id);
    rv.set(p);
}

/// Outbound `fetch` — the op behind the harness's `fetch()`. Resolves to a JSON
/// `{status, body, headers}` string. Streaming is a later layer.
fn op_fetch(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let method = args.get(0).to_rust_string_lossy(scope);
    let url = args.get(1).to_rust_string_lossy(scope);
    let b = args.get(2);
    let body: Option<Vec<u8>> = if b.is_undefined() || b.is_null() {
        None
    } else {
        serde_json::from_str(&b.to_rust_string_lossy(scope)).ok()
    };
    let headers: Vec<(String, String)> =
        serde_json::from_str(&args.get(3).to_rust_string_lossy(scope)).unwrap_or_default();
    let redirect = args.get(4).to_rust_string_lossy(scope);
    let client = if redirect == "manual" {
        HTTP_MANUAL.with(|client| client.clone())
    } else {
        HTTP.with(|client| client.clone())
    };
    let id = asyncrt::enqueue(async move {
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
        // a timeout bounds a black-hole host: the future settles (Err) instead
        // of parking run_loop forever — the hang the Drop guard can't catch.
        let fetch_timeout = std::env::var("CELLS_FETCH_TIMEOUT_S").ok()
            .and_then(|value| value.parse().ok()).filter(|seconds| *seconds > 0)
            .unwrap_or(120);
        let mut rb = client.request(m, &url)
            .timeout(std::time::Duration::from_secs(fetch_timeout));
        for (name, value) in headers {
            rb = rb.header(name, value);
        }
        if let Some(b) = body { rb = rb.body(b); }
        match rb.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let headers = resp.headers().iter()
                    .map(|(name, value)| (
                        name.as_str().to_string(),
                        value.to_str().unwrap_or_default().to_string(),
                    ))
                    .collect::<Vec<_>>();
                let stream_id = NEXT_HTTP_STREAM_ID.fetch_add(1, Ordering::Relaxed);
                register_http_stream(stream_id, HttpStreamSource::Response(resp));
                Ok(serde_json::json!({
                    "status": status, "streamId": stream_id, "headers": headers,
                }).to_string())
            }
            Err(e) => Err(format!("fetch: {e}")),
        }
    });
    let p = promise_for(scope, id);
    rv.set(p);
}

fn op_asset_fetch(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let script = args.get(0).to_rust_string_lossy(scope);
    let method = args.get(1).to_rust_string_lossy(scope);
    let url = args.get(2).to_rust_string_lossy(scope);
    let headers: Vec<(String, String)> =
        serde_json::from_str(&args.get(3).to_rust_string_lossy(scope)).unwrap_or_default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = ASSET_CALL_TX.get().is_some_and(|sender| {
        sender
            .send(AssetCallReq {
                script,
                url,
                method,
                headers,
                reply: tx,
            })
            .is_ok()
    });
    let id = asyncrt::enqueue(async move {
        if !sent {
            return Err("no asset resolver channel".to_string());
        }
        match rx.await {
            Ok(Ok(response)) => {
                let stream_id = NEXT_HTTP_STREAM_ID.fetch_add(1, Ordering::Relaxed);
                let (body_tx, body_rx) = tokio::sync::mpsc::channel(1);
                if !response.body.is_empty() {
                    let _ = body_tx.send(Ok(response.body)).await;
                }
                drop(body_tx);
                register_http_stream(stream_id, HttpStreamSource::Receiver(body_rx));
                Ok(serde_json::json!({
                    "status": response.status,
                    "streamId": stream_id,
                    "headers": response.headers,
                })
                .to_string())
            }
            Ok(Err(error)) => Err(format!("asset fetch: {error}")),
            Err(error) => Err(format!("asset resolver dropped: {error}")),
        }
    });
    rv.set(promise_for(scope, id));
}

async fn next_http_stream_chunk(source: &mut HttpStreamSource) -> Result<Option<Vec<u8>>, String> {
    match source {
        HttpStreamSource::Response(response) => response
            .chunk()
            .await
            .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
            .map_err(|error| format!("response stream: {error}")),
        HttpStreamSource::Receiver(receiver) => match receiver.recv().await {
            Some(Ok(bytes)) => Ok(Some(bytes)),
            Some(Err(error)) => Err(error),
            None => Ok(None),
        },
    }
}

/// Move a host response source into a channel-owned pump. This stream lifetime
/// intentionally outlives the JS handler: the receiver returned in
/// HttpResponse owns it, and dropping the receiver stops the pump.
fn pump_http_stream(mut source: HttpStreamSource) -> HttpChunkReceiver {
    let (tx, rx) = tokio::sync::mpsc::channel(16);
    asyncrt::op_handle().spawn(async move {
        loop {
            match next_http_stream_chunk(&mut source).await {
                Ok(Some(bytes)) => {
                    if tx.send(Ok(bytes)).await.is_err() { break }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = tx.send(Err(error)).await;
                    break;
                }
            }
        }
    });
    rx
}

fn http_stream_receiver(source: HttpStreamSource) -> HttpChunkReceiver {
    match source {
        HttpStreamSource::Receiver(receiver) => receiver,
        source => pump_http_stream(source),
    }
}

/// Host-native tee for an outbound response. Both branches are represented by
/// stream IDs, so one can be returned through Axum while JS independently
/// scans the other (Dactyl's /api/llm usage accounting path).
fn tee_http_stream(mut source: HttpStreamSource) -> (u64, u64) {
    let (tx1, rx1) = tokio::sync::mpsc::channel(16);
    let (tx2, rx2) = tokio::sync::mpsc::channel(16);
    let id1 = NEXT_HTTP_STREAM_ID.fetch_add(1, Ordering::Relaxed);
    let id2 = NEXT_HTTP_STREAM_ID.fetch_add(1, Ordering::Relaxed);
    register_http_stream(id1, HttpStreamSource::Receiver(rx1));
    register_http_stream(id2, HttpStreamSource::Receiver(rx2));
    asyncrt::op_handle().spawn(async move {
        loop {
            match next_http_stream_chunk(&mut source).await {
                Ok(Some(bytes)) => {
                    let first = tx1.send(Ok(bytes.clone())).await.is_ok();
                    let second = tx2.send(Ok(bytes)).await.is_ok();
                    if !first && !second { break }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = tx1.send(Err(error.clone())).await;
                    let _ = tx2.send(Err(error)).await;
                    break;
                }
            }
        }
    });
    (id1, id2)
}

fn op_http_stream_read(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                       mut rv: v8::ReturnValue<v8::Value>) {
    let stream_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let source = http_streams()
        .lock()
        .unwrap()
        .get_mut(&stream_id)
        .and_then(|stream| {
            stream.source.take().map(|source| {
                (source, stream.cancelled.subscribe())
            })
        });
    let id = asyncrt::enqueue(async move {
        let Some((mut source, mut cancelled)) = source else {
            return Ok(serde_json::json!({ "done": true }).to_string());
        };
        let next = tokio::select! {
            result = next_http_stream_chunk(&mut source) => Some(result),
            _ = cancelled.changed() => None,
        };
        match next {
            None => Ok(serde_json::json!({ "done": true }).to_string()),
            Some(Ok(Some(bytes))) => {
                if let Some(stream) = http_streams().lock().unwrap().get_mut(&stream_id) {
                    stream.created = Instant::now();
                    stream.source = Some(source);
                }
                Ok(serde_json::json!({ "done": false, "bytes": bytes }).to_string())
            }
            Some(Ok(None)) => {
                http_streams().lock().unwrap().remove(&stream_id);
                Ok(serde_json::json!({ "done": true }).to_string())
            }
            Some(Err(error)) => {
                http_streams().lock().unwrap().remove(&stream_id);
                Err(error)
            }
        }
    });
    rv.set(promise_for(scope, id));
}

fn op_http_stream_tee(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let stream_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let source = http_streams()
        .lock()
        .unwrap()
        .remove(&stream_id)
        .and_then(|stream| stream.source);
    let Some(source) = source else {
        let message = v8::String::new(scope, "response stream is no longer available").unwrap();
        let exception = v8::Exception::type_error(scope, message);
        scope.throw_exception(exception);
        return;
    };
    let ids = tee_http_stream(source);
    let json = serde_json::to_string(&ids).unwrap();
    rv.set(v8::String::new(scope, &json).unwrap().into());
}

fn op_http_stream_cancel(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                         _rv: v8::ReturnValue<v8::Value>) {
    let stream_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    if let Some(stream) = http_streams().lock().unwrap().remove(&stream_id) {
        let _ = stream.cancelled.send(true);
    }
}

fn op_response_stream_create(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let stream_id = NEXT_HTTP_STREAM_ID.fetch_add(1, Ordering::Relaxed);
    let (writer, receiver) = tokio::sync::mpsc::channel(1);
    let (finished, _) = tokio::sync::watch::channel(false);
    let now = Instant::now();
    register_http_stream(stream_id, HttpStreamSource::Receiver(receiver));
    let mut writers = response_stream_writers().lock().unwrap();
    writers.retain(|_, stream| stream.created.elapsed() < Duration::from_secs(60));
    writers.insert(stream_id, ResponseStreamWriter { created: now, writer, finished });
    rv.set(v8::Number::new(scope, stream_id as f64).into());
}

fn op_response_stream_write(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let stream_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let bytes = args
        .get(1)
        .try_cast::<v8::ArrayBufferView>()
        .ok()
        .map(|view| {
            let mut bytes = vec![0; view.byte_length()];
            view.copy_contents(&mut bytes);
            bytes
        });
    let writer = response_stream_writers()
        .lock()
        .unwrap()
        .get_mut(&stream_id)
        .map(|stream| {
            stream.created = Instant::now();
            stream.writer.clone()
        });
    let id = asyncrt::enqueue(async move {
        let Some(bytes) = bytes else {
            return Err("response stream chunks must be ArrayBuffer views".into());
        };
        let Some(writer) = writer else {
            return Err("response stream consumer canceled".into());
        };
        if writer.send(Ok(bytes)).await.is_err() {
            response_stream_writers().lock().unwrap().remove(&stream_id);
            return Err("response stream consumer canceled".into());
        }
        Ok(String::new())
    });
    rv.set(promise_for(scope, id));
}

fn op_response_stream_closed(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let stream_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let (writer, mut finished) = response_stream_writers()
        .lock()
        .unwrap()
        .get(&stream_id)
        .map(|stream| (stream.writer.clone(), stream.finished.subscribe()))
        .unzip();
    let id = asyncrt::enqueue(async move {
        let cancelled = match (writer, finished.as_mut()) {
            (Some(writer), Some(finished)) => tokio::select! {
                biased;
                result = finished.changed() => result.is_err(),
                _ = writer.closed() => true,
            },
            _ => false,
        };
        Ok(String::from(if cancelled { "cancelled" } else { "finished" }))
    });
    rv.set(promise_for(scope, id));
}

fn op_response_stream_close(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let stream_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let error = args.get(1).to_rust_string_lossy(scope);
    let stream = response_stream_writers()
        .lock()
        .unwrap()
        .remove(&stream_id);
    let id = asyncrt::enqueue(async move {
        if let Some(stream) = stream {
            let _ = stream.finished.send(true);
            if !error.is_empty() {
                let _ = stream.writer.send(Err(error)).await;
            }
        }
        Ok(String::new())
    });
    rv.set(promise_for(scope, id));
}

pub fn reqwest_response_stream(response: reqwest::Response) -> HttpChunkReceiver {
    pump_http_stream(HttpStreamSource::Response(response))
}

/// Timer op behind `setTimeout`: a promise resolving after `ms`.
fn op_timer(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let timer_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let ms = args.get(1).number_value(scope).unwrap_or(0.0).max(0.0) as u64;
    let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel();
    timer_cancels().lock().unwrap().insert(timer_id, cancel_tx);
    let id = asyncrt::enqueue(async move {
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(ms)) => {}
            _ = &mut cancel_rx => {}
        }
        timer_cancels().lock().unwrap().remove(&timer_id);
        Ok(String::new())
    });
    let p = promise_for(scope, id);
    rv.set(p);
}

fn op_timer_alloc(scope: &mut v8::PinScope, _args: v8::FunctionCallbackArguments,
                  mut rv: v8::ReturnValue<v8::Value>) {
    let id = v8::Number::new(scope, NEXT_TIMER_ID.fetch_add(1, Ordering::Relaxed) as f64);
    rv.set(id.into());
}

fn op_timer_cancel(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                   _rv: v8::ReturnValue<v8::Value>) {
    let timer_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    if let Some(cancel) = timer_cancels().lock().unwrap().remove(&timer_id) {
        let _ = cancel.send(());
    }
}

fn durable_object_id_key(namespace_key: &str) -> [u8; 32] {
    DO_ID_KEYS.with(|keys| {
        if let Some(key) = keys.borrow().get(namespace_key) {
            return *key;
        }
        use sha2::Digest;
        let key: [u8; 32] = sha2::Sha256::digest(namespace_key.as_bytes()).into();
        keys.borrow_mut().insert(namespace_key.to_string(), key);
        key
    })
}

fn durable_object_id_hmac(key: &[u8; 32], input: &[u8]) -> hmac::Hmac<sha2::Sha256> {
    use hmac::Mac;
    let mut mac = <hmac::Hmac<sha2::Sha256> as hmac::Mac>::new_from_slice(key)
        .expect("SHA-256 accepts any HMAC key");
    mac.update(input);
    mac
}

fn durable_object_id_for_name(namespace_key: &str, name: &str) -> [u8; 32] {
    use hmac::Mac;

    let key = durable_object_id_key(namespace_key);
    let mut id = [0_u8; 32];
    let digest = durable_object_id_hmac(&key, name.as_bytes())
        .finalize()
        .into_bytes();
    id[..16].copy_from_slice(&digest[..16]);
    let digest = durable_object_id_hmac(&key, &id[..16])
        .finalize()
        .into_bytes();
    id[16..].copy_from_slice(&digest[..16]);
    id
}

fn durable_object_id_hex(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn decode_durable_object_id(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 {
        return None;
    }
    let mut output = [0_u8; 32];
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        let nibble = |byte| match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        };
        output[index] = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(output)
}

fn throw_durable_object_id_error(scope: &mut v8::PinScope, message: &str) {
    let message = v8::String::new(scope, message).unwrap();
    let exception = v8::Exception::type_error(scope, message);
    scope.throw_exception(exception);
}

fn register_actor_name(
    scope: &mut v8::PinScope,
    actor_scope: &str,
    name: Option<&str>,
) -> Result<()> {
    let Some(name) = name else {
        return Ok(());
    };
    let context = scope.get_current_context();
    let global = context.global(scope);
    let cell_key = v8::String::new(scope, "__cell").unwrap();
    let cell = global
        .get(scope, cell_key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing __cell runtime state"))?;
    let names_key = v8::String::new(scope, "idNames").unwrap();
    let names = cell
        .get(scope, names_key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing Durable Object name registry"))?;
    let actor_scope_key = v8::String::new(scope, actor_scope).unwrap();
    if let Some(existing) = names.get(scope, actor_scope_key.into()) {
        if !existing.is_undefined() {
            if existing.to_rust_string_lossy(scope) == name {
                return Ok(());
            }
            anyhow::bail!("actor name conflicts with active identity for {actor_scope}");
        }
    }

    let (class_name, id) = actor_scope
        .split_once(':')
        .ok_or_else(|| anyhow!("named Durable Object scope has no class separator"))?;
    let namespace_keys_key = v8::String::new(scope, "namespaceKeys").unwrap();
    let namespace_keys = cell
        .get(scope, namespace_keys_key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing Durable Object namespace registry"))?;
    let class_name_key = v8::String::new(scope, class_name).unwrap();
    let namespace_key = namespace_keys
        .get(scope, class_name_key.into())
        .filter(|value| value.is_string())
        .ok_or_else(|| anyhow!("missing namespace key for Durable Object class {class_name}"))?
        .to_rust_string_lossy(scope);
    let expected = durable_object_id_hex(&durable_object_id_for_name(&namespace_key, name));
    if id != expected {
        anyhow::bail!("actor name does not match Durable Object ID for {actor_scope}");
    }
    storage::set_actor_name(actor_scope, name)?;

    let name_value = v8::String::new(scope, name).unwrap();
    if !names
        .set(scope, actor_scope_key.into(), name_value.into())
        .unwrap_or(false)
    {
        anyhow::bail!("could not register Durable Object name");
    }
    Ok(())
}

fn op_do_id(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    use hmac::Mac;

    let namespace_key = args.get(0).to_rust_string_lossy(scope);
    let operation = args.get(1).to_rust_string_lossy(scope);
    let input = args.get(2).to_rust_string_lossy(scope);
    let key = durable_object_id_key(&namespace_key);
    let mut id = [0_u8; 32];

    match operation.as_str() {
        "name" => {
            id = durable_object_id_for_name(&namespace_key, &input);
            rv.set(v8::String::new(scope, &durable_object_id_hex(&id)).unwrap().into());
            return;
        }
        "unique" => {
            if getrandom::fill(&mut id[..16]).is_err() {
                throw_durable_object_id_error(scope, "secure random generation failed");
                return;
            }
        }
        "validate" => {
            let Some(decoded) = decode_durable_object_id(&input) else {
                throw_durable_object_id_error(
                    scope,
                    "Invalid Durable Object ID: must be 64 hex digits",
                );
                return;
            };
            if durable_object_id_hmac(&key, &decoded[..16])
                .verify_truncated_left(&decoded[16..])
                .is_err()
            {
                throw_durable_object_id_error(
                    scope,
                    "Durable Object ID is not valid for this namespace",
                );
                return;
            }
            rv.set(v8::String::new(scope, &input.to_ascii_lowercase()).unwrap().into());
            return;
        }
        _ => {
            throw_durable_object_id_error(scope, "unknown Durable Object ID operation");
            return;
        }
    }

    let digest = durable_object_id_hmac(&key, &id[..16])
        .finalize()
        .into_bytes();
    id[16..].copy_from_slice(&digest[..16]);
    rv.set(v8::String::new(scope, &durable_object_id_hex(&id)).unwrap().into());
}

fn crypto_bytes(value: &serde_json::Value, name: &str) -> Result<Vec<u8>> {
    serde_json::from_value(value.get(name).cloned().unwrap_or_default())
        .map_err(|_| anyhow!("invalid {name} bytes"))
}

fn rsa_jwk_uint(value: &serde_json::Value, name: &str) -> Result<rsa::BigUint> {
    use base64::Engine;
    let encoded = value.get(name).and_then(|value| value.as_str())
        .ok_or_else(|| anyhow!("RSA JWK missing {name}"))?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded)
        .map_err(|_| anyhow!("invalid RSA JWK {name}"))?;
    Ok(rsa::BigUint::from_bytes_be(&bytes))
}

fn rsa_jwk_encode(value: &rsa::BigUint) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_bytes_be())
}

fn crypto_operation(operation: &str, args: &serde_json::Value) -> Result<serde_json::Value> {
    match operation {
        "hmac-sign" => {
            use hmac::Mac;
            let key = crypto_bytes(args, "key")?;
            let data = crypto_bytes(args, "data")?;
            let hash = args.get("hash").and_then(|value| value.as_str()).unwrap_or("SHA-256");
            if !hash.eq_ignore_ascii_case("SHA-256") && !hash.eq_ignore_ascii_case("SHA256") {
                return Err(anyhow!("unsupported HMAC hash"));
            }
            let mut mac = <hmac::Hmac<sha2::Sha256> as hmac::Mac>::new_from_slice(&key)
                .map_err(|_| anyhow!("invalid HMAC key"))?;
            mac.update(&data);
            Ok(serde_json::json!({ "bytes": mac.finalize().into_bytes().to_vec() }))
        }
        "aes-gcm-encrypt" | "aes-gcm-decrypt" => {
            use aes_gcm::aead::{Aead, KeyInit};
            let key = crypto_bytes(args, "key")?;
            let iv = crypto_bytes(args, "iv")?;
            let data = crypto_bytes(args, "data")?;
            let cipher = aes_gcm::Aes256Gcm::new_from_slice(&key)
                .map_err(|_| anyhow!("AES-GCM requires a 256-bit key"))?;
            let nonce = aes_gcm::Nonce::from_slice(&iv);
            let bytes = if operation == "aes-gcm-encrypt" {
                cipher.encrypt(nonce, data.as_ref())
            } else {
                cipher.decrypt(nonce, data.as_ref())
            }.map_err(|_| anyhow!("AES-GCM operation failed"))?;
            Ok(serde_json::json!({ "bytes": bytes }))
        }
        "ed25519-sign" => {
            use ed25519_dalek::pkcs8::DecodePrivateKey;
            use ed25519_dalek::Signer;
            let key = crypto_bytes(args, "key")?;
            let data = crypto_bytes(args, "data")?;
            let key = ed25519_dalek::SigningKey::from_pkcs8_der(&key)
                .map_err(|_| anyhow!("invalid Ed25519 PKCS#8 key"))?;
            Ok(serde_json::json!({ "bytes": key.sign(&data).to_bytes().to_vec() }))
        }
        "p256-sign" => {
            use p256::ecdsa::signature::Signer;
            use p256::pkcs8::DecodePrivateKey;
            let key = crypto_bytes(args, "key")?;
            let data = crypto_bytes(args, "data")?;
            let key = p256::ecdsa::SigningKey::from_pkcs8_der(&key)
                .map_err(|_| anyhow!("invalid P-256 PKCS#8 key"))?;
            let signature: p256::ecdsa::Signature = key.sign(&data);
            Ok(serde_json::json!({ "bytes": signature.to_bytes().to_vec() }))
        }
        "rsa-generate" => {
            use rsa::traits::{PrivateKeyParts, PublicKeyParts};
            let mut rng = rand::rngs::OsRng;
            let mut private = rsa::RsaPrivateKey::new(&mut rng, 2048)?;
            private.precompute()?;
            let public = rsa::RsaPublicKey::from(&private);
            let public_jwk = serde_json::json!({
                "kty": "RSA",
                "n": rsa_jwk_encode(public.n()),
                "e": rsa_jwk_encode(public.e()),
                "alg": "RSA-OAEP-256",
                "ext": true,
                "key_ops": ["encrypt"],
            });
            let private_jwk = serde_json::json!({
                "kty": "RSA",
                "n": rsa_jwk_encode(private.n()),
                "e": rsa_jwk_encode(private.e()),
                "d": rsa_jwk_encode(private.d()),
                "p": rsa_jwk_encode(&private.primes()[0]),
                "q": rsa_jwk_encode(&private.primes()[1]),
                "alg": "RSA-OAEP-256",
                "ext": true,
                "key_ops": ["decrypt"],
            });
            Ok(serde_json::json!({ "publicKey": public_jwk, "privateKey": private_jwk }))
        }
        "rsa-oaep-decrypt" => {
            let jwk = args.get("jwk").ok_or_else(|| anyhow!("missing RSA JWK"))?;
            let n = rsa_jwk_uint(jwk, "n")?;
            let e = rsa_jwk_uint(jwk, "e")?;
            let d = rsa_jwk_uint(jwk, "d")?;
            let p = rsa_jwk_uint(jwk, "p")?;
            let q = rsa_jwk_uint(jwk, "q")?;
            let mut key = rsa::RsaPrivateKey::from_components(n, e, d, vec![p, q])?;
            key.precompute()?;
            let data = crypto_bytes(args, "data")?;
            let bytes = key.decrypt(rsa::Oaep::new::<sha2::Sha256>(), &data)?;
            Ok(serde_json::json!({ "bytes": bytes }))
        }
        _ => Err(anyhow!("unsupported crypto operation")),
    }
}

fn op_crypto_operation(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                       mut rv: v8::ReturnValue<v8::Value>) {
    let operation = args.get(0).to_rust_string_lossy(scope);
    let input: serde_json::Value =
        serde_json::from_str(&args.get(1).to_rust_string_lossy(scope)).unwrap_or_default();
    match crypto_operation(&operation, &input) {
        Ok(value) => {
            let json = value.to_string();
            rv.set(v8::String::new(scope, &json).unwrap().into());
        }
        Err(error) => {
            let message = v8::String::new(scope, &format!("crypto: {error}")).unwrap();
            let exception = v8::Exception::error(scope, message);
            scope.throw_exception(exception);
        }
    }
}

fn view_bytes(value: v8::Local<v8::Value>) -> Option<Vec<u8>> {
    let view = v8::Local::<v8::ArrayBufferView>::try_from(value).ok()?;
    let mut bytes = vec![0_u8; view.byte_length()];
    view.copy_contents(&mut bytes);
    Some(bytes)
}

fn webcrypto_return_bytes(
    scope: &mut v8::PinScope,
    mut rv: v8::ReturnValue<v8::Value>,
    bytes: &[u8],
) {
    let buffer = v8::ArrayBuffer::new(scope, bytes.len());
    if !bytes.is_empty() {
        let store = buffer.get_backing_store();
        let destination = unsafe {
            std::slice::from_raw_parts_mut(
                store.data().unwrap().as_ptr() as *mut u8,
                bytes.len(),
            )
        };
        destination.copy_from_slice(bytes);
    }
    let view = v8::Uint8Array::new(scope, buffer, 0, bytes.len()).unwrap();
    rv.set(view.into());
}

/// Fill an existing integer typed array in-place. JS performs the WebCrypto
/// type and 65,536-byte quota checks before entering this deno3-shaped op.
fn op_webcrypto_random(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(args.get(0)) else {
        return;
    };
    let Some(buffer) = view.buffer(scope) else { return };
    let store = buffer.get_backing_store();
    let offset = view.byte_offset();
    let len = view.byte_length();
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(
            store[offset..offset + len].as_ptr() as *mut u8,
            len,
        )
    };
    if getrandom::fill(bytes).is_err() {
        let message = v8::String::new(scope, "secure random generation failed").unwrap();
        let exception = v8::Exception::error(scope, message);
        scope.throw_exception(exception);
    }
}

/// WebCrypto digest: (algorithm, ArrayBufferView) -> Uint8Array.
fn op_webcrypto_digest(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue<v8::Value>,
) {
    use sha2::Digest;
    let algorithm = args.get(0).to_rust_string_lossy(scope).to_ascii_uppercase();
    let Some(bytes) = view_bytes(args.get(1)) else { return };
    let digest = match algorithm.as_str() {
        "MD5" => md5::Md5::digest(&bytes).to_vec(),
        "SHA-1" => sha1::Sha1::digest(&bytes).to_vec(),
        "SHA-224" => sha2::Sha224::digest(&bytes).to_vec(),
        "SHA-256" => sha2::Sha256::digest(&bytes).to_vec(),
        "SHA-384" => sha2::Sha384::digest(&bytes).to_vec(),
        "SHA-512" => sha2::Sha512::digest(&bytes).to_vec(),
        _ => return,
    };
    webcrypto_return_bytes(scope, rv, &digest);
}

fn op_webcrypto_hmac_sign(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue<v8::Value>,
) {
    use hmac::Mac;
    let algorithm = args.get(0).to_rust_string_lossy(scope).to_ascii_uppercase();
    let Some(key) = view_bytes(args.get(1)) else { return };
    let Some(data) = view_bytes(args.get(2)) else { return };
    macro_rules! sign {
        ($digest:ty) => {{
            let Ok(mut mac) =
                <hmac::Hmac<$digest> as hmac::Mac>::new_from_slice(&key)
            else {
                return;
            };
            mac.update(&data);
            mac.finalize().into_bytes().to_vec()
        }};
    }
    let signature = match algorithm.as_str() {
        "MD5" => sign!(md5::Md5),
        "SHA-1" => sign!(sha1::Sha1),
        "SHA-224" => sign!(sha2::Sha224),
        "SHA-256" => sign!(sha2::Sha256),
        "SHA-384" => sign!(sha2::Sha384),
        "SHA-512" => sign!(sha2::Sha512),
        _ => return,
    };
    webcrypto_return_bytes(scope, rv, &signature);
}

/// HMAC-based KDF cores for node:crypto. Manual PBKDF2 (RFC 2898) and HKDF
/// (RFC 5869) over the hmac crate — no extra dependencies. The JS layer has
/// already validated the digest name and the 255×hashLen output cap.
fn hmac_once<D>(key: &[u8], parts: &[&[u8]]) -> Vec<u8>
where
    D: hmac::digest::Digest + hmac::digest::core_api::BlockSizeUser,
{
    use hmac::Mac;
    let mut mac = <hmac::SimpleHmac<D> as hmac::Mac>::new_from_slice(key)
        .expect("HMAC accepts any key length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().to_vec()
}

fn pbkdf2_kdf<D>(password: &[u8], salt: &[u8], iterations: u32, keylen: usize)
    -> Vec<u8>
where
    D: hmac::digest::Digest + hmac::digest::core_api::BlockSizeUser,
{
    let mut out = Vec::with_capacity(keylen);
    let mut block: u32 = 1;
    while out.len() < keylen {
        let mut u = hmac_once::<D>(
            password, &[salt, &block.to_be_bytes()]);
        let mut t = u.clone();
        for _ in 1..iterations {
            u = hmac_once::<D>(password, &[&u]);
            for (t_, u_) in t.iter_mut().zip(&u) {
                *t_ ^= u_;
            }
        }
        out.extend_from_slice(&t);
        block += 1;
    }
    out.truncate(keylen);
    out
}

fn hkdf_kdf<D>(ikm: &[u8], salt: &[u8], info: &[u8], length: usize) -> Vec<u8>
where
    D: hmac::digest::Digest + hmac::digest::core_api::BlockSizeUser,
{
    let prk = hmac_once::<D>(salt, &[ikm]);
    let mut out = Vec::with_capacity(length);
    let mut t: Vec<u8> = Vec::new();
    let mut counter: u8 = 1;
    while out.len() < length {
        t = hmac_once::<D>(&prk, &[&t, info, &[counter]]);
        out.extend_from_slice(&t);
        counter += 1;
    }
    out.truncate(length);
    out
}

macro_rules! dispatch_digest {
    ($name:expr, $fn:ident, ($($arg:expr),*)) => {
        match $name {
            "MD5" => Some($fn::<md5::Md5>($($arg),*)),
            "SHA-1" => Some($fn::<sha1::Sha1>($($arg),*)),
            "SHA-224" => Some($fn::<sha2::Sha224>($($arg),*)),
            "SHA-256" => Some($fn::<sha2::Sha256>($($arg),*)),
            "SHA-384" => Some($fn::<sha2::Sha384>($($arg),*)),
            "SHA-512" => Some($fn::<sha2::Sha512>($($arg),*)),
            _ => None,
        }
    };
}

/// `$$pbkdf2(algorithm, password, salt, iterations, keylen)` -> Uint8Array
fn op_node_pbkdf2(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue<v8::Value>,
) {
    let algorithm = args.get(0).to_rust_string_lossy(scope);
    let Some(password) = view_bytes(args.get(1)) else { return };
    let Some(salt) = view_bytes(args.get(2)) else { return };
    let iterations = args.get(3).uint32_value(scope).unwrap_or(0).max(1);
    let keylen = args.get(4).uint32_value(scope).unwrap_or(0) as usize;
    let out = dispatch_digest!(
        algorithm.as_str(), pbkdf2_kdf, (&password, &salt, iterations, keylen));
    if let Some(out) = out {
        webcrypto_return_bytes(scope, rv, &out);
    }
}

/// `$$hkdf(algorithm, ikm, salt, info, length)` -> Uint8Array
fn op_node_hkdf(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue<v8::Value>,
) {
    let algorithm = args.get(0).to_rust_string_lossy(scope);
    let Some(ikm) = view_bytes(args.get(1)) else { return };
    let Some(salt) = view_bytes(args.get(2)) else { return };
    let Some(info) = view_bytes(args.get(3)) else { return };
    let length = args.get(4).uint32_value(scope).unwrap_or(0) as usize;
    let out = dispatch_digest!(
        algorithm.as_str(), hkdf_kdf, (&ikm, &salt, &info, length));
    if let Some(out) = out {
        webcrypto_return_bytes(scope, rv, &out);
    }
}

fn op_webcrypto_hmac_verify(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    use hmac::Mac;
    let algorithm = args.get(0).to_rust_string_lossy(scope).to_ascii_uppercase();
    let Some(key) = view_bytes(args.get(1)) else { return };
    let Some(signature) = view_bytes(args.get(2)) else { return };
    let Some(data) = view_bytes(args.get(3)) else { return };
    macro_rules! verify {
        ($digest:ty) => {{
            let Ok(mut mac) =
                <hmac::Hmac<$digest> as hmac::Mac>::new_from_slice(&key)
            else {
                return;
            };
            mac.update(&data);
            mac.verify_slice(&signature).is_ok()
        }};
    }
    let valid = match algorithm.as_str() {
        "SHA-1" => verify!(sha1::Sha1),
        "SHA-256" => verify!(sha2::Sha256),
        "SHA-384" => verify!(sha2::Sha384),
        "SHA-512" => verify!(sha2::Sha512),
        _ => return,
    };
    rv.set(v8::Boolean::new(scope, valid).into());
}

fn op_webcrypto_aes_encrypt(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue<v8::Value>,
) {
    use aes_gcm::aead::{Aead, KeyInit};
    let Some(key) = view_bytes(args.get(0)) else { return };
    let Some(iv) = view_bytes(args.get(1)) else { return };
    let Some(data) = view_bytes(args.get(2)) else { return };
    if iv.len() != 12 { return }
    let nonce = aes_gcm::Nonce::from_slice(&iv);
    let encrypted = match key.len() {
        16 => {
            let Ok(cipher) = aes_gcm::Aes128Gcm::new_from_slice(&key) else { return };
            cipher.encrypt(nonce, data.as_ref())
        }
        32 => {
            let Ok(cipher) = aes_gcm::Aes256Gcm::new_from_slice(&key) else { return };
            cipher.encrypt(nonce, data.as_ref())
        }
        _ => return,
    };
    let Ok(encrypted) = encrypted else { return };
    webcrypto_return_bytes(scope, rv, &encrypted);
}

fn op_webcrypto_aes_decrypt(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue<v8::Value>,
) {
    use aes_gcm::aead::{Aead, KeyInit};
    let Some(key) = view_bytes(args.get(0)) else { return };
    let Some(iv) = view_bytes(args.get(1)) else { return };
    let Some(data) = view_bytes(args.get(2)) else { return };
    if iv.len() != 12 { return }
    let nonce = aes_gcm::Nonce::from_slice(&iv);
    let decrypted = match key.len() {
        16 => {
            let Ok(cipher) = aes_gcm::Aes128Gcm::new_from_slice(&key) else { return };
            cipher.decrypt(nonce, data.as_ref())
        }
        32 => {
            let Ok(cipher) = aes_gcm::Aes256Gcm::new_from_slice(&key) else { return };
            cipher.decrypt(nonce, data.as_ref())
        }
        _ => return,
    };
    let Ok(decrypted) = decrypted else { return };
    webcrypto_return_bytes(scope, rv, &decrypted);
}

fn op_zlib(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
           mut rv: v8::ReturnValue<v8::Value>) {
    use std::io::{Read, Write};
    let mode = args.get(0).to_rust_string_lossy(scope);
    let bytes: Vec<u8> = serde_json::from_str(&args.get(1).to_rust_string_lossy(scope))
        .unwrap_or_default();
    let result = (|| -> Result<Vec<u8>> {
        match mode.as_str() {
            "gzip" => {
                let mut encoder =
                    flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(&bytes)?;
                Ok(encoder.finish()?)
            }
            "gunzip" => {
                let mut decoder = flate2::read::GzDecoder::new(bytes.as_slice());
                let mut out = Vec::new();
                decoder.read_to_end(&mut out)?;
                Ok(out)
            }
            "deflate" => {
                let mut encoder =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(&bytes)?;
                Ok(encoder.finish()?)
            }
            "inflate" => {
                let mut decoder = flate2::read::ZlibDecoder::new(bytes.as_slice());
                let mut out = Vec::new();
                decoder.read_to_end(&mut out)?;
                Ok(out)
            }
            "deflateRaw" => {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(&bytes)?;
                Ok(encoder.finish()?)
            }
            "inflateRaw" => {
                let mut decoder = flate2::read::DeflateDecoder::new(bytes.as_slice());
                let mut out = Vec::new();
                decoder.read_to_end(&mut out)?;
                Ok(out)
            }
            _ => Err(anyhow!("unsupported zlib operation")),
        }
    })();
    match result {
        Ok(bytes) => {
            let json = serde_json::to_string(&bytes).unwrap();
            rv.set(v8::String::new(scope, &json).unwrap().into());
        }
        Err(error) => {
            let message = v8::String::new(scope, &format!("zlib: {error}")).unwrap();
            let exception = v8::Exception::error(scope, message);
            scope.throw_exception(exception);
        }
    }
}

/// One live `CompressionStream`/`DecompressionStream`: a stateful flate2
/// writer whose `Vec` sink is drained after every push, so output streams
/// chunk by chunk instead of arriving once at close.
enum ZlibStream {
    GzipEncode(flate2::write::GzEncoder<Vec<u8>>),
    GzipDecode(flate2::write::GzDecoder<Vec<u8>>),
    ZlibEncode(flate2::write::ZlibEncoder<Vec<u8>>),
    ZlibDecode(flate2::write::ZlibDecoder<Vec<u8>>),
    RawEncode(flate2::write::DeflateEncoder<Vec<u8>>),
    RawDecode(flate2::write::DeflateDecoder<Vec<u8>>),
}

/// The six writer types share `write`/`flush`/`get_mut`/`finish` but no
/// trait, so dispatch once here.
macro_rules! zlib_each {
    ($stream:expr, $w:ident => $body:expr) => {
        match $stream {
            ZlibStream::GzipEncode($w) => $body,
            ZlibStream::GzipDecode($w) => $body,
            ZlibStream::ZlibEncode($w) => $body,
            ZlibStream::ZlibDecode($w) => $body,
            ZlibStream::RawEncode($w) => $body,
            ZlibStream::RawDecode($w) => $body,
        }
    };
}

impl ZlibStream {
    fn new(format: &str, decompress: bool) -> Option<ZlibStream> {
        use flate2::write as z;
        let level = flate2::Compression::default();
        let sink = Vec::new;
        Some(match (format, decompress) {
            ("gzip", false) =>
                Self::GzipEncode(z::GzEncoder::new(sink(), level)),
            ("gzip", true) => Self::GzipDecode(z::GzDecoder::new(sink())),
            ("deflate", false) =>
                Self::ZlibEncode(z::ZlibEncoder::new(sink(), level)),
            ("deflate", true) => Self::ZlibDecode(z::ZlibDecoder::new(sink())),
            ("deflate-raw", false) =>
                Self::RawEncode(z::DeflateEncoder::new(sink(), level)),
            ("deflate-raw", true) =>
                Self::RawDecode(z::DeflateDecoder::new(sink())),
            _ => return None,
        })
    }

    fn decompress(&self) -> bool {
        matches!(self, Self::GzipDecode(_) | Self::ZlibDecode(_)
            | Self::RawDecode(_))
    }

    /// Workerd's canonical message, matched by its conformance suite.
    fn failure(&self) -> &'static str {
        if self.decompress() { "Decompression failed." }
        else { "Compression failed." }
    }

    /// Write one chunk and return whatever output it produced. Decoded
    /// output flows per chunk; encoders hold theirs until a full buffer
    /// accumulates (matching Workerd, whose suite reads a small message
    /// back as one chunk), with the rest arriving from `finish`. A
    /// decoder that stops consuming input has hit the end of the
    /// compressed stream, so leftover bytes are trailing garbage —
    /// Workerd's strict_compression_checks.
    fn push(&mut self, mut input: &[u8]) -> Result<Vec<u8>> {
        use std::io::Write;
        const ENCODER_CHUNK: usize = 32 * 1024;
        let failure = self.failure();
        let held = if self.decompress() { 0 } else { ENCODER_CHUNK };
        zlib_each!(self, w => {
            while !input.is_empty() {
                let n = w.write(input).map_err(|_| anyhow!(failure))?;
                if n == 0 { return Err(anyhow!(failure)); }
                input = &input[n..];
            }
            if w.get_ref().len() < held { return Ok(Vec::new()); }
            Ok(std::mem::take(w.get_mut()))
        })
    }

    /// Terminate the stream and return the final output. For gzip this
    /// also validates the trailer, so a truncated stream errors here.
    fn finish(self) -> Result<Vec<u8>> {
        let failure = self.failure();
        zlib_each!(self, w => w.finish().map_err(|_| anyhow!(failure)))
    }
}

thread_local! {
    static ZLIB_STREAMS: std::cell::RefCell<
        std::collections::HashMap<u64, ZlibStream>> = Default::default();
    static ZLIB_STREAM_NEXT: std::cell::Cell<u64> =
        const { std::cell::Cell::new(1) };
}

fn zlib_stream_return(scope: &mut v8::PinScope,
                      rv: v8::ReturnValue<v8::Value>,
                      result: Result<Vec<u8>>) {
    match result {
        Ok(bytes) => webcrypto_return_bytes(scope, rv, &bytes),
        Err(error) => {
            let message =
                v8::String::new(scope, &error.to_string()).unwrap();
            let exception = v8::Exception::type_error(scope, message);
            scope.throw_exception(exception);
        }
    }
}

/// `__zlib_stream_new(format, decompress)` -> id. JS validates the format
/// and throws the spec TypeError, so an unknown one here is a bug.
fn op_zlib_stream_new(scope: &mut v8::PinScope,
                      args: v8::FunctionCallbackArguments,
                      mut rv: v8::ReturnValue<v8::Value>) {
    let format = args.get(0).to_rust_string_lossy(scope);
    let decompress = args.get(1).boolean_value(scope);
    let stream = ZlibStream::new(&format, decompress)
        .expect("JS validated the compression format");
    let id = ZLIB_STREAM_NEXT.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    ZLIB_STREAMS.with(|streams| streams.borrow_mut().insert(id, stream));
    rv.set(v8::Number::new(scope, id as f64).into());
}

/// `__zlib_stream_push(id, view)` -> Uint8Array (possibly empty). An
/// error poisons the stream: its native state is dropped and the
/// TypeError errors both sides of the transform.
fn op_zlib_stream_push(scope: &mut v8::PinScope,
                       args: v8::FunctionCallbackArguments,
                       rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).integer_value(scope).unwrap_or(0) as u64;
    let bytes = view_bytes(args.get(1)).unwrap_or_default();
    let result = ZLIB_STREAMS.with(|streams| {
        let mut streams = streams.borrow_mut();
        let stream = streams.get_mut(&id)
            .ok_or_else(|| anyhow!("zlib stream already closed"))?;
        let out = stream.push(&bytes);
        if out.is_err() { streams.remove(&id); }
        out
    });
    zlib_stream_return(scope, rv, result);
}

/// `__zlib_stream_end(id)` -> the final Uint8Array. Consumes the stream.
fn op_zlib_stream_end(scope: &mut v8::PinScope,
                      args: v8::FunctionCallbackArguments,
                      rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).integer_value(scope).unwrap_or(0) as u64;
    let result = ZLIB_STREAMS.with(|streams| {
        streams.borrow_mut().remove(&id)
            .ok_or_else(|| anyhow!("zlib stream already closed"))
    });
    zlib_stream_return(scope, rv, result.and_then(ZlibStream::finish));
}

/// `__zlib_stream_drop(id)` — cancelled/aborted transform cleanup.
fn op_zlib_stream_drop(scope: &mut v8::PinScope,
                       args: v8::FunctionCallbackArguments,
                       _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).integer_value(scope).unwrap_or(0) as u64;
    ZLIB_STREAMS.with(|streams| streams.borrow_mut().remove(&id));
}

fn op_asset_get(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                mut rv: v8::ReturnValue<v8::Value>) {
    let url = args.get(0).to_rust_string_lossy(scope);
    let path = url::Url::parse(&url).ok().map(|url| url.path().to_string())
        .unwrap_or(url);
    let response = std::env::var("CELLS_ASSETS_DIR").ok()
        .and_then(|root| asset_path(&root, &path))
        .and_then(|path| std::fs::read_to_string(&path).ok().map(|body| (path, body)))
        .map(|(path, body)| serde_json::json!({
            "status": 200,
            "body": body,
            "headers": [["content-type", asset_content_type(&path)]],
        }))
        .unwrap_or_else(|| serde_json::json!({
            "status": 404,
            "body": "Not found",
            "headers": [["content-type", "text/plain; charset=utf-8"]],
        }));
    rv.set(v8::String::new(scope, &response.to_string()).unwrap().into());
}

pub(crate) fn asset_path(root: &str, request_path: &str) -> Option<std::path::PathBuf> {
    let root = std::path::Path::new(root);
    let relative = request_path.trim_start_matches('/');
    if std::path::Path::new(relative).components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
        && !relative.is_empty()
    {
        return None;
    }
    let exact = root.join(relative);
    if exact.is_file() { return Some(exact); }
    let index = exact.join("index.html");
    if index.is_file() { return Some(index); }
    if relative == "p" || relative.starts_with("p/") {
        let app = root.join("p/index.html");
        if app.is_file() { return Some(app); }
    }
    None
}

pub(crate) fn asset_content_type(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "woff2" => "font/woff2",
        "xml" => "application/xml",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn op_ws_send(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).to_integer(scope).map(|n| n.value() as u64).unwrap_or(0);
    let data = args.get(1).to_rust_string_lossy(scope);
    ws_emit(id, WsOut::Text(data));
}
fn op_ws_close(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).to_integer(scope).map(|n| n.value() as u64).unwrap_or(0);
    let code = args.get(1).uint32_value(scope).unwrap_or(1000) as u16;
    let reason = args.get(2).to_rust_string_lossy(scope);
    ws_emit(id, WsOut::Close(code, reason));
}
fn op_ws_alloc(scope: &mut v8::PinScope, _args: v8::FunctionCallbackArguments,
               mut rv: v8::ReturnValue<v8::Value>) {
    rv.set(v8::Number::new(scope, ws_next_id() as f64).into());
}
fn op_ws_accept(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).to_integer(scope).map(|n| n.value() as u64).unwrap_or(0);
    let cell = args.get(1).to_rust_string_lossy(scope);
    let tags: Vec<String> = serde_json::from_str(&args.get(2).to_rust_string_lossy(scope))
        .unwrap_or_default();
    let replaced_regular_scope = {
        let mut sockets = ws_meta().lock().unwrap();
        let replaced_regular_scope = sockets
            .get(&id)
            .filter(|meta| !meta.hibernatable)
            .map(|meta| meta.scope.clone());
        sockets.entry(id).and_modify(|meta| {
            meta.scope = cell.clone();
            meta.hibernatable = true;
            meta.tags = tags.clone();
        }).or_insert(WsMeta {
            scope: cell.clone(),
            hibernatable: true,
            tags,
            attachment: None,
            pending: Vec::new(),
        });
        replaced_regular_scope
    };
    if let Some(scope) = replaced_regular_scope {
        decrement_regular_ws(&scope);
    }
    tracing::info!(ws_id = id, scope = %cell, "accepted hibernatable WebSocket");
}
fn op_ws_accept_regular(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                        _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).to_integer(scope).map(|n| n.value() as u64).unwrap_or(0);
    let cell = args.get(1).to_rust_string_lossy(scope);
    let inserted = {
        let mut sockets = ws_meta().lock().unwrap();
        if let std::collections::hash_map::Entry::Vacant(entry) = sockets.entry(id) {
            entry.insert(WsMeta {
                scope: cell.clone(),
                hibernatable: false,
                tags: Vec::new(),
                attachment: None,
                pending: Vec::new(),
            });
            true
        } else {
            false
        }
    };
    if inserted {
        increment_regular_ws(&cell);
    }
    tracing::info!(ws_id = id, scope = %cell, "accepted regular WebSocket");
}
fn op_ws_list(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
              mut rv: v8::ReturnValue<v8::Value>) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let tag = args.get(1);
    let tag = if tag.is_undefined() || tag.is_null() {
        None
    } else {
        Some(tag.to_rust_string_lossy(scope))
    };
    let rows = ws_meta().lock().unwrap().iter()
        .filter(|(_, meta)| meta.hibernatable && meta.scope == cell &&
            tag.as_ref().is_none_or(|tag| meta.tags.contains(tag)))
        .map(|(id, meta)| serde_json::json!({
            "id": id,
            "tags": meta.tags,
            "attachment": meta.attachment,
        }))
        .collect::<Vec<_>>();
    let json = serde_json::to_string(&rows).unwrap();
    rv.set(v8::String::new(scope, &json).unwrap().into());
}
fn op_ws_attachment_set(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                        _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).to_integer(scope).map(|n| n.value() as u64).unwrap_or(0);
    let attachment = args.get(1).to_rust_string_lossy(scope);
    if let Some(meta) = ws_meta().lock().unwrap().get_mut(&id) {
        meta.attachment = Some(attachment);
    }
}
fn op_storage_get(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let scope_s = args.get(0).to_rust_string_lossy(scope);
    let key = args.get(1).to_rust_string_lossy(scope);
    touch(&scope_s);
    match storage::get_stored(&scope_s, &key) {
        Ok(Some(value)) => {
            if let Some((value, _)) =
                deserialize_stored(scope, value, args.get(2))
            {
                rv.set(value);
            }
        }
        Ok(None) => rv.set(v8::undefined(scope).into()),
        Err(error) => throw_storage_error(scope, "get", error),
    }
}
fn op_storage_get_many(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let keys = match storage_string_array(scope, args.get(1)) {
        Ok(keys) => keys,
        Err(error) => {
            throw_storage_error(scope, "get", error);
            return;
        }
    };
    touch(&cell);
    match storage::get_many_stored(&cell, &keys) {
        Ok(entries) => {
            let sentinel = args.get(2);
            if let Some((map, tagged)) =
                storage_entries_map(scope, entries, sentinel)
            {
                rv.set(if tagged {
                    wrap_stored(scope, sentinel, map.into())
                } else {
                    map.into()
                });
            }
        }
        Err(error) => throw_storage_error(scope, "get", error),
    }
}
fn op_storage_put(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let k = args.get(1).to_rust_string_lossy(scope);
    let Some(value) = serialize_storage_value(scope, args.get(2)) else {
        return;
    };
    touch(&s);
    if let Err(error) = storage::put_serialized(&s, &k, &value) {
        throw_storage_error(scope, "put", error);
    }
}
fn op_storage_put_many(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let Ok(entries) = v8::Local::<v8::Array>::try_from(args.get(1)) else {
        throw_storage_error(scope, "put", "entries must be an array");
        return;
    };
    let mut serialized = Vec::with_capacity(entries.length() as usize);
    for index in 0..entries.length() {
        let Some(entry) = entries.get_index(scope, index) else {
            return;
        };
        let Ok(entry) = v8::Local::<v8::Array>::try_from(entry) else {
            throw_storage_error(scope, "put", "entry must be a key/value pair");
            return;
        };
        let Some(key) = entry.get_index(scope, 0) else {
            return;
        };
        let Some(value) = entry.get_index(scope, 1) else {
            return;
        };
        let Some(value) = serialize_storage_value(scope, value) else {
            return;
        };
        serialized.push((key.to_rust_string_lossy(scope), value));
    }
    touch(&cell);
    if let Err(error) = storage::put_many_serialized(&cell, &serialized) {
        throw_storage_error(scope, "put", error);
    }
}

/// `__storage_put_serialized(cell, key, bytes)`: write pre-encoded row
/// bytes verbatim — the stored-stub envelope (or a plain clone) built by
/// the JS storage wrapper after a plain clone failed. Never on the fast
/// path.
fn op_storage_put_serialized(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let key = args.get(1).to_rust_string_lossy(scope);
    let Some(bytes) = view_bytes(args.get(2)) else {
        throw_storage_error(scope, "put", "serialized row must be bytes");
        return;
    };
    touch(&cell);
    if let Err(error) = storage::put_serialized(&cell, &key, &bytes) {
        throw_storage_error(scope, "put", error);
    }
}

/// The queued flavor of [`op_storage_put_serialized`], joining the same
/// pending-puts batch the plain queue ops feed.
fn op_storage_queue_put_serialized(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let key = args.get(1).to_rust_string_lossy(scope);
    let Some(bytes) = view_bytes(args.get(2)) else {
        throw_storage_error(scope, "put", "serialized row must be bytes");
        return;
    };
    queue_serialized_puts(scope, cell, vec![(key, bytes)]);
}

fn actor_runtime_state(scope: &mut v8::PinScope) -> Arc<ActorRuntimeState> {
    scope
        .get_slot::<Arc<ActorRuntimeState>>()
        .expect("actor runtime state slot")
        .clone()
}

fn queue_serialized_puts(
    scope: &mut v8::PinScope,
    cell: String,
    entries: Vec<(String, Vec<u8>)>,
) {
    actor_runtime_state(scope)
        .pending_puts
        .lock()
        .expect("pending puts lock poisoned")
        .entry(cell)
        .or_default()
        .extend(entries);
}

fn op_storage_queue_put(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let key = args.get(1).to_rust_string_lossy(scope);
    let Some(value) = serialize_storage_value(scope, args.get(2)) else {
        return;
    };
    queue_serialized_puts(scope, cell, vec![(key, value)]);
}

fn op_storage_queue_put_many(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let Ok(entries) = v8::Local::<v8::Array>::try_from(args.get(1)) else {
        throw_storage_error(scope, "put", "entries must be an array");
        return;
    };
    let mut serialized = Vec::with_capacity(entries.length() as usize);
    for index in 0..entries.length() {
        let Some(entry) = entries.get_index(scope, index) else {
            return;
        };
        let Ok(entry) = v8::Local::<v8::Array>::try_from(entry) else {
            throw_storage_error(scope, "put", "entry must be a key/value pair");
            return;
        };
        let Some(key) = entry.get_index(scope, 0) else {
            return;
        };
        let Some(value) = entry.get_index(scope, 1) else {
            return;
        };
        let Some(value) = serialize_storage_value(scope, value) else {
            return;
        };
        serialized.push((key.to_rust_string_lossy(scope), value));
    }
    queue_serialized_puts(scope, cell, serialized);
}

fn op_storage_flush_pending_puts(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let entries = actor_runtime_state(scope)
        .pending_puts
        .lock()
        .expect("pending puts lock poisoned")
        .remove(&cell)
        .unwrap_or_default();
    if entries.is_empty() {
        return;
    }
    touch(&cell);
    if let Err(error) = storage::put_many_serialized(&cell, &entries) {
        throw_storage_error(scope, "put", error);
    }
}

fn op_storage_cancel_pending_puts(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    actor_runtime_state(scope)
        .pending_puts
        .lock()
        .expect("pending puts lock poisoned")
        .remove(&cell);
}

fn op_actor_abort(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let reason = args.get(1).to_rust_string_lossy(scope);
    let state = actor_runtime_state(scope);
    state
        .pending_puts
        .lock()
        .expect("pending puts lock poisoned")
        .remove(&cell);
    *state
        .termination
        .lock()
        .expect("termination lock poisoned") = Some(ExecutionTermination {
            error: format!("__CELLS_ACTOR_ABORT__:{reason}"),
            actor_scope: Some(cell),
        });
    scope.terminate_execution();
}

fn op_process_exit(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let code = args.get(0).integer_value(scope).unwrap_or(0);
    let actor_scope = args.get(1).to_rust_string_lossy(scope);
    let actor_scope = (!actor_scope.is_empty()).then_some(actor_scope);
    let state = actor_runtime_state(scope);
    if let Some(actor_scope) = actor_scope.as_deref() {
        state
            .pending_puts
            .lock()
            .expect("pending puts lock poisoned")
            .remove(actor_scope);
    } else {
        state
            .worker_exit_requested
            .store(true, Ordering::Relaxed);
    }
    *state
        .termination
        .lock()
        .expect("termination lock poisoned") = Some(ExecutionTermination {
            error: format!(
                "__CELLS_PROCESS_EXIT__:The Node.js process.exit({code}) API was called."
            ),
            actor_scope,
        });
    scope.terminate_execution();
}

fn op_log(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let msg: Vec<String> = (0..args.length())
        .map(|i| args.get(i).to_rust_string_lossy(scope)).collect();
    tracing::info!(target: "cell_console", "{}", msg.join(" "));
}
fn op_heap_limit_excessively_exceeded(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let exceeded = scope
        .get_slot::<Arc<HeapLimitState>>()
        .is_some_and(|state| state.excessively_exceeded.load(Ordering::Relaxed));
    rv.set(v8::Boolean::new(scope, exceeded).into());
}
#[cfg(all(test, feature = "private-tests"))]
fn op_test_set_heap_limit_excessively_exceeded(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    if let Some(state) = scope.get_slot::<Arc<HeapLimitState>>() {
        state
            .excessively_exceeded
            .store(args.get(0).boolean_value(scope), Ordering::Relaxed);
    }
}
#[cfg(all(test, feature = "private-tests"))]
fn op_test_gc(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    scope.request_garbage_collection_for_testing(v8::GarbageCollectionType::Full);
}
/// `ctx.storage.sql.exec(query, ...binds)` — args: scope, query, binds(JSON).
/// Returns a JSON `{columns, rows, rowsWritten}` (or `{error}`).
fn op_sql_exec(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let sc = args.get(0).to_rust_string_lossy(scope);
    let query = args.get(1).to_rust_string_lossy(scope);
    let binds: Vec<serde_json::Value> =
        serde_json::from_str(&args.get(2).to_rust_string_lossy(scope)).unwrap_or_default();
    touch(&sc);
    let out = match storage::sql_exec(&sc, &query, &binds) {
        Ok((columns, rows, rows_written)) => serde_json::json!({
            "columns": columns, "rows": rows, "rowsWritten": rows_written,
        }),
        Err(e) => serde_json::json!({ "error": e }),
    };
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}
fn op_sql_ingest(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let input = args.get(1).to_rust_string_lossy(scope);
    touch(&cell);
    let out = match storage::sql_ingest(&cell, &input) {
        Ok((remainder, rows_written, statement_count)) => serde_json::json!({
            "remainder": remainder,
            "rowsWritten": rows_written,
            "statementCount": statement_count,
        }),
        Err(error) => serde_json::json!({ "error": error }),
    };
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}
fn op_sql_cursor_start(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let query = args.get(1).to_rust_string_lossy(scope);
    let binds: Vec<serde_json::Value> =
        serde_json::from_str(&args.get(2).to_rust_string_lossy(scope)).unwrap_or_default();
    touch(&cell);
    let out = match storage::sql_cursor_start(&cell, &query, &binds) {
        Ok((cursor, columns, row, rows_written, reused_cached_query)) => serde_json::json!({
            "native": true,
            "cursorId": cursor,
            "columns": columns,
            "row": row,
            "rowsWritten": rows_written,
            "reusedCachedQuery": reused_cached_query,
        }),
        Err(error) => serde_json::json!({ "error": error }),
    };
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}
fn op_sql_cursor_next(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cursor = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let out = match storage::sql_cursor_next(cursor) {
        Ok((row, rows_written)) => serde_json::json!({
            "row": row,
            "rowsWritten": rows_written,
        }),
        Err(error) => serde_json::json!({ "error": error }),
    };
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}
fn op_sql_cursor_close(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cursor = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    storage::sql_cursor_close(cursor);
}
fn op_sql_database_size(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    touch(&cell);
    match storage::sql_database_size(&cell) {
        Ok(bytes) => rv.set(v8::Number::new(scope, bytes as f64).into()),
        Err(error) => throw_storage_error(scope, "sql.databaseSize", error),
    }
}
#[cfg(all(test, feature = "private-tests"))]
fn op_sql_set_max_page_count_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let pages = args.get(1).uint32_value(scope).unwrap_or(0);
    touch(&cell);
    if let Err(error) = storage::set_max_page_count_for_test(&cell, pages) {
        throw_storage_error(scope, "sql.setMaxPageCountForTest", error);
    }
}
#[cfg(all(test, feature = "private-tests"))]
fn op_sql_set_write_fault_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    storage::set_write_fault_for_test(args.get(0).boolean_value(scope));
}
#[cfg(all(test, feature = "private-tests"))]
fn op_sql_set_cache_size_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let pages = args.get(1).int32_value(scope).unwrap_or(0);
    touch(&cell);
    if let Err(error) = storage::set_cache_size_for_test(&cell, pages) {
        throw_storage_error(scope, "sql.setCacheSizeForTest", error);
    }
}
#[cfg(all(test, feature = "private-tests"))]
fn op_sql_set_interrupt_fault_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let enabled = args.get(1).boolean_value(scope);
    touch(&cell);
    if let Err(error) = storage::set_interrupt_fault_for_test(&cell, enabled) {
        throw_storage_error(scope, "sql.setInterruptFaultForTest", error);
    }
}
#[cfg(all(test, feature = "private-tests"))]
fn op_sql_register_nomem_function_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    touch(&cell);
    if let Err(error) = storage::register_nomem_function_for_test(&cell) {
        throw_storage_error(scope, "sql.registerNomemFunctionForTest", error);
    }
}
fn op_storage_transaction_control(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let action = args.get(1).to_rust_string_lossy(scope);
    let nested = args.get(2).boolean_value(scope);
    let savepoint = args.get(3).to_rust_string_lossy(scope);
    touch(&cell);
    if let Err(error) = storage::transaction_control(&cell, &action, nested, &savepoint) {
        throw_storage_error(scope, "transaction", error);
    }
}
fn op_storage_delete(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let k = args.get(1).to_rust_string_lossy(scope);
    touch(&s);
    match storage::delete(&s, &k) {
        Ok(deleted) => rv.set(v8::Boolean::new(scope, deleted).into()),
        Err(error) => throw_storage_error(scope, "delete", error),
    }
}
fn op_storage_delete_many(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let keys = match storage_string_array(scope, args.get(1)) {
        Ok(keys) => keys,
        Err(error) => {
            throw_storage_error(scope, "delete", error);
            return;
        }
    };
    touch(&cell);
    match storage::delete_many(&cell, &keys) {
        Ok(deleted) => rv.set(v8::Number::new(scope, deleted as f64).into()),
        Err(error) => throw_storage_error(scope, "delete", error),
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct StorageListOptions {
    start: Option<String>,
    end: Option<String>,
    start_after: Option<String>,
    prefix: Option<String>,
    limit: Option<usize>,
    reverse: bool,
}

fn op_storage_list(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let options = match serde_json::from_str::<StorageListOptions>(
        &args.get(1).to_rust_string_lossy(scope),
    ) {
        Ok(options) => options,
        Err(error) => {
            throw_storage_error(scope, "list", error);
            return;
        }
    };
    touch(&cell);
    match storage::list_stored_with_options(
        &cell,
        options.start.as_deref(),
        options.end.as_deref(),
        options.start_after.as_deref(),
        options.prefix.as_deref(),
        options.limit,
        options.reverse,
    ) {
        Ok(entries) => {
            let sentinel = args.get(2);
            if let Some((map, tagged)) =
                storage_entries_map(scope, entries, sentinel)
            {
                rv.set(if tagged {
                    wrap_stored(scope, sentinel, map.into())
                } else {
                    map.into()
                });
            }
        }
        Err(error) => throw_storage_error(scope, "list", error),
    }
}

fn op_storage_sync_list_start(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let options = match serde_json::from_str::<StorageListOptions>(
        &args.get(1).to_rust_string_lossy(scope),
    ) {
        Ok(options) => options,
        Err(error) => {
            throw_storage_error(scope, "kv.list", error);
            return;
        }
    };
    touch(&cell);
    match storage::sync_list_start(
        &cell,
        options.start.as_deref(),
        options.end.as_deref(),
        options.start_after.as_deref(),
        options.prefix.as_deref(),
        options.limit,
        options.reverse,
    ) {
        Ok(cursor) => rv.set(v8::Number::new(scope, cursor as f64).into()),
        Err(error) => throw_storage_error(scope, "kv.list", error),
    }
}

fn op_storage_sync_list_next(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cursor = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    match storage::sync_list_next(cursor) {
        Ok(Some((key, value))) => {
            let Some((decoded, _)) =
                deserialize_stored(scope, value, args.get(1))
            else {
                throw_storage_error(
                    scope,
                    "kv.list",
                    format!("deserialization failed for key {key}"),
                );
                return;
            };
            let pair = v8::Array::new(scope, 2);
            let key = v8::String::new(scope, &key).unwrap();
            pair.set_index(scope, 0, key.into());
            pair.set_index(scope, 1, decoded);
            rv.set(pair.into());
        }
        Ok(None) => rv.set(v8::null(scope).into()),
        Err(error) => throw_storage_error(scope, "kv.list", error),
    }
}

struct StorageValueDelegate;

impl v8::ValueSerializerImpl for StorageValueDelegate {
    fn throw_data_clone_error(
        &self,
        scope: &mut v8::PinScope,
        message: v8::Local<v8::String>,
    ) {
        let exception = v8::Exception::type_error(scope, message);
        scope.throw_exception(exception);
    }
}

impl v8::ValueDeserializerImpl for StorageValueDelegate {}

fn serialize_storage_value(
    scope: &mut v8::PinScope,
    value: v8::Local<v8::Value>,
) -> Option<Vec<u8>> {
    let context = scope.get_current_context();
    let serializer = v8::ValueSerializer::new(scope, Box::new(StorageValueDelegate));
    serializer.write_header();
    if !serializer.write_value(context, value).unwrap_or(false) {
        return None;
    }
    let mut bytes = serializer.release();
    // Workerd pins persisted actor values to V8 wire version 15 so rolling
    // upgrades remain readable by older processes. V8 150 writes version 16;
    // for Cells' supported (sub-4GiB) ArrayBuffers its varint encoding is
    // byte-compatible, so retain the Workerd on-disk version tag.
    if bytes.starts_with(&[0xff, 0x10]) {
        bytes[1] = 0x0f;
    }
    Some(bytes)
}

fn deserialize_storage_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: storage::StoredValue,
) -> Option<v8::Local<'s, v8::Value>> {
    match value {
        storage::StoredValue::LegacyJson(json) => {
            let json = v8::String::new(scope, &json)?;
            v8::json::parse(scope, json)
        }
        storage::StoredValue::V8(bytes) => {
            let context = scope.get_current_context();
            let deserializer =
                v8::ValueDeserializer::new(scope, Box::new(StorageValueDelegate), &bytes);
            deserializer.set_supports_legacy_wire_format(true);
            if !deserializer.read_header(context).unwrap_or(false) {
                return None;
            }
            deserializer.read_value(context)
        }
    }
}

/// First byte of a stored-stub row: a durable stub marker tree follows
/// as an ordinary V8 clone. Plain rows keep V8's own 0xff prefix, so
/// the tag branch never runs for them.
const STORED_STUB_TAG: u8 = 0x01;

fn wrap_stored<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    sentinel: v8::Local<v8::Value>,
    value: v8::Local<v8::Value>,
) -> v8::Local<'s, v8::Value> {
    let pair = v8::Array::new(scope, 2);
    pair.set_index(scope, 0, sentinel);
    pair.set_index(scope, 1, value);
    pair.into()
}

/// Decode one stored row for JS. A stub-tagged row comes back as
/// `[sentinel, tree]` (plus `true`), which only the storage wrapper —
/// holder of the closure-private sentinel — turns back into live stubs.
fn deserialize_stored<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: storage::StoredValue,
    sentinel: v8::Local<v8::Value>,
) -> Option<(v8::Local<'s, v8::Value>, bool)> {
    match value {
        storage::StoredValue::V8(bytes)
            if bytes.first() == Some(&STORED_STUB_TAG) =>
        {
            let tree = deserialize_storage_value(
                scope,
                storage::StoredValue::V8(bytes[1..].to_vec()),
            )?;
            Some((wrap_stored(scope, sentinel, tree), true))
        }
        value => deserialize_storage_value(scope, value)
            .map(|value| (value, false)),
    }
}

/// `__sc_encode(value)` -> Uint8Array: V8 structured clone, sharing the
/// storage serializer (same delegate, same pinned wire version). The RPC
/// marshalling seam — a failed clone leaves the delegate's throw pending.
fn op_sc_encode(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                mut rv: v8::ReturnValue<v8::Value>) {
    if let Some(bytes) = serialize_storage_value(scope, args.get(0)) {
        rv.set(bytes_value(scope, bytes));
    }
}

/// `__sc_decode(bytes)` -> value: inverse of `__sc_encode`.
fn op_sc_decode(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                mut rv: v8::ReturnValue<v8::Value>) {
    let Some(bytes) = view_bytes(args.get(0)) else {
        let message =
            v8::String::new(scope, "__sc_decode expects bytes").unwrap();
        let exception = v8::Exception::type_error(scope, message);
        scope.throw_exception(exception);
        return;
    };
    match deserialize_storage_value(scope, storage::StoredValue::V8(bytes)) {
        Some(value) => rv.set(value),
        None => throw_storage_error(scope, "rpc", "corrupt clone payload"),
    }
}

fn storage_string_array(
    scope: &mut v8::PinScope,
    value: v8::Local<v8::Value>,
) -> std::result::Result<Vec<String>, &'static str> {
    let array = v8::Local::<v8::Array>::try_from(value).map_err(|_| "keys must be an array")?;
    let mut keys = Vec::with_capacity(array.length() as usize);
    for index in 0..array.length() {
        let value = array.get_index(scope, index).ok_or("missing key")?;
        keys.push(value.to_rust_string_lossy(scope));
    }
    Ok(keys)
}

/// The `bool` reports whether any entry was a stored-stub row, so the
/// caller wraps the whole map only then — plain maps cross unwrapped and
/// the JS side never walks them.
fn storage_entries_map<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    entries: Vec<(String, storage::StoredValue)>,
    sentinel: v8::Local<v8::Value>,
) -> Option<(v8::Local<'s, v8::Map>, bool)> {
    let map = v8::Map::new(scope);
    let mut any_tagged = false;
    for (key, value) in entries {
        let key = v8::String::new(scope, &key)?;
        let (value, tagged) = deserialize_stored(scope, value, sentinel)?;
        any_tagged |= tagged;
        map.set(scope, key.into(), value)?;
    }
    Some((map, any_tagged))
}

fn throw_storage_error(
    scope: &mut v8::PinScope,
    operation: &str,
    error: impl std::fmt::Display,
) {
    let message = v8::String::new(scope, &format!("storage.{operation}: {error}")).unwrap();
    let exception = v8::Exception::error(scope, message);
    scope.throw_exception(exception);
}
fn op_storage_delete_all(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments,
                         _rv: v8::ReturnValue<v8::Value>) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let delete_alarm = args.get(1).boolean_value(scope);
    touch(&cell);
    if let Err(error) = storage::delete_all_with_alarm(&cell, delete_alarm) {
        let message = v8::String::new(scope, &format!("deleteAll: {error}")).unwrap();
        let exception = v8::Exception::error(scope, message);
        scope.throw_exception(exception);
    }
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

// URLPattern host seam, split like Deno's: pattern parsing and match-input
// canonicalization run in Rust via the `urlpattern` crate; per-match regex
// execution stays in JS `RegExp` (prelude/url_pattern.js). JSON is the
// boundary — both ops run at construct/match-canonicalize time only.

/// `$$urlPatternParse(inputJson, baseURL?, ignoreCase)` -> json. Input is a
/// pattern string or an init object of string components. Returns
/// per-component `{ patternString, regexpString, groupNameList }` plus
/// `hasRegexpGroups`. Throws TypeError on an invalid pattern.
fn op_urlpattern_parse(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    use urlpattern::quirks;
    let input = args.get(0).to_rust_string_lossy(scope);
    let input: quirks::StringOrInit = serde_json::from_str(&input).unwrap();
    let base = args.get(1);
    let base = (!base.is_undefined())
        .then(|| base.to_rust_string_lossy(scope));
    let options = urlpattern::UrlPatternOptions {
        ignore_case: args.get(2).boolean_value(scope),
    };
    let pattern = quirks::process_construct_pattern_input(
        input, base.as_deref())
        .and_then(|init| quirks::parse_pattern(init, options));
    let p = match pattern {
        Ok(p) => p,
        Err(e) => {
            let msg = v8::String::new(scope, &e.to_string()).unwrap();
            let exc = v8::Exception::type_error(scope, msg);
            scope.throw_exception(exc);
            return;
        }
    };
    let component = |c: &quirks::UrlPatternComponent| {
        serde_json::json!({
            "patternString": c.pattern_string,
            "regexpString": c.regexp_string,
            "groupNameList": c.group_name_list,
        })
    };
    let out = serde_json::json!({
        "protocol": component(&p.protocol),
        "username": component(&p.username),
        "password": component(&p.password),
        "hostname": component(&p.hostname),
        "port": component(&p.port),
        "pathname": component(&p.pathname),
        "search": component(&p.search),
        "hash": component(&p.hash),
        "hasRegexpGroups": p.has_regexp_groups,
    });
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}

/// `$$urlPatternMatchInput(inputJson, baseURL?)` -> json `[8 strings]` in
/// component order (protocol..hash), or `null` when the input does not parse
/// as a URL. Throws TypeError for an init combined with a baseURL argument.
fn op_urlpattern_match_input(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    use urlpattern::quirks;
    let input = args.get(0).to_rust_string_lossy(scope);
    let input: quirks::StringOrInit = serde_json::from_str(&input).unwrap();
    let base = args.get(1);
    let base = (!base.is_undefined())
        .then(|| base.to_rust_string_lossy(scope));
    let null = v8::null(scope).into();
    let m = match quirks::process_match_input(input, base.as_deref()) {
        Ok(Some((input_, _inputs))) => match quirks::parse_match_input(input_)
        {
            Some(m) => m,
            None => return rv.set(null),
        },
        Ok(None) => return rv.set(null),
        Err(e) => {
            let msg = v8::String::new(scope, &e.to_string()).unwrap();
            let exc = v8::Exception::type_error(scope, msg);
            scope.throw_exception(exc);
            return;
        }
    };
    let out = serde_json::json!([
        m.protocol, m.username, m.password, m.hostname,
        m.port, m.pathname, m.search, m.hash,
    ]);
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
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

// node:util introspection seam: V8-level queries that JS cannot perform,
// mirroring Workerd's C++ `node-internal:util` builtin. Only the lazy
// node:async_hooks prelude calls these. The value is V8's
// continuation-preserved embedder data — the primitive Workerd's
// AsyncContextFrame rides — which V8 itself captures and restores
// around every promise reaction. No promise hooks are installed, and an
// isolate that never touches AsyncLocalStorage never sets the value, so
// a bundle that does not import async_hooks pays nothing per promise.

fn op_als_get(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(scope.get_continuation_preserved_embedder_data());
}

fn op_als_set(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    scope.set_continuation_preserved_embedder_data(args.get(0));
}

// node:util prelude calls these; registration is the sole per-isolate cost.

/// Type-check bitmask. Bit order must match `T` in prelude/node_util.js.
fn op_util_type_flags(
    _scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let v = args.get(0);
    let checks: [bool; 27] = [
        v.is_external(),
        v.is_date(),
        v.is_arguments_object(),
        v.is_big_int_object(),
        v.is_boolean_object(),
        v.is_number_object(),
        v.is_string_object(),
        v.is_symbol_object(),
        v.is_native_error(),
        v.is_reg_exp(),
        v.is_async_function(),
        v.is_generator_function(),
        v.is_generator_object(),
        v.is_promise(),
        v.is_map(),
        v.is_set(),
        v.is_map_iterator(),
        v.is_set_iterator(),
        v.is_weak_map(),
        v.is_weak_set(),
        v.is_array_buffer(),
        v.is_data_view(),
        v.is_shared_array_buffer(),
        v.is_proxy(),
        v.is_module_namespace_object(),
        v.is_typed_array(),
        v.is_array_buffer_view(),
    ];
    let mut flags: u32 = 0;
    for (i, hit) in checks.iter().enumerate() {
        if *hit { flags |= 1 << i; }
    }
    rv.set_uint32(flags);
}

fn op_util_constructor_name(
    _scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Ok(obj) = v8::Local::<v8::Object>::try_from(args.get(0)) else {
        return; // undefined
    };
    rv.set(obj.get_constructor_name().into());
}

/// `[target, handler]` for a proxy, undefined otherwise.
fn op_util_proxy_details(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Ok(proxy) = v8::Local::<v8::Proxy>::try_from(args.get(0)) else {
        return;
    };
    let target = proxy.get_target(scope);
    let handler = proxy.get_handler(scope);
    rv.set(v8::Array::new_with_elements(scope, &[target, handler]).into());
}

/// `[state]` for a pending promise, `[state, result]` otherwise,
/// undefined for a non-promise. States: 0 pending, 1 fulfilled, 2 rejected.
fn op_util_promise_details(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Ok(promise) = v8::Local::<v8::Promise>::try_from(args.get(0)) else {
        return;
    };
    let state = match promise.state() {
        v8::PromiseState::Pending => 0,
        v8::PromiseState::Fulfilled => 1,
        v8::PromiseState::Rejected => 2,
    };
    let pending = state == 0;
    let state: v8::Local<v8::Value> = v8::Integer::new(scope, state).into();
    let elements = if pending {
        vec![state]
    } else {
        vec![state, promise.result(scope)]
    };
    rv.set(v8::Array::new_with_elements(scope, &elements).into());
}

/// `[entries, isKeyValue]` for collections and their iterators (V8's
/// PreviewEntries), undefined when V8 has no preview.
fn op_util_preview_entries(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Ok(obj) = v8::Local::<v8::Object>::try_from(args.get(0)) else {
        return;
    };
    let (entries, is_key_value) = obj.preview_entries(scope);
    let Some(entries) = entries else { return };
    let flag: v8::Local<v8::Value> =
        v8::Boolean::new(scope, is_key_value).into();
    rv.set(
        v8::Array::new_with_elements(scope, &[entries.into(), flag]).into(),
    );
}

fn op_alarm_set(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let at = args.get(1).number_value(scope).unwrap_or(0.0) as i64;
    if let Err(error) = storage::set_alarm(&s, at) {
        throw_storage_error(scope, "setAlarm", error);
    }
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
    if let Err(error) = storage::delete_alarm(&s) {
        throw_storage_error(scope, "deleteAlarm", error);
    }
}

fn op_btoa(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    use base64::Engine;
    let input = args.get(0).to_rust_string_lossy(scope);
    let bytes: Vec<u8> = input.chars().map(|c| c as u8).collect();
    let s = base64::engine::general_purpose::STANDARD.encode(bytes);
    rv.set(v8::String::new(scope, &s).unwrap().into());
}

// ---- WHATWG legacy text decoders (encoding_rs) ----
//
// TextDecoder's utf-8/utf-16 hot path stays pure JS in
// prelude/text_encoding.js; these ops back every other WHATWG label
// (windows-1252, Big5, GBK/GB18030, ISO-2022-JP, x-user-defined, …).
// Streaming decoders live in a thread-local table keyed by id; JS frees
// one on the final decode (last=true), on a fatal error (encoding_rs
// poisons an errored decoder), or via FinalizationRegistry when a
// mid-stream decoder is abandoned. Ids are never reused, so a late
// finalizer free of an already-closed id is a no-op.

thread_local! {
    static TEXT_DECODERS: std::cell::RefCell<
        std::collections::HashMap<u64, encoding_rs::Decoder>> =
            Default::default();
    static TEXT_DECODER_NEXT: std::cell::Cell<u64> =
        const { std::cell::Cell::new(1) };
}

/// `$$textDecoderLabel(label)` -> canonical lowercase name, or undefined
/// for unknown labels and the replacement encoding (RangeError in JS).
fn op_text_decoder_label(scope: &mut v8::PinScope,
                         args: v8::FunctionCallbackArguments,
                         mut rv: v8::ReturnValue<v8::Value>) {
    let label = args.get(0).to_rust_string_lossy(scope);
    if let Some(enc) =
        encoding_rs::Encoding::for_label_no_replacement(label.as_bytes())
    {
        let name = enc.name().to_ascii_lowercase();
        rv.set(v8::String::new(scope, &name).unwrap().into());
    }
}

/// `$$textDecoderNew(name, ignoreBOM)` -> id.
fn op_text_decoder_new(scope: &mut v8::PinScope,
                       args: v8::FunctionCallbackArguments,
                       mut rv: v8::ReturnValue<v8::Value>) {
    let name = args.get(0).to_rust_string_lossy(scope);
    let ignore_bom = args.get(1).boolean_value(scope);
    let enc = encoding_rs::Encoding::for_label(name.as_bytes())
        .expect("JS resolved the label");
    let dec = if ignore_bom {
        enc.new_decoder_without_bom_handling()
    } else {
        enc.new_decoder_with_bom_removal()
    };
    let id = TEXT_DECODER_NEXT.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    TEXT_DECODERS.with(|table| table.borrow_mut().insert(id, dec));
    rv.set(v8::Number::new(scope, id as f64).into());
}

/// `$$textDecoderDecode(id, view, fatal, last)` -> string. Frees the
/// decoder when `last` is true or on a fatal malformed sequence
/// (TypeError).
fn op_text_decoder_decode(scope: &mut v8::PinScope,
                          args: v8::FunctionCallbackArguments,
                          mut rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).integer_value(scope).unwrap_or(0) as u64;
    let bytes = view_bytes(args.get(1)).unwrap_or_default();
    let fatal = args.get(2).boolean_value(scope);
    let last = args.get(3).boolean_value(scope);
    // Per spec an empty streaming chunk is a no-op, but encoding_rs
    // 0.8 flushes a pending multibyte lead when fed an empty non-last
    // slice (e.g. Shift_JIS 0x82, "", 0xA0 would yield U+FFFD instead
    // of あ). Skip the decoder entirely.
    if bytes.is_empty() && !last {
        rv.set(v8::String::empty(scope).into());
        return;
    }
    let mut dec = TEXT_DECODERS
        .with(|table| table.borrow_mut().remove(&id))
        .expect("JS holds the only live id");
    let mut out = String::new();
    let ok = if fatal {
        let cap = dec
            .max_utf8_buffer_length_without_replacement(bytes.len())
            .unwrap();
        out.reserve(cap);
        matches!(
            dec.decode_to_string_without_replacement(&bytes, &mut out, last),
            (encoding_rs::DecoderResult::InputEmpty, _),
        )
    } else {
        let cap = dec.max_utf8_buffer_length(bytes.len()).unwrap();
        out.reserve(cap);
        let _ = dec.decode_to_string(&bytes, &mut out, last);
        true
    };
    if !ok {
        let msg =
            v8::String::new(scope, "The encoded data was not valid.").unwrap();
        let exc = v8::Exception::type_error(scope, msg);
        scope.throw_exception(exc);
        return;
    }
    if !last {
        TEXT_DECODERS.with(|table| table.borrow_mut().insert(id, dec));
    }
    rv.set(v8::String::new(scope, &out).unwrap().into());
}

/// `$$textDecoderFree(id)` — FinalizationRegistry cleanup for a decoder
/// abandoned mid-stream.
fn op_text_decoder_free(scope: &mut v8::PinScope,
                        args: v8::FunctionCallbackArguments,
                        _rv: v8::ReturnValue<v8::Value>) {
    let id = args.get(0).integer_value(scope).unwrap_or(0) as u64;
    TEXT_DECODERS.with(|table| table.borrow_mut().remove(&id));
}

// ---- the JS harness: Web API + the DO object model ----

/// The WPT-conformant Web APIs lifted from deno3 (ry's own runtime): TextEncoder,
/// URL/URLSearchParams, atob/btoa, Headers. Run once per isolate before the
/// Cells/Cloudflare-specific harness.
fn install_prelude(scope: &mut v8::PinScope) -> Result<()> {
    const PRELUDE: &[(&str, &str)] = &[
        ("text_encoding.js", include_str!("../prelude/text_encoding.js")),
        ("url_search_params.js", include_str!("../prelude/url_search_params.js")),
        ("url.js", include_str!("../prelude/url.js")),
        ("atob_btoa.js", include_str!("../prelude/atob_btoa.js")),
        ("headers.js", include_str!("../prelude/headers.js")),
        ("streams.js", include_str!("../prelude/streams.js")),
        ("writable_stream.js", include_str!("../prelude/writable_stream.js")),
        (
            "text_encoding_streams.js",
            include_str!("../prelude/text_encoding_streams.js"),
        ),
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
      function __bodyBytes(body) {
        if (body == null) return new Uint8Array();
        if (body && body.__celldBodyBytes instanceof Uint8Array)
          return body.__celldBodyBytes.slice();
        if (body instanceof ArrayBuffer) return new Uint8Array(body.slice(0));
        if (ArrayBuffer.isView(body))
          return new Uint8Array(body.buffer, body.byteOffset, body.byteLength).slice();
        return new TextEncoder().encode(String(body));
      }
      function __chunkBytes(chunk) {
        if (chunk instanceof ArrayBuffer) return new Uint8Array(chunk);
        if (ArrayBuffer.isView(chunk))
          return new Uint8Array(
            chunk.buffer, chunk.byteOffset, chunk.byteLength);
        throw new TypeError(
          "Iterable bodies must produce ArrayBuffer or " +
          "ArrayBufferView chunks");
      }
      // Workerd's "gen" bodies: async iterables become a body stream;
      // sync iterables of buffers/views concatenate eagerly. Called only
      // for object bodies that are not streams or Blobs — an object with
      // a custom toString/@@toPrimitive stringifies instead, unless it is
      // an array or async-iterable (Workerd's precedence). Returns null
      // for the string-coercion path.
      function __iterableBody(body) {
        if (body instanceof ArrayBuffer || ArrayBuffer.isView(body))
          return null;
        const asyncIter = body[Symbol.asyncIterator];
        if (typeof asyncIter === "function") {
          const iterator = asyncIter.call(body);
          return new ReadableStream({
            async pull(controller) {
              const result = await iterator.next();
              if (result.done) { controller.close(); return; }
              controller.enqueue(__chunkBytes(result.value));
            },
            cancel(reason) {
              if (typeof iterator.return === "function")
                iterator.return(reason);
            },
          }, { highWaterMark: 0 });
        }
        if (!Array.isArray(body) &&
            (body.toString !== Object.prototype.toString ||
             body[Symbol.toPrimitive] !== undefined))
          return null;
        if (typeof body[Symbol.iterator] !== "function") return null;
        const chunks = [];
        let length = 0;
        for (const chunk of body) {
          if (!(chunk instanceof ArrayBuffer) && !ArrayBuffer.isView(chunk))
            return null;
          const view = __chunkBytes(chunk);
          chunks.push(view);
          length += view.byteLength;
        }
        const bytes = new Uint8Array(length);
        let offset = 0;
        for (const view of chunks) {
          bytes.set(view, offset);
          offset += view.byteLength;
        }
        return bytes;
      }
      // Drain a Request/Response body stream, caching the result on the
      // instance so later consumers see the materialized bytes.
      async function __drainBody(target) {
        const chunks = [];
        let length = 0;
        const reader = target.body.getReader();
        for (;;) {
          const result = await reader.read();
          if (result.done) break;
          chunks.push(result.value);
          length += result.value.byteLength;
        }
        const bytes = new Uint8Array(length);
        let offset = 0;
        for (const chunk of chunks) {
          bytes.set(chunk, offset);
          offset += chunk.byteLength;
        }
        target._bodyBytes = bytes;
        target._body = new TextDecoder().decode(bytes);
        return bytes;
      }
      class CelldBodyStream extends ReadableStream {
        constructor(body) {
          const bytes = __bodyBytes(body);
          const st = { bytes, off: 0 };
          super({
            pull(controller) {
              if (st.off >= st.bytes.byteLength) {
                controller.close();
                return;
              }
              const end = Math.min(st.off + 64 * 1024, st.bytes.byteLength);
              controller.enqueue(st.bytes.subarray(st.off, end));
              st.off = end;
            },
          }, { highWaterMark: 0 });
          this._st = st;
          this.__celldBodyBytes = bytes;
          // Known length, so re-using this stream as a subrequest body
          // still advertises Content-Length.
          this._expectedLength = bytes.byteLength;
        }
        get __celldBodyText() { return new TextDecoder().decode(this.__celldBodyBytes); }
        // Workerd body streams are internal streams, so BYOB readers
        // work on them. Naming ReadableStreamBYOBReader compiles the
        // lazy byte-stream prelude; a worker that never asks for byob
        // mode never pays for it.
        getReader(options) {
          if (options !== undefined && options !== null &&
              options.mode !== undefined) {
            if (String(options.mode) !== "byob")
              throw new TypeError(`Invalid reader mode '${options.mode}'`);
            if (this._ictl === undefined)
              this._ictl = ReadableStreamBYOBReader._buffered(this._st);
            return new ReadableStreamBYOBReader(this);
          }
          return super.getReader(options);
        }
        // Cancelling a body stream poisons later consumption: text()
        // and friends reject, as they would over a real socket.
        _cancel(reason) {
          this._cancelled = true;
          return super._cancel(reason);
        }
      }
      class CelldHttpBodyStream extends ReadableStream {
        constructor(streamId) {
          const id = Number(streamId);
          super({
            async pull(controller) {
              const chunk = JSON.parse(await __http_stream_read(id));
              if (chunk.done) controller.close();
              else controller.enqueue(Uint8Array.from(chunk.bytes || []));
            },
            cancel() { __http_stream_cancel(id); },
          }, { highWaterMark: 0 });
          this.__celldStreamId = id;
        }
        tee() {
          if (this.locked) throw new TypeError("ReadableStream is locked");
          this._locked = true;
          this._disturbed = true;
          const [left, right] = JSON.parse(
            __http_stream_tee(this.__celldStreamId),
          );
          return [
            new CelldHttpBodyStream(left),
            new CelldHttpBodyStream(right),
          ];
        }
      }
      globalThis.Response = class Response {
        constructor(body, init = {}) {
          // Streaming/iterable detection runs only for object bodies, so
          // the common string path skips every instanceof below.
          let stream = null;
          let blob = null;
          if (body !== null && typeof body === "object") {
            if (body instanceof ReadableStream) stream = body;
            else if (globalThis.Blob && body instanceof Blob) blob = body;
            else {
              const iterable = __iterableBody(body);
              if (iterable instanceof ReadableStream) stream = iterable;
              else if (iterable !== null) body = iterable;
            }
          }
          this._bodyBytes = stream !== null
            ? null
            : blob ? blob._bytes.slice() : __bodyBytes(body);
          this._body = stream !== null
            ? null
            : new TextDecoder().decode(this._bodyBytes);
          // Hono rebuilds a response after middleware with
          // `new Response(response.body, response)`; the held stream (or a
          // fresh CelldBodyStream) preserves the payload across that
          // standard clone shape.
          this.body = body == null
            ? null
            : stream !== null
              ? stream
              : new CelldBodyStream(this._bodyBytes);
          this.status = init.status === undefined ? 200 : Number(init.status);
          this.statusText = init.statusText === undefined ? "" : String(init.statusText);
          this.headers = new Headers(init.headers);
          if (blob && blob.type && !this.headers.has("content-type"))
            this.headers.set("content-type", blob.type);
          this.webSocket = init.webSocket;
          this._wsTarget = init.__wsTarget || init._wsTarget || null;
          this.ok = this.status >= 200 && this.status <= 299;
          this.redirected = false;
          this.type = "default";
          this.url = "";
          this.bodyUsed = false;
          if (init.cf !== undefined) this.cf = init.cf;
        }
        static json(data, init = {}) {
          const headers = new Headers(init.headers || {});
          if (!headers.has("content-type"))
            headers.set("content-type", "application/json");
          return new Response(JSON.stringify(data), { ...init, headers });
        }
        async _consume() {
          if (this._bodyBytes !== null) {
            if (this.body !== null && this.body._cancelled)
              throw new TypeError(
                "Body has already been used. It can only be used once. " +
                "Use tee() first if you need to read it multiple times.");
            return this._bodyBytes;
          }
          return __drainBody(this);
        }
        async text() {
          this.bodyUsed = true;
          return new TextDecoder().decode(await this._consume());
        }
        async json() { return JSON.parse(await this.text()); }
        async formData() {
          return __parseFormData(
            await this.text(), this.headers.get('content-type'));
        }
        async arrayBuffer() {
          this.bodyUsed = true;
          return (await this._consume()).slice().buffer;
        }
        async blob() {
          return new Blob([await this.arrayBuffer()],
            { type: this.headers.get("content-type") || "" });
        }
        clone() {
          if (this.bodyUsed) throw new TypeError("Body has already been consumed");
          if (this._bodyBytes === null)
            throw new TypeError("Cannot clone a streaming response before consumption");
          return new Response(this._bodyBytes, {
            status: this.status, statusText: this.statusText, headers: this.headers,
            webSocket: this.webSocket, __wsTarget: this._wsTarget, cf: this.cf,
          });
        }
      };
      // Hoisted: this would otherwise allocate an array and scan it on
      // every Request construction, which is the HTTP hot path.
      const __HTTP_METHODS = new Set(
        ["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"]);
      globalThis.Request = class Request {
        constructor(input, init = {}) {
          const prior = input instanceof Request ? input : null;
          const suppliedSignal = init.signal !== undefined;
          // The cache option needs the cache_option_enabled compat flag,
          // which Cells does not implement (Workerd's cache-disabled path).
          if (init.cache !== undefined)
            throw new Error("The 'cache' field on 'RequestInitializerDict' " +
              "is not implemented.");
          this.url = prior ? prior.url : String(input);
          {
            // Workers upper-cases every method (the
            // upper_case_all_http_methods flag) but rejects anything outside
            // the known set, reporting the original casing.
            const raw = String(init.method === undefined
              ? (prior ? prior.method : "GET") : init.method);
            const upper = raw.toUpperCase();
            if (!__HTTP_METHODS.has(upper))
              throw new TypeError(`Invalid HTTP method string: ${raw}`);
            this.method = upper;
          }
          const hasBody =
            Object.prototype.hasOwnProperty.call(init, "body");
          let body = hasBody ? init.body : null;
          let stream = null;
          let blob = null;
          if (hasBody && body !== null && typeof body === "object") {
            if (body instanceof ReadableStream) stream = body;
            else if (globalThis.Blob && body instanceof Blob) blob = body;
            else {
              const iterable = __iterableBody(body);
              if (iterable instanceof ReadableStream) stream = iterable;
              else if (iterable !== null) body = iterable;
            }
          }
          if (!hasBody && prior && prior._bodyBytes === null) {
            // Adopt the prior request's stream; per spec the prior body
            // is disturbed by the new request.
            stream = prior.body;
            prior.bodyUsed = true;
          }
          this._bodyBytes = stream !== null
            ? null
            : hasBody
              ? (blob ? blob._bytes.slice() : __bodyBytes(body))
              : (prior ? prior._bodyBytes.slice() : new Uint8Array());
          this._body = this._bodyBytes === null
            ? null
            : new TextDecoder().decode(this._bodyBytes);
          this.headers = new Headers(init.headers === undefined && prior ? prior.headers : init.headers);
          if (blob && blob.type && !this.headers.has("content-type"))
            this.headers.set("content-type", blob.type);
          this.bodyUsed = false;
          this.body = stream !== null
            ? stream
            : ["GET", "HEAD"].includes(this.method)
              ? null : new CelldBodyStream(this._bodyBytes);
          this.redirect = init.redirect || (prior ? prior.redirect : "follow");
          const cf = init.cf === undefined
            ? (prior ? prior.cf : undefined) : init.cf;
          if (cf !== undefined) this.cf = cf;
          this.signal = suppliedSignal
            ? init.signal
            : (prior ? prior.signal : new AbortController().signal);
          this._signalForSubrequests = init.__celldIncomingSignal
            ? null
            : suppliedSignal
              ? this.signal
              : (prior ? prior._signalForSubrequests : null);
        }
        async _consume() {
          if (this._bodyBytes !== null) return this._bodyBytes;
          return __drainBody(this);
        }
        async text() {
          this.bodyUsed = true;
          if (this._body !== null) return this._body;
          await this._consume();
          return this._body;
        }
        async json() { return JSON.parse(await this.text()); }
        async formData() {
          return __parseFormData(
            await this.text(), this.headers.get('content-type'));
        }
        async arrayBuffer() {
          this.bodyUsed = true;
          return (await this._consume()).slice().buffer;
        }
        async blob() {
          return new Blob([await this.arrayBuffer()],
            { type: this.headers.get("content-type") || "" });
        }
        clone() {
          if (this.bodyUsed) throw new TypeError("Body has already been consumed");
          if (this._bodyBytes === null) {
            // Streaming body: tee, keep one branch, clone the other.
            const [left, right] = this.body.tee();
            this.body = left;
            return new Request(this, { body: right });
          }
          return new Request(this);
        }
      };
      globalThis.__makeRequest = (
        url, method, body, headersJson = "[]", signal = undefined,
        incomingSignal = false,
      ) => new Request(url, {
        method, body, headers: JSON.parse(headersJson), signal,
        __celldIncomingSignal: incomingSignal,
      });
      const __fmt = (a) => a.map((x) => {
        if (typeof x === "string") return x;
        if (x instanceof Error) return x.stack || (x.name + ": " + x.message);
        try { return JSON.stringify(x); } catch { return String(x); }
      }).join(" ");
      globalThis.console = {
        log: (...a) => __log(__fmt(a)), info: (...a) => __log(__fmt(a)),
        error: (...a) => __log("ERROR " + __fmt(a)), warn: (...a) => __log("WARN " + __fmt(a)),
        debug() {}, trace() {}, group() {}, groupEnd() {}, table() {},
      };

      // async-op shims: outbound fetch + timers, driven by the host event loop.
      globalThis.fetch = async (input, init) => {
        const req = new Request(input, init);
        const bytes = ["GET", "HEAD"].includes(req.method)
          ? null : await req._consume();
        const body = bytes === null
          ? undefined : JSON.stringify(Array.from(bytes));
        const r = JSON.parse(await __op_fetch(
          req.method, req.url, body, JSON.stringify(Array.from(req.headers)), req.redirect,
        ));
        const response = new Response(
          new CelldHttpBodyStream(r.streamId),
          { status: r.status, headers: r.headers },
        );
        response.url = req.url;
        return response;
      };
      globalThis.__assetsBinding = {
        async fetch(input, init) {
          const req = input instanceof Request ? new Request(input, init) : new Request(input, init);
          const response = JSON.parse(__asset_get(req.url));
          return new Response(response.body, {
            status: response.status,
            headers: response.headers,
          });
        },
      };
      globalThis.__makeAssetsBinding = (script) => ({
        async fetch(input, init) {
          const req = input instanceof Request ? new Request(input, init) : new Request(input, init);
          const r = JSON.parse(await __asset_fetch(
            script,
            req.method,
            req.url,
            JSON.stringify(Array.from(req.headers)),
          ));
          const response = new Response(
            new CelldHttpBodyStream(r.streamId),
            { status: r.status, headers: r.headers },
          );
          response.url = req.url;
          return response;
        },
      });
      // R2 is deliberately not implemented. The binding exists so a worker
      // that declares r2_buckets still loads, but every method fails loudly
      // instead of pretending to be a bucket.
      globalThis.__makeR2Bucket = (name) => {
        const fail = (method) => () => {
          throw new Error(
            `R2 is not implemented in celld (binding ${name}, ` +
              `method ${method})`,
          );
        };
        const bucket = {};
        for (const method of ["head", "get", "put", "delete", "list",
          "createMultipartUpload", "resumeMultipartUpload"]) {
          bucket[method] = fail(method);
        }
        return bucket;
      };
      globalThis.__makeAiBinding = (url) => ({
        async run(model, input) {
          const response = await fetch(url, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ model, input }),
          });
          if (!response.ok) throw new Error(`AI binding returned ${response.status}`);
          return response.json();
        },
      });
      const __timers = new Map();
      globalThis.setTimeout = (cb, ms, ...a) => {
        const id = __timer_alloc();
        __timers.set(id, true);
        __op_timer(id, ms | 0).then(() => {
          if (!__timers.delete(id)) return;
          cb(...a);
        });
        return id;
      };
      globalThis.clearTimeout = (id) => {
        if (!__timers.delete(id)) return;
        __timer_cancel(id);
      };
      globalThis.setInterval = () => {
        throw new Error("setInterval is not implemented in celld");
      };
      globalThis.clearInterval = () => {};

      const __sqlCursorFinalizer = typeof FinalizationRegistry === "function"
        ? new FinalizationRegistry((cursorId) => __sql_cursor_close(cursorId))
        : null;

      // A `SqlStorageCursor` over one exec's result (Cloudflare DO SQL API).
      class SqlCursor {
        constructor(res) {
          if (res.error) throw new Error("SQL error: " + res.error);
          this._decode = (value) => value && typeof value === "object" &&
            Array.isArray(value.__celld_bytes)
            ? Uint8Array.from(value.__celld_bytes).buffer
            : value;
          this.columns = res.columns;
          this.rowsWritten = Number(res.rowsWritten || 0);
          this.reusedCachedQueryForTest = Boolean(res.reusedCachedQuery);
          this._deferredError = null;
          if (res.native) {
            this._native = true;
            this._cursorId = Number(res.cursorId || 0);
            this._prefetched = res.row === null
              ? null
              : res.row.map(this._decode);
            this.rowsRead = this._prefetched === null ? 0 : 1;
            this._finalizerToken = null;
            if (this._cursorId && __sqlCursorFinalizer) {
              this._finalizerToken = {};
              __sqlCursorFinalizer.register(
                this, this._cursorId, this._finalizerToken,
              );
            }
          } else {
            this._native = false;
            this._rows = res.rows.map((row) => row.map(this._decode));
            this._rowCount = this._rows.length;
            this._index = 0;
            this.rowsRead = Math.min(1, this._rowCount);
          }
        }
        _obj(r) { const o = {}; for (let i = 0; i < this.columns.length; i++) o[this.columns[i]] = r[i]; return o; }
        _finishNative() {
          if (this._finalizerToken && __sqlCursorFinalizer)
            __sqlCursorFinalizer.unregister(this._finalizerToken);
          this._finalizerToken = null;
          this._cursorId = 0;
        }
        _advanceNative() {
          if (!this._cursorId) {
            this._prefetched = null;
            return;
          }
          const result = JSON.parse(__sql_cursor_next(this._cursorId));
          if (result.error) {
            this._deferredError = new Error("SQL error: " + result.error);
            this._prefetched = null;
            this._finishNative();
            return;
          }
          this.rowsWritten = Number(result.rowsWritten || this.rowsWritten);
          if (result.row === null) {
            this._prefetched = null;
            this._finishNative();
          } else {
            this._prefetched = result.row.map(this._decode);
            this.rowsRead++;
          }
        }
        _nextRaw() {
          if (this._native) {
            if (this._deferredError) {
              const error = this._deferredError;
              this._deferredError = null;
              throw error;
            }
            if (this._prefetched === null) return { done: true };
            const value = this._prefetched;
            this._advanceNative();
            return { done: false, value };
          }
          if (this._index >= this._rowCount) return { done: true };
          const index = this._index++;
          const value = this._rows[index];
          // Release consumed rows even if the cursor itself remains reachable.
          this._rows[index] = null;
          this.rowsRead = Math.min(this._index + 1, this._rowCount);
          return { done: false, value };
        }
        toArray() {
          const rows = [];
          while (true) {
            const result = this.next();
            if (result.done) return rows;
            rows.push(result.value);
            if (__heap_limit_excessively_exceeded())
              throw new Error("result set is too large to fit in memory");
          }
        }
        one() {
          const first = this.next();
          if (first.done)
            throw new Error("Expected exactly one result from SQL query, but got no results");
          if (!this.next().done)
            throw new Error("Expected exactly one result from SQL query, but got multiple results");
          return first.value;
        }
        *raw() {
          while (true) {
            const result = this._nextRaw();
            if (result.done) return;
            yield result.value;
          }
        }
        get columnNames() { return this.columns; }
        next() {
          const result = this._nextRaw();
          return result.done ? result : { done: false, value: this._obj(result.value) };
        }
        [Symbol.iterator]() { return this; }
      }
      class SqlStorage {
        constructor(scope) { this._scope = scope; }
        prepare(query) {
          const storage = this;
          const source = String(query);
          return (...binds) => storage.exec(source, ...binds);
        }
        exec(query, ...binds) {
          const encode = (value) => {
            if (value instanceof ArrayBuffer)
              return { __celld_bytes: Array.from(new Uint8Array(value)) };
            if (ArrayBuffer.isView(value))
              return { __celld_bytes: Array.from(
                new Uint8Array(value.buffer, value.byteOffset, value.byteLength),
              ) };
            return value;
          };
          return new SqlCursor(JSON.parse(__sql_cursor_start(
            this._scope, query, JSON.stringify(binds.map(encode)),
          )));
        }
        ingest(input) {
          const result = JSON.parse(__sql_ingest(this._scope, String(input)));
          if (result.error) throw new Error("SQL error: " + result.error);
          return result;
        }
        get databaseSize() { return __sql_database_size(this._scope); }
        setMaxPageCountForTest(pages) {
          if (typeof __sql_set_max_page_count_for_test !== "function")
            throw new Error("setMaxPageCountForTest is only available in tests");
          __sql_set_max_page_count_for_test(this._scope, Number(pages));
        }
        setWriteFaultForTest(enabled) {
          if (typeof __sql_set_write_fault_for_test !== "function")
            throw new Error("setWriteFaultForTest is only available in tests");
          __sql_set_write_fault_for_test(!!enabled);
        }
        setCacheSizeForTest(pages) {
          if (typeof __sql_set_cache_size_for_test !== "function")
            throw new Error("setCacheSizeForTest is only available in tests");
          __sql_set_cache_size_for_test(this._scope, Number(pages));
        }
        setInterruptFaultForTest(enabled) {
          if (typeof __sql_set_interrupt_fault_for_test !== "function")
            throw new Error(
              "setInterruptFaultForTest is only available in tests");
          __sql_set_interrupt_fault_for_test(this._scope, !!enabled);
        }
        registerNomemFunctionForTest() {
          if (typeof __sql_register_nomem_function_for_test !== "function")
            throw new Error(
              "registerNomemFunctionForTest is only available in tests");
          __sql_register_nomem_function_for_test(this._scope);
        }
      }
      function __readStoredValue(scope, key, read) {
        try {
          return read();
        } catch (error) {
          const message = String(error && error.message || error);
          if (!message.toLowerCase().includes("deserialize cloned data"))
            throw error;
          const contextual = new Error(
            "actor storage deserialization failed; actorId = " +
            scope + "; key = " + key + "; " + message,
          );
          contextual.cause = error;
          throw contextual;
        }
      }
      class SyncKvListIterator {
        constructor(root, generation, cursor) {
          this._root = root;
          this._generation = generation;
          this._cursor = cursor;
        }
        [Symbol.iterator]() { return this; }
        next() {
          if (this._generation !== this._root._syncKvListGeneration) {
            throw new Error(
              "kv.list() iterator was invalidated because a new call to kv.list() was started. " +
              "Only one kv.list() iterator can exist at a time.",
            );
          }
          const value =
            __storage_sync_list_next(this._cursor, __storedSentinel);
          if (value === null) return { done: true, value: undefined };
          value[1] = __unwrapStored(value[1]);
          return { done: false, value };
        }
      }
      class SyncKvStorage {
        constructor(storage) {
          this._storage = storage;
          this._root = storage._transactionRoot;
        }
        get(key) {
          key = String(key);
          return __unwrapStored(__readStoredValue(
            this._storage._scope, key,
            () => __storage_get(this._storage._scope, key,
                                __storedSentinel),
          ));
        }
        put(key, value) {
          key = String(key);
          try {
            __storage_put(this._storage._scope, key, value);
          } catch (error) {
            __storage_put_serialized(this._storage._scope, key,
                                     __storedBytes(value, error));
          }
        }
        delete(key) {
          return __storage_delete(this._storage._scope, String(key));
        }
        list(options = {}) {
          const generation = ++this._root._syncKvListGeneration;
          const cursor = __storage_sync_list_start(
            this._storage._scope, JSON.stringify(options),
          );
          return new SyncKvListIterator(
            this._root, generation, cursor,
          );
        }
      }
      class DurableObjectStorage {
        constructor(
          scope,
          state = null,
          transactionRoot = null,
          transactionDepth = 0,
          transactionControl = null,
        ) {
          this._scope = scope;
          this._state = state;
          this.sql = new SqlStorage(scope);
          this._transactionRoot = transactionRoot || this;
          this._transactionDepth = transactionDepth;
          this._transactionControl = transactionControl;
          if (!transactionRoot) {
            this._transactionSerial = 0;
            this._transactionTail = Promise.resolve();
            this._syncKvListGeneration = 0;
          }
          this._kv = new SyncKvStorage(this);
        }
        get kv() { return this._kv; }
        _flushPendingPuts() {
          if (this._state && this._state._aborted) return false;
          __storage_flush_pending_puts(this._scope);
          return true;
        }
        async get(k) {
          await Promise.resolve();
          if (!this._flushPendingPuts()) return;
          const key = Array.isArray(k) ? JSON.stringify(k) : String(k);
          return __readStoredValue(this._scope, key, () => {
            if (Array.isArray(k))
              return __unwrapStoredMap(
                __storage_get_many(this._scope, k, __storedSentinel));
            return __unwrapStored(
              __storage_get(this._scope, k, __storedSentinel));
          });
        }
        async put(k, val) {
          if (typeof k === "string") {
            try {
              __storage_queue_put(this._scope, k, val);
            } catch (error) {
              __storage_queue_put_serialized(this._scope, k,
                                             __storedBytes(val, error));
            }
            await Promise.resolve();
            this._flushPendingPuts();
            return;
          }
          const source = k instanceof Map ? Array.from(k) : Object.entries(k);
          if (source.length === 0) return;
          const entries =
            source.map(([key, value]) => [String(key), value]);
          try {
            __storage_queue_put_many(this._scope, entries);
          } catch (error) {
            // A batch with a stub entry: encode every entry first (plain
            // entries keep their native clone bytes, stub entries take
            // the stored-stub envelope), then queue — so a genuinely
            // uncloneable entry still queues nothing, like the batch op,
            // which serializes fully before queueing.
            const encoded = entries.map(([key, value]) => {
              try {
                return [key, __sc_encode(value)];
              } catch (error_) {
                return [key, __storedBytes(value, error_)];
              }
            });
            for (const [key, bytes] of encoded)
              __storage_queue_put_serialized(this._scope, key, bytes);
          }
          await Promise.resolve();
          this._flushPendingPuts();
        }
        async delete(k) {
          await Promise.resolve();
          if (!this._flushPendingPuts()) return;
          if (Array.isArray(k)) {
            if (k.length === 0) return 0;
            return __storage_delete_many(this._scope, k);
          }
          return __storage_delete(this._scope, k);
        }
        async list(options = {}) {
          await Promise.resolve();
          if (!this._flushPendingPuts()) return new Map();
          return __unwrapStoredMap(__storage_list(
            this._scope, JSON.stringify(options), __storedSentinel));
        }
        async deleteAll() {
          await Promise.resolve();
          if (!this._flushPendingPuts()) return;
          __storage_delete_all(this._scope, __cell.deleteAllDeletesAlarm);
        }
        async sync() {
          await Promise.resolve();
          this._flushPendingPuts();
        }
        async setAlarm(t) {
          await Promise.resolve();
          if (!this._flushPendingPuts()) return;
          __alarm_set(this._scope, t instanceof Date ? t.getTime() : Number(t));
        }
        async getAlarm() {
          await Promise.resolve();
          if (!this._flushPendingPuts()) return null;
          const v = __alarm_get(this._scope);
          return v === null ? null : v;
        }
        async deleteAlarm() {
          await Promise.resolve();
          if (!this._flushPendingPuts()) return;
          __alarm_delete(this._scope);
        }
        _transactionStart() {
          const root = this._transactionRoot;
          const savepoint = "cells_tx_" + (++root._transactionSerial);
          __storage_transaction_control(
            this._scope, "start", this._transactionDepth > 0, savepoint,
          );
          return savepoint;
        }
        _transactionCommit(savepoint) {
          __storage_transaction_control(
            this._scope, "commit", this._transactionDepth > 0, savepoint,
          );
        }
        _transactionRollback(savepoint, explicit = false) {
          __storage_transaction_control(
            this._scope,
            explicit ? "rollback_explicit" : "rollback",
            this._transactionDepth > 0,
            savepoint,
          );
        }
        _transactionView(transactionControl) {
          return new DurableObjectStorage(
            this._scope,
            this._state,
            this._transactionRoot,
            this._transactionDepth + 1,
            transactionControl,
          );
        }
        rollback() {
          const control = this._transactionControl;
          if (!control)
            throw new TypeError("rollback() must be called on a transaction");
          if (!control.rolledBack) {
            control.rollback();
            control.rolledBack = true;
          }
        }
        transactionSync(f) {
          const savepoint = this._transactionStart();
          const control = {
            rolledBack: false,
            rollback: () => this._transactionRollback(savepoint, true),
          };
          try {
            const value = f(this._transactionView(control));
            if (!control.rolledBack) this._transactionCommit(savepoint);
            return value;
          } catch (error) {
            if (!control.rolledBack) {
              try { this._transactionRollback(savepoint); } catch {}
            }
            throw error;
          }
        }
        async _runTransaction(f) {
          const savepoint = this._transactionStart();
          const control = {
            rolledBack: false,
            rollback: () => this._transactionRollback(savepoint, true),
          };
          try {
            const value = await f(this._transactionView(control));
            if (!control.rolledBack) this._transactionCommit(savepoint);
            return value;
          } catch (error) {
            if (!control.rolledBack) {
              try { this._transactionRollback(savepoint); } catch {}
            }
            throw error;
          }
        }
        async transaction(f) {
          if (this._transactionDepth > 0) return this._runTransaction(f);
          const root = this._transactionRoot;
          const previous = root._transactionTail;
          let release;
          root._transactionTail = new Promise((resolve) => { release = resolve; });
          await previous;
          try {
            return await this._runTransaction(f);
          } finally {
            release();
          }
        }
      }
      class DurableObjectId {
        constructor(className, value, name = undefined) {
          Object.defineProperties(this, {
            _className: { value: className },
            _value: { value },
          });
          this.name = name;
          this.jurisdiction = undefined;
        }
        toString() { return this._value; }
        equals(other) {
          return other instanceof DurableObjectId && other._value === this._value;
        }
        _scope() { return this._className + ":" + this._value; }
      }
      globalThis.DurableObjectRoutingError = class DurableObjectRoutingError
        extends Error {
        constructor(detail = {}) {
          super("The Durable Object owner is currently unreachable");
          this.name = "DurableObjectRoutingError";
          this.code = "owner_unreachable";
          this.retryable = true;
          if (typeof detail.scope === "string") this.scope = detail.scope;
          if (typeof detail.owner === "string") this.owner = detail.owner;
        }
      };
      const __durableObjectRoutingError = (error) => {
        const marker = "__CELLS_DO_ROUTING_ERROR__:";
        const message = String(error && error.message || error);
        const offset = message.indexOf(marker);
        if (offset < 0) return null;
        try {
          return new DurableObjectRoutingError(
            JSON.parse(message.slice(offset + marker.length)),
          );
        } catch {
          return new DurableObjectRoutingError();
        }
      };
      class DurableObjectState {
        constructor(scope) {
          this._scope = scope;
          this._aborted = false;
          this.storage = new DurableObjectStorage(scope, this);
          this._gate = Promise.resolve();
          this._blockDepth = 0;
          const separator = scope.indexOf(":");
          const className = separator < 0 ? scope : scope.slice(0, separator);
          const value = separator < 0 ? scope : scope.slice(separator + 1);
          this.id = new DurableObjectId(
            className, value, __cell.idNames[scope],
          );
        }
        // Workerd's DurableObjectState.exports (actor-state.h): the same
        // loopback surface as ctx.exports on stateless entrypoints.
        get exports() { return __ctxExports(); }
        blockConcurrencyWhile(f) {
          if (typeof f !== "function")
            throw new TypeError("blockConcurrencyWhile() requires a function");
          if (this._blockDepth >= 64)
            throw new Error(
              "blockConcurrencyWhile() calls are nested too deeply.",
            );
          if (this._blockDepth > 0) return this._runConcurrencyBlock(f);
          const next = this._gate.then(() => this._runConcurrencyBlock(f));
          this._gate = next;
          return next;
        }
        _runConcurrencyBlock(f) {
          this._blockDepth++;
          let result;
          try {
            result = f();
          } catch (error) {
            this._blockDepth--;
            this._resetAfterConcurrencyFailure(error);
            throw error;
          }
          const timerId = __timer_alloc();
          let settled = false;
          const timeout = __op_timer(
            timerId,
            30_000,
          ).then(() => {
            if (!settled) {
              throw new Error(
                "A call to blockConcurrencyWhile() in a Durable Object waited for " +
                "too long. The call was canceled and the Durable Object was reset.",
              );
            }
          });
          return Promise.race([Promise.resolve(result), timeout]).then(
            (value) => {
              settled = true;
              __timer_cancel(timerId);
              this._blockDepth--;
              return value;
            },
            (error) => {
              settled = true;
              __timer_cancel(timerId);
              this._blockDepth--;
              this._resetAfterConcurrencyFailure(error);
              throw error;
            },
          );
        }
        _resetAfterConcurrencyFailure(error) {
          this._aborted = true;
          __storage_cancel_pending_puts(this._scope);
          const instance = __cell.instances[this._scope];
          if (instance && instance.__celldState === this)
            delete __cell.instances[this._scope];
          // Under a stub-mediated caller (this scope is not the current
          // event) the failure breaks the actor, as Workerd joins it
          // into the on-abort promise; a direct event keeps reset-only
          // semantics — its caller sees the rejection itself.
          if (__actorEventStack[__actorEventStack.length - 1] !==
              this._scope)
            __actorBreak(this._scope, error);
        }
        abort(reason) {
          this._aborted = true;
          __storage_cancel_pending_puts(this._scope);
          const instance = __cell.instances[this._scope];
          if (instance && instance.__celldState === this)
            delete __cell.instances[this._scope];
          const message = reason instanceof Error
            ? reason.message
            : String(reason);
          // Direct host-dispatched event on this actor: the uncatchable
          // terminate_execution path. Under a same-isolate stub caller,
          // termination would unwind the caller too, so break in JS.
          if (__actorEventStack[__actorEventStack.length - 1] ===
              this._scope) {
            __actor_abort(this._scope, message);
            return;
          }
          __actorBreak(this._scope,
            reason instanceof Error ? reason : new Error(message));
        }
        _ready() { return this._gate; }
        getWebSockets(tag) {
          return JSON.parse(__ws_list(this._scope, tag)).map((row) => __socketFromRow(row));
        }
        acceptWebSocket(ws, tags = []) {
          ws._target = { id: ws._id, scope: this._scope };
          if (ws._peer) ws._peer._target = ws._target;
          ws._hibernatable = true;
          if (ws._peer) ws._peer._hibernatable = true;
          ws._tags = Array.from(tags, String);
          __ws_accept(ws._id, this._scope, JSON.stringify(ws._tags));
          __sockets.set(ws._id, ws);
        }
        _socket(id) {
          return __sockets.get(Number(id)) ||
            this.getWebSockets().find((ws) => ws._id === id) ||
            __wsStub(id);
        }
        waitUntil(promise) {
          globalThis.__registerWaitUntil(promise);
        }
      }
      function _instance(scope) {
        let inst = __cell.instances[scope];
        if (!inst) {
          const className = scope.split(":")[0];
          const cls = __cell.classes[className];
          if (!cls) throw new Error("no DO class " + className);
          const state = new DurableObjectState(scope);
          inst = new cls(state, __cell.env);
          Object.defineProperty(inst, "__celldState", { value: state });
          // Workerd worker-rpc.c++ getTargetInfo(): RPC needs `extends
          // DurableObject` unless the js_rpc compat flag is on. Decided
          // once here; dispatch reads a boolean.
          state._rpcOk = __cell.compat.jsRpc ||
            __cell.doExports[className] === true;
          __cell.instances[scope] = inst;
        }
        return inst;
      }
      async function _readyInstance(scope) {
        const inst = _instance(scope);
        await inst.__celldState._ready();
        return inst;
      }
      const __actorEventStack = [];
      const __incomingRequestSignals = new Map();
      const __abortSignal = (signal, reason) => {
        if (signal.aborted) return;
        signal.aborted = true;
        signal.reason = reason;
        signal.dispatchEvent(new Event("abort"));
      };
      globalThis.__abortIncomingRequest = (requestId) => {
        const signal = __incomingRequestSignals.get(String(requestId));
        if (signal && !signal.aborted) {
          __abortSignal(signal, new Error("The client has disconnected"));
          return true;
        }
        return false;
      };
      globalThis.__registerIncomingRequest = (requestId, request) => {
        __incomingRequestSignals.set(String(requestId), request.signal);
      };
      globalThis.__finishIncomingRequest = (requestId) => {
        __incomingRequestSignals.delete(String(requestId));
      };
      globalThis.__endTerminatedActorEvent = (scope) => {
        for (let index = __actorEventStack.length - 1; index >= 0; index--) {
          if (__actorEventStack[index] === scope) {
            __actorEventStack.splice(index, 1);
            return;
          }
        }
      };
      // Race a pending dispatch against the caller's abort signal: on abort,
      // run `abandon` (which reaches the target's side) and reject with the
      // caller's reason. The dispatch keeps its settle handlers, so a late
      // settlement after abandonment cannot trip the unhandled-rejection
      // signal.
      const __raceCallerAbort = (dispatch, signal, abandon) =>
        new Promise((resolve, reject) => {
          let settled = false;
          const onAbort = () => {
            if (settled) return;
            settled = true;
            abandon();
            reject(signal.reason);
          };
          signal.addEventListener("abort", onAbort, { once: true });
          dispatch.then(
            (value) => {
              if (settled) return;
              settled = true;
              signal.removeEventListener("abort", onAbort);
              resolve(value);
            },
            (error) => {
              if (settled) return;
              settled = true;
              signal.removeEventListener("abort", onAbort);
              reject(error);
            },
          );
        });
      const __awaitCancellableDoCall = (operation, signal) => {
        if (signal.aborted) {
          __do_call_cancel(operation.__celldCancelId);
          return Promise.reject(signal.reason);
        }
        return __raceCallerAbort(operation, signal,
          () => __do_call_cancel(operation.__celldCancelId));
      };
      // Workerd semantics: a Response crossing a service binding is a fresh
      // fetch-shaped Response — immutable headers, default reason phrase,
      // the request URL, and a real body stream — never the callee's own
      // mutable object.
      const __STATUS_TEXT = {
        100: "Continue", 101: "Switching Protocols", 102: "Processing",
        103: "Early Hints", 200: "OK", 201: "Created", 202: "Accepted",
        203: "Non-Authoritative Information", 204: "No Content",
        205: "Reset Content", 206: "Partial Content", 207: "Multi-Status",
        208: "Already Reported", 226: "IM Used", 300: "Multiple Choices",
        301: "Moved Permanently", 302: "Found", 303: "See Other",
        304: "Not Modified", 305: "Use Proxy", 307: "Temporary Redirect",
        308: "Permanent Redirect", 400: "Bad Request", 401: "Unauthorized",
        402: "Payment Required", 403: "Forbidden", 404: "Not Found",
        405: "Method Not Allowed", 406: "Not Acceptable",
        407: "Proxy Authentication Required", 408: "Request Timeout",
        409: "Conflict", 410: "Gone", 411: "Length Required",
        412: "Precondition Failed", 413: "Payload Too Large",
        414: "URI Too Long", 415: "Unsupported Media Type",
        416: "Range Not Satisfiable", 417: "Expectation Failed",
        418: "I'm a teapot", 421: "Misdirected Request",
        422: "Unprocessable Entity", 423: "Locked", 424: "Failed Dependency",
        425: "Too Early", 426: "Upgrade Required",
        428: "Precondition Required", 429: "Too Many Requests",
        431: "Request Header Fields Too Large",
        451: "Unavailable For Legal Reasons", 500: "Internal Server Error",
        501: "Not Implemented", 502: "Bad Gateway",
        503: "Service Unavailable", 504: "Gateway Timeout",
        505: "HTTP Version Not Supported", 506: "Variant Also Negotiates",
        507: "Insufficient Storage", 508: "Loop Detected",
        510: "Not Extended", 511: "Network Authentication Required",
      };
      const __wrapServiceResponse = (res, url) => {
        const wrapped = new Response(
          // Buffered bodies re-stream (an empty buffer still yields a
          // stream, as over real HTTP); a streaming body passes through.
          res._bodyBytes !== null ? res._bodyBytes : res.body,
          {
            status: res.status,
            statusText:
              res.statusText || __STATUS_TEXT[res.status] || "",
            headers: res.headers,
            webSocket: res.webSocket,
            __wsTarget: res._wsTarget,
          },
        );
        // The constructor copies headers, so mark the copy.
        Object.defineProperty(wrapped.headers, "_immutable", { value: true });
        wrapped.url = url;
        // An upgraded pair whose both ends live in this isolate: link them
        // directly — the host connection seam only reaches external
        // clients. Frames the handler queued before linking flush first.
        const client = wrapped.webSocket;
        if (wrapped.status === 101 && client && client._peer) {
          const server = client._peer;
          client._loopback = server;
          server._loopback = client;
          for (const frame of server._pending.splice(0)) {
            if (frame[0] === "send")
              queueMicrotask(() => client._dispatchMessage(frame[1]));
            else
              queueMicrotask(
                () => client._dispatchClose(frame[1], frame[2], true));
          }
        }
        return wrapped;
      };
      // `[[services]]` binding: a Fetcher pointed at another Worker in this
      // process. No identity to resolve, so it goes straight to __svc_call.
      globalThis.__makeServiceBinding = (script, entrypoint = null) => {
        const target = {
        async fetch(input, init) {
          const req = new Request(input, init);
          const signal = req._signalForSubrequests;
          if (signal?.aborted) throw signal.reason;
          // A stream body advertises its length the way the HTTP layer
          // would: known length → Content-Length, unknown → chunked.
          if (req._bodyBytes === null &&
              !req.headers.has("content-length") &&
              !req.headers.has("transfer-encoding")) {
            const length = req.body._expectedLength;
            if (length === undefined)
              req.headers.set("transfer-encoding", "chunked");
            else req.headers.set("content-length", String(length));
          }
          // Fast path: the target is this same script, so its handler lives in
          // this isolate. Skip the op + pool-thread hop and call it directly,
          // inside its own event so the target's waitUntil does not attach to
          // the caller's. Cross-script targets still need their own isolate.
          if (script === __cell.script && entrypoint !== null) {
            // Mirror __dispatchTo: the target sees a fresh incoming signal,
            // aborted with "The client has disconnected" when the caller
            // abandons the call or cancels the response body; the caller's
            // own signal races the dispatch so an abandoned call rejects
            // immediately instead of pinning on a hung target.
            const requestController = new AbortController();
            const dispatch = __dispatchEntrypointFetch(
              entrypoint,
              new Request(req, {
                signal: requestController.signal,
                __celldIncomingSignal: true,
              }));
            const response = signal
              ? await __raceCallerAbort(dispatch, signal, () =>
                  requestController.abort(
                    new Error("The client has disconnected")))
              : await dispatch;
            __attachResponseRequestCancellation(
              response, requestController, true);
            return __wrapServiceResponse(response, req.url);
          }
          if (entrypoint !== null)
            throw new Error(
              "Cross-script service bindings with an entrypoint do not " +
              "support fetch() yet; only same-script targets do.");
          if (script === __cell.script && typeof __cell.selfFetch === "function") {
            if (__cell.svcDepth >= 8)
              throw new Error(
                "Service binding recursion limit exceeded (8)");
            __cell.svcDepth = (__cell.svcDepth || 0) + 1;
            const ctx = __beginEvent();
            try {
              return __wrapServiceResponse(
                await __ctxRun(undefined,
                  () => __cell.selfFetch(req, __cell.env, ctx)),
                req.url);
            } finally {
              __cell.svcDepth--;
              __endEvent();
            }
          }
          const headers = JSON.stringify(Array.from(req.headers));
          // Cross-isolate calls carry the body as a string; a stream
          // body is drained (and per spec disturbed) first.
          const body_ = req._bodyBytes === null
            ? await req.text() : req._body;
          const r = JSON.parse(await (signal
            ? __awaitCancellableDoCall(
              __svc_call_cancellable(
                script, req.url, req.method, body_, headers),
              signal)
            : __svc_call(
              script, req.url, req.method, body_, headers)));
          const body = r.streamId !== undefined
            ? new CelldHttpBodyStream(r.streamId)
            : r.body !== undefined
              ? r.body
              : Uint8Array.from(r.bodyBytes || []);
          return __wrapServiceResponse(
            new Response(body, { status: r.status, headers: r.headers }),
            req.url);
        },
        // Workerd's test-visible Fetcher.scheduled(): invoke the target's
        // scheduled handler and report the outcome.
        async scheduled(options = {}) {
          if (script !== __cell.script || entrypoint !== null ||
              typeof __cell.selfScheduled !== "function")
            throw new Error(
              "scheduled() is only implemented for same-script service " +
              "bindings whose target has a scheduled handler");
          let noRetry = false;
          const ctrl = {
            scheduledTime: options.scheduledTime === undefined
              ? Date.now() : Number(options.scheduledTime),
            cron: options.cron === undefined ? "" : String(options.cron),
            noRetry() { noRetry = true; },
          };
          const ctx = __beginEvent();
          try {
            await __cell.selfScheduled(ctrl, __cell.env, ctx);
            return { outcome: "ok", noRetry };
          } finally {
            __endEvent();
          }
        },
        };
        if (entrypoint === null) return target;
        // With `entrypoint = "Name"`, any property other than fetch is an
        // awaitable/callable pipeline node rooted at that class: awaiting
        // resolves the property remotely (a property-GET wire op), calling
        // invokes it, and deeper access extends the path, resolved on the
        // receiver side in one op. Same-script dispatch stays in this
        // isolate, so stub-able values may cross. A property path rooted
        // directly at the binding is context-free (ctx null): awaiting it
        // starts a fresh session, as in Workerd.
        const session =
          __entrypointSession(entrypoint, script === __cell.script, script);
        return new Proxy(target, {
          getPrototypeOf: () => __cf.ServiceStub.prototype,
          get: (base, prop) => {
          if (prop === "then") return undefined; // a stub is not a thenable
          if (Reflect.has(base, prop)) return Reflect.get(base, prop);
          if (typeof prop !== "string") return undefined;
          // Workerd's test hook: the named method as a callable handle,
          // resolved — and refused — on the receiver side.
          if (prop === "getRpcMethodForTestOnly")
            return (name) => __makeNode(session, [String(name)], null);
          return __makeNode(session, [prop], null);
        }});
      };
      // RPC marshalling: V8 structured clone (Workerd js-rpc semantics), so
      // undefined, Date, Map, Set, BigInt, typed arrays, and cycles survive.
      // A value V8 cannot clone throws DataCloneError, as in Workerd.
      //
      // The envelope's first byte tags the payload. 0xff (the clone version
      // header) = plain clone, decoded as-is — the common case pays one
      // byte-compare and nothing else. 0x01 = clone of a lifted tree in
      // which RpcTarget instances, functions, and Durable Object stubs were
      // replaced by stub markers; the lift runs only after a plain clone
      // already threw, so plain-data calls never walk. 0x02 = a lifted
      // tree carrying only by-value host types (Blob/File, Headers,
      // Request/Response) and no capabilities — decoded like 0x01, but a
      // reply so tagged does not root its callee context. 0x00 = clone of
      // [error, ownProps] — a callee exception crossing as a real Error.
      const __dataCloneError = (error) => new DOMException(
        String(error && error.message || error), "DataCloneError");
      const __tagged = (tag, sc) => {
        const out = new Uint8Array(sc.length + 1);
        out[0] = tag;
        out.set(sc, 1);
        return out;
      };
      // ---- request-context confinement -------------------------------
      // Workerd ties I/O objects to the IoContext of the event that made
      // them. Cells' equivalent: each dispatched event enters an
      // async-context frame (the same CPED the ALS rides, so it survives
      // awaits) carrying a context id. Stubs remember their owning
      // context and refuse to serialize elsewhere; pipeline nodes refuse
      // foreign awaits and calls — each with Workerd's exact error.
      let __nextCtxId = 1;
      const __ctxKey = Symbol("celld.ctx");
      const __ctxNow = () => {
        const frame = __als_get();
        return frame === undefined ? undefined : frame.get(__ctxKey);
      };
      // Run `fn` under context `id` (undefined = a fresh one). An async
      // fn started inside keeps the frame across its awaits. The prior
      // frame is cloned so user AsyncLocalStorage stores still flow into
      // same-isolate callees, as they did before contexts existed.
      const __ctxRun = (id, fn) => {
        const prior = __als_get();
        const frame = new Map(prior);
        frame.set(__ctxKey, id ?? __nextCtxId++);
        __als_set(frame);
        try {
          return fn();
        } finally {
          __als_set(prior);
        }
      };
      const __ctxError = (kind) => new Error(
        "Cannot perform I/O on behalf of a different request. I/O " +
        "objects (such as streams, request/response bodies, and others) " +
        "created in the context of one request handler cannot be " +
        "accessed from a different request's handler. This is a " +
        "limitation of Cloudflare Workers which allows us to improve " +
        "overall performance. (I/O type: " + kind + ")");
      // ---- abortable request contexts --------------------------------
      // Workerd's ctx.abort(reason) on an entrypoint aborts the request's
      // IoContext: the in-flight call rejects with the reason, and stubs
      // the context holds are disposed (their disposal callbacks fire).
      // State is allocated only when a context first holds a stub handle
      // or aborts, so plain-data dispatch pays nothing; call paths gate
      // every abort lookup on `__abortedCtxs.size` (one field read).
      // Aborted ids stay recorded: a stub rooted in a dead context must
      // keep rejecting with the reason.
      const __abortedCtxs = new Map();
      // An actor-flavored abort reason: in-flight ops reject with the
      // wrapped reason, later ops with Workerd's post-abort message
      // (upstream TODO(bug): should propagate the reason, but doesn't).
      class __ActorAbort { constructor(reason) { this.reason = reason; } }
      const __postAbortError = (aborted) => aborted instanceof __ActorAbort
        ? new Error("The execution context which hosts this callback " +
            "is no longer running.")
        : aborted;
      // ctx id -> Set of live stub handles (metas) the context holds.
      const __ctxStubs = new Map();
      // ctx id -> Set of reject callbacks for stub ops in flight against
      // that context. A hung callee never settles, so a context abort
      // must reject its pending callers directly.
      const __ctxPendingOps = new Map();
      const __opTrack = (ctx, reject) => {
        let set = __ctxPendingOps.get(ctx);
        if (set === undefined) __ctxPendingOps.set(ctx, set = new Set());
        set.add(reject);
        return () => {
          set.delete(reject);
          if (set.size === 0) __ctxPendingOps.delete(ctx);
        };
      };
      const __ctxRegister = (meta) => {
        if (meta.ctx === undefined) return;
        let set = __ctxStubs.get(meta.ctx);
        if (set === undefined) __ctxStubs.set(meta.ctx, set = new Set());
        set.add(meta);
      };
      const __ctxUnregister = (meta) => {
        const set = __ctxStubs.get(meta.ctx);
        if (set === undefined) return;
        set.delete(meta);
        if (set.size === 0) __ctxStubs.delete(meta.ctx);
      };
      // Tear down a context: dispose every handle it still holds, so a
      // dup() leaked into it reaches the sender's disposal callback.
      const __ctxEnd = (id) => {
        const set = __ctxStubs.get(id);
        if (set === undefined) return;
        __ctxStubs.delete(id);
        for (const meta of set) __disposeStub(meta);
      };
      const __ctxAbort = (id, reason) => {
        if (id === undefined || __abortedCtxs.has(id)) return;
        const stored = reason === undefined
          ? new Error("The execution context has been aborted.")
          : reason;
        __abortedCtxs.set(id, stored);
        __ctxEnd(id);
        const pending = __ctxPendingOps.get(id);
        if (pending === undefined) return;
        __ctxPendingOps.delete(id);
        const live =
          stored instanceof __ActorAbort ? stored.reason : stored;
        for (const reject of pending) reject(live);
      };
      // The entrypoint ctx.abort. Instances are cached across calls, so
      // the construction-time ctx cannot pin a request id (Workerd
      // constructs per request); the current frame's id at abort() time
      // is the request being served, which matches Workerd observably.
      const __ctxAbortCurrent =
        (reason) => __ctxAbort(__ctxNow(), reason);
      // ---- same-process RPC stubs ------------------------------------
      // A stub entry owns a local target; `refs` counts live handles
      // across dup()s. When the last handle is disposed the target's own
      // Symbol.dispose runs (async, matching Workerd's disposal callback).
      // Stubs cross same-isolate transports only (the DO owned fast path
      // and same-script entrypoint RPC); a marker revived elsewhere fails
      // loudly on use instead of aliasing an unrelated local entry.
      // `ctx` records the owning request context: the entry's for
      // running its target, the handle's for the serialize-elsewhere
      // check.
      const __stubEntries = new Map();
      const __stubMeta = new WeakMap();
      let __nextStubId = 1;
      const __stubIsolate = Math.random().toString(36).slice(2);
      const __newEntry = (target) => {
        // `scope` records the actor event that minted the entry (top of
        // the event stack at lift time), so an actor breakage can find
        // and abort the contexts hosting its exported stubs.
        const entry = {
          id: __nextStubId++, target, refs: 1, ctx: __ctxNow(),
          scope: __actorEventStack[__actorEventStack.length - 1],
        };
        __stubEntries.set(entry.id, entry);
        return entry;
      };
      // Actors broken in JS: scope -> reason. Workerd's DO ctx.abort
      // rejects in-flight and future calls; when the abort fires under a
      // same-isolate stub caller, terminate_execution would unwind that
      // caller too (the routed dispatch re-enters the isolate), so the
      // breakage is recorded here instead: contexts hosting the actor's
      // exported stubs abort (in-flight ops reject with the reason,
      // later ops with the post-abort message) and RPC dispatch to the
      // scope rejects with the reason. Direct host-dispatched DO events
      // keep the uncatchable terminate_execution path.
      const __brokenActors = new Map();
      const __actorBreak = (scope, reason) => {
        if (__brokenActors.has(scope)) return;
        __brokenActors.set(scope, reason);
        for (const entry of __stubEntries.values())
          if (entry.scope === scope)
            __ctxAbort(entry.ctx, new __ActorAbort(reason));
      };
      const __disposeStub = (meta) => {
        if (meta.disposed) return;
        meta.disposed = true;
        __ctxUnregister(meta);
        const entry = meta.entry;
        if (--entry.refs > 0) return;
        __stubEntries.delete(entry.id);
        const disposer = entry.target?.[Symbol.dispose];
        if (typeof disposer === "function")
          Promise.resolve().then(() => disposer.call(entry.target));
      };
      const __stubDisposedError = () =>
        new Error("RPC stub used after being disposed.");
      // Shared brand value for RpcTarget instances; see the RpcTarget
      // constructor.
      const __rpcNoClone = () => {};
      // Workerd method-visibility rules by target kind: an RpcTarget
      // exposes inherited methods/accessors (never own instance state,
      // never Object.prototype); a plain object or function exposes own
      // properties only. Property reads go through normal [[Get]] so
      // Proxy handlers participate, as in Workerd.
      const __rpcNoSuchMethod = (prop) => new TypeError(
        'The RPC receiver does not implement the method "' + prop + '".');
      const __stubResolve = (target, prop) => {
        if (target instanceof __cf.RpcTarget) {
          if (Object.hasOwn(target, prop) || !(prop in target) ||
              prop in Object.prototype) throw __rpcNoSuchMethod(prop);
        } else if (!Object.hasOwn(target, prop)) {
          throw __rpcNoSuchMethod(prop);
        }
        const value = target[prop];
        // Bind plain methods to their receiver, but never touch `.bind` on
        // a stub or pipeline node — property access on those is remote.
        return typeof value === "function" && !__stubMeta.has(value) &&
            !(value instanceof __cf.RpcPromise) &&
            !(value instanceof __cf.RpcProperty)
          ? value.bind(target) : value;
      };
      // ---- streams over RPC ------------------------------------------
      // A live stream crosses as a handle in the caps table: the sender
      // locks the origin (reader/writer acquired at lift) behind a
      // bridge entry, and the receiver's endpoint is an ordinary
      // ReadableStream/WritableStream whose pulls and writes are stub
      // ops against the bridge — one bounded reverse call per chunk,
      // the clone being the one wire copy. Backpressure is the op in
      // flight: hwm 0 pulls only on demand, and the writable carries
      // one chunk per op. EOF, close, and errors cross as op results;
      // teardown (param disposal, context end, context abort) runs the
      // bridge disposer, which cancels or aborts an unfinished origin
      // with Workerd's generic disconnect errors — reasons do not
      // propagate, matching Workerd's own TODOs (and its verbatim
      // "endeded" typo).
      const __wsDisconnect = () => new Error(
        "WritableStream received over RPC was disconnected because " +
        "the remote execution context has endeded.");
      const __rsDisconnect = () => new Error(
        "ReadableStream received over RPC disconnected prematurely.");
      // Receiver wrapper stream -> its handle meta, for forwarding.
      const __rpcStreamMeta = new WeakMap();
      const __readableBridge = (reader) => {
        const bridge = {
          done: false,
          async read() {
            let result;
            try {
              result = await reader.read();
            } catch (error) {
              bridge.done = true;
              throw error;
            }
            if (result.done) bridge.done = true;
            return result;
          },
          cancel() {
            if (bridge.done) return;
            bridge.done = true;
            reader.cancel(__rsDisconnect()).catch(() => {});
          },
          [Symbol.dispose]() { bridge.cancel(); },
        };
        return bridge;
      };
      const __writableBridge = (writer) => {
        const bridge = {
          done: false,
          write: (chunk) => writer.write(chunk),
          close() {
            bridge.done = true;
            return writer.close();
          },
          abort() {
            bridge.done = true;
            return writer.abort(__wsDisconnect());
          },
          [Symbol.dispose]() {
            if (!bridge.done) bridge.abort().catch(() => {});
          },
        };
        return bridge;
      };
      const __liftStream = (v) => {
        const readable = v instanceof ReadableStream;
        const key = readable ? "__celld$rs" : "__celld$ws";
        const meta = __rpcStreamMeta.get(v);
        if (meta !== undefined && !meta.disposed && !v.locked) {
          // Re-serializing a received, untouched stream forwards the
          // original handle: the reference moves (like a stub) and
          // the local wrapper is dead — a round trip stays one hop.
          meta.disposed = true;
          __ctxUnregister(meta);
          return { [key]: meta.entry.id, t: __stubIsolate };
        }
        if (v.locked)
          throw new TypeError(readable
            ? "The ReadableStream has been locked to a reader."
            : "The WritableStream has been locked to a writer.");
        const bridge = readable
          ? __readableBridge(v.getReader())
          : __writableBridge(v.getWriter());
        return { [key]: __newEntry(bridge).id, t: __stubIsolate };
      };
      // Replace stub-able values with wire markers. Runs only after a
      // plain clone failed, so plain-data serialization never pays for
      // it. Passing an existing stub transfers its reference: the
      // sender's handle is disposed (dup() first to keep one) and the
      // receiver adopts it. Returns null when nothing was liftable.
      const __stubLift = (value) => {
        let lifted = false;
        // Capabilities (stubs, disposers) root the callee context;
        // by-value host types do not — they pick the 0x02 envelope.
        let caps = false;
        const seen = new Map();
        const ctx = __ctxNow();
        // A buffered body crosses as its bytes; a live-stream body
        // crosses as a stream handle (a capability, so the reply
        // roots its callee context and the pulls keep working).
        const liftBody = (v) => {
          if (v._bodyBytes !== null) return v._bodyBytes;
          caps = true;
          return __liftStream(v.body);
        };
        const lift = (v) => {
          if (v === null ||
              (typeof v !== "object" && typeof v !== "function")) return v;
          const cached = seen.get(v);
          if (cached !== undefined) return cached;
          const meta = __stubMeta.get(v);
          if (meta) {
            lifted = true;
            caps = true;
            if (meta.disposed) throw __stubDisposedError();
            // A stub belongs to the request that received it; another
            // request cannot serialize it (Workerd's IoContext rule).
            if (meta.ctx !== ctx) throw __ctxError("Client");
            meta.disposed = true; // the ref moves to the receiver
            __ctxUnregister(meta);
            const marker = { "__celld$stub": meta.entry.id,
                             t: __stubIsolate, c: meta.callable };
            seen.set(v, marker);
            return marker;
          }
          const svc = __svcMeta.get(v);
          if (svc !== undefined) {
            // A loopback service stub (ctx.exports): name + props cross
            // as plain data and revive as a fresh loopback stub. Props
            // are lifted too — they may nest further stubs (Workerd's
            // nested channel tokens).
            lifted = true;
            caps = true;
            const marker = { "__celld$svc": svc.name, t: __stubIsolate };
            seen.set(v, marker);
            if (svc.props !== undefined) marker.p = lift(svc.props);
            return marker;
          }
          // Workerd refuses to serialize its promise/property handles.
          if (v instanceof __cf.RpcPromise || v instanceof __cf.RpcProperty)
            throw new DOMException(
              'Could not serialize object of type "' +
              (v instanceof __cf.RpcPromise ? "RpcPromise" : "RpcProperty") +
              '". This type does not support serialization.',
              "DataCloneError");
          if (typeof v === "function" || v instanceof __cf.RpcTarget) {
            lifted = true;
            caps = true;
            const marker = { "__celld$stub": __newEntry(v).id,
                             t: __stubIsolate,
                             c: typeof v === "function" };
            seen.set(v, marker);
            return marker;
          }
          const doId = v.__celldDo;
          if (doId !== undefined) {
            lifted = true;
            caps = true;
            const marker = { "__celld$do": doId._className,
                             v: doId._value, n: v.name ?? null };
            seen.set(v, marker);
            return marker;
          }
          // HTTP host types cross by value, as in Workerd's RPC
          // serialization: entry lists for Headers, the buffered bytes
          // for bodies (the marker aliases the live buffer; the clone
          // is the one wire copy), and no signal — the receiver mints
          // a fresh one. A live stream body cannot cross yet.
          let marker;
          if (v instanceof Headers) {
            marker = { "__celld$hdr": [...v] };
          } else if (v instanceof Blob) {
            marker = { "__celld$blob": v._bytes, y: v.type };
            if (v instanceof File) {
              marker.n = v.name;
              marker.m = v.lastModified;
            }
          } else if (v instanceof Request) {
            marker = { "__celld$req": v.url, m: v.method,
                       h: [...v.headers], r: v.redirect, c: v.cf,
                       b: liftBody(v) };
          } else if (v instanceof Response) {
            marker = { "__celld$res": v.status,
                       t: v.statusText ||
                          __STATUS_TEXT[v.status] || "",
                       h: [...v.headers], c: v.cf,
                       b: v.body === null ? null : liftBody(v) };
          } else if (v instanceof ReadableStream ||
                     v instanceof WritableStream) {
            caps = true;
            marker = __liftStream(v);
          } else if (v instanceof AbortSignal) {
            // A live signal handle: the receiver mints a fresh signal
            // wired to this one (same isolate); foreign bytes revive
            // a snapshot of the aborted flag.
            caps = true;
            marker = { "__celld$sig": __newEntry(v).id,
                       t: __stubIsolate, a: v.aborted };
          }
          if (marker !== undefined) {
            lifted = true;
            seen.set(v, marker);
            return marker;
          }
          const proto = Object.getPrototypeOf(v);
          if (!Array.isArray(v) &&
              proto !== Object.prototype && proto !== null) {
            // A Proxy emulating neither a plain object nor an RpcTarget
            // is Workerd's canonical proxy serialization error.
            if (__util_proxy_details(v) !== undefined)
              throw new DOMException(
                "Proxy could not be serialized because it is not a " +
                "valid RPC receiver type. The Proxy must emulate either " +
                "a plain object or an RpcTarget, as indicated by the " +
                "Proxy's prototype chain.", "DataCloneError");
            return v; // host/other: leave to the clone
          }
          const out = Array.isArray(v) ? [] : {};
          seen.set(v, out);
          for (const key of Object.keys(v)) out[key] = lift(v[key]);
          const disposer = v[Symbol.dispose];
          if (!Array.isArray(v) && typeof disposer === "function") {
            lifted = true;
            caps = true;
            out["__celld$disp"] = __newEntry(disposer.bind(v)).id;
          }
          return out;
        };
        const tree = lift(value);
        return lifted ? { tree, caps } : null;
      };
      // Revive host-type markers into real instances, adopting the wire
      // bytes directly — no copy beyond the clone's own.
      const __reviveBlob = (marker, bytes) => {
        const blob = marker.n !== undefined
          ? new File([], marker.n,
              { type: marker.y, lastModified: marker.m })
          : new Blob([], { type: marker.y });
        blob._bytes = bytes;
        blob.size = bytes.byteLength;
        return blob;
      };
      const __adoptBody = (target, bytes) => {
        target._bodyBytes = bytes;
        target._body = new TextDecoder().decode(bytes);
        const body = target.body;
        if (body !== null) {
          body._st.bytes = bytes;
          body.__celldBodyBytes = bytes;
          body._expectedLength = bytes.byteLength;
        }
      };
      // A non-bytes `b` is a live-stream body marker: revive it and
      // let the constructor adopt it as a streaming body.
      const __reviveRequest = (marker, url, revive) => {
        if (!(marker.b instanceof Uint8Array))
          return new Request(url, { method: marker.m,
            headers: marker.h, redirect: marker.r, cf: marker.c,
            body: revive(marker.b) });
        const req = new Request(url, { method: marker.m,
          headers: marker.h, redirect: marker.r, cf: marker.c });
        __adoptBody(req, marker.b);
        return req;
      };
      const __reviveResponse = (marker, revive) => {
        const bytes = marker.b instanceof Uint8Array;
        const res = new Response(
          marker.b === null ? null : bytes ? "" : revive(marker.b), {
            status: marker["__celld$res"], statusText: marker.t,
            headers: marker.h, cf: marker.c });
        if (bytes) __adoptBody(res, marker.b);
        return res;
      };
      // Wire a received stream handle to a local endpoint built with
      // the ordinary constructors — nothing new threads through the
      // stream hot paths. Read errors surface as Workerd's generic
      // premature-disconnect; write errors propagate (Workerd sends
      // real errors back through the write loop).
      const __foreignStreamOp = () => Promise.reject(new Error(
        "RPC streams cannot cross isolate boundaries yet."));
      const __reviveStream = (marker, id, readable, handles) => {
        const entry = marker.t === __stubIsolate
          ? __stubEntries.get(id) : undefined;
        if (entry === undefined)
          return readable
            ? new ReadableStream({ pull: __foreignStreamOp })
            : new WritableStream({ write: __foreignStreamOp,
                close: __foreignStreamOp, abort: __foreignStreamOp });
        const meta = { entry, disposed: false, ctx: __ctxNow() };
        __ctxRegister(meta);
        handles.push(meta);
        const stream = readable
          ? new ReadableStream({
              async pull(controller) {
                let result;
                try {
                  result = await __stubOp(meta, ["read"], []);
                } catch {
                  throw __rsDisconnect();
                }
                if (result.done) controller.close();
                else controller.enqueue(result.value);
              },
              cancel: () =>
                __stubOp(meta, ["cancel"], []).catch(() => {}),
            }, { highWaterMark: 0 })
          : new WritableStream({
              write: (chunk) => __stubOp(meta, ["write"], [chunk]),
              close: () => __stubOp(meta, ["close"], []),
              abort: () =>
                __stubOp(meta, ["abort"], []).catch(() => {}),
            });
        __rpcStreamMeta.set(stream, meta);
        return stream;
      };
      const __reviveSignal = (marker, id) => {
        const entry = marker.t === __stubIsolate
          ? __stubEntries.get(id) : undefined;
        const controller = new AbortController();
        if (entry === undefined) {
          if (marker.a) controller.abort();
          return controller.signal;
        }
        __stubEntries.delete(id);
        const signal = entry.target;
        if (signal.aborted) controller.abort(signal.reason);
        else signal.addEventListener("abort",
          () => controller.abort(signal.reason), { once: true });
        return controller.signal;
      };
      // The inverse: markers become live handles. `handles` collects the
      // revived stubs (for call-end param disposal or result-tree
      // disposal); `disposers` collects remote Symbol.dispose entries.
      const __stubRevive = (value) => {
        const handles = [];
        const disposers = [];
        const seen = new Set();
        const revive = (v) => {
          if (v === null || typeof v !== "object") return v;
          const stubId = v["__celld$stub"];
          if (stubId !== undefined) {
            const entry = v.t === __stubIsolate
              ? __stubEntries.get(stubId) : undefined;
            const stub = entry === undefined
              ? __foreignStub()
              : __makeStub(entry, v.c);
            const meta = __stubMeta.get(stub);
            if (meta) handles.push(meta);
            return stub;
          }
          const svcName = v["__celld$svc"];
          if (svcName !== undefined)
            return v.t === __stubIsolate
              ? __entrypointStub(svcName, revive(v.p))
              : __foreignStub();
          const doClass = v["__celld$do"];
          if (doClass !== undefined) {
            const namespace = __cell.makeNamespace(doClass);
            return namespace.get(
              new DurableObjectId(doClass, v.v, v.n ?? undefined));
          }
          const hdr = v["__celld$hdr"];
          if (hdr !== undefined) return new Headers(hdr);
          const blobBytes = v["__celld$blob"];
          if (blobBytes !== undefined) return __reviveBlob(v, blobBytes);
          const reqUrl = v["__celld$req"];
          if (reqUrl !== undefined)
            return __reviveRequest(v, reqUrl, revive);
          if (v["__celld$res"] !== undefined)
            return __reviveResponse(v, revive);
          const rsId = v["__celld$rs"];
          if (rsId !== undefined)
            return __reviveStream(v, rsId, true, handles);
          const wsId = v["__celld$ws"];
          if (wsId !== undefined)
            return __reviveStream(v, wsId, false, handles);
          const sigId = v["__celld$sig"];
          if (sigId !== undefined) return __reviveSignal(v, sigId);
          if (seen.has(v)) return v;
          seen.add(v);
          if (Array.isArray(v)) {
            for (let i = 0; i < v.length; i++) v[i] = revive(v[i]);
            return v;
          }
          const proto = Object.getPrototypeOf(v);
          if (proto !== Object.prototype && proto !== null) return v;
          for (const key of Object.keys(v)) {
            if (key === "__celld$disp") {
              const entry = __stubEntries.get(v[key]);
              if (entry) disposers.push(entry);
              delete v[key];
              continue;
            }
            v[key] = revive(v[key]);
          }
          return v;
        };
        return { value: revive(value), handles, disposers };
      };
      // A marker that crossed an isolate boundary: fail on use, loudly.
      const __foreignStub = () => new Proxy(function () {}, {
        get: (_b, prop) => {
          if (prop === "then" || typeof prop !== "string") return undefined;
          return () => Promise.reject(new Error(
            "RPC stubs cannot cross isolate boundaries yet."));
        },
        apply: () => Promise.reject(new Error(
          "RPC stubs cannot cross isolate boundaries yet.")),
      });
      // Workerd's entrypoint method-visibility rules (worker-rpc.c++):
      // reserved lifecycle names are refused outright; only prototype
      // methods and accessors are visible — never own instance state
      // (env/ctx live there) and never Object.prototype.
      const __entrypointReserved = new Set([
        "constructor", "fetch", "connect", "alarm", "scheduled",
        "webSocketMessage", "webSocketClose", "webSocketError", "dup",
      ]);
      const __entrypointResolve = (inst, prop) => {
        if (__entrypointReserved.has(prop))
          throw new TypeError("'" + prop +
            "' is a reserved method and cannot be called over RPC.");
        if (Object.hasOwn(inst, prop) || !(prop in inst) ||
            prop in Object.prototype)
          throw __rpcNoSuchMethod(prop);
        const value = inst[prop];
        return typeof value === "function" && !__stubMeta.has(value) &&
            !(value instanceof __cf.RpcPromise) &&
            !(value instanceof __cf.RpcProperty)
          ? value.bind(inst) : value;
      };
      // A pipeline hop may continue only through plain data, functions,
      // RpcTargets, and stubs — never through an RPC promise/property
      // handle or a class instance (Workerd's receiver rules).
      const __walkable = (v) =>
        v instanceof __cf.RpcPromise || v instanceof __cf.RpcProperty
          ? false
          : typeof v === "function" || v instanceof __cf.RpcTarget ||
            (typeof v === "object" && v !== null &&
              (Object.getPrototypeOf(v) === Object.prototype ||
                Array.isArray(v)));
      // Receiver-side pipeline walk: resolve `path` from `root`, then
      // GET the final member (`args` null) or CALL it. Errors name the
      // path walked so far, as Workerd's do. A stub mid-walk continues
      // against its own target, in the stub's owning context.
      const __rpcWalk = async (root, path, args, entrypointRoot) => {
        let value = root;
        for (let i = 0; i < path.length; i++) {
          const meta = __stubMeta.get(value);
          if (meta) {
            if (meta.disposed) throw __stubDisposedError();
            const rest = path.slice(i);
            return await __ctxRun(meta.entry.ctx,
              () => __rpcWalk(meta.entry.target, rest, args, false));
          }
          if (i > 0 && !__walkable(value))
            throw __rpcNoSuchMethod(path[i - 1]);
          const prop = path[i];
          const next = entrypointRoot && i === 0
            ? __entrypointResolve(value, prop)
            : __stubResolve(value, prop);
          if (i === path.length - 1) {
            if (args === null) return next;
            if (typeof next !== "function")
              throw new TypeError(
                '"' + path.join(".") + '" is not a function.');
            return next(...args);
          }
          if (next instanceof __cf.RpcPromise ||
              next instanceof __cf.RpcProperty)
            throw __rpcNoSuchMethod(prop);
          value = next;
        }
        // An empty path applies the root itself (a callable stub).
        if (args === null) return value;
        if (typeof value !== "function")
          throw new TypeError("The RPC stub is not callable.");
        return value(...args);
      };
      // One stub-mediated op: clone through the RPC envelope both ways,
      // so nested stubs, errors, and uncloneables behave exactly as a
      // dispatched call. Args serialize in the caller's context (its
      // stubs must be its own to transfer); the decode, the walk, and
      // the reply serialization run in the stub's owning context, so
      // stubs minted by the target belong to the target's context.
      // Params received by the target are disposed when the op ends
      // (Workerd's param-disposal rule).
      const __stubOp = (meta, path, args) => {
        if (meta.disposed) return Promise.reject(__stubDisposedError());
        const entry = meta.entry;
        // A stub rooted in an aborted context is broken: reject with the
        // abort reason, before and after the dispatch (the target may
        // abort its own context mid-call). Gated on one field read.
        if (__abortedCtxs.size !== 0) {
          const aborted = __abortedCtxs.get(entry.ctx);
          if (aborted !== undefined)
            return Promise.reject(__postAbortError(aborted));
        }
        const argsSc = args === null ? null : __rpcOut(args, true);
        const dispatch = (async () => {
          // Workerd delivers RPC asynchronously: the callee must not run
          // before the caller's synchronous code. A call made just after
          // a not-yet-delivered ctx.abort counts as in flight (rejects
          // with the reason, not the post-abort message). Bodies queue
          // in call order, so e-order holds.
          await null;
          const reply = await __ctxRun(entry.ctx,
            () => __rpcRun(async () => {
              const decoded =
                argsSc === null ? null : __rpcDesArgs(argsSc);
              try {
                return await __rpcWalk(entry.target, path,
                  decoded === null ? null : decoded.args, false);
              } finally {
                if (decoded !== null)
                  for (const handle of decoded.received)
                    __disposeStub(handle);
              }
            }, true));
          if (__abortedCtxs.size !== 0) {
            const aborted = __abortedCtxs.get(entry.ctx);
            if (aborted !== undefined)
              throw aborted instanceof __ActorAbort
                ? aborted.reason : aborted;
          }
          return __rpcDes(reply);
        })();
        if (entry.ctx === undefined) return dispatch;
        // Race the op against its hosting context's abort: a hung callee
        // never settles, so the settlement check above cannot reach it.
        // A late settlement lands on an already-settled promise (no-op).
        return new Promise((resolve, reject) => {
          const untrack = __opTrack(entry.ctx, reject);
          dispatch.then(
            (value) => { untrack(); resolve(value); },
            (error) => { untrack(); reject(error); });
        });
      };
      // Resolve a path against a local, already-revived value. A hop
      // landing on a same-isolate stub delegates the rest of the path
      // to the stub's target; everything else is a plain [[Get]] so
      // Durable Object stubs and Proxies participate.
      const __walkLocal = (parent, path, args) => {
        for (let i = 0; i < path.length; i++) {
          const meta = __stubMeta.get(parent);
          if (meta) return __stubOp(meta, path.slice(i), args);
          const prop = path[i];
          const member = parent == null ? undefined : parent[prop];
          if (i < path.length - 1) {
            parent = member;
            continue;
          }
          if (args === null) return member;
          if (typeof member !== "function") {
            if (member === undefined) throw __rpcNoSuchMethod(prop);
            throw new TypeError('"' + prop + '" is not a function.');
          }
          // [[Call]] directly: `.apply` on a stub proxy would be a
          // remote property access, not an invocation.
          return Reflect.apply(member, parent, args);
        }
        if (args === null) return parent;
        const meta = __stubMeta.get(parent);
        if (meta) return __stubOp(meta, [], args);
        if (typeof parent !== "function")
          throw new TypeError("The RPC value is not callable.");
        return parent(...args);
      };
      // A session is one place pipeline ops resolve: the local value a
      // call returned, a same-isolate stub's target, or a named
      // entrypoint (whose paths resolve receiver-side in one op).
      const __valueSession = (promise) => ({
        root: () => promise,
        get: (path) => promise.then((v) => __walkLocal(v, path, null)),
        call: (path, args) =>
          promise.then((v) => __walkLocal(v, path, args)),
      });
      const __stubSession = (meta) => ({
        get: (path) => __stubOp(meta, path, null),
        call: (path, args) => __stubOp(meta, path, args),
      });
      const __entrypointSession = (name, local, script, makeInst) => ({
        get: (path) => local
          ? (async () => __rpcDes(
              await __entrypointOp(name, path, null, true, makeInst)))()
          : Promise.reject(new Error(
              "Awaitable properties on cross-script service bindings " +
              "are not supported yet.")),
        call: (path, args) => (async () => {
          const argsSc = __rpcOut(args, local);
          if (local)
            return __rpcDes(await __entrypointOp(
              name, path, argsSc, true, makeInst));
          if (path.length !== 1)
            throw new Error(
              "Pipelined property paths on cross-script service " +
              "bindings are not supported yet.");
          return __rpcDes(
            await __svc_rpc(script, name, path[0], argsSc));
        })(),
      });
      // Workerd's JsRpcPromise/JsRpcProperty: awaitable, callable, and
      // property access extends a path resolved at the far end, so
      // intermediates obey Workerd's receiver rules. `ctx` is the node's
      // owning request context — null marks a context-free node (a
      // property path rooted directly at a service binding, which
      // starts a fresh session per await); a foreign context awaiting a
      // property or calling through the node gets Workerd's
      // cross-context error. Depth is capped like Workerd's
      // MAX_PROPERTY_DEPTH.
      const __makeNode = (session, path, ctx) => {
        let promise;
        const value = () => promise ??= (() => {
          if (path.length === 0) return session.root();
          if (ctx !== null && ctx !== __ctxNow())
            return Promise.reject(__ctxError("Pipeline"));
          return session.get(path);
        })();
        const brand =
          path.length === 0 ? __cf.RpcPromise : __cf.RpcProperty;
        return new Proxy(function () {}, {
          getPrototypeOf: () => brand.prototype,
          get: (_b, p) => {
            if (p === "then")
              return (onOk, onErr) => value().then(onOk, onErr);
            if (p === "catch") return (onErr) => value().catch(onErr);
            if (p === "finally")
              return (onDone) => value().finally(onDone);
            if (typeof p !== "string") return undefined;
            if (path.length >= 5120)
              throw new TypeError(
                "RPC pipelined property chain is too deep.");
            return __makeNode(session, [...path, p], ctx);
          },
          apply: (_b, _this, args) => {
            let call;
            if (ctx !== null && ctx !== __ctxNow()) {
              call = Promise.reject(__ctxError("JsRpcPromise"));
              call.catch(() => {});
            } else {
              // Eager, so concurrent calls keep e-order.
              call = session.call(path, args);
            }
            return __makeNode(
              __valueSession(call), [], ctx ?? __ctxNow());
          },
        });
      };
      const __makeStub = (entry, callable) => {
        const meta =
          { entry, callable, disposed: false, ctx: __ctxNow() };
        __ctxRegister(meta);
        const stub = new Proxy(function () {}, {
          getPrototypeOf: () => __cf.RpcStub.prototype,
          get: (_b, prop) => {
            if (prop === "then") return undefined;
            if (prop === Symbol.dispose) return () => __disposeStub(meta);
            if (prop === "dup") return () => {
              if (meta.disposed) throw __stubDisposedError();
              entry.refs++;
              return __makeStub(entry, callable);
            };
            if (typeof prop !== "string") return undefined;
            return __makeNode(__stubSession(meta), [prop], __ctxNow());
          },
          apply: (_b, _this, args) => __makeNode(
            __valueSession(__stubOp(meta, [], args)), [], __ctxNow()),
        });
        __stubMeta.set(stub, meta);
        return stub;
      };
      // A loopback service stub for one of this worker's own
      // entrypoints — the ctx.exports surface. Calling the stub itself
      // returns a new stub carrying per-instance props, delivered to
      // the class constructor as ctx.props (Workerd's
      // ctx.exports.Name({ props })).
      const __svcMeta = new WeakMap();
      const __entrypointStub = (name, props) => {
        let inst;
        const makeInst = props === undefined ? undefined : () => {
          if (inst !== undefined) return inst;
          const cls = __cell.entrypoints[name];
          if (typeof cls !== "function")
            throw new TypeError(
              "The entrypoint " + name + " cannot carry props.");
          // Construction gets its own event, like __entrypointInstance.
          const ctx = __beginEvent(props);
          try {
            inst = new cls(ctx, __cell.env);
          } finally {
            __endEvent();
          }
          return inst;
        };
        const session = __entrypointSession(name, true, null, makeInst);
        const stub = new Proxy(function () {}, {
          getPrototypeOf: () => __cf.ServiceStub.prototype,
          get: (_b, prop) => {
            if (prop === "then") return undefined;
            if (typeof prop !== "string") return undefined;
            if (prop === "getRpcMethodForTestOnly")
              return (n) => __makeNode(session, [String(n)], null);
            return __makeNode(session, [prop], null);
          },
          apply: (_b, _this, args) =>
            __entrypointStub(name, args[0]?.props),
        });
        __svcMeta.set(stub, { name, props });
        return stub;
      };
      // ---- stored stubs ----------------------------------------------
      // Durable Object storage accepts only stubs with durable identity:
      // loopback service stubs (entrypoint name + props re-mint a fresh
      // stub on read) and Durable Object stubs (HMAC'd id + class revive
      // in any isolate). A transient handle — a received RPC stub, a
      // function, an RpcTarget — dies with its isolate; persisting its
      // entry id would revive garbage after a restart, so it is refused.
      // A stub-bearing row is written as 0x01 + clone(marker tree), off
      // the plain-clone fast path (the lift runs only after the plain
      // clone already threw, exactly like the RPC envelope). Reads hand
      // tagged rows to JS as [sentinel, tree]; the sentinel never leaves
      // this script and no user value can decode to it, so revival
      // cannot be spoofed by data shaped like a marker.
      const __storedSentinel = {};
      const __storedLift = (value) => {
        let lifted = false;
        const seen = new Map();
        const lift = (v) => {
          if (v === null ||
              (typeof v !== "object" && typeof v !== "function")) return v;
          const cached = seen.get(v);
          if (cached !== undefined) return cached;
          // Ordering mirrors __stubLift: identify proxies by their
          // side tables and brands before touching any property — a
          // stub or pipeline proxy answers every property read with a
          // fresh RpcProperty node.
          if (__stubMeta.has(v) || v instanceof __cf.RpcTarget)
            throw new DOMException(
              "Durable Object storage can only store stubs with " +
              "durable identity: service stubs from ctx.exports and " +
              "Durable Object stubs. This value is a transient RPC " +
              "handle that would not survive a restart.",
              "DataCloneError");
          const svc = __svcMeta.get(v);
          if (svc !== undefined) {
            lifted = true;
            const marker = { "__celld$svc": svc.name };
            seen.set(v, marker);
            if (svc.props !== undefined) marker.p = lift(svc.props);
            return marker;
          }
          if (v instanceof __cf.RpcPromise ||
              v instanceof __cf.RpcProperty)
            throw new DOMException(
              'Could not serialize object of type "' +
              (v instanceof __cf.RpcPromise ? "RpcPromise" : "RpcProperty") +
              '". This type does not support serialization.',
              "DataCloneError");
          if (typeof v === "function") return v; // leave to the clone
          const doId = v.__celldDo;
          if (doId !== undefined) {
            lifted = true;
            const marker = { "__celld$do": doId._className,
                             v: doId._value, n: v.name ?? null };
            seen.set(v, marker);
            return marker;
          }
          if (Array.isArray(v)) {
            const out = [];
            seen.set(v, out);
            for (let i = 0; i < v.length; i++) out[i] = lift(v[i]);
            return out;
          }
          const proto = Object.getPrototypeOf(v);
          if (proto !== Object.prototype && proto !== null)
            return v; // host/other: leave to the clone
          const out = {};
          seen.set(v, out);
          for (const key of Object.keys(v)) out[key] = lift(v[key]);
          return out;
        };
        const tree = lift(value);
        return lifted ? tree : null;
      };
      // Encode one stub-bearing value for storage. Rethrows the original
      // clone error when nothing was liftable, so plain uncloneables
      // fail exactly as they always did.
      const __storedBytes = (value, error) => {
        const tree = __storedLift(value);
        if (tree === null) throw error;
        return __tagged(1, __sc_encode(tree));
      };
      const __storedRevive = (value) => {
        const seen = new Set();
        const revive = (v) => {
          if (v === null || typeof v !== "object") return v;
          const svcName = v["__celld$svc"];
          if (svcName !== undefined)
            return __entrypointStub(svcName, revive(v.p));
          const doClass = v["__celld$do"];
          if (doClass !== undefined)
            return __cell.makeNamespace(doClass).get(
              new DurableObjectId(doClass, v.v, v.n ?? undefined));
          if (seen.has(v)) return v;
          seen.add(v);
          if (Array.isArray(v)) {
            for (let i = 0; i < v.length; i++) v[i] = revive(v[i]);
            return v;
          }
          const proto = Object.getPrototypeOf(v);
          if (proto !== Object.prototype && proto !== null) return v;
          for (const key of Object.keys(v)) v[key] = revive(v[key]);
          return v;
        };
        return revive(value);
      };
      const __unwrapStored = (v) =>
        Array.isArray(v) && v[0] === __storedSentinel
          ? __storedRevive(v[1]) : v;
      // A map result is wrapped as a whole only when it holds at least
      // one tagged row, so the per-entry walk never runs on plain data.
      const __unwrapStoredMap = (v) => {
        if (!Array.isArray(v) || v[0] !== __storedSentinel) return v;
        const map = v[1];
        for (const [key, value] of map)
          map.set(key, __unwrapStored(value));
        return map;
      };
      // ctx.exports: loopback stubs for every exported entrypoint plus
      // this worker's Durable Object namespaces. Built once, on first
      // access — ctx construction itself only carries the getter.
      let __ctxExportsCache;
      const __ctxExports = () => __ctxExportsCache ??= (() => {
        const out = {};
        for (const name of Object.keys(__cell.entrypoints))
          out[name] = __entrypointStub(name, undefined);
        for (const name of Object.keys(__cell.objectEntrypoints))
          if (name !== "default")
            out[name] = __entrypointStub(name, undefined);
        for (const name of Object.keys(__cell.namespaceKeys))
          out[name] = __cell.makeNamespace(name);
        return out;
      })();
      // ---- RPC envelope ----------------------------------------------
      // Serialize one payload. `lift` marks a same-isolate transport,
      // where stub-able values may cross as markers; elsewhere they stay
      // a DataCloneError, exactly as before stubs existed.
      const __rpcOut = (value, lift) => {
        try {
          return __sc_encode(value);
        } catch (error) {
          const lifted = lift ? __stubLift(value) : null;
          if (lifted === null) throw __dataCloneError(error);
          try {
            return __tagged(
              lifted.caps ? 1 : 2, __sc_encode(lifted.tree));
          } catch (error_) {
            throw __dataCloneError(error_);
          }
        }
      };
      // A callee exception as tagged bytes: the Error crosses by value
      // (V8 serializes Error natively), custom own properties beside it.
      const __rpcErrOut = (error) => {
        // `name` rides in the props: V8 only round-trips the standard
        // Error subclass names, and e.g. DataCloneError must survive.
        const props = error instanceof Error
          ? { ...error, name: error.name } : {};
        let sc;
        try {
          sc = __sc_encode([error, props]);
        } catch {
          const error_ = new Error(String(error?.message ?? error));
          sc = __sc_encode([error_, { name: String(error?.name ?? "Error") }]);
        }
        return __tagged(0, sc);
      };
      // The callee half of one RPC: run `body`, answer tagged bytes.
      const __rpcRun = async (body, lift) => {
        try {
          return __rpcOut(await body(), lift);
        } catch (error) {
          return __rpcErrOut(error);
        }
      };
      const __rpcDesArgs = (bytes) => {
        if (bytes[0] === 0xff)
          return { args: __sc_decode(bytes), received: [] };
        const revived = __stubRevive(__sc_decode(bytes.subarray(1)));
        return { args: revived.value, received: revived.handles };
      };
      // The caller half: decode a reply, rebuilding stubs and rethrowing
      // callee exceptions as real Errors with the callee's own
      // properties, `.remote`, and a local (caller-side) stack.
      const __rpcDes = (bytes) => {
        if (bytes[0] === 0xff) return __sc_decode(bytes);
        if (bytes[0] === 1 || bytes[0] === 2) {
          const { value, handles, disposers } =
            __stubRevive(__sc_decode(bytes.subarray(1)));
          if (value !== null && typeof value === "object" &&
              !__stubMeta.has(value) &&
              (handles.length > 0 || disposers.length > 0)) {
            Object.defineProperty(value, Symbol.dispose, {
              configurable: true,
              value: () => {
                for (const handle of handles) __disposeStub(handle);
                for (const entry of disposers) {
                  __stubEntries.delete(entry.id);
                  Promise.resolve().then(() => entry.target());
                }
              },
            });
          }
          return value;
        }
        const [error, props] = __sc_decode(bytes.subarray(1));
        if (error instanceof Error) {
          Object.assign(error, props);
          error.remote = true;
          const local = new Error().stack;
          error.stack = error.name + ": " + error.message +
            local.slice(local.indexOf("\n"));
        }
        throw error;
      };
      // Deprecated Fetcher `get()`/`put()`/`delete()` HTTP helpers, kept by
      // the fetcher_has_get_put_delete compat flag (Workerd http.c++):
      // shortcuts for fetch() with the corresponding method.
      const __fetcherStatus = (res, method) => {
        if (res.status >= 200 && res.status < 300) return;
        throw new Error("HTTP " + method + " request failed: " + res.status +
          " " + (res.statusText || __STATUS_TEXT[res.status] || ""));
      };
      const __fetcherHelper = (fetch, prop) => {
        if (prop === "get") return async (url, type) => {
          const res = await fetch(url, { method: "GET" });
          if (res.status === 404 || res.status === 410) return null;
          __fetcherStatus(res, "GET");
          if (type === "stream")
            return res.body ?? new ReadableStream({ start(c) { c.close(); } });
          if (type === "arrayBuffer") return res.arrayBuffer();
          if (type === "json") return res.json();
          return res.text();
        };
        if (prop === "put") return async (url, body, options) => {
          const { expiration, expirationTtl } = options ?? {};
          if (expiration !== undefined || expirationTtl !== undefined) {
            const url_ = new URL(url);
            if (expiration !== undefined)
              url_.searchParams.append("expiration", expiration);
            if (expirationTtl !== undefined)
              url_.searchParams.append("expiration_ttl", expirationTtl);
            url = url_.toString();
          }
          __fetcherStatus(await fetch(url, { method: "PUT", body }), "PUT");
        };
        return async (url) => {
          __fetcherStatus(await fetch(url, { method: "DELETE" }), "DELETE");
        };
      };
      function makeNamespace(className) {
        const namespaceKey = __cell.namespaceKeys[className];
        if (typeof namespaceKey !== "string")
          throw new Error("no Durable Object namespace key for " + className);
        const namespace = {
          idFromName(name) {
            name = String(name);
            return new DurableObjectId(
              className, __do_id(namespaceKey, "name", name), name,
            );
          },
          idFromString(value) {
            return new DurableObjectId(
              className, __do_id(namespaceKey, "validate", String(value)),
            );
          },
          newUniqueId(options = {}) {
            const jurisdiction = options == null ? undefined : options.jurisdiction;
            if (jurisdiction != null)
              throw new Error("Jurisdiction restrictions are not implemented");
            return new DurableObjectId(
              className, __do_id(namespaceKey, "unique", ""),
            );
          },
          jurisdiction(value) {
            if (value == null) return namespace;
            throw new Error("Jurisdiction restrictions are not implemented");
          },
          getByName(name, options) {
            return namespace.get(namespace.idFromName(name), options);
          },
          get(id) {
            if (!(id instanceof DurableObjectId) || id._className !== className)
              throw new TypeError("Durable Object ID is not valid for this namespace");
            const scope = id._scope();
            // Emulate production: the actor recovers its name only when it is
            // <= 1024 UTF-8 bytes; longer names are dropped so ctx.id.name is
            // undefined. The full name still seeds the routing hash, so
            // dispatch is unchanged. Short names skip the byte count (< 256
            // chars is always <= 1020 bytes) to keep the hot path alloc-free.
            const nm = id.name;
            const dispatchName = nm === undefined ? undefined
              : nm.length < 256 || new TextEncoder().encode(nm).length <= 1024
                ? nm : undefined;
            if (dispatchName !== undefined) __cell.idNames[scope] = dispatchName;
            // Fetch and native RPC use the same host routing/activation seam.
            // Never expose `.then`: a DO stub is not itself a promise.
            // `__celldDo` brands the stub so the RPC lift can send it as a
            // revivable marker rather than failing the clone; non-enumerable
            // so Object.keys(stub) stays Workerd's [id, name].
            const target = { id, name: dispatchName };
            Object.defineProperty(target, "__celldDo", { value: id });
            const abortMarker = "__CELLS_ACTOR_ABORT__:";
            const processExitMarker = "__CELLS_PROCESS_EXIT__:";
            let brokenReason = null;
            const invoke = async (operation) => {
              if (brokenReason !== null) throw new Error(brokenReason);
              try {
                return await operation();
              } catch (error) {
                const routingError = __durableObjectRoutingError(error);
                if (routingError !== null) throw routingError;
                const message = String(error && error.message || error);
                const marker = [abortMarker, processExitMarker]
                  .find((candidate) => message.includes(candidate));
                if (!marker) throw error;
                brokenReason = message.slice(message.indexOf(marker) + marker.length);
                throw new Error(brokenReason);
              }
            };
            const doFetch = async (input, init) => {
                const req = new Request(input, init);
                const signal = req._signalForSubrequests;
                if (signal?.aborted) throw signal.reason;
                // The DO seam carries the body as a string; a stream
                // body is drained (and per spec disturbed) first.
                const body_ = req._bodyBytes === null
                  ? await req.text() : req._body;
                // Fast path: this isolate owns the target cell — run the DO
                // in-isolate, avoiding the __do_call host round trip.
                if (__cell.owned[scope]) {
                  return await invoke(() => __dispatchTo(
                    scope, req.url, req.method, body_,
                    JSON.stringify(Array.from(req.headers)),
                    null,
                    true,
                    signal,
                  ));
                }
                const r = JSON.parse(await invoke(() => {
                  if (!signal) return __do_call(
                    scope, dispatchName ?? null, req.url, req.method, body_,
                    JSON.stringify(Array.from(req.headers)),
                  );
                  return __awaitCancellableDoCall(
                    __do_call_cancellable(
                      scope, dispatchName ?? null, req.url, req.method, body_,
                      JSON.stringify(Array.from(req.headers)),
                    ),
                    signal,
                  );
                }));
                // Text body arrives as a string; binary as a byte array.
                const body = r.streamId !== undefined
                  ? new CelldHttpBodyStream(r.streamId)
                  : r.body !== undefined
                    ? r.body
                    : Uint8Array.from(r.bodyBytes || []);
                return new Response(body, {
                  status: r.status, headers: r.headers, __wsTarget: r.wsTarget,
                });
            };
            const stub = new Proxy(target, { get: (_target, prop) => {
              if (prop === "then") return undefined;
              if (Reflect.has(_target, prop)) return Reflect.get(_target, prop);
              if (prop === "fetch") return doFetch;
              if (typeof prop !== "string") return undefined;
              if (__cell.compat.fetcherGetPutDelete &&
                  (prop === "get" || prop === "put" || prop === "delete"))
                return __fetcherHelper(doFetch, prop);
              // Fast path: this isolate owns the target cell — run the DO RPC
              // in-isolate, avoiding the __rpc_call host round trip. Still a
              // structured clone each way: Workerd extracts a copy even for a
              // same-isolate call, and JSON round-tripped here before. The
              // reply decodes inside invoke() so abort/exit markers rethrown
              // from the envelope still trip the broken-stub sniffing.
              if (__cell.owned[scope])
                return async (...args) => invoke(
                  async () => __rpcDes(await __dispatchRpc(
                    scope, prop, __rpcOut(args, true))),
                );
              // The routed channel also lifts: same-process dispatch
              // re-enters this isolate, where the markers revive; bytes
              // that land elsewhere revive as loud foreign stubs.
              return async (...args) => invoke(
                async () => __rpcDes(await __rpc_call(
                  scope, dispatchName ?? null, prop, __rpcOut(args, true),
                )),
              );
            }});
            return stub;
          }
        };
        return namespace;
      }
      const __attachResponseRequestCancellation = (
        response,
        requestController,
        wrapBody,
      ) => {
        if (!(response instanceof Response) ||
            response._bodyBytes !== null ||
            response.body === null) {
          return;
        }
        const requestControllers = Array.isArray(
          response.__celldRequestControllers,
        )
          ? response.__celldRequestControllers
          : [requestController];
        if (requestControllers !== response.__celldRequestControllers) {
          Object.defineProperty(response, "__celldRequestControllers", {
            value: requestControllers,
          });
        } else {
          requestControllers.push(requestController);
        }
        if (!wrapBody || response.__celldCancellationWrapped) return;
        const reader = response.body.getReader();
        response.body = new ReadableStream({
          async pull(controller) {
            const result = await reader.read();
            if (result.done) controller.close();
            else controller.enqueue(result.value);
          },
          async cancel() {
            const reason = new Error("The client has disconnected");
            for (const controller of requestControllers) {
              if (!controller.signal.aborted) controller.abort(reason);
            }
            try {
              await reader.cancel(reason);
            } catch {}
          },
        }, { highWaterMark: 0 });
        Object.defineProperty(response, "__celldCancellationWrapped", {
          value: true,
        });
      };
      // called on the owner node by the /__do/<scope> endpoint: run one object.
      // Returns the Response; Rust's read_response unwraps it (don't double-wrap).
      // A top-level (non-actor) request whose signal can be aborted by id, so a
      // disconnected HTTP or service-binding caller reaches the target's
      // `request.signal`.
      globalThis.__makeIncomingRequest = (
        url, method, body, headersJson,
      ) => __makeRequest(
        url, method, body, headersJson, undefined, true);
      globalThis.__dispatchTo = async (
        scope, url, method, body, headersJson, requestId = null, inline = false,
        callerSignal = null,
      ) => {
        // Request already allocates a default controller for an absent signal.
        // Retain that same allocation so a streamed response can report reader
        // cancellation after the handler has returned.
        const requestController = new AbortController();
        if (requestId !== null)
          __incomingRequestSignals.set(
            String(requestId), requestController.signal);
        __actorEventStack.push(scope);
        try {
          const dispatch = (async () => {
            const inst = await _readyInstance(scope);
            return await __ctxRun(undefined, () => inst.fetch(
              __makeRequest(
                url,
                method,
                body,
                headersJson,
                requestController.signal,
                true,
              )));
          })();
          // The owned in-isolate fast path carries the caller's signal here
          // directly (the routed channel reaches this signal through
          // __do_call_cancel/__abortIncomingRequest instead). Mirror those
          // semantics: abandonment aborts the target's fresh incoming signal
          // with the canonical disconnect reason and rejects the caller with
          // its own reason; the abandoned dispatch keeps its settle handlers
          // and drains its waitUntil work.
          const response = callerSignal === null
            ? await dispatch
            : await __raceCallerAbort(dispatch, callerSignal, () =>
                requestController.abort(
                  new Error("The client has disconnected")));
          __attachResponseRequestCancellation(
            response,
            requestController,
            inline,
          );
          if (response instanceof Response && response.status === 101 &&
              response.webSocket && !response.webSocket._target) {
            const socket = response.webSocket._peer;
            const target = { id: response.webSocket._id, scope };
            response.webSocket._target = target;
            if (socket) {
              socket._target = target;
              if (!socket._hibernatable)
                __ws_accept_regular(socket._id, scope);
              __sockets.set(socket._id, socket);
              socket._flushPending();
            }
          }
          return response;
        } finally {
          if (requestId !== null)
            __incomingRequestSignals.delete(String(requestId));
          if (__actorEventStack[__actorEventStack.length - 1] === scope)
            __actorEventStack.pop();
        }
      };
      const __rpcTargetMethod = async (scope, method) => {
        const inst = await _readyInstance(scope);
        if (!inst.__celldState._rpcOk)
          throw new TypeError(
            "The receiving Durable Object does not support RPC, because " +
            "its class was not declared with `extends DurableObject`. In " +
            "order to enable RPC, make sure your class extends the " +
            "special class `DurableObject`, which can be imported from " +
            "the module \"cloudflare:workers\".");
        const fn = inst[method];
        if (typeof fn !== "function")
          throw new TypeError(method + " is not a function");
        return [inst, fn];
      };
      // The byte path always lifts stub-able values into the reply: the
      // markers carry the isolate token, so they revive only back in this
      // isolate (the owned fast path and same-process routed dispatch)
      // and fail loudly on use anywhere else. Callee exceptions cross in
      // the error envelope on every flavor.
      globalThis.__dispatchRpc = async (scope, method, args) => {
        __actorEventStack.push(scope);
        try {
          // A string is the legacy JSON flavor (test harness, old cross-node
          // envelope); bytes are V8 structured clone. Answer in kind.
          if (typeof args === "string") {
            const [inst, fn] = await __rpcTargetMethod(scope, method);
            const result = await fn.apply(inst, JSON.parse(args));
            return JSON.stringify(result) ?? "null";
          }
          return await __ctxRun(undefined, () => (async () => {
            const decoded = __rpcDesArgs(args);
            try {
              return await __rpcRun(async () => {
                // A broken actor (JS-flavored ctx.abort) rejects every
                // later call with the reason. One gated field read.
                if (__brokenActors.size !== 0) {
                  const broken = __brokenActors.get(scope);
                  if (broken !== undefined) throw broken;
                }
                const [inst, fn] = await __rpcTargetMethod(scope, method);
                return fn.apply(inst, decoded.args);
              }, true);
            } finally {
              for (const handle of decoded.received) __disposeStub(handle);
            }
          })());
        } finally {
          if (__actorEventStack[__actorEventStack.length - 1] === scope)
            __actorEventStack.pop();
        }
      };
      // Invoke a method on a named WorkerEntrypoint. Instances are cached per
      // entrypoint: the class is stateless across calls the way a Worker is,
      // so re-constructing per call would only add allocation.
      const __entrypointInstances = new Map();
      const __entrypointInstance = (name) => {
        const cls = __cell.entrypoints[name];
        if (typeof cls !== "function") {
          // Workerd getExportedHandler(): distinguish a Durable Object class
          // misused as a stateless entrypoint from a name that resolves to
          // nothing. Error path only; both lookups are O(1).
          if (__cell.classes[name] !== undefined || __cell.doExports[name])
            throw new TypeError(
              `The entrypoint name ${name} refers to a Durable Object ` +
              "class, but the incoming request is trying to invoke it as " +
              "a stateless worker.");
          throw new TypeError(
            `The entrypoint name ${name} was not found in this worker. ` +
            "Ensure the worker exports an entrypoint with that name.");
        }
        let inst = __entrypointInstances.get(name);
        if (inst === undefined) {
          // End the construction event immediately: ctx.waitUntil registers
          // into whichever event is current at call time, so leaving this
          // event on the stack would swallow every later registration in the
          // isolate.
          const ctx = __beginEvent();
          try {
            inst = new cls(ctx, __cell.env);
          } finally {
            __endEvent();
          }
          __entrypointInstances.set(name, inst);
        }
        return inst;
      };
      // `env.NAME.fetch()` where NAME is bound with `entrypoint = "..."` goes
      // to that class's fetch, not the module's default export. A plain
      // object export (Workerd's non-class entrypoint) dispatches its
      // handler functions as fn(arg, env, ctx).
      globalThis.__dispatchEntrypointFetch = async (name, request) => {
        const handler = __cell.objectEntrypoints[name];
        if (handler !== undefined) {
          if (typeof handler.fetch !== "function")
            throw new TypeError(
              `Entrypoint ${JSON.stringify(name)} has no fetch handler`);
          const ctx = __beginEvent();
          try {
            return await __ctxRun(undefined,
              () => handler.fetch(request, __cell.env, ctx));
          } finally {
            __endEvent();
          }
        }
        const inst = __entrypointInstance(name);
        if (typeof inst.fetch !== "function")
          throw new TypeError(
            `Entrypoint ${JSON.stringify(name)} has no fetch handler`);
        return await __ctxRun(undefined, () => inst.fetch(request));
      };
      // Workerd's simple-handler RPC rules (worker-rpc.c++): a non-class
      // handler method is called as fn(arg, env, ctx), the client must send
      // exactly one argument, and the handler must not declare more than
      // (arg, env, ctx). The messages are Workerd's, verbatim.
      const __callObjectEntrypoint = (handler, method, args) => {
        const fn = handler[method];
        if (typeof fn !== "function")
          throw new TypeError(
            'The RPC receiver does not implement the method "' + method +
            '".');
        if (fn.length > 3)
          throw new TypeError(
            'Cannot call handler function "' + method + '" over RPC ' +
            "because it has the wrong number of arguments. A simple " +
            "function handler can only be called over RPC if it has " +
            "exactly the arguments (arg, env, ctx), where only the first " +
            "argument comes from the client. To support multi-argument " +
            "RPC functions, use class-based syntax (extending " +
            "WorkerEntrypoint) instead.");
        if (args.length !== 1)
          throw new TypeError(
            'Attempted to call RPC function "' + method + '" with the ' +
            "wrong number of arguments. When calling a top-level handler " +
            "function that is not declared as part of a class, you must " +
            "always send exactly one argument. In order to support " +
            "variable numbers of arguments, the server must use " +
            "class-based syntax (extending WorkerEntrypoint) instead.");
        const ctx = {
          waitUntil: globalThis.__registerWaitUntil,
          passThroughOnException() {},
          abort: __ctxAbortCurrent,
          props: __defaultProps,
          get exports() { return __ctxExports(); },
        };
        return fn.call(handler, args[0], __cell.env, ctx);
      };
      // One entrypoint op (a call, or a property GET when argsSc is
      // null), inside a fresh request context — the callee owns stubs
      // revived from its params, and stubs it mints belong to it.
      const __entrypointOp = (name, path, argsSc, local, makeInst) => {
        const id = __nextCtxId++;
        return __ctxRun(id, () => (async () => {
        const decoded = argsSc === null ? null : __rpcDesArgs(argsSc);
        let drain = null;
        try {
          const reply = await __rpcRun(async () => {
            // The handler's synchronous part runs inside its own event so
            // ctx.waitUntil and the imported waitUntil have a target. The
            // event pops before the first await — the event stack is
            // strictly LIFO and an event held across an await would be
            // popped by whichever event settles next — and its registered
            // work drains before a plain reply (below).
            __beginEvent();
            let result;
            try {
              const handler = __cell.objectEntrypoints[name];
              if (handler !== undefined && makeInst === undefined) {
                // Simple-handler entrypoints expose single-method calls
                // only; property GETs and deeper paths are refused.
                if (argsSc === null || path.length !== 1)
                  throw __rpcNoSuchMethod(path[0]);
                result = __callObjectEntrypoint(
                  handler, path[0], decoded.args);
              } else {
                const inst = makeInst === undefined
                  ? __entrypointInstance(name) : makeInst();
                result = __rpcWalk(inst, path,
                  decoded === null ? null : decoded.args, true);
              }
            } finally {
              drain = __endEvent();
            }
            return await result;
          }, local);
          // Registered work drains before a plain reply. A
          // capability-bearing reply (tag 1) must not wait: a returned
          // stream's chunks may be produced by that very work, which
          // cannot finish until the caller pulls (returnReadableStream's
          // waitUntil writer would deadlock behind its own reply).
          if (reply[0] !== 1 && drain !== null) await drain;
          // ctx.abort() during the call supersedes its result; the raw
          // reason rejects the caller (same isolate — identity holds).
          if (__abortedCtxs.size !== 0) {
            const reason = __abortedCtxs.get(id);
            if (reason !== undefined) throw reason;
          }
          // A reply that exports no stubs (tag 0xff plain, tag 0 error)
          // leaves nothing rooting this context: tear it down now, so a
          // dup() the callee leaked reaches its disposal callback
          // promptly (Workerd tears the IoContext down at call end
          // unless returned capabilities hold it open).
          if (reply[0] !== 1) __ctxEnd(id);
          return reply;
        } finally {
          if (decoded !== null)
            for (const handle of decoded.received) __disposeStub(handle);
        }
      })());
      };
      // Cross-isolate and host callers still pass a single method name.
      globalThis.__dispatchEntrypointRpc =
        (name, path, argsSc, local = false) => __entrypointOp(
          name, typeof path === "string" ? [path] : path, argsSc, local,
          undefined);
      // WebSocket: the host holds the socket; these deliver events into the DO.
      // `ws` is a lightweight stub whose send/close route back to the host task
      // by wsId — so the isolate can be hibernated between messages.
      globalThis.__wsStub = (wsId) => ({
        _hibernatable: true,
        send: (d) => __ws_send(wsId, typeof d === "string" ? d : JSON.stringify(d)),
        close: (code = 1000, reason = "") => __ws_close(wsId, code, reason),
      });
      globalThis.__wsMessage = async (scope, wsId, msg) => {
        __actorEventStack.push(scope);
        try {
          const inst = await _readyInstance(scope);
          const socket = inst.__celldState._socket(wsId);
          if (!socket._hibernatable && typeof socket._dispatchMessage === "function")
            socket._dispatchMessage(msg);
          else if (typeof inst.webSocketMessage === "function")
            await inst.webSocketMessage(socket, msg);
        } finally {
          if (__actorEventStack[__actorEventStack.length - 1] === scope)
            __actorEventStack.pop();
        }
      };
      globalThis.__wsClosed = async (scope, wsId, code, reason, wasClean) => {
        __actorEventStack.push(scope);
        try {
          const inst = await _readyInstance(scope);
          const socket = inst.__celldState._socket(wsId);
          if (!socket._hibernatable && typeof socket._dispatchClose === "function")
            socket._dispatchClose(code, reason, wasClean);
          else if (typeof inst.webSocketClose === "function")
            await inst.webSocketClose(socket, code, reason, wasClean);
        } finally {
          if (__actorEventStack[__actorEventStack.length - 1] === scope)
            __actorEventStack.pop();
        }
      };
      // called by celld's scheduler when an alarm is due. Returns a promise.
      globalThis.__fireAlarm = async (scope, scheduledTime, retryCount) => {
        __actorEventStack.push(scope);
        try {
          const inst = await _readyInstance(scope);
          if (typeof inst.alarm !== "function") return;
          await inst.alarm({ scheduledTime, retryCount, isRetry: retryCount > 0 });
        } finally {
          if (__actorEventStack[__actorEventStack.length - 1] === scope)
            __actorEventStack.pop();
        }
      };
      globalThis.__cell = {
        entrypoints: {},
        objectEntrypoints: {},
        doExports: {},
        classes: {},
        instances: {},
        env: {},
        owned: {},
        idNames: {},
        namespaceKeys: {},
        node: "",
        deleteAllDeletesAlarm: false,
        compat: { jsRpc: false, fetcherGetPutDelete: false },
        makeNamespace,
      };
      // `cloudflare:workers` module surface. The DO base class sets ctx/env the
      // way `class X extends DurableObject` expects; env aliases the cell env.
      globalThis.__cf = {
        DurableObject: class DurableObject {
          constructor(ctx, env) { this.ctx = ctx; this.env = env; }
        },
        // The enumerable function-valued brand makes V8's structured clone
        // fail on every RpcTarget instance, forcing it off the silent
        // plain-clone path and into the stub lift (Workerd rejects these
        // from plain serialization outright).
        RpcTarget: class RpcTarget {
          constructor() {
            Object.defineProperty(this, "__celldRpcTarget", {
              value: __rpcNoClone, enumerable: true,
            });
          }
        },
        // Named entrypoint for `[[services]]` with `entrypoint = "Name"`.
        WorkerEntrypoint: class WorkerEntrypoint {
          constructor(ctx, env) { this.ctx = ctx; this.env = env; }
        },
        // `new RpcStub(target)` wraps any local object or function in a
        // loopback stub; the constructor returns the proxy, so instanceof
        // works through __makeStub's getPrototypeOf trap.
        RpcStub: class RpcStub {
          constructor(target) {
            if (target === null ||
                (typeof target !== "object" && typeof target !== "function"))
              throw new TypeError(
                "RpcStub requires an object or function.");
            return __makeStub(
              __newEntry(target), typeof target === "function");
          }
        },
        RpcPromise: class RpcPromise extends Promise {},
        RpcProperty: class RpcProperty {},
        ServiceStub: class ServiceStub {},
        // `import { waitUntil } from "cloudflare:workers"`: register into
        // the current event; outside any event this is Workerd's
        // global-scope error.
        waitUntil(promise) {
          if (__eventStack.length === 0)
            throw new Error(
              "Disallowed operation called within global scope.");
          globalThis.__registerWaitUntil(promise);
        },
        exports: {},
        get env() { return globalThis.__cell.env; },
      };
      // Pass-through proxy standing in for unsupported node:* builtins: callable,
      // constructable, and every property returns itself — so bundle evaluation
      // never crashes on a builtin the fetch path doesn't actually exercise.
      globalThis.__nodeStub = new Proxy(function () {}, {
        get: (_t, p) => {
          // Never masquerade as a thenable. `await` probes `.then`; returning
          // the callable proxy here creates a promise that can never settle.
          if (p === "then") return undefined;
          // coerce cleanly in string/number contexts so evaluation never throws
          if (p === Symbol.toPrimitive || p === "toString" || p === "valueOf") return () => "";
          if (p === Symbol.toStringTag) return "NodeStub";
          if (p === Symbol.iterator) return function* () {};
          return globalThis.__nodeStub;
        },
        apply: () => globalThis.__nodeStub,
        construct: () => globalThis.__nodeStub,
      });
      if (!globalThis.Event) {
        globalThis.Event = class Event {
          // Private fields: stored in the object itself, so an Event costs no
          // side allocation and no defineProperty call at construction. The
          // public members are accessors because the DOM standard makes them
          // read-only; EventTarget drives them through _begin/_end.
          #type; #bubbles; #cancelable; #composed;
          #defaultPrevented = false;
          #eventPhase = 0;
          #target; #currentTarget; #path;
          #stop = false; #stopImmediate = false; #dispatching = false;
          // Workerd: events the runtime delivers are trusted; events a
          // script constructs and dispatches itself are not.
          #trusted = false;
          constructor(type, init = {}) {
            if (arguments.length === 0)
              throw new TypeError(
                "Failed to construct 'Event': 1 argument required, but only " +
                "0 present.");
            if (init !== undefined && init !== null &&
                typeof init !== "object")
              throw new TypeError(
                "Failed to construct 'Event': The provided value is not of " +
                "type 'EventInit'.");
            const options = init || {};
            // Template interpolation, not String(): it must throw for a
            // Symbol, which String() would happily format.
            this.#type = `${type}`;
            this.#bubbles = !!options.bubbles;
            this.#cancelable = !!options.cancelable;
            this.#composed = !!options.composed;
          }
          get type() { return this.#type; }
          get bubbles() { return this.#bubbles; }
          get cancelable() { return this.#cancelable; }
          get composed() { return this.#composed; }
          get defaultPrevented() { return this.#defaultPrevented; }
          get eventPhase() { return this.#eventPhase; }
          get target() { return this.#target; }
          get currentTarget() { return this.#currentTarget; }
          get isTrusted() { return this.#trusted; }
          get timeStamp() { return 0; }
          get returnValue() { return !this.#defaultPrevented; }
          // The one writable member, per the DOM standard.
          get cancelBubble() { return this.#stop; }
          set cancelBubble(value) { if (value) this.#stop = true; }
          composedPath() { return this.#path ? this.#path.slice() : []; }
          preventDefault() {
            if (this.#cancelable) this.#defaultPrevented = true;
          }
          stopPropagation() { this.#stop = true; }
          stopImmediatePropagation() {
            this.#stop = true;
            this.#stopImmediate = true;
          }
          // Internal dispatch hooks used by EventTarget.
          get _dispatching() { return this.#dispatching; }
          get _stopImmediate() { return this.#stopImmediate; }
          _trust() { this.#trusted = true; }
          _begin(target) {
            this.#dispatching = true;
            this.#target = target;
            this.#currentTarget = target;
            this.#eventPhase = 2; // AT_TARGET
            this.#path = [target];
            this.#stop = false;
            this.#stopImmediate = false;
          }
          // Workerd leaves currentTarget set after dispatch (the DOM standard
          // nulls it); only the phase is reset.
          _end() {
            this.#eventPhase = 0;
            this.#dispatching = false;
          }
        };
        {
          const phases = {
            NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3,
          };
          for (const [name, value] of Object.entries(phases)) {
            const d = { value, writable: false, enumerable: true,
              configurable: false };
            Object.defineProperty(globalThis.Event, name, d);
            Object.defineProperty(globalThis.Event.prototype, name, d);
          }
        }
      }
      if (!globalThis.CustomEvent) {
        globalThis.CustomEvent = class CustomEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.detail = init.detail === undefined ? null : init.detail;
          }
        };
      }
      if (!globalThis.ExtendableEvent) {
        // Exists as a type but is not constructable from user code.
        globalThis.ExtendableEvent = class ExtendableEvent extends Event {
          constructor() {
            throw new TypeError("Illegal constructor");
          }
        };
      }
      if (!globalThis.EventTarget) {
        globalThis.EventTarget = class EventTarget {
          constructor() { this._listeners = new Map(); }
          addEventListener(type, callback, options = {}) {
            if (callback === null || callback === undefined) return;
            if (typeof callback !== "function" &&
                typeof callback.handleEvent !== "function")
              throw new TypeError(
                "Failed to execute 'addEventListener' on 'EventTarget': " +
                "parameter 2 is not of type 'EventListener'.");
            const object = typeof options === "object" && options !== null;
            // Capture and passive are accepted for portability but must be
            // false: Cells dispatches only at the target, so honouring them
            // would silently change ordering.
            if (object ? options.capture || options.passive : !!options)
              throw new TypeError(
                "Cells does not support the 'capture' or 'passive' options " +
                "on addEventListener().");
            const signal = object ? options.signal : undefined;
            if (signal && signal.aborted) return;
            const key = String(type);
            const list = this._listeners.get(key) || [];
            if (list.some((e) => e.callback === callback)) return;
            list.push({ callback, once: object && !!options.once });
            this._listeners.set(key, list);
            if (signal)
              signal.addEventListener("abort", () =>
                this.removeEventListener(key, callback), { once: true });
          }
          removeEventListener(type, callback, options = {}) {
            const object = typeof options === "object" && options !== null;
            if (object ? options.capture : !!options)
              throw new TypeError(
                "Cells does not support the 'capture' option on " +
                "removeEventListener().");
            const list = this._listeners.get(String(type));
            if (!list) return;
            const index = list.findIndex((e) => e.callback === callback);
            if (index >= 0) list.splice(index, 1);
          }
          dispatchEvent(event) {
            if (!(event instanceof Event))
              throw new TypeError("argument is not an Event");
            if (event._dispatching)
              throw new DOMException(
                "The event is already being dispatched.",
                "InvalidStateError");
            event._begin(this);
            // Copy: a listener may add or remove listeners mid-dispatch.
            for (const item of (this._listeners.get(event.type) || []).slice()) {
              if (event._stopImmediate) break;
              if (item.once)
                this.removeEventListener(event.type, item.callback);
              if (typeof item.callback === "function")
                item.callback.call(this, event);
              else item.callback.handleEvent(event);
            }
            const handler = this["on" + event.type];
            if (!event._stopImmediate && typeof handler === "function")
              handler.call(this, event);
            event._end();
            return !event.defaultPrevented;
          }
        };
      }
      // The global scope is itself an EventTarget.
      if (typeof globalThis.addEventListener !== "function") {
        const globalTarget = new EventTarget();
        for (const name of
          ["addEventListener", "removeEventListener", "dispatchEvent"])
          globalThis[name] = globalTarget[name].bind(globalTarget);
      }
      if (!globalThis.MessageEvent) {
        globalThis.MessageEvent = class MessageEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.data = init.data;
            this.origin = String(init.origin || "");
            this.lastEventId = String(init.lastEventId || "");
          }
        };
      }
      if (!globalThis.CloseEvent) {
        globalThis.CloseEvent = class CloseEvent extends Event {
          constructor(type, init = {}) {
            super(type, init);
            this.code = Number(init.code || 0);
            this.reason = String(init.reason || "");
            this.wasClean = !!init.wasClean;
          }
        };
      }
      if (!globalThis.DOMException) {
        globalThis.DOMException = class DOMException extends Error {
          constructor(message = "", name = "Error") { super(message); this.name = name; }
        };
        // WebIDL legacy code constants, enumerable on both the interface
        // object and its prototype, in spec order.
        {
          const codes = [
            ["INDEX_SIZE_ERR", 1], ["DOMSTRING_SIZE_ERR", 2],
            ["HIERARCHY_REQUEST_ERR", 3], ["WRONG_DOCUMENT_ERR", 4],
            ["INVALID_CHARACTER_ERR", 5], ["NO_DATA_ALLOWED_ERR", 6],
            ["NO_MODIFICATION_ALLOWED_ERR", 7], ["NOT_FOUND_ERR", 8],
            ["NOT_SUPPORTED_ERR", 9], ["INUSE_ATTRIBUTE_ERR", 10],
            ["INVALID_STATE_ERR", 11], ["SYNTAX_ERR", 12],
            ["INVALID_MODIFICATION_ERR", 13], ["NAMESPACE_ERR", 14],
            ["INVALID_ACCESS_ERR", 15], ["VALIDATION_ERR", 16],
            ["TYPE_MISMATCH_ERR", 17], ["SECURITY_ERR", 18],
            ["NETWORK_ERR", 19], ["ABORT_ERR", 20],
            ["URL_MISMATCH_ERR", 21], ["QUOTA_EXCEEDED_ERR", 22],
            ["TIMEOUT_ERR", 23], ["INVALID_NODE_TYPE_ERR", 24],
            ["DATA_CLONE_ERR", 25],
          ];
          for (const [name, value] of codes) {
            const d = { value, writable: false, enumerable: true,
              configurable: false };
            Object.defineProperty(globalThis.DOMException, name, d);
            Object.defineProperty(globalThis.DOMException.prototype, name, d);
          }
        }
      }
      if (!globalThis.AbortSignal) {
        globalThis.AbortSignal = class AbortSignal extends EventTarget {
          // The Headers/Blob clone-poisoning brand: V8's structured
          // clone throws on functions, so a live signal reaches the
          // RPC lift instead of silently flattening to plain data.
          constructor() {
            super();
            this.aborted = false;
            this.reason = undefined;
            this.__celldHost = __rpcNoClone;
          }
          throwIfAborted() { if (this.aborted) throw this.reason; }
          static abort(reason = new DOMException("This operation was aborted", "AbortError")) {
            const c = new AbortController(); c.abort(reason); return c.signal;
          }
          static timeout(ms) {
            const c = new AbortController();
            setTimeout(() => c.abort(new DOMException(
              "The operation was aborted due to timeout", "TimeoutError",
            )), ms);
            return c.signal;
          }
          static any(signals) {
            const c = new AbortController();
            for (const signal of signals) {
              if (signal.aborted) { c.abort(signal.reason); break; }
              signal.addEventListener("abort", () => c.abort(signal.reason), { once: true });
            }
            return c.signal;
          }
        };
        globalThis.AbortController = class AbortController {
          constructor() { this.signal = new AbortSignal(); }
          abort(reason = new DOMException("This operation was aborted", "AbortError")) {
            __abortSignal(this.signal, reason);
          }
        };
      }
      if (!globalThis.Blob) {
        // Same clone-poisoning brand as Headers: an enumerable
        // function-valued property makes V8's structured clone throw, so
        // a Blob reaches the RPC lift instead of silently flattening.
        const __blobNoClone = () => {};
        globalThis.Blob = class Blob {
          constructor(parts = [], options = {}) {
            // size is assigned before type so both land in the order the
            // inspect output below reports them.
            if (options && options.endings !== undefined)
              throw new Error(
                "The 'endings' field on 'Options' is not implemented.");
            this.size = 0;
            // A type outside U+0020..U+007E is not a valid MIME type and is
            // dropped rather than stored.
            const rawType = String(options.type || "");
            this.type = /^[\u0020-\u007e]*$/.test(rawType)
              ? rawType.toLowerCase() : "";
            this.__celldHost = __blobNoClone;
            // Two passes. First convert every part in order — string
            // conversion runs user code (Symbol.toPrimitive), which may
            // resize a backing buffer. Buffers and views are carried through
            // as-is so a length-tracking view is measured *after* those side
            // effects, matching Workerd. Then allocate once and copy.
            //
            // The previous shape pushed every byte into a plain array with a
            // spread, costing roughly 8x the memory and exceeding the
            // argument limit on multi-megabyte parts.
            const sources = [];
            for (const part of parts) {
              if (part instanceof Blob) sources.push(part._bytes);
              else if (part instanceof ArrayBuffer ||
                       ArrayBuffer.isView(part)) sources.push(part);
              else sources.push(new TextEncoder().encode(String(part)));
            }
            const chunks = sources.map((source) =>
              source instanceof Uint8Array ? source
                : source instanceof ArrayBuffer ? new Uint8Array(source)
                  : new Uint8Array(
                    source.buffer, source.byteOffset, source.byteLength));
            let total = 0;
            for (const chunk of chunks) total += chunk.byteLength;
            const LIMIT = 134217728;
            if (total > LIMIT)
              throw new RangeError(
                `Blob size ${total} exceeds limit ${LIMIT}`);
            const bytes = new Uint8Array(total);
            let offset = 0;
            for (const chunk of chunks) {
              bytes.set(chunk, offset);
              offset += chunk.byteLength;
            }
            // Non-enumerable: the backing store is not part of the object's
            // observable shape (inspect, JSON, spread).
            Object.defineProperty(this, "_bytes", {
              value: bytes, writable: true, configurable: true,
            });
            this.size = total;
          }
          async arrayBuffer() { return this._bytes.slice().buffer; }
          async bytes() { return this._bytes.slice(); }
          async text() { return new TextDecoder().decode(this._bytes); }
          stream() {
            const bytes = this._bytes;
            return new ReadableStream({
              start(controller) {
                if (bytes.byteLength) controller.enqueue(bytes.slice());
                controller.close();
              },
            });
          }
          [Symbol.for("nodejs.util.inspect.custom")]() {
            return `Blob { size: ${this.size}, type: '${this.type}' }`;
          }
          slice(start = 0, end = this.size, type = "") {
            const norm = (n, fallback) => {
              n = n === undefined ? fallback : Number(n);
              return n < 0 ? Math.max(this.size + n, 0) : Math.min(n, this.size);
            };
            const a = norm(start, 0), b = norm(end, this.size);
            return new Blob(
              [this._bytes.subarray(a, Math.max(a, b))], { type });
          }
          get [Symbol.toStringTag]() { return "Blob"; }
        };
      }
      if (!globalThis.File) {
        // WebIDL-ish per Workerd: name is required, name/lastModified are
        // brand-checked prototype getters (enumerable, matching the
        // workers_api_getters_setters_on_prototype flag), and lastModified
        // coerces via ToNumber (throws for BigInt), NaN becoming 0.
        globalThis.File = class File extends Blob {
          #name;
          #lastModified;
          constructor(parts, name, options = {}) {
            if (arguments.length < 2)
              throw new TypeError(
                "Failed to construct 'File': 2 arguments required, but " +
                `only ${arguments.length} present.`);
            super(parts, options);
            this.#name = String(name);
            const lm = options == null ? undefined : options.lastModified;
            if (lm === undefined) this.#lastModified = Date.now();
            else {
              const n = +lm; // ToNumber: throws for BigInt, like WebIDL
              this.#lastModified = Number.isFinite(n) ? Math.trunc(n) : 0;
            }
          }
          get name() { return this.#name; }
          get lastModified() { return this.#lastModified; }
          get [Symbol.toStringTag]() { return "File"; }
          [Symbol.for("nodejs.util.inspect.custom")]() {
            return `File { name: '${this.name}', ` +
              `lastModified: ${this.lastModified}, size: ${this.size}, ` +
              `type: '${this.type}' }`;
          }
        };
        for (const key of ["name", "lastModified"]) {
          const desc =
            Object.getOwnPropertyDescriptor(File.prototype, key);
          desc.enumerable = true;
          Object.defineProperty(File.prototype, key, desc);
        }
      }
      if (!globalThis.FormData) {
      // Body -> FormData for multipart/form-data and
      // application/x-www-form-urlencoded. Kept out of the class so V8 only
      // pre-parses it; the body is compiled on first actual formData() call.
      globalThis.__parseFormData = (text, contentType) => {
        const ct = String(contentType || "");
        if (/^\s*application\/x-www-form-urlencoded/i.test(ct)) {
          const form = new FormData();
          for (const [key, value] of new URLSearchParams(text))
            form.append(key, value);
          return form;
        }
        if (!/^\s*multipart\/form-data/i.test(ct))
          throw new TypeError(
            "Unrecognized Content-Type header value. FormData can only " +
            "parse the following MIME types: multipart/form-data, " +
            "application/x-www-form-urlencoded");
        const found = /boundary\s*=\s*(?:"([^"]*)"|([^;]+))/i.exec(ct);
        if (!found)
          throw new TypeError(
            "No boundary was found in the multipart/form-data " +
            "Content-Type header.");
        const boundary = (found[1] !== undefined ? found[1] : found[2]).trim();
        const form = new FormData();
        const delimiter = "--" + boundary;
        // Parts are delimited by the boundary; the preamble before the first
        // delimiter and the epilogue after the closing one are ignored.
        const chunks = text.split(delimiter);
        for (let i = 1; i < chunks.length; i++) {
          let chunk = chunks[i];
          if (chunk.startsWith("--")) break; // closing delimiter
          chunk = chunk.replace(/^\r?\n/, "");
          const split = /\r?\n\r?\n/.exec(chunk);
          if (!split) continue;
          const rawHeaders = chunk.slice(0, split.index);
          // Trim the CRLF that belongs to the following delimiter.
          const body = chunk
            .slice(split.index + split[0].length)
            .replace(/\r?\n$/, "");
          let disposition = null;
          let type = "";
          for (const line of rawHeaders.split(/\r?\n/)) {
            const colon = line.indexOf(":");
            if (colon < 0) continue;
            const name = line.slice(0, colon).trim().toLowerCase();
            const value = line.slice(colon + 1).trim();
            if (name === "content-disposition") disposition = value;
            else if (name === "content-type") type = value;
          }
          if (disposition === null)
            throw new TypeError(
              "Content-Disposition header is required for each FormData " +
              "part.");
          const kind = disposition.split(";")[0].trim();
          if (kind.toLowerCase() !== "form-data")
            throw new TypeError(
              "Content-Disposition header for FormData part must have the " +
              "value \"form-data\", possibly followed by parameters. Got: " +
              "\"" + kind + "\"");
          const param = (key) => {
            const m = new RegExp(
              key + "\\s*=\\s*(?:\"((?:[^\"\\\\]|\\\\.)*)\"|([^;]*))", "i",
            ).exec(disposition);
            if (!m) return undefined;
            const raw = m[1] !== undefined ? m[1] : (m[2] || "").trim();
            if (/\\$/.test(raw.replace(/\\\\/g, "")))
              throw new TypeError(
                "Name or filename can't end with backslash");
            return raw.replace(/\\(.)/g, "$1");
          };
          const name = param("name");
          if (name === undefined)
            throw new TypeError(
              "Content-Disposition header for FormData part must have a " +
              "name parameter.");
          const filename = param("filename");
          if (filename === undefined) form.append(name, body);
          else
            form.append(
              name, new File([body], filename, { type: type || "" }));
        }
        return form;
      };
        // Spec entry conversion: strings stay strings; a Blob becomes a
        // File named "blob" (or `filename`); a File is renamed only when a
        // filename is supplied.
        const __formDataValue = (value, filename) => {
          if (!(value instanceof Blob)) return String(value);
          if (value instanceof File && filename === undefined) return value;
          return new File(
            [value],
            filename === undefined ? "blob" : String(filename),
            {
              type: value.type,
              lastModified:
                value instanceof File ? value.lastModified : undefined,
            },
          );
        };
        globalThis.FormData = class FormData {
          constructor() { this._entries = []; }
          append(name, value, filename) {
            this._entries.push(
              [String(name), __formDataValue(value, filename)]);
          }
          set(name, value, filename) {
            value = __formDataValue(value, filename);
            const key = String(name);
            // Spec: replace the first match in place, keeping its position,
            // and drop any later matches.
            const first = this._entries.findIndex(([k]) => k === key);
            if (first < 0) { this._entries.push([key, value]); return; }
            this._entries[first] = [key, value];
            for (let i = this._entries.length - 1; i > first; i--)
              if (this._entries[i][0] === key) this._entries.splice(i, 1);
          }
          get(name) {
            const row = this._entries.find(([key]) => key === String(name));
            return row ? row[1] : null;
          }
          getAll(name) {
            return this._entries.filter(([key]) => key === String(name)).map(([, value]) => value);
          }
          has(name) { return this._entries.some(([key]) => key === String(name)); }
          delete(name) {
            const key = String(name);
            // Splice in place: the iterators below read the live list, so the
            // array identity must survive a delete during iteration.
            for (let i = this._entries.length - 1; i >= 0; i--)
              if (this._entries[i][0] === key) this._entries.splice(i, 1);
          }
          // Iteration is live: the iterator holds an index and re-reads the
          // entry list, so entries appended during iteration are visited and
          // an exhausted iterator resumes if entries are added later. A
          // generator cannot do this — once it returns it is done forever.
          _iterate(pick) {
            const self = this;
            let index = 0;
            const iterator = {
              next() {
                if (index >= self._entries.length)
                  return { value: undefined, done: true };
                return { value: pick(self._entries[index++]), done: false };
              },
              [Symbol.iterator]() { return iterator; },
            };
            return iterator;
          }
          entries() { return this._iterate((e) => [e[0], e[1]]); }
          keys() { return this._iterate((e) => e[0]); }
          values() { return this._iterate((e) => e[1]); }
          [Symbol.iterator]() { return this.entries(); }
          forEach(callback, thisArg) {
            if (typeof callback !== "function")
              throw new TypeError(
                "Failed to execute 'forEach' on 'FormData': parameter 1 is " +
                "not of type 'Function'.");
            for (const [key, value] of this.entries())
              callback.call(thisArg, value, key, this);
          }
        };
      }
      // Node's Buffer lives in prelude/node_buffer.js, compiled
      // lazily (LAZY_GLOBALS / LAZY_MODULES) on first use.
      // Web API globals a real bundle references at module scope but that the
      // prelude doesn't provide. Stub as empty classes (guarded so we never
      // clobber a real prelude implementation). Enough to LOAD; runtime use of
      // an unimplemented one is a separate gap.
      for (const n of ["WebSocket", "EventTarget", "Event", "MessageEvent",
        "CloseEvent", "ErrorEvent", "EventSource", "MessageChannel",
        "MessagePort", "BroadcastChannel", "SubtleCrypto", "TransformStream",
        "ReadableStream", "WritableStream", "ReadableStreamDefaultReader",
        "WritableStreamDefaultWriter",
        "ByteLengthQueuingStrategy", "CountQueuingStrategy",
        "TextEncoderStream", "TextDecoderStream", "FileReader"]) {
        if (!globalThis[n]) globalThis[n] = class {};
      }
      globalThis.__sockets = new Map();
      globalThis.WebSocket = class WebSocket extends EventTarget {
        static READY_STATE_CONNECTING = 0;
        static READY_STATE_OPEN = 1;
        static READY_STATE_CLOSING = 2;
        static READY_STATE_CLOSED = 3;
        constructor(id) {
          super();
          this._id = Number(id);
          this._attachment = undefined;
          this._target = null;
          this._accepted = false;
          this._hibernatable = false;
          this._pending = [];
          // The other end of an in-isolate upgrade (a WebSocketPair served
          // over a same-script service binding); frames route to it
          // directly instead of through the host connection.
          this._loopback = null;
          this.readyState = 1;
          this.binaryType = "arraybuffer";
        }
        accept() { this._accepted = true; }
        send(data) {
          const text = typeof data === "string" ? data : JSON.stringify(data);
          if (this._loopback) {
            const peer = this._loopback;
            queueMicrotask(() => peer._dispatchMessage(text));
            return;
          }
          if (this._accepted && !this._target) {
            this._pending.push(["send", text]);
            return;
          }
          __ws_send(this._id, text);
        }
        close(code = 1000, reason = "") {
          this.readyState = 3;
          if (this._loopback) {
            const peer = this._loopback;
            queueMicrotask(() => peer._dispatchClose(code, reason, true));
            return;
          }
          if (this._accepted && !this._target) {
            this._pending.push(["close", code, reason]);
            return;
          }
          __ws_close(this._id, code, reason);
        }
        _flushPending() {
          const pending = this._pending.splice(0);
          for (const frame of pending) {
            if (frame[0] === "send") __ws_send(this._id, frame[1]);
            else __ws_close(this._id, frame[1], frame[2]);
          }
        }
        serializeAttachment(value) {
          this._attachment = value;
          __ws_attachment_set(this._id, JSON.stringify(value));
        }
        deserializeAttachment() { return this._attachment; }
        _dispatchMessage(data) {
          const event = new MessageEvent("message", { data });
          event._trust();
          this.dispatchEvent(event);
        }
        _dispatchClose(code, reason, wasClean) {
          this.readyState = WebSocket.READY_STATE_CLOSED;
          const event = new CloseEvent("close", { code, reason, wasClean });
          event._trust();
          this.dispatchEvent(event);
        }
      };
      globalThis.__makeSocket = (id) => new WebSocket(id);
      globalThis.__socketFromRow = (row) => {
        let ws = __sockets.get(Number(row.id));
        if (!ws) {
          ws = __makeSocket(row.id);
          __sockets.set(Number(row.id), ws);
        }
        ws._tags = row.tags || [];
        ws._hibernatable = true;
        if (row.attachment != null) {
          try { ws._attachment = JSON.parse(row.attachment); } catch { ws._attachment = undefined; }
        }
        return ws;
      };
      globalThis.WebSocketPair = function WebSocketPair() {
        const id = __ws_alloc();
        const client = __makeSocket(id);
        const server = __makeSocket(id);
        client._peer = server;
        server._peer = client;
        return { 0: client, 1: server };
      };
      if (!globalThis.performance)
        globalThis.performance = { now: () => Date.now(), timeOrigin: 0, mark() {}, measure() {} };
      if (!globalThis.navigator) globalThis.navigator = {
        userAgent: "Cloudflare-Workers", hardwareConcurrency: 1,
        language: "en", languages: ["en"],
      };
      if (!globalThis.queueMicrotask)
        globalThis.queueMicrotask = (f) => Promise.resolve().then(f);
      if (!globalThis.scheduler)
        globalThis.scheduler = {
          wait: (ms) => new Promise((resolve) => setTimeout(resolve, Number(ms) || 0)),
        };
      if (!globalThis.structuredClone) {
        globalThis.structuredClone = (value, options) => {
          const seen = new Map();
          const clone = (input) => {
            if (input === null || typeof input !== "object") return input;
            if (seen.has(input)) return seen.get(input);
            if (input instanceof Date) return new Date(input.getTime());
            if (input instanceof ArrayBuffer) return input.slice(0);
            if (ArrayBuffer.isView(input))
              return new input.constructor(input.buffer.slice(
                input.byteOffset, input.byteOffset + input.byteLength,
              ));
            if (input instanceof Map) {
              const out = new Map(); seen.set(input, out);
              for (const [k, v] of input) out.set(clone(k), clone(v));
              return out;
            }
            if (input instanceof Set) {
              const out = new Set(); seen.set(input, out);
              for (const v of input) out.add(clone(v));
              return out;
            }
            const out = Array.isArray(input) ? [] : Object.create(Object.getPrototypeOf(input));
            seen.set(input, out);
            for (const key of Reflect.ownKeys(input)) out[key] = clone(input[key]);
            return out;
          };
          const result = clone(value);
          // Transfer semantics: the source buffer is detached. The clone
          // above already copied its bytes, which is what the spec's
          // "transferred" clone observes.
          for (const item of (options && options.transfer) || []) {
            if (item instanceof ArrayBuffer) item.transfer();
          }
          return result;
        };
      }
      // Web Crypto is installed after the rest of the harness so the lifted
      // deno3 module can use DOMException, structuredClone, and Buffer.
      // `Buffer` is read at call time, which materializes the lazy global.
      const __zlibSync = (mode, data) => Buffer.from(JSON.parse(__zlib(
        mode,
        JSON.stringify(Array.from(Buffer.from(data))),
      )));
      globalThis.__zlibModule = {
        constants: {
          Z_NO_FLUSH: 0,
          Z_PARTIAL_FLUSH: 1,
          Z_SYNC_FLUSH: 2,
          Z_FULL_FLUSH: 3,
          Z_FINISH: 4,
          Z_BLOCK: 5,
        },
        gzipSync: (data, _options) => __zlibSync("gzip", data),
        gunzipSync: (data, _options) => __zlibSync("gunzip", data),
        deflateSync: (data, _options) => __zlibSync("deflate", data),
        inflateSync: (data, _options) => __zlibSync("inflate", data),
        deflateRawSync: (data, _options) => __zlibSync("deflateRaw", data),
        inflateRawSync: (data, _options) => __zlibSync("inflateRaw", data),
      };
      if (!globalThis.process) globalThis.process = {
        env: {}, platform: "linux", arch: "x64", version: "v20.0.0",
        versions: { node: "20.0.0" }, argv: [], cwd: () => "/",
        stdin: { fd: 0, isTTY: false },
        stdout: { fd: 1, isTTY: false, write: (s) => { __log(String(s)); return true; } },
        stderr: { fd: 2, isTTY: false, write: (s) => { __log(String(s)); return true; } },
        nextTick: (f, ...a) => queueMicrotask(() => f(...a)),
        on() {}, once() {}, off() {}, emit() {}, hrtime: () => [0, 0],
      };
      globalThis.process.exit = (code = 0) => {
        const actorScope = __actorEventStack[__actorEventStack.length - 1] || "";
        if (actorScope) {
          const instance = __cell.instances[actorScope];
          if (instance?.__celldState)
            instance.__celldState._resetAfterConcurrencyFailure();
        }
        __process_exit(Number(code) || 0, actorScope);
      };
      globalThis.process.getBuiltinModule =
        (id) => __builtin_module(String(id));
      if (!globalThis.global) globalThis.global = globalThis;
      const __eventStack = [];
      globalThis.__registerWaitUntil = (promise) => {
        const event = __eventStack[__eventStack.length - 1];
        const tracked = Promise.resolve(promise).catch((error) => {
          console.error("waitUntil rejected", error);
        });
        if (event) event.waitUntil.push(tracked);
      };
      // `props` are the per-stub props a loopback service stub carries
      // (ctx.props); `exports` is built once, on first access.
      const __defaultProps = {};
      globalThis.__beginEvent = (props = __defaultProps) => {
        const event = { waitUntil: [] };
        __eventStack.push(event);
        return {
          waitUntil: globalThis.__registerWaitUntil,
          passThroughOnException() {},
          abort: __ctxAbortCurrent,
          props,
          get exports() { return __ctxExports(); },
        };
      };
      globalThis.__endEvent = () => {
        const event = __eventStack.pop();
        if (!event || event.waitUntil.length === 0) return null;
        return Promise.allSettled(event.waitUntil);
      };
      // fs stub that behaves like a no-filesystem env: reads throw ENOENT and
      // existsSync is false, so the common `try { readFileSync } catch (ENOENT)`
      // fallbacks in real deps (e.g. pi-agent config) take their default path.
      const __enoent = () => { const e = new Error("ENOENT: no filesystem"); e.code = "ENOENT"; throw e; };
      globalThis.__fs = new Proxy({}, { get: (_t, p) => {
        if (p === "existsSync") return () => false;
        if (["readFileSync", "readdirSync", "statSync", "lstatSync", "realpathSync", "readlinkSync"].includes(p)) return __enoent;
        return globalThis.__nodeStub;
      }});
      const __bridgeResponseStream = (body, requestControllers) => {
        const streamId = __response_stream_create();
        const pump = (async () => {
          const reader = body.getReader();
          const consumerClosed = __response_stream_closed(streamId)
            .then((status) => status === "cancelled"
              ? { consumerClosed: true }
              : new Promise(() => {}));
          const cancelProducer = async () => {
            const reason = new Error("The client has disconnected");
            for (const controller of requestControllers || []) {
              if (!controller.signal.aborted) controller.abort(reason);
            }
            try {
              await reader.cancel(reason);
            } catch {}
            await __response_stream_close(streamId, "");
          };
          try {
            for (;;) {
              const result = await Promise.race([
                reader.read().then((read) => ({ read })),
                consumerClosed,
              ]);
              if (result.consumerClosed) {
                await cancelProducer();
                return;
              }
              if (result.read.done) {
                await __response_stream_close(streamId, "");
                return;
              }
              const bytes = __bodyBytes(result.read.value);
              for (let offset = 0; offset < bytes.byteLength; offset += 64 * 1024) {
                await __response_stream_write(
                  streamId,
                  bytes.subarray(offset, offset + 64 * 1024),
                );
              }
            }
          } catch (error) {
            if (String(error).includes("response stream consumer canceled")) {
              await cancelProducer();
              return;
            }
            await __response_stream_close(streamId, String(error));
          }
        })();
        globalThis.__registerWaitUntil(pump);
        return streamId;
      };
      globalThis.__readResponse = (r) => {
        if (!(r instanceof Response)) {
          return {
            status: 200,
            bodyBytes: new TextEncoder().encode(String(r)),
            bodyStreamId: 0,
            headersJson: "[]",
            wsTargetJson: "null",
          };
        }
        const bodyStreamId = r._bodyBytes === null
          ? typeof r.body?.__celldStreamId === "number" &&
              !r.__celldRequestControllers
            ? r.body.__celldStreamId
            : __bridgeResponseStream(
              r.body,
              r.__celldRequestControllers,
            )
          : 0;
        if (bodyStreamId) {
          return {
            status: r.status,
            bodyBytes: new Uint8Array(),
            bodyStreamId,
            headersJson: JSON.stringify(Array.from(r.headers)),
            wsTargetJson: JSON.stringify(
              r._wsTarget || (r.webSocket && r.webSocket._target) || null,
            ),
          };
        }
        const bytes = r._bodyBytes;
        return {
          status: r.status,
          bodyBytes: bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes),
          bodyStreamId: 0,
          headersJson: JSON.stringify(Array.from(r.headers)),
          wsTargetJson: JSON.stringify(
            r._wsTarget || (r.webSocket && r.webSocket._target) || null,
          ),
        };
      };
    "#;
    let code = v8::String::new(scope, boot).unwrap();
    let s = v8::Script::compile(scope, code, None).ok_or_else(|| anyhow!("boot compile"))?;
    s.run(scope).ok_or_else(|| anyhow!("boot run"))?;
    let crypto = v8::String::new(scope, include_str!("../prelude/crypto.js")).unwrap();
    let script = v8::Script::compile(scope, crypto, None)
        .ok_or_else(|| anyhow!("crypto prelude compile"))?;
    script.run(scope).ok_or_else(|| anyhow!("crypto prelude run"))?;
    Ok(())
}

#[cfg(test)]
fn init_engine_for_tests() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        v8::V8::set_flags_from_string("--expose-gc");
        Engine::init();
    });
}

#[cfg(test)]
mod smoke_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);

    /// What one isolate costs to stand up — the number every addition to
    /// the prelude, the harness or the op table has to answer to. Ignored
    /// by default; run it as a controlled A/B (the same tree with and
    /// without a change), never as a before/after across a session:
    /// machine drift is larger than most changes being measured.
    ///
    ///     cargo test -p celld isolate_load_cost -- --ignored --nocapture
    #[test]
    #[ignore]
    fn isolate_load_cost() {
        init_engine_for_tests();
        asyncrt::init();
        let script =
            r#"export default { fetch() { return new Response("ok"); } };"#;
        let mut rounds = Vec::new();
        for _ in 0..5 {
            let start = std::time::Instant::now();
            for _ in 0..60 {
                Worker::load(script, "bench", &[], &[], &[], None, &[], &[],
                             "test-node", &[], Compat::default())
                    .expect("load");
            }
            rounds.push(start.elapsed().as_micros() / 60);
        }
        rounds.sort_unstable();
        println!("load: median={}us rounds={rounds:?}", rounds[2]);
    }

    #[test]
    fn raw_v8_durable_object_storage_smoke() {
        init_engine_for_tests();
        asyncrt::init();
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("PublicSmokeDO:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-public-js-smoke-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open smoke database");
        let script = r#"
          import { DurableObject } from "cloudflare:workers";
          export class PublicSmokeDO extends DurableObject {
            async ping(value) {
              await this.ctx.storage.put({});
              if (await this.ctx.storage.delete([]) !== 0)
                throw new Error("empty delete count");
              value = await this.ctx.blockConcurrencyWhile(() =>
                this.ctx.blockConcurrencyWhile(() => value)
              );
              const sql = this.ctx.storage.sql;
              sql.exec("CREATE TABLE IF NOT EXISTS smoke(value INTEGER)");
              sql.exec("INSERT INTO smoke VALUES (?)", value);
              return sql.exec("SELECT value FROM smoke").one().value;
            }
          }
          export default { fetch() { return new Response("ok"); } };
        "#;
        let mut worker = Worker::load(
            script,
            "public-smoke-script",
            &["PublicSmokeDO".to_string()],
            &[("NS".to_string(), "PublicSmokeDO".to_string())],
            &[],
            None,
            &[],
            std::slice::from_ref(&scope),
            "test-node",
            &[],
            Compat::default(),
        )
        .expect("load smoke worker");
        let (_sender, receiver) = std::sync::mpsc::channel();
        assert_eq!(
            worker
                .dispatch_rpc(&scope, "ping", "[42]", &receiver)
                .expect("dispatch smoke RPC"),
            "42",
        );

        drop(worker);
        storage::close(&scope);
        let _ = std::fs::remove_file(&path);
        let path = path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }

    #[test]
    fn raw_v8_durable_object_routing_error_surface() {
        init_engine_for_tests();
        asyncrt::init();
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("RoutingErrorDO:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-public-routing-error-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open routing-error database");
        let script = r#"
          import { DurableObject } from "cloudflare:workers";
          export class RoutingErrorDO extends DurableObject {
            probe() {
              const marker = "__CELLS_DO_ROUTING_ERROR__:";
              const error = __durableObjectRoutingError(new Error(
                marker + JSON.stringify({
                  scope: "RoutingErrorDO:abc",
                  owner: "10.0.0.1:8080",
                }),
              ));
              return {
                instance: error instanceof DurableObjectRoutingError,
                name: error.name,
                code: error.code,
                retryable: error.retryable,
                message: error.message,
                scope: error.scope,
                owner: error.owner,
              };
            }
          }
          export default { fetch() { return new Response("ok"); } };
        "#;
        let mut worker = Worker::load(
            script,
            "routing-error-script",
            &["RoutingErrorDO".to_string()],
            &[("NS".to_string(), "RoutingErrorDO".to_string())],
            &[],
            None,
            &[],
            std::slice::from_ref(&scope),
            "test-node",
            &[],
            Compat::default(),
        )
        .expect("load routing-error worker");
        let (_sender, receiver) = std::sync::mpsc::channel();
        let got: serde_json::Value = serde_json::from_str(
            &worker
                .dispatch_rpc(&scope, "probe", "[]", &receiver)
                .expect("dispatch routing-error probe"),
        )
        .expect("routing-error probe is JSON");
        assert_eq!(got["instance"], true);
        assert_eq!(got["name"], "DurableObjectRoutingError");
        assert_eq!(got["code"], "owner_unreachable");
        assert_eq!(got["retryable"], true);
        assert_eq!(
            got["message"],
            "The Durable Object owner is currently unreachable",
        );
        assert_eq!(got["scope"], "RoutingErrorDO:abc");
        assert_eq!(got["owner"], "10.0.0.1:8080");

        drop(worker);
        storage::close(&scope);
        let _ = std::fs::remove_file(&path);
        let path = path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }

    /// A service-binding caller that disconnects must reach the *target's*
    /// `request.signal`, so a hanging handler stops instead of running to
    /// completion. Proven by timing: the handler would otherwise sit on a five
    /// second timer.
    #[test]
    fn service_target_request_aborts_mid_flight() {
        init_engine_for_tests();
        asyncrt::init();
        let script = r#"
          globalThis.__abortSeen = false;
          export default {
            async fetch(request) {
              await new Promise((resolve) => {
                request.signal.addEventListener("abort", () => {
                  globalThis.__abortSeen = true;
                  resolve();
                }, { once: true });
                setTimeout(resolve, 5000);
              });
              return new Response(request.signal.aborted ? "aborted" : "timeout");
            },
          };
        "#;
        let mut worker = Worker::load(
            script, "abort-script", &[], &[], &[], None, &[], &[], "test-node",
            &[], Compat::default(),
        )
        .expect("load abort worker");

        let request_id = next_request_id();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            abort_request(request_id);
        });

        let (reply, result) = tokio::sync::oneshot::channel();
        let started = std::time::Instant::now();
        worker
            .fetch_and_reply_id(
                "https://internal/hang", "GET", "", &[], Some(request_id), reply,
            )
            .expect("dispatch hanging fetch");
        let outcome = result.blocking_recv().expect("reply channel");
        let elapsed = started.elapsed();
        let outcome_description = match &outcome {
            Ok(response) => format!("Ok(status={})", response.status),
            Err(error) => format!("Err({error:#})"),
        };

        // Well under the handler's own 5s timer: the abort, not the timeout,
        // ended it.
        assert!(
            elapsed < std::time::Duration::from_secs(3),
            "abort did not reach the target: took {elapsed:?}; {outcome_description}",
        );
        // The run loop reports the cancellation rather than a response.
        assert!(outcome.is_err(), "cancelled request should not reply normally");
        let context_g = worker.context.clone();
        v8::scope!(let hs, &mut worker.isolate);
        let context = v8::Local::new(hs, context_g);
        let scope = &mut v8::ContextScope::new(hs, context);
        let key = v8::String::new(scope, "__abortSeen").unwrap();
        let seen = context
            .global(scope)
            .get(scope, key.into())
            .expect("abort observation");
        assert!(
            seen.boolean_value(scope),
            "the target request.signal did not fire; took {elapsed:?}; {outcome_description}",
        );
    }

    /// `entrypoint = "Name"` turns the binding into an RPC stub over that
    /// class. Real arguments and return values, not an HTTP round trip.
    #[test]
    fn service_binding_entrypoint_rpc() {
        init_engine_for_tests();
        asyncrt::init();
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("EntryDO:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-entry-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open entrypoint database");
        let script = r#"
          import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";
          export class Greeter extends WorkerEntrypoint {
            fetch() { return new Response("from Greeter"); }
            greet(name, punctuation) {
              return { hello: name + punctuation, hasEnv: !!this.env };
            }
            async slow(value) { return value * 2; }
            notAFunction = 5;
          }
          export class EntryDO extends DurableObject {
            async probe() {
              const out = {};
              // fetch() on an entrypoint-bound binding must reach the
              // entrypoint's own handler, not the module default export.
              out.entrypointFetch =
                await (await this.env.AUTH.fetch("https://internal/")).text();
              out.greet = await this.env.AUTH.greet("world", "!");
              out.slow = await this.env.AUTH.slow(21);
              // fetch() stays available alongside the RPC methods.
              out.hasFetch = typeof this.env.AUTH.fetch === "function";
              // A stub must never look like a promise.
              out.notThenable = this.env.AUTH.then === undefined;
              try {
                await this.env.AUTH.missing();
                out.missing = "resolved";
              } catch (error) {
                out.missing = String(error && error.message);
              }
              return out;
            }
          }
          export default { fetch() { return new Response("ok"); } };
        "#;
        let config = std::sync::Arc::new(
            WorkerConfig::new(
                script.to_string(),
                "entry-script".to_string(),
                vec!["EntryDO".to_string()],
                vec![("NS".to_string(), "EntryDO".to_string())],
                Vec::new(),
                None,
                Vec::new(),
                "test-node".to_string(),
                Vec::new(),
                Compat::default(),
            )
            .with_services(vec![(
                "AUTH".to_string(),
                "entry-script".to_string(),
                Some("Greeter".to_string()),
            )]),
        );
        let mut worker =
            Worker::load_config(config, std::slice::from_ref(&scope))
                .expect("load entrypoint worker");
        let (_sender, receiver) = std::sync::mpsc::channel();
        let got: serde_json::Value = serde_json::from_str(
            &worker
                .dispatch_rpc(&scope, "probe", "[]", &receiver)
                .expect("dispatch probe"),
        )
        .expect("probe result is JSON");
        assert_eq!(got["entrypointFetch"], "from Greeter");
        assert_eq!(got["greet"]["hello"], "world!");
        assert_eq!(got["greet"]["hasEnv"], true);
        assert_eq!(got["slow"], 42);
        assert_eq!(got["hasFetch"], true);
        assert_eq!(got["notThenable"], true);
        // Workerd's canonical message for an unknown entrypoint RPC method.
        assert_eq!(
            got["missing"],
            "The RPC receiver does not implement the method \"missing\"."
        );

        drop(worker);
        storage::close(&scope);
        let _ = std::fs::remove_file(&path);
        let path = path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }

    /// Lazy globals arrive fully formed, and runtime plumbing stays out of
    /// the way of a bundle that walks `globalThis`.
    #[test]
    fn identity_transform_stream_and_hidden_internals() {
        init_engine_for_tests();
        asyncrt::init();
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("LazyDO:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-lazy-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open lazy-global database");
        let script = r#"
          import { DurableObject } from "cloudflare:workers";
          export class LazyDO extends DurableObject {
            async probe() {
              const out = {};
              // A subclass of TransformStream, so the base is not an
              // instance of it.
              out.subclass = new IdentityTransformStream() instanceof
                TransformStream;
              out.notBase = !(new TransformStream() instanceof
                IdentityTransformStream);
              const { readable, writable } = new IdentityTransformStream();
              const writer = writable.getWriter();
              const reader = readable.getReader();
              const [, first] = await Promise.all([
                writer.write(new TextEncoder().encode("hi")),
                reader.read(),
              ]);
              out.passthrough = new TextDecoder().decode(first.value);
              // The writable side is bytes only.
              const bytesOnly = new IdentityTransformStream();
              bytesOnly.readable.getReader().read().catch(() => {});
              out.rejectsStrings = await bytesOnly.writable.getWriter()
                .write("nope").then(() => "resolved", (e) => e.name);
              // A FixedLengthStream that never sees its bytes errors on
              // close rather than closing short.
              const fixed = new FixedLengthStream(8);
              fixed.readable.getReader().read().catch(() => {});
              const short = fixed.writable.getWriter();
              await short.write(new Uint8Array(4));
              out.shortClose = await short.close().then(
                () => "resolved", (e) => e.message);
              // Runtime internals must not show up in a `for…in` walk of
              // the globals: one of them used to abort the actor when
              // constructed.
              out.hiddenOps = Object.keys(globalThis)
                .filter((k) => k.startsWith("__cell") ||
                               k.startsWith("__actor")).length;
              return out;
            }
          }
          export default { fetch() { return new Response("ok"); } };
        "#;
        let mut worker = Worker::load(
            script, "lazy-script", &["LazyDO".to_string()],
            &[("NS".to_string(), "LazyDO".to_string())], &[], None, &[],
            std::slice::from_ref(&scope), "test-node", &[],
            Compat::default(),
        )
        .expect("load lazy-global worker");
        let (_sender, receiver) = std::sync::mpsc::channel();
        let got: serde_json::Value = serde_json::from_str(
            &worker
                .dispatch_rpc(&scope, "probe", "[]", &receiver)
                .expect("dispatch probe"),
        )
        .expect("probe result is JSON");
        assert_eq!(got["subclass"], true);
        assert_eq!(got["notBase"], true);
        assert_eq!(got["passthrough"], "hi");
        assert_eq!(got["rejectsStrings"], "TypeError");
        assert_eq!(
            got["shortClose"],
            "FixedLengthStream did not see all expected bytes before close().",
        );
        assert_eq!(got["hiddenOps"], 0);

        drop(worker);
        storage::close(&scope);
        let _ = std::fs::remove_file(&path);
        let path = path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }

    /// A binding targeting this same script runs the handler in this isolate
    /// rather than crossing to a pool thread. Proven by module state the
    /// caller can observe: a pool thread would be a different isolate and
    /// would not see the mutation.
    #[test]
    fn self_service_binding_runs_in_isolate() {
        init_engine_for_tests();
        asyncrt::init();
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("SelfSvcDO:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-self-svc-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open self service binding database");
        let script = r#"
          import { DurableObject } from "cloudflare:workers";
          let touched = 0;
          export class SelfSvcDO extends DurableObject {
            async probe() {
              const before = touched;
              const res = await this.env.SELF.fetch("https://internal/ping");
              return {
                body: await res.text(),
                status: res.status,
                // Same isolate ⇒ the handler's mutation is visible here.
                sameIsolate: touched === before + 1,
              };
            }
            async probeRecursion() {
              try {
                await this.env.SELF.fetch("https://internal/recurse");
                return "resolved";
              } catch (error) {
                return String(error && error.message);
              }
            }
          }
          export default {
            async fetch(request) {
              touched++;
              const url = new URL(request.url);
              if (url.pathname === "/recurse")
                return await __cell.env.SELF.fetch(request);
              return new Response("pong");
            },
          };
        "#;
        let config = std::sync::Arc::new(
            WorkerConfig::new(
                script.to_string(),
                "self-svc-script".to_string(),
                vec!["SelfSvcDO".to_string()],
                vec![("NS".to_string(), "SelfSvcDO".to_string())],
                Vec::new(),
                None,
                Vec::new(),
                "test-node".to_string(),
                Vec::new(),
                Compat::default(),
            )
            .with_services(vec![(
                "SELF".to_string(),
                "self-svc-script".to_string(),
                None,
            )]),
        );
        let mut worker =
            Worker::load_config(config, std::slice::from_ref(&scope))
                .expect("load self service binding worker");
        let (_sender, receiver) = std::sync::mpsc::channel();
        let got: serde_json::Value = serde_json::from_str(
            &worker
                .dispatch_rpc(&scope, "probe", "[]", &receiver)
                .expect("dispatch probe"),
        )
        .expect("probe result is JSON");
        assert_eq!(got["body"], "pong");
        assert_eq!(got["status"], 200);
        assert_eq!(got["sameIsolate"], true);

        // Unbounded self-recursion must be refused rather than exhausting the
        // stack.
        let recursion: serde_json::Value = serde_json::from_str(
            &worker
                .dispatch_rpc(&scope, "probeRecursion", "[]", &receiver)
                .expect("dispatch recursion probe"),
        )
        .expect("recursion result is JSON");
        assert_eq!(
            recursion,
            "Service binding recursion limit exceeded (8)",
        );

        drop(worker);
        storage::close(&scope);
        let _ = std::fs::remove_file(&path);
        let path = path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }

    /// A service binding surfaces on `env` as a Fetcher. The dispatch itself
    /// needs the router in `main`, so this asserts the binding's shape and
    /// that an unrouted call rejects rather than silently resolving — the
    /// failure mode that would make a missing target look like success.
    #[test]
    fn service_binding_surfaces_on_env() {
        init_engine_for_tests();
        asyncrt::init();
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("SvcDO:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-svc-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open service binding database");
        let script = r#"
          import { DurableObject } from "cloudflare:workers";
          export class SvcDO extends DurableObject {
            async probe() {
              const binding = this.env.AUTH;
              const shape = {
                present: binding !== undefined,
                hasFetch: typeof binding.fetch === "function",
              };
              try {
                await binding.fetch("https://internal/verify");
                shape.call = "resolved";
              } catch (error) {
                shape.call = "rejected";
              }
              // An already-aborted signal must surface the signal's reason,
              // not a generic dispatch failure, and must not hang.
              const controller = new AbortController();
              controller.abort(new Error("gone"));
              try {
                await binding.fetch(new Request("https://internal/verify", {
                  signal: controller.signal,
                }));
                shape.aborted = "resolved";
              } catch (error) {
                shape.aborted = String(error && error.message);
              }
              return shape;
            }
          }
          export default { fetch() { return new Response("ok"); } };
        "#;
        let config = std::sync::Arc::new(
            WorkerConfig::new(
                script.to_string(),
                "svc-script".to_string(),
                vec!["SvcDO".to_string()],
                vec![("NS".to_string(), "SvcDO".to_string())],
                Vec::new(),
                None,
                Vec::new(),
                "test-node".to_string(),
                Vec::new(),
                Compat::default(),
            )
            .with_services(vec![(
                "AUTH".to_string(),
                "auth-worker".to_string(),
                None,
            )]),
        );
        let mut worker =
            Worker::load_config(config, std::slice::from_ref(&scope))
                .expect("load service binding worker");
        let (_sender, receiver) = std::sync::mpsc::channel();
        let raw = worker
            .dispatch_rpc(&scope, "probe", "[]", &receiver)
            .expect("dispatch probe");
        let got: serde_json::Value =
            serde_json::from_str(&raw).expect("probe result is JSON");
        assert_eq!(got["present"], true);
        assert_eq!(got["hasFetch"], true);
        // No router is installed in this test, so the call must reject.
        assert_eq!(got["call"], "rejected");
        // The caller's abort reason wins over the dispatch failure.
        assert_eq!(got["aborted"], "gone");

        drop(worker);
        storage::close(&scope);
        let _ = std::fs::remove_file(&path);
        let path = path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }

    /// `node:assert` must actually throw. Before it was implemented, the
    /// module resolved to the `__nodeStub` pass-through proxy, so every
    /// assertion silently succeeded — any conformance suite importing it
    /// (all of Workerd's Web-platform tests do) would have passed vacuously.
    /// Each case records "pass" (no throw), "assert" (AssertionError), or
    /// "error" (some other throw).
    #[test]
    fn node_assert_enforces_assertions() {
        init_engine_for_tests();
        asyncrt::init();
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let scope = format!("AssertDO:{sequence}");
        let path = std::env::temp_dir().join(format!(
            "cells-assert-{}-{sequence}.sqlite",
            std::process::id(),
        ));
        storage::open(&scope, path.to_str().expect("temporary path is UTF-8"))
            .expect("open assert database");
        let script = r#"
          import assert, {
            strictEqual, notStrictEqual, deepStrictEqual, ok, throws,
            rejects, match, fail, AssertionError,
          } from "node:assert";
          import { DurableObject } from "cloudflare:workers";
          const check = async (f) => {
            try { await f(); return "pass"; } catch (e) {
              return e instanceof AssertionError || e.name === "AssertionError"
                ? "assert" : "error";
            }
          };
          export class AssertDO extends DurableObject {
            async run() {
              const r = {};
              // Must PASS.
              r.okTrue = await check(() => ok(1));
              r.strictSame = await check(() => strictEqual("a", "a"));
              r.nanIsNan = await check(() => strictEqual(NaN, NaN));
              r.notStrict = await check(() => notStrictEqual(1, 2));
              r.deepNested = await check(() =>
                deepStrictEqual({ a: [1, { b: 2 }] }, { a: [1, { b: 2 }] }));
              r.deepMap = await check(() =>
                deepStrictEqual(new Map([["a", 1]]), new Map([["a", 1]])));
              r.deepSetUnordered = await check(() =>
                deepStrictEqual(new Set([1, 2]), new Set([2, 1])));
              r.deepDate = await check(() =>
                deepStrictEqual(new Date(5), new Date(5)));
              r.deepBytes = await check(() =>
                deepStrictEqual(new Uint8Array([1, 2]), new Uint8Array([1, 2])));
              r.deepRegExp = await check(() => deepStrictEqual(/x/g, /x/g));
              r.throwsCtor = await check(() =>
                throws(() => { throw new TypeError("boom"); }, TypeError));
              r.throwsShape = await check(() =>
                throws(() => { throw new Error("boom"); }, { message: "boom" }));
              r.rejectsThrown = await check(() =>
                rejects(async () => { throw new Error("x"); }));
              r.matchHit = await check(() => match("hello", /ell/));
              r.assertTrue = await check(() => assert(true));
              // Must FAIL with AssertionError.
              r.okFalse = await check(() => ok(0));
              r.strictDiff = await check(() => strictEqual(1, 2));
              r.signedZero = await check(() => strictEqual(0, -0));
              r.strictTypes = await check(() => strictEqual(1, "1"));
              r.deepValueDiff = await check(() =>
                deepStrictEqual({ a: 1 }, { a: 2 }));
              r.deepTypeCoerce = await check(() =>
                deepStrictEqual({ a: 1 }, { a: "1" }));
              r.deepExtraKey = await check(() =>
                deepStrictEqual({ a: 1 }, { a: 1, b: 2 }));
              r.deepMapDiff = await check(() =>
                deepStrictEqual(new Map([["a", 1]]), new Map([["a", 2]])));
              r.deepBytesDiff = await check(() =>
                deepStrictEqual(new Uint8Array([1, 2]), new Uint8Array([1, 3])));
              r.deepDateDiff = await check(() =>
                deepStrictEqual(new Date(5), new Date(6)));
              r.throwsNothing = await check(() => throws(() => {}));
              r.rejectsResolved = await check(() => rejects(async () => 1));
              r.matchMiss = await check(() => match("hello", /zzz/));
              r.failAlways = await check(() => fail("nope"));
              r.assertFalse = await check(() => assert(false));
              // A non-assertion throw must surface unchanged, and a `throws`
              // whose matcher does not match must rethrow the original.
              r.throwsWrongCtor = await check(() =>
                throws(() => { throw new TypeError("x"); }, RangeError));
              // Circular structures must terminate rather than recurse away.
              const a = { v: 1 }; a.self = a;
              const b = { v: 1 }; b.self = b;
              r.deepCircular = await check(() => deepStrictEqual(a, b));
              return r;
            }
          }
          export default { fetch() { return new Response("ok"); } };
        "#;
        let mut worker = Worker::load(
            script,
            "assert-script",
            &["AssertDO".to_string()],
            &[("NS".to_string(), "AssertDO".to_string())],
            &[],
            None,
            &[],
            std::slice::from_ref(&scope),
            "test-node",
            &[],
            Compat::default(),
        )
        .expect("load assert worker");
        let (_sender, receiver) = std::sync::mpsc::channel();
        let raw = worker
            .dispatch_rpc(&scope, "run", "[]", &receiver)
            .expect("dispatch assert RPC");
        let got: serde_json::Value =
            serde_json::from_str(&raw).expect("assert result is JSON");

        let passes = [
            "okTrue", "strictSame", "nanIsNan", "notStrict", "deepNested",
            "deepMap", "deepSetUnordered", "deepDate", "deepBytes",
            "deepRegExp", "throwsCtor", "throwsShape", "rejectsThrown",
            "matchHit", "assertTrue", "deepCircular",
        ];
        let failures = [
            "okFalse", "strictDiff", "signedZero", "strictTypes",
            "deepValueDiff", "deepTypeCoerce", "deepExtraKey", "deepMapDiff",
            "deepBytesDiff", "deepDateDiff", "throwsNothing",
            "rejectsResolved", "matchMiss", "failAlways", "assertFalse",
        ];
        for key in passes {
            assert_eq!(got[key], "pass", "{key} should not have thrown");
        }
        for key in failures {
            assert_eq!(got[key], "assert", "{key} should be an AssertionError");
        }
        // The original TypeError propagates; it is not swallowed or reshaped.
        assert_eq!(got["throwsWrongCtor"], "error");

        drop(worker);
        storage::close(&scope);
        let _ = std::fs::remove_file(&path);
        let path = path.to_string_lossy();
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
    }
}

#[cfg(all(test, feature = "private-tests"))]
mod private_runtime_tests {
    include!(env!("CELLS_PRIVATE_JS_RUNTIME_TESTS"));
}

#[cfg(all(test, feature = "private-tests"))]
mod private_web_platform_tests {
    include!(env!("CELLS_PRIVATE_WEB_PLATFORM_TESTS"));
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

/// Populate `cloudflare:workers` `exports` with the worker module's own exports:
/// a Durable Object class is exposed as its namespace (idFromName/get/RPC), any
/// other export by value. `default` is omitted (it is the fetch entrypoint, not
/// an importable export). Mirrors Workerd's `import { exports }` surface.
fn populate_cf_exports(
    scope: &mut v8::PinScope,
    ns: v8::Local<v8::Object>,
    do_classes: &[String],
) -> Result<()> {
    let context = scope.get_current_context();
    let global = context.global(scope);
    let cf = global
        .get(scope, v8::String::new(scope, "__cf").unwrap().into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing __cf runtime state"))?;
    let exports = cf
        .get(scope, v8::String::new(scope, "exports").unwrap().into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing __cf.exports"))?;
    let cell = global
        .get(scope, v8::String::new(scope, "__cell").unwrap().into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing __cell runtime state"))?;
    let make_ns: v8::Local<v8::Function> = cell
        .get(scope, v8::String::new(scope, "makeNamespace").unwrap().into())
        .and_then(|value| value.try_into().ok())
        .ok_or_else(|| anyhow!("missing __cell.makeNamespace"))?;
    let do_set: std::collections::HashSet<&str> =
        do_classes.iter().map(String::as_str).collect();
    let names = ns
        .get_own_property_names(scope, Default::default())
        .ok_or_else(|| anyhow!("no module export names"))?;
    for index in 0..names.length() {
        let name_value = names.get_index(scope, index).unwrap();
        let name = name_value.to_rust_string_lossy(scope);
        if name == "default" {
            continue;
        }
        let export_value = if do_set.contains(name.as_str()) {
            let arg = v8::String::new(scope, &name).unwrap().into();
            make_ns
                .call(scope, cell.into(), &[arg])
                .ok_or_else(|| anyhow!("makeNamespace({name}) failed"))?
        } else {
            ns.get(scope, name_value).ok_or_else(|| anyhow!("export {name}"))?
        };
        let key = v8::String::new(scope, &name).unwrap();
        exports.set(scope, key.into(), export_value);
    }
    Ok(())
}

fn inject_namespace_keys(
    scope: &mut v8::PinScope,
    script_name: &str,
    do_classes: &[String],
) -> Result<()> {
    let context = scope.get_current_context();
    let global = context.global(scope);
    let cell_key = v8::String::new(scope, "__cell").unwrap();
    let cell = global
        .get(scope, cell_key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing __cell runtime state"))?;
    let keys_key = v8::String::new(scope, "namespaceKeys").unwrap();
    let keys = cell
        .get(scope, keys_key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing Durable Object namespace registry"))?;
    let script_key = v8::String::new(scope, "script").unwrap();
    let script_value = v8::String::new(scope, script_name).unwrap();
    cell.set(scope, script_key.into(), script_value.into());
    for class_name in do_classes {
        let class_key = v8::String::new(scope, class_name).unwrap();
        let namespace_key = format!(
            "cells:v1:{}:{script_name}:{class_name}",
            script_name.len(),
        );
        let namespace_key = v8::String::new(scope, &namespace_key).unwrap();
        if !keys
            .set(scope, class_key.into(), namespace_key.into())
            .unwrap_or(false)
        {
            anyhow::bail!("could not register namespace key for {class_name}");
        }
    }
    Ok(())
}

/// `globalThis.Cloudflare.compatibilityFlags`. Only flags Cells actually
/// honours are listed; a flag Cells does not model is absent (falsy) rather
/// than reported as enabled.
///
/// Built through the V8 object API rather than by compiling a snippet: this
/// runs on every isolate load, and a separate `Script::compile` there cost
/// ~100us per worker.
fn inject_compatibility_flags(
    scope: &mut v8::PinScope,
    compat: Compat,
) -> Result<()> {
    let context = scope.get_current_context();
    let global = context.global(scope);
    let flags = v8::Object::new(scope);
    let set_flag = |scope: &mut v8::PinScope, name: &str, value: bool| {
        let key = v8::String::new(scope, name).unwrap();
        let value = v8::Boolean::new(scope, value);
        flags.set(scope, key.into(), value.into());
    };
    set_flag(scope, "upper_case_all_http_methods", true);
    // Cells' async stream/pipe methods return rejected promises
    // rather than throwing synchronously, which is exactly the
    // behavior this flag names.
    set_flag(scope, "capture_async_api_throws", true);
    set_flag(
        scope,
        "delete_all_deletes_alarm",
        compat.delete_all_deletes_alarm,
    );
    set_flag(scope, "js_rpc", compat.js_rpc);
    set_flag(
        scope,
        "fetcher_no_get_put_delete",
        !compat.fetcher_get_put_delete,
    );
    let cloudflare = v8::Object::new(scope);
    let key = v8::String::new(scope, "compatibilityFlags").unwrap();
    cloudflare.set(scope, key.into(), flags.into());
    let key = v8::String::new(scope, "Cloudflare").unwrap();
    global.set(scope, key.into(), cloudflare.into());
    Ok(())
}

fn build_env(
    scope: &mut v8::PinScope,
    script_name: &str,
    bindings: &[(String, String)],
    r2_bindings: &[String],
    ai_binding: Option<&str>,
    vars: &[(String, String)],
    services: &[(String, String, Option<String>)],
    asset_binding: Option<&str>,
) -> Result<()> {
    // call the harness: for each binding, env[bindingName] = makeNamespace(className)
    let src = {
        let mut lines = String::from("(() => { const e = __cell.env;\n");
        for (bname, cname) in bindings {
            lines.push_str(&format!("e[{:?}] = __cell.makeNamespace({:?});\n", bname, cname));
        }
        for name in r2_bindings {
            lines.push_str(&format!("e[{:?}] = __makeR2Bucket({:?});\n", name, name));
        }
        if let (Some(name), Ok(url)) = (ai_binding, std::env::var("CELLS_AI_URL")) {
            lines.push_str(&format!("e[{:?}] = __makeAiBinding({:?});\n", name, url));
        }
        for (binding, script, entrypoint) in services {
            let entrypoint = match entrypoint {
                Some(name) => format!("{name:?}"),
                None => "null".to_string(),
            };
            lines.push_str(&format!(
                "e[{:?}] = __makeServiceBinding({:?}, {});\n",
                binding, script, entrypoint));
        }
        for (name, value) in vars {
            lines.push_str(&format!("e[{:?}] = {:?};\n", name, value));
        }
        if let Some(name) = asset_binding {
            lines.push_str(&format!(
                "e[{:?}] = __makeAssetsBinding({:?});\n",
                name, script_name
            ));
        } else if std::env::var_os("CELLS_ASSETS_DIR").is_some() {
            lines.push_str("e.ASSETS = globalThis.__assetsBinding;\n");
        }
        lines.push_str("})();");
        lines
    };
    let code = v8::String::new(scope, &src).unwrap();
    let s = v8::Script::compile(scope, code, None).ok_or_else(|| anyhow!("env compile"))?;
    s.run(scope).ok_or_else(|| anyhow!("env run"))?;
    Ok(())
}

/// Record every exported class deriving from `WorkerEntrypoint` in
/// `__cell.entrypoints`, so a service binding with `entrypoint = "Name"` can
/// resolve it, and every export deriving from `DurableObject` in
/// `__cell.doExports`, so misrouting a DO class as a stateless entrypoint is
/// reported as such (Workerd getExportedHandler()). Runs once per load; the
/// check is a prototype walk, not a call into user code.
fn register_entrypoints(
    scope: &mut v8::PinScope,
    ns: v8::Local<v8::Object>,
) -> Result<()> {
    let context = scope.get_current_context();
    let global = context.global(scope);
    let cell_key = v8::String::new(scope, "__cell").unwrap();
    let cell = global
        .get(scope, cell_key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing __cell runtime state"))?;
    let key = v8::String::new(scope, "entrypoints").unwrap();
    let entrypoints = cell
        .get(scope, key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing entrypoint registry"))?;
    let key = v8::String::new(scope, "objectEntrypoints").unwrap();
    let object_entrypoints = cell
        .get(scope, key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing object-entrypoint registry"))?;
    let key = v8::String::new(scope, "doExports").unwrap();
    let do_exports = cell
        .get(scope, key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing doExports registry"))?;
    let cf_key = v8::String::new(scope, "__cf").unwrap();
    let cf = global
        .get(scope, cf_key.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| anyhow!("missing __cf"))?;
    let key = v8::String::new(scope, "WorkerEntrypoint").unwrap();
    let entrypoint_base = cf
        .get(scope, key.into())
        .ok_or_else(|| anyhow!("missing WorkerEntrypoint base"))?;
    let key = v8::String::new(scope, "DurableObject").unwrap();
    let durable_base = cf
        .get(scope, key.into())
        .ok_or_else(|| anyhow!("missing DurableObject base"))?;
    let Some(names) = ns.get_own_property_names(scope, Default::default())
    else {
        return Ok(());
    };
    let yes = v8::Boolean::new(scope, true);
    for index in 0..names.length() {
        let Some(name) = names.get_index(scope, index) else { continue };
        let Some(value) = ns.get(scope, name) else { continue };
        if !value.is_function() {
            // A plain-object export is Workerd's non-class entrypoint; its
            // handler functions dispatch as fn(arg, env, ctx).
            if value.is_object() {
                object_entrypoints.set(scope, name, value);
            }
            continue;
        }
        // Walk the prototype chain rather than calling anything.
        let mut proto = value.to_object(scope).and_then(|o| o.get_prototype(scope));
        while let Some(current) = proto {
            if current == entrypoint_base {
                entrypoints.set(scope, name, value);
                break;
            }
            if current == durable_base {
                do_exports.set(scope, name, yes.into());
                break;
            }
            proto = current.to_object(scope).and_then(|o| o.get_prototype(scope));
        }
    }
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

fn inject_storage_compatibility(
    scope: &mut v8::PinScope,
    compat: Compat,
) -> Result<()> {
    let source = format!(
        "__cell.deleteAllDeletesAlarm = {};\n\
         __cell.compat.jsRpc = {};\n\
         __cell.compat.fetcherGetPutDelete = {};",
        compat.delete_all_deletes_alarm,
        compat.js_rpc,
        compat.fetcher_get_put_delete,
    );
    let code = v8::String::new(scope, &source).unwrap();
    let script =
        v8::Script::compile(scope, code, None).ok_or_else(|| anyhow!("compatibility compile"))?;
    script
        .run(scope)
        .ok_or_else(|| anyhow!("compatibility run"))?;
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

fn begin_event_context<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Value>> {
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "__beginEvent").unwrap();
    let function: v8::Local<v8::Function> = global.get(scope, key.into())
        .ok_or_else(|| anyhow!("no __beginEvent"))?
        .try_into().map_err(|_| anyhow!("__beginEvent is not a function"))?;
    let recv = v8::undefined(scope).into();
    function.call(scope, recv, &[])
        .ok_or_else(|| anyhow!("__beginEvent threw"))
}

fn end_event_context<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<Option<v8::Local<'s, v8::Promise>>> {
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "__endEvent").unwrap();
    let function: v8::Local<v8::Function> = global.get(scope, key.into())
        .ok_or_else(|| anyhow!("no __endEvent"))?
        .try_into().map_err(|_| anyhow!("__endEvent is not a function"))?;
    let recv = v8::undefined(scope).into();
    let value = function.call(scope, recv, &[])
        .ok_or_else(|| anyhow!("__endEvent threw"))?;
    if value.is_null_or_undefined() {
        Ok(None)
    } else {
        Ok(Some(value.try_into()
            .map_err(|_| anyhow!("__endEvent did not return a promise"))?))
    }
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
                let name = part.split_whitespace().next().unwrap_or("");
                // A commented-out binding inside the braces is not a name.
                if !name.is_empty() && !name.starts_with("//") {
                    set.insert(name.to_string());
                }
            }
        }
        let head = clause.split(['{', '*']).next().unwrap_or("")
            .trim().trim_end_matches(',').trim();
        if !head.is_empty() { set.insert("default".into()); } // default import
        // `import * as x` consumes the whole namespace; the stub must then
        // export the module's full surface, not just the scanned names.
        if clause.contains('*') { set.insert("*".into()); }
    }
    map
}

/// A stub ES module for `spec`. `cloudflare:workers` binds the real DO base
/// class from the harness; every other builtin routes to a pass-through proxy
/// so evaluation never crashes on an unsupported node/cf API.
/// A module Cells really implements in JS. Its source is injected into the
/// generated stub module, and `register_stubs` only builds stubs for
/// specifiers a bundle actually imports — so an isolate that never imports it
/// pays nothing at load. `global` is what the source defines and doubles as
/// the redefinition guard when a bundle imports several aliases.
struct LazyModule {
    specs: &'static [&'static str],
    global: &'static str,
    source: &'static str,
}

const LAZY_MODULES: &[LazyModule] = &[
    LazyModule {
        specs: &["assert", "node:assert"],
        global: "__assertModule",
        source: include_str!("../prelude/node_assert.js"),
    },
    LazyModule {
        specs: &["assert/strict", "node:assert/strict"],
        global: "__assertStrictModule",
        source: include_str!("../prelude/node_assert.js"),
    },
    LazyModule {
        specs: &["timers/promises", "node:timers/promises"],
        global: "__timersPromises",
        source: include_str!("../prelude/node_timers.js"),
    },
    LazyModule {
        specs: &["test", "node:test", "node:test/reporters"],
        global: "__nodeTest",
        source: include_str!("../prelude/node_test.js"),
    },
    LazyModule {
        specs: &["util", "node:util"],
        global: "__utilModule",
        source: include_str!("../prelude/node_util.js"),
    },
    // Same source, different namespace: node:util/types has the type
    // predicates as its named exports. The shared source defines both
    // globals, so either entry's guard covers the other.
    LazyModule {
        specs: &["util/types", "node:util/types"],
        global: "__utilTypesModule",
        source: include_str!("../prelude/node_util.js"),
    },
    LazyModule {
        specs: &["events", "node:events"],
        global: "__eventsModule",
        source: include_str!("../prelude/node_events.js"),
    },
    LazyModule {
        specs: &["path", "node:path", "path/posix", "node:path/posix"],
        global: "__pathModule",
        source: include_str!("../prelude/node_path.js"),
    },
    // Same source; either entry's guard covers the other.
    LazyModule {
        specs: &["path/win32", "node:path/win32"],
        global: "__pathWin32Module",
        source: include_str!("../prelude/node_path.js"),
    },
    // Shares its source with the `Buffer` LAZY_GLOBALS entry; the script
    // is self-guarded, so whichever seam runs first wins and the other
    // reuses the same classes.
    LazyModule {
        specs: &["buffer", "node:buffer"],
        global: "__buffer",
        source: include_str!("../prelude/node_buffer.js"),
    },
    LazyModule {
        specs: &["crypto", "node:crypto"],
        global: "__cryptoModule",
        source: include_str!("../prelude/node_crypto.js"),
    },
    LazyModule {
        specs: &["async_hooks", "node:async_hooks"],
        global: "__asyncHooksModule",
        source: include_str!("../prelude/node_async_hooks.js"),
    },
    // One source defines the whole stream family; whichever entry runs
    // first, its guard covers the others.
    LazyModule {
        specs: &["stream", "node:stream"],
        global: "__streamModule",
        source: include_str!("../prelude/node_stream.js"),
    },
    LazyModule {
        specs: &["stream/promises", "node:stream/promises"],
        global: "__streamPromises",
        source: include_str!("../prelude/node_stream.js"),
    },
    LazyModule {
        specs: &["stream/web", "node:stream/web"],
        global: "__streamWeb",
        source: include_str!("../prelude/node_stream.js"),
    },
    LazyModule {
        specs: &["stream/consumers", "node:stream/consumers"],
        global: "__streamConsumers",
        source: include_str!("../prelude/node_stream.js"),
    },
];

/// A global whose definition only compiles when something reads the name.
/// One script may define several names; touching any of them installs them
/// all. A bundle that names none pays only the `SetLazyDataProperty` calls
/// at boot, so this is where a new global belongs unless the prelude has to
/// see it.
struct LazyGlobal {
    names: &'static [&'static str],
    source: &'static str,
}

const LAZY_GLOBALS: &[LazyGlobal] = &[
    LazyGlobal {
        names: &["IdentityTransformStream", "FixedLengthStream"],
        source: include_str!("../prelude/identity_transform_stream.js"),
    },
    LazyGlobal {
        names: &["CompressionStream", "DecompressionStream"],
        source: include_str!("../prelude/compression_streams.js"),
    },
    LazyGlobal {
        names: &[
            "ReadableByteStreamController",
            "ReadableStreamBYOBReader",
            "ReadableStreamBYOBRequest",
        ],
        source: include_str!("../prelude/byte_streams.js"),
    },
    LazyGlobal {
        names: &["Buffer"],
        source: include_str!("../prelude/node_buffer.js"),
    },
    LazyGlobal {
        names: &["setImmediate", "clearImmediate"],
        source: include_str!("../prelude/set_immediate.js"),
    },
    LazyGlobal {
        names: &["URLPattern"],
        source: include_str!("../prelude/url_pattern.js"),
    },
];

/// Runs once per group, the first time one of its names is read. V8 then
/// replaces the accessor with the returned value, so the script never
/// compiles twice.
fn lazy_global_getter(
    scope: &mut v8::PinScope,
    name: v8::Local<v8::Name>,
    args: v8::PropertyCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let index = args.data().integer_value(scope).unwrap();
    let group = &LAZY_GLOBALS[index as usize];
    let code = v8::String::new(scope, group.source).unwrap();
    let script = v8::Script::compile(scope, code, None).unwrap();
    let exports = script.run(scope).unwrap();
    let exports: v8::Local<v8::Object> = exports.try_into().unwrap();
    // The group's other names are still lazy; define them now or reading one
    // would compile the same script again. Not this one — V8 asserts the
    // property is still an accessor when the getter returns.
    let global = scope.get_current_context().global(scope);
    for other in group.names {
        let key = v8::String::new(scope, other).unwrap();
        if name.strict_equals(key.into()) { continue; }
        let value = exports.get(scope, key.into()).unwrap();
        global.create_data_property(scope, key.into(), value);
    }
    rv.set(exports.get(scope, name.into()).unwrap());
}

fn install_lazy_globals(scope: &mut v8::PinScope) -> Result<()> {
    let global = scope.get_current_context().global(scope);
    for (i, group) in LAZY_GLOBALS.iter().enumerate() {
        let data = v8::Integer::new(scope, i as i32);
        for name in group.names {
            let key = v8::String::new(scope, name).unwrap();
            global.set_lazy_data_property_with_data(
                scope,
                key.into(),
                lazy_global_getter,
                data.into(),
                v8::PropertyAttribute::NONE,
                v8::SideEffectType::HasSideEffect,
                v8::SideEffectType::HasSideEffect,
            );
        }
    }
    Ok(())
}

/// Globals already installed by the prelude/harness for partially supported
/// builtins. These cost every isolate, so new modules belong in
/// `LAZY_MODULES` instead.
fn eager_module_global(spec: &str) -> Option<&'static str> {
    Some(match spec {
        "fs" | "node:fs" | "fs/promises" | "node:fs/promises" => "globalThis.__fs",
        "zlib" | "node:zlib" => "globalThis.__zlibModule",
        _ => return None,
    })
}

fn stub_source(spec: &str, names: &std::collections::BTreeSet<String>) -> String {
    let cf = spec == "cloudflare:workers";
    let lazy = LAZY_MODULES.iter().find(|m| m.specs.contains(&spec));
    let eager = eager_module_global(spec);
    let base = if cf {
        "globalThis.__cf".to_string()
    } else if let Some(m) = lazy {
        format!("globalThis.{}", m.global)
    } else if let Some(global) = eager {
        global.to_string()
    } else {
        "globalThis.__nodeStub".to_string()
    };
    let real = cf || lazy.is_some() || eager.is_some();
    let mut out = String::new();
    if let Some(m) = lazy {
        out.push_str(&format!("if (!globalThis.{}) {{\n", m.global));
        out.push_str(m.source);
        out.push_str("}\n");
    }
    for n in names {
        if n == "*" {
            continue; // namespace imports take the full-surface path
        } else if n == "default" {
            out.push_str(&format!("export default {base};\n"));
        } else if cf && matches!(n.as_str(),
                "DurableObject" | "RpcTarget" | "WorkerEntrypoint" | "env"
                    | "exports") {
            out.push_str(&format!("export const {n} = globalThis.__cf.{n};\n"));
        } else if real {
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
    let reg = |spec: String, source: String, scope: &mut v8::PinScope| {
        if let Some(m) = compile_module(scope, &spec, &source) {
            MODREG.with(|r| r.borrow_mut().insert(spec, v8::Global::new(scope, m)));
        } else { tracing::warn!(%spec, "module stub failed to compile"); }
    };
    for (spec, names) in scan_external_imports(src) {
        // `import * as x` binds the whole namespace, so the stub's exports
        // must be the module's full surface — probed from the backing
        // object, like dynamic import() — not just the scanned names.
        let s = if names.contains("*") {
            full_surface_source(scope, &spec, &names)
                .unwrap_or_else(|| stub_source(&spec, &names))
        } else {
            stub_source(&spec, &names)
        };
        reg(spec, s, scope);
    }
    // sibling text modules (wrangler Text rule: `import md from './x.md'`)
    for (spec, content) in text {
        let s = format!("export default {};", serde_json::to_string(content).unwrap());
        reg(spec.clone(), s, scope);
    }
    tracing::debug!(mods = MODREG.with(|r| r.borrow().len()), "registered import stubs + text modules");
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

/// The (guarded setup script, backing-object expression) pair for a builtin
/// specifier, or None if `spec` is not one. The setup materializes a lazy
/// module's source at most once; the expression then names its global.
fn builtin_source(spec: &str) -> Option<(String, String)> {
    if spec == "cloudflare:workers" {
        return Some((String::new(), "globalThis.__cf".into()));
    }
    if let Some(m) = LAZY_MODULES.iter().find(|m| m.specs.contains(&spec)) {
        return Some((
            format!("if (!globalThis.{}) {{\n{}}}\n", m.global, m.source),
            format!("globalThis.{}", m.global),
        ));
    }
    if let Some(global) = eager_module_global(spec) {
        return Some((String::new(), global.to_string()));
    }
    is_external(spec)
        .then(|| (String::new(), "globalThis.__nodeStub".to_string()))
}

/// Full-surface module source for a builtin: run the (guarded) setup, probe
/// the backing object's enumerable keys, and re-export each one. Serves both
/// `import * as x` stubs and dynamic import(). `extra` adds statically
/// scanned names the probe may have missed, so mixed named + namespace
/// imports still link. String export names sidestep identifier restrictions.
fn full_surface_source(
    scope: &mut v8::PinScope,
    spec: &str,
    extra: &std::collections::BTreeSet<String>,
) -> Option<String> {
    let (setup, expr) = builtin_source(spec)?;
    let probe = format!("{setup}JSON.stringify(Object.keys(Object({expr})))");
    let code = v8::String::new(scope, &probe)?;
    let script = v8::Script::compile(scope, code, None)?;
    let keys = script.run(scope)?.to_rust_string_lossy(scope);
    let mut names: Vec<String> = serde_json::from_str(&keys).unwrap_or_default();
    for name in extra {
        if name != "*" && !names.contains(name) {
            names.push(name.clone());
        }
    }
    let mut src = format!("const __b = {expr};\nexport default __b;\n");
    for (i, name) in names.iter().enumerate() {
        if name == "default" { continue; }
        let name = serde_json::to_string(name).unwrap();
        src.push_str(&format!(
            "const __e{i} = __b[{name}]; export {{ __e{i} as {name} }};\n"));
    }
    Some(src)
}

/// `process.getBuiltinModule(id)`: the builtin's backing object, or
/// undefined for anything that is not a node builtin.
fn op_builtin_module(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let spec = args.get(0).to_rust_string_lossy(scope);
    if spec.starts_with("cloudflare:") {
        return; // not a node builtin
    }
    let Some((setup, expr)) = builtin_source(&spec) else { return };
    let code = v8::String::new(scope, &format!("{setup}{expr}")).unwrap();
    if let Some(script) = v8::Script::compile(scope, code, None) {
        if let Some(value) = script.run(scope) {
            rv.set(value);
        }
    }
}

/// Evaluate (once per isolate) a full-namespace module for a builtin
/// specifier. Unlike the static stubs, whose exports are the statically
/// scanned import names, this re-exports every enumerable key of the
/// backing object — a dynamic import's consumer can reach for any of them.
/// Cached in MODREG under a `dyn:` key so later import() calls are a
/// table lookup.
fn dynamic_namespace<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    spec: &str,
) -> Result<v8::Local<'s, v8::Value>> {
    let key = format!("dyn:{spec}");
    let cached = MODREG
        .with(|r| r.borrow().get(&key).map(|g| v8::Local::new(scope, g)));
    if let Some(module) = cached {
        return Ok(module.get_module_namespace());
    }
    let src = full_surface_source(scope, spec, &Default::default())
        .ok_or_else(|| anyhow!("dynamic import of \"{spec}\" is not supported"))?;
    let module = compile_module(scope, spec, &src)
        .ok_or_else(|| anyhow!("dynamic module for {spec} did not compile"))?;
    module.instantiate_module(scope, resolve_external)
        .ok_or_else(|| anyhow!("dynamic module for {spec} did not link"))?;
    module.evaluate(scope)
        .ok_or_else(|| anyhow!("dynamic module for {spec} threw"))?;
    if module.get_status() != v8::ModuleStatus::Evaluated {
        return Err(anyhow!("dynamic module for {spec} failed to evaluate"));
    }
    MODREG.with(|r| {
        r.borrow_mut().insert(key, v8::Global::new(scope, module))
    });
    Ok(module.get_module_namespace())
}

/// Dynamic `import()` host hook. Builtin specifiers resolve through the same
/// table static imports use; anything else rejects — celld bundles are
/// single-file, so there is nothing else to load.
fn host_import_module_dynamically<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _host_defined_options: v8::Local<'s, v8::Data>,
    _resource_name: v8::Local<'s, v8::Value>,
    specifier: v8::Local<'s, v8::String>,
    _import_attributes: v8::Local<'s, v8::FixedArray>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let resolver = v8::PromiseResolver::new(scope)?;
    let promise = resolver.get_promise(scope);
    let spec = specifier.to_rust_string_lossy(scope);
    let tc = std::pin::pin!(v8::TryCatch::new(scope));
    let tc = &mut tc.init();
    match dynamic_namespace(tc, &spec) {
        Ok(namespace) => { resolver.resolve(tc, namespace); }
        Err(error) => {
            let caught = tc.exception();
            tc.reset();
            let exception = caught.unwrap_or_else(|| {
                let message =
                    v8::String::new(tc, &error.to_string()).unwrap();
                v8::Exception::error(tc, message)
            });
            resolver.reject(tc, exception);
        }
    }
    Some(promise)
}

/// Like `make_request`, but marks the request as incoming. Its signal is
/// registered only if the handler actually suspends, preserving the
/// synchronous request path.
fn make_incoming_request<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    url: &str,
    method: &str,
    body: &str,
    headers: &[(String, String)],
) -> Result<v8::Local<'s, v8::Value>> {
    let global = tc.get_current_context().global(tc);
    let key = v8::String::new(tc, "__makeIncomingRequest").unwrap();
    let f: v8::Local<v8::Function> = global
        .get(tc, key.into())
        .ok_or_else(|| anyhow!("no __makeIncomingRequest"))?
        .try_into()
        .map_err(|_| anyhow!("not fn"))?;
    let url = v8::String::new(tc, url).unwrap();
    let method = v8::String::new(tc, method).unwrap();
    let body = v8::String::new(tc, body).unwrap();
    let headers = v8::String::new(
        tc, &serde_json::to_string(headers).unwrap_or_else(|_| "[]".into())).unwrap();
    let recv = v8::undefined(tc).into();
    f.call(tc, recv, &[url.into(), method.into(), body.into(), headers.into()])
        .ok_or_else(|| anyhow!("__makeIncomingRequest threw"))
}

fn register_incoming_request(
    tc: &mut v8::PinScope,
    request_id: RequestId,
    request: v8::Local<v8::Value>,
) -> Result<()> {
    let global = tc.get_current_context().global(tc);
    let key = v8::String::new(tc, "__registerIncomingRequest").unwrap();
    let function: v8::Local<v8::Function> = global
        .get(tc, key.into())
        .ok_or_else(|| anyhow!("no __registerIncomingRequest"))?
        .try_into()
        .map_err(|_| anyhow!("__registerIncomingRequest is not a function"))?;
    let id = v8::String::new(tc, &request_id_string(request_id)).unwrap();
    let recv = v8::undefined(tc).into();
    function
        .call(tc, recv, &[id.into(), request])
        .ok_or_else(|| anyhow!("__registerIncomingRequest threw"))?;
    Ok(())
}

fn finish_incoming_request(tc: &mut v8::PinScope, request_id: RequestId) {
    let global = tc.get_current_context().global(tc);
    let key = v8::String::new(tc, "__finishIncomingRequest").unwrap();
    let Some(value) = global.get(tc, key.into()) else {
        return;
    };
    let Ok(function) = value.try_cast::<v8::Function>() else {
        return;
    };
    let id = v8::String::new(tc, &request_id_string(request_id)).unwrap();
    let recv = v8::undefined(tc).into();
    let _ = function.call(tc, recv, &[id.into()]);
}

fn make_request<'s>(tc: &mut v8::PinScope<'s, '_>, url: &str, method: &str, body: &str,
                    headers: &[(String, String)])
    -> Result<v8::Local<'s, v8::Value>>
{
    let g = tc.get_current_context().global(tc);
    let k = v8::String::new(tc, "__makeRequest").unwrap();
    let f: v8::Local<v8::Function> = g.get(tc, k.into()).unwrap().try_into().unwrap();
    let u = v8::String::new(tc, url).unwrap();
    let m = v8::String::new(tc, method).unwrap();
    let b = v8::String::new(tc, body).unwrap();
    let h = v8::String::new(tc, &serde_json::to_string(headers)?).unwrap();
    let recv = v8::undefined(tc).into();
    f.call(tc, recv, &[u.into(), m.into(), b.into(), h.into()])
        .ok_or_else(|| anyhow!("makeRequest threw"))
}

fn read_response(scope: &mut v8::PinScope, ret: v8::Local<v8::Value>,
                 cell_rx: Option<&std::sync::mpsc::Receiver<CellJob>>) -> Result<HttpResponse> {
    let ctx = scope.get_current_context();
    let global = ctx.global(scope);
    let key = v8::String::new(scope, "__readResponse").unwrap();
    let f: v8::Local<v8::Function> = global.get(scope, key.into())
        .ok_or_else(|| anyhow!("no __readResponse"))?.try_into().map_err(|_| anyhow!("not fn"))?;
    let recv = v8::undefined(scope).into();
    let out = f.call(scope, recv, &[ret]).ok_or_else(|| anyhow!("readResponse threw"))?;
    let out = if let Ok(promise) = out.try_cast::<v8::Promise>() {
        run_loop(scope, promise, cell_rx)?
    } else {
        out
    };
    let out = out.to_object(scope).ok_or_else(|| anyhow!("not object"))?;
    let sk = v8::String::new(scope, "status").unwrap();
    let bk = v8::String::new(scope, "bodyBytes").unwrap();
    let tk = v8::String::new(scope, "bodyStreamId").unwrap();
    let hk = v8::String::new(scope, "headersJson").unwrap();
    let wk = v8::String::new(scope, "wsTargetJson").unwrap();
    let status = out.get(scope, sk.into()).and_then(|v| v.uint32_value(scope)).unwrap_or(200) as u16;
    // Body bytes cross as a Uint8Array copied directly out of V8 — no JSON
    // number array (which was ~4x the bytes to serialize + parse per response).
    let body = out.get(scope, bk.into())
        .and_then(|v| v8::Local::<v8::ArrayBufferView>::try_from(v).ok())
        .map(|view| {
            let mut buf = vec![0u8; view.byte_length()];
            view.copy_contents(&mut buf);
            buf
        })
        .unwrap_or_default();
    let stream_id = out.get(scope, tk.into())
        .and_then(|value| value.integer_value(scope)).unwrap_or(0).max(0) as u64;
    let stream = if stream_id == 0 {
        None
    } else {
        http_streams()
            .lock()
            .unwrap()
            .remove(&stream_id)
            .and_then(|stream| stream.source)
            .map(http_stream_receiver)
    };
    if stream_id != 0 && stream.is_none() {
        return Err(anyhow!("response stream {stream_id} is no longer available"));
    }
    let headers = out.get(scope, hk.into())
        .and_then(|v| serde_json::from_str(&v.to_rust_string_lossy(scope)).ok())
        .unwrap_or_default();
    let ws_json = out.get(scope, wk.into())
        .map(|v| v.to_rust_string_lossy(scope)).unwrap_or_else(|| "null".into());
    let ws = serde_json::from_str(&ws_json).ok();
    if status == 101 {
        tracing::info!(%ws_json, has_target = ws.is_some(), "JS WebSocket response");
    }
    Ok(HttpResponse { status, body, stream, headers, ws })
}
