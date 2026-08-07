// Copyright 2026 Deno Land Inc. Apache-2.0 license.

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
use anyhow::{anyhow, Context as _, Result};
use futures_util::StreamExt as _;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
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
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
    pub reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    /// Where this call sits in its caller's order for this cell.
    pub order: Option<CallOrder>,
    /// The dispatching handler's trace context, read from CPED at the
    /// call site, so the cell's span joins the caller's trace.
    pub parent: Option<crate::telemetry::TraceIds>,
}
static DO_CALL_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<DoCallReq>> = OnceLock::new();

/// Delivery order, per caller and per cell.
///
/// Two calls a script makes back-to-back on one Durable Object stub reach
/// the cell in that order. Workerd guarantees it — one pipe per stub — and
/// celld did too, while a cell's events came off one channel. Nothing
/// between the call and the cell keeps it now: the caller's two ops race to
/// the proxy channel, the proxy polls them in a `FuturesUnordered`, and two
/// drives race for the isolate. So the order is taken where it is still
/// true, synchronously in `op_do_call_impl`, and carried to the one place
/// that decides when an event is delivered.
///
/// It is a chain, not a counter: each call leaves behind the receiver its
/// successor waits on, and takes its predecessor's.
///
/// **The chain lives on the caller.** It was a process-wide map keyed by
/// `(context, cell)`, which made every Durable Object call in the node take
/// one global lock to record something only its own caller could ever read.
/// A shared mutex on a per-request path is a scalability cliff that a small
/// machine cannot show you, and the state was never shared to begin with.
///
/// **Local delivery only.** A call routed to another node crosses HTTP,
/// where this order has nowhere to ride, so it is dropped there. Workerd
/// has the same seam in a different place, and a cell that moves mid-flight
/// reorders under both.
pub struct CallOrder {
    /// The call before this one, or `None` if this is the first.
    ahead: Option<tokio::sync::oneshot::Receiver<Place>>,
    /// What the call behind this one waits on.
    release: Option<tokio::sync::oneshot::Sender<Place>>,
    /// The caller that owns the chain, and this call's place in it.
    caller: Arc<IoContext>,
    cell: String,
    seq: u64,
    delivered: bool,
}

/// What a call hands to the one behind it.
///
/// `None` once this call has been delivered: the queue has moved on. `Some`
/// when it died on the way to a cell and never took its turn, and then it
/// is this call's own unfinished place — so the call behind waits for what
/// this one was waiting for instead of jumping the queue.
///
/// Without the handoff a failed call releases its successor immediately,
/// and a third call can be delivered ahead of a first that is still in
/// flight. Rare, since it needs a call to fail between two that do not, and
/// silent, since every call involved still gets an answer.
struct Place(Option<Box<tokio::sync::oneshot::Receiver<Place>>>);

impl CallOrder {
    /// Wait for every call before this one to be delivered.
    ///
    /// A loop rather than one await because a call that died hands back
    /// what *it* was waiting for. `Err` is the chain ahead going away
    /// entirely, which is nothing left to wait for.
    pub async fn wait(&mut self) {
        let mut ahead = self.ahead.take();
        while let Some(place) = ahead {
            ahead = match place.await {
                Ok(Place(forward)) => forward.map(|boxed| *boxed),
                Err(_) => None,
            };
        }
    }

    /// This call has been delivered; the one behind it may go.
    pub fn delivered(&mut self) {
        self.delivered = true;
    }
}

impl Drop for CallOrder {
    fn drop(&mut self) {
        // Nothing followed this call, so the chain is empty and its tail is
        // only a leak. A caller's chains outlive its calls otherwise, and a
        // cell isolate's default caller outlives everything.
        let mut chains = self.caller.call_chains.lock().unwrap();
        if chains
            .tails
            .get(&self.cell)
            .is_some_and(|(seq, _)| *seq == self.seq)
        {
            chains.tails.remove(&self.cell);
        }
        drop(chains);
        if let Some(release) = self.release.take() {
            let forward = (!self.delivered).then(|| self.ahead.take()).flatten();
            let _ = release.send(Place(forward.map(Box::new)));
        }
    }
}

/// One caller's chains, one per cell it has called.
#[derive(Default)]
struct CallChains {
    next_seq: u64,
    tails: HashMap<String, (u64, tokio::sync::oneshot::Receiver<Place>)>,
}

/// Take this call's place in its caller's chain for `cell`. Synchronous, so
/// the places are taken in the order the script made the calls.
fn enter_call_order(caller: Arc<IoContext>, cell: &str) -> CallOrder {
    let (release, next) = tokio::sync::oneshot::channel();
    let (seq, ahead) = {
        let mut chains = caller.call_chains.lock().unwrap();
        chains.next_seq += 1;
        let seq = chains.next_seq;
        let ahead = chains
            .tails
            .insert(cell.to_string(), (seq, next))
            .map(|(_, ahead)| ahead);
        (seq, ahead)
    };
    CallOrder {
        ahead,
        release: Some(release),
        caller,
        cell: cell.to_string(),
        seq,
        delivered: false,
    }
}

/// An output-gate request for the co-hosted (same-isolate) Durable Object fast
/// path. That path runs a resident DO's `fetch` inline, bypassing
/// `dispatch_do_call` where the gate lives; the inline handler samples the
/// cell's committed-write position and, on a write, asks the actor to hold the
/// inline response here until the cell is durable. `position` is the sampled
/// committed-write position (the same signal the routed gate uses).
pub struct GateReq {
    pub scope: String,
    pub position: u64,
    pub reply: tokio::sync::oneshot::Sender<Result<(), celld_logic::RequestError>>,
}
static GATE_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<GateReq>> = OnceLock::new();
pub fn set_gate_tx(tx: tokio::sync::mpsc::UnboundedSender<GateReq>) {
    let _ = GATE_TX.set(tx);
}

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
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
    pub reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
}
static SVC_CALL_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<SvcCallReq>> = OnceLock::new();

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
static SVC_RPC_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<SvcRpcReq>> = OnceLock::new();
pub fn set_svc_rpc_tx(tx: tokio::sync::mpsc::UnboundedSender<SvcRpcReq>) {
    let _ = SVC_RPC_TX.set(tx);
}
pub fn set_svc_call_tx(tx: tokio::sync::mpsc::UnboundedSender<SvcCallReq>) {
    let _ = SVC_CALL_TX.set(tx);
}
pub fn set_asset_call_tx(tx: tokio::sync::mpsc::UnboundedSender<AssetCallReq>) {
    let _ = ASSET_CALL_TX.set(tx);
}
pub fn set_do_call_tx(tx: tokio::sync::mpsc::UnboundedSender<DoCallReq>) {
    let _ = DO_CALL_TX.set(tx);
}

/// Hand a Durable Object call to the dispatcher. Public HTTP ingress uses the
/// same queue a Worker's `env.NAME.get(id).fetch()` does, so both resolve
/// ownership, forward, and redispatch by one policy rather than two.
#[must_use]
pub fn submit_do_call(call: DoCallReq) -> bool {
    DO_CALL_TX.get().is_some_and(|tx| tx.send(call).is_ok())
}

/// The arm-time wake-entry gate, output-gate style (matching Durable
/// Objects): `setAlarm()` resolves optimistically on the committed local
/// write — it never yields the cell's event scheduling to remote I/O — and
/// the cell's response edge is withheld until every pending wake-entry PUT
/// has landed. Invariant: an arm the caller has OBSERVED acknowledged
/// (received the response) is covered by a durable entry.
pub struct ArmGate {
    pub bucket: crate::bucket::Bucket,
    pub flusher: Arc<crate::wake::WakeFlusher>,
}
static ARM_GATE: OnceLock<ArmGate> = OnceLock::new();
pub fn set_arm_gate(gate: ArmGate) {
    let _ = ARM_GATE.set(gate);
}

/// Whether this node still holds a wake entry for `cell`.
pub fn wake_entry_tracked(cell: &str) -> bool {
    ARM_GATE.get().is_some_and(|gate| gate.flusher.tracks(cell))
}

/// Drop this node's belief about `cell`'s wake entry — the cell fenced or
/// resolved to a remote owner, so the entry is no longer ours to manage.
/// Defined since the wake audit and now actually called (it was dead code,
/// which meant a node that lost a cell kept believing in its entry).
pub fn forget_wake_entry(cell: &str) {
    if let Some(gate) = ARM_GATE.get() {
        gate.flusher.forget(cell);
    }
}

/// Adopt the wake entry a restored alarm implies, so consuming that alarm
/// deletes it rather than orphaning it.
pub fn adopt_wake_entry(cell: &str, at_ms: i64) {
    if let Some(gate) = ARM_GATE.get() {
        gate.flusher.adopt(cell, at_ms);
    }
}

/// Bring the bucket's wake entry for `cell` into line with its alarm.
///
/// Arming writes an entry; something has to take it away again once the alarm
/// has been consumed, or the entry outlives its alarm and every later due scan
/// finds it and wakes a cell with nothing to do. `consume_durable` gates that
/// final delete on the consuming commit being replicated -- removing the hint
/// while the commit that consumed the alarm is still only local would lose
/// both the alarm and the record that could have revived it.
pub async fn reconcile_wake_entry(cell: &str, next_alarm_ms: i64, consume_durable: bool) {
    let Some(gate) = ARM_GATE.get() else {
        return;
    };
    gate.flusher
        .reconcile(&gate.bucket, cell, next_alarm_ms, consume_durable)
        .await;
}

type ArmGateRx = tokio::sync::oneshot::Receiver<Result<(), String>>;
static PENDING_ARM_GATES: OnceLock<Mutex<HashMap<String, Vec<ArmGateRx>>>> = OnceLock::new();
fn pending_arm_gates() -> &'static Mutex<HashMap<String, Vec<ArmGateRx>>> {
    PENDING_ARM_GATES.get_or_init(Default::default)
}

/// A committed alarm tightened the durable wake bound: launch the entry PUT
/// and register it against the cell's output gate. No-op when the bound
/// already covers it or no gate is configured (unit tests).
fn spawn_arm_gate(cell: &str, at_ms: i64) {
    let Some(gate) = ARM_GATE.get() else { return };
    let Some(celld_logic::wake::Op::Put { key, due_ms }) = gate.flusher.arm_op(cell, at_ms) else {
        return;
    };
    let cell_ = cell.to_string();
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut pending = pending_arm_gates().lock().unwrap();
        let gates = pending.entry(cell_.clone()).or_default();
        // Arms with no response edge to drain them (alarm handlers,
        // WebSocket events) must not accumulate: drop already-settled gates.
        gates.retain_mut(|gate| {
            matches!(
                gate.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            )
        });
        gates.push(rx);
    }
    asyncrt::op_handle().spawn(async move {
        let gate = ARM_GATE.get().unwrap();
        // The core may have demanded this PUT because the tracked entry's
        // consume-delete is already on the wire; the PUT must land after
        // that delete, not race it (S3 orders concurrent same-key writes
        // arbitrarily).
        gate.flusher.await_no_inflight_delete(&cell_).await;
        let body = format!("{{\"cell\":{cell_:?},\"due_ms\":{due_ms}}}");
        let result = gate
            .bucket
            .put(&key, body.into_bytes())
            .await
            .map(|_| gate.flusher.confirm_arm(&cell_, due_ms, key))
            .map_err(|e| format!("setAlarm wake entry: {e}"));
        let _ = tx.send(result);
    });
}

/// Await the cell's pending wake-entry PUTs — the output-gate drain a
/// response edge performs before releasing its reply. An error means an arm
/// the response would acknowledge is not durably covered; the caller must
/// fail the response rather than lie (the flusher retries the entry).
pub async fn drain_arm_gates(cell: &str) -> Result<(), String> {
    let gates = pending_arm_gates().lock().unwrap().remove(cell);
    let Some(gates) = gates else { return Ok(()) };
    for gate in gates {
        match gate.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err("wake-entry gate task dropped".into()),
        }
    }
    Ok(())
}

pub type RequestId = u128;

#[derive(Clone, Copy)]
pub struct FetchRequest<'a> {
    pub url: &'a str,
    pub method: &'a str,
    pub body: &'a [u8],
    pub headers: &'a [(String, String)],
    pub request_id: Option<RequestId>,
}

/// Allocate an id for an ingress or service-binding request so it can be
/// aborted mid-flight.
pub fn next_request_id() -> RequestId {
    next_do_request_id()
}

static NEXT_DO_REQUEST_ID: AtomicU64 = AtomicU64::new(1);
static DO_REQUEST_PROCESS_PREFIX: OnceLock<u64> = OnceLock::new();
static DO_CALL_CANCELS: OnceLock<
    std::sync::Mutex<HashMap<RequestId, tokio::sync::oneshot::Sender<()>>>,
> = OnceLock::new();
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
pub fn set_rpc_call_tx(tx: tokio::sync::mpsc::UnboundedSender<RpcCallReq>) {
    let _ = RPC_CALL_TX.set(tx);
}

pub struct OutboundWsReq {
    pub scope: String,
    pub id: u64,
    pub url: String,
    pub protocols: Vec<String>,
    /// Present for an isolate-polled (Worker) socket. Created and registered
    /// on the JS thread before the request is sent, so `__ws_next` can never
    /// run ahead of its own queue.
    pub pull: Option<WsPullSender>,
    /// Extra request headers, for the `fetch()` upgrade form.
    pub headers: Vec<(String, String)>,
    /// A `fetch()` upgrade wants the whole handshake outcome, including the
    /// ordinary response a server that declines to upgrade sent instead.
    pub want_response: bool,
    pub reply: tokio::sync::oneshot::Sender<Result<OutboundWsOpen>>,
}

/// The ordinary HTTP response a server sent instead of upgrading. `fetch()`
/// returns it verbatim rather than turning it into a connection error.
pub struct DeclinedUpgrade {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What an outbound handshake produced.
pub struct OutboundWsOpen {
    pub protocol: Option<String>,
    pub declined: Option<DeclinedUpgrade>,
}
static OUTBOUND_WS_TX: OnceLock<tokio::sync::mpsc::UnboundedSender<OutboundWsReq>> =
    OnceLock::new();
pub fn set_outbound_ws_tx(tx: tokio::sync::mpsc::UnboundedSender<OutboundWsReq>) {
    let _ = OUTBOUND_WS_TX.set(tx);
}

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
    Stream(HttpChunkStream),
}
struct HttpStreamEntry {
    created: Instant,
    source: Option<HttpStreamSource>,
    cancelled: tokio::sync::watch::Sender<bool>,
}
static HTTP_STREAMS: OnceLock<std::sync::Mutex<HashMap<u64, HttpStreamEntry>>> = OnceLock::new();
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
static RESPONSE_STREAM_WRITERS: OnceLock<std::sync::Mutex<HashMap<u64, ResponseStreamWriter>>> =
    OnceLock::new();
fn response_stream_writers() -> &'static std::sync::Mutex<HashMap<u64, ResponseStreamWriter>> {
    RESPONSE_STREAM_WRITERS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

pub type HttpChunkStream =
    Pin<Box<dyn futures_util::Stream<Item = Result<Vec<u8>, String>> + Send>>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WsTarget {
    pub id: u64,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_addr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_epoch: Option<u64>,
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
        register_http_stream(stream_id, HttpStreamSource::Stream(stream));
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
    pub stream: Option<HttpChunkStream>,
    pub headers: Vec<(String, String)>,
    pub ws: Option<WsTarget>,
    /// The cell's committed-write position after the handler ran, for a local
    /// Durable Object request. The shell gates the response on durability when
    /// this advanced past the cell's last seen position. `None` for responses
    /// with no cell storage (Worker, asset, or proxied remote).
    pub write_position: Option<u64>,
}

/// Which alarm a dispatch runs, and who owns its bookkeeping.
pub enum AlarmDispatch {
    /// Claim whatever is due now, and record the outcome. Production only
    /// ever asks for this.
    Due,
    /// Claim whatever is armed, however far ahead its deadline. Test-only:
    /// the corpus asserts on retry accounting without waiting out real
    /// deadlines.
    Armed,
    /// The caller has already claimed it. Dispatch with this retry count and
    /// leave the bookkeeping to them. Test-only, so the corpus can assert on
    /// the claim and the handler separately.
    Claimed(i64),
}

/// One event a cell receives.
///
/// Every variant is something the outside world did to the cell, and each
/// becomes an `InFlight` entry driven by its own tokio task. Lifecycle —
/// taking a cell in, giving it back, cancelling a request — is not here: it
/// is a direct call on the isolate, because it is not an event and has no
/// handler to run.
pub enum CellJob {
    Fetch {
        request_id: Option<RequestId>,
        scope: String,
        name: Option<String>,
        url: String,
        method: String,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
        /// Where this call sits in its caller's order for this cell, if it
        /// came from a script rather than from a peer or the ingress.
        order: Option<CallOrder>,
    },
    Rpc {
        scope: String,
        name: Option<String>,
        method: String,
        args: RpcData,
        reply: tokio::sync::oneshot::Sender<Result<RpcOutcome>>,
    },
    WsOpen {
        scope: String,
        ws_id: u64,
        protocol: String,
        reply: tokio::sync::oneshot::Sender<Result<()>>,
    },
    WsMessage {
        scope: String,
        ws_id: u64,
        data: WsIn,
        reply: tokio::sync::oneshot::Sender<Result<WsDispatch>>,
    },
    WsClosed {
        scope: String,
        ws_id: u64,
        code: u16,
        reason: String,
        was_clean: bool,
        reply: tokio::sync::oneshot::Sender<Result<()>>,
    },
    Alarm {
        scope: String,
        scheduled_ms: i64,
        /// Which alarm to run, and who owns the bookkeeping.
        claim: AlarmDispatch,
        /// Replies with (next alarm, the handler's write delta). The delta is
        /// sampled inside the turn — cell storage must never be reached from
        /// the shell — and the shell uses it to prove the consuming commit
        /// durable before the core settles. Every answer shape samples it the
        /// same way now, in `InFlight::answer_settled`.
        reply: tokio::sync::oneshot::Sender<Result<(Option<i64>, Option<u64>)>>,
    },
}

impl CellJob {
    /// The cell this event addresses, which is also the realm it runs in.
    pub fn scope(&self) -> &str {
        match self {
            CellJob::Fetch { scope, .. }
            | CellJob::Rpc { scope, .. }
            | CellJob::WsOpen { scope, .. }
            | CellJob::WsMessage { scope, .. }
            | CellJob::WsClosed { scope, .. }
            | CellJob::Alarm { scope, .. } => scope,
        }
    }

    /// This event's place in its caller's order, taken out so the drive can
    /// wait on it and then release the call behind it.
    pub fn take_order(&mut self) -> Option<CallOrder> {
        match self {
            CellJob::Fetch { order, .. } => order.take(),
            _ => None,
        }
    }

    /// Fail this event without running it.
    pub fn fail(self, error: anyhow::Error) {
        match self {
            CellJob::Fetch { reply, .. } => drop(reply.send(Err(error))),
            CellJob::Rpc { reply, .. } => drop(reply.send(Err(error))),
            CellJob::WsOpen { reply, .. } => drop(reply.send(Err(error))),
            CellJob::WsMessage { reply, .. } => drop(reply.send(Err(error))),
            CellJob::WsClosed { reply, .. } => drop(reply.send(Err(error))),
            CellJob::Alarm { reply, .. } => drop(reply.send(Err(error))),
        }
    }
}

/// Outbound WebSocket traffic from a DO's `ws.send`/`ws.close`. The host holds
/// the socket in a task decoupled from the isolate (so the cell can hibernate
/// while the socket lives); `ws.send` routes here by wsId.
pub enum WsOut {
    Text(String),
    Binary(Vec<u8>),
    Close(u16, String),
}

/// The result of delivering one `webSocketMessage`. `frames` are the outbound
/// frames the handler produced, captured by the output gate; `write_position`
/// is the cell's committed-write count after the handler when it advanced past
/// where it stood before — i.e. the handler wrote, and its frames must be held
/// until that position is durable. `None` means no write: flush the frames.
pub struct WsDispatch {
    pub frames: Vec<(u64, WsOut)>,
    pub write_position: Option<u64>,
}

/// One inbound event on a socket the ISOLATE polls, rather than one the host
/// pushes into a cell.
///
/// A Durable Object socket must survive between events and wake a hibernated
/// cell, so its frames arrive as `CellJob`s. A Worker socket cannot work that
/// way: the stateless pool has no addressable isolate, and `asyncrt`'s region
/// aborts every pending op when the request ends. That is not a limitation to
/// route around — it is exactly the lifetime Cloudflare gives a Worker socket,
/// which lives and dies with its `IoContext`. So the isolate pulls, the same
/// way it already pulls a streamed response body.
pub enum WsPull {
    Open(String),
    Text(String),
    Binary(Vec<u8>),
    Close(u16, String, bool),
}

/// Tags for the byte frame `__ws_next` resolves with. A tagged buffer keeps a
/// binary message on its fast path instead of base64 through a JSON envelope.
const WS_PULL_TAG_TEXT: u8 = 0;
const WS_PULL_TAG_BINARY: u8 = 1;
const WS_PULL_TAG_OPEN: u8 = 2;
const WS_PULL_TAG_CLOSE: u8 = 3;

impl WsPull {
    fn encode(self) -> Vec<u8> {
        let (tag, mut body) = match self {
            WsPull::Text(text) => (WS_PULL_TAG_TEXT, text.into_bytes()),
            WsPull::Binary(bytes) => (WS_PULL_TAG_BINARY, bytes),
            WsPull::Open(protocol) => (WS_PULL_TAG_OPEN, protocol.into_bytes()),
            WsPull::Close(code, reason, was_clean) => (
                WS_PULL_TAG_CLOSE,
                serde_json::json!({
                    "code": code,
                    "reason": reason,
                    "wasClean": was_clean,
                })
                .to_string()
                .into_bytes(),
            ),
        };
        let mut framed = Vec::with_capacity(body.len() + 1);
        framed.push(tag);
        framed.append(&mut body);
        framed
    }
}

pub type WsPullReceiver = tokio::sync::mpsc::UnboundedReceiver<WsPull>;
pub type WsPullSender = tokio::sync::mpsc::UnboundedSender<WsPull>;

/// One socket's inbound queue. Shared so an op can await it without holding
/// the registry lock; one isolate polls a given socket serially.
type WsPullQueue = Arc<tokio::sync::Mutex<WsPullReceiver>>;
type WsPullRegistry = std::sync::Mutex<HashMap<u64, WsPullQueue>>;

/// Inbound queues for isolate-polled sockets, keyed by wsId.
static WS_PULL: OnceLock<WsPullRegistry> = OnceLock::new();

fn ws_pull() -> &'static WsPullRegistry {
    WS_PULL.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

pub fn ws_pull_register(id: u64, rx: WsPullReceiver) {
    ws_pull()
        .lock()
        .unwrap()
        .insert(id, Arc::new(tokio::sync::Mutex::new(rx)));
}

pub fn ws_pull_unregister(id: u64) {
    ws_pull().lock().unwrap().remove(&id);
}

pub fn ws_region_enter() {
    let context = current_context();
    let adopted = context.pending_sockets.lock().unwrap().drain(..).collect();
    context.sockets.lock().unwrap().push(adopted);
}

/// Close every isolate-polled socket the closing region opened. A Worker
/// socket lives and dies with its request, exactly as it does on Cloudflare.
pub fn ws_region_exit() {
    let opened = current_context()
        .sockets
        .lock()
        .unwrap()
        .pop()
        .unwrap_or_default();
    for id in opened {
        ws_emit(id, WsOut::Close(1001, "request ended".into()));
        ws_pull_unregister(id);
        ws_unregister(id);
    }
}

fn ws_region_track(id: u64) {
    let context = current_context();
    let mut regions = context.sockets.lock().unwrap();
    match regions.last_mut() {
        Some(current) => current.push(id),
        None => {
            drop(regions);
            context.pending_sockets.lock().unwrap().push(id);
        }
    }
}
pub enum WsIn {
    Text(String),
    Binary(Vec<u8>),
}
struct WsMeta {
    scope: String,
    hibernatable: bool,
    tags: Vec<String>,
    /// Structured-clone bytes, not JSON: `serializeAttachment` accepts
    /// anything cloneable, so Date, Map and Set must survive a round trip.
    attachment: Option<Vec<u8>>,
    pending: Vec<WsOut>,
}
#[derive(Default)]
struct WsRegistry {
    outputs: HashMap<u64, tokio::sync::mpsc::UnboundedSender<WsOut>>,
    metadata: HashMap<u64, WsMeta>,
}
impl WsRegistry {
    fn register(&mut self, id: u64, tx: tokio::sync::mpsc::UnboundedSender<WsOut>) {
        if let Some(meta) = self.metadata.get_mut(&id) {
            for pending in meta.pending.drain(..) {
                let _ = tx.send(pending);
            }
        }
        self.outputs.insert(id, tx);
    }

    fn unregister(&mut self, id: u64) -> Option<WsMeta> {
        self.outputs.remove(&id);
        self.metadata.remove(&id)
    }

    fn emit(&mut self, id: u64, out: WsOut) {
        if let Some(tx) = self.outputs.get(&id) {
            tracing::debug!(ws_id = id, "queued outbound WebSocket frame");
            let _ = tx.send(out);
        } else if let Some(meta) = self.metadata.get_mut(&id) {
            tracing::debug!(ws_id = id, "buffered pre-upgrade WebSocket frame");
            meta.pending.push(out);
        } else {
            // The socket is gone and the frame has nowhere to go. Silence here
            // is what made a held frame indistinguishable from a sent one.
            tracing::warn!(ws_id = id, "dropped a frame for a closed WebSocket");
        }
    }
}
static WS_REGISTRY: OnceLock<std::sync::Mutex<WsRegistry>> = OnceLock::new();
static REGULAR_WS_COUNTS: OnceLock<std::sync::Mutex<HashMap<String, usize>>> = OnceLock::new();
static NEXT_WS_ID: AtomicU64 = AtomicU64::new(1);
fn ws_registry() -> &'static std::sync::Mutex<WsRegistry> {
    WS_REGISTRY.get_or_init(|| std::sync::Mutex::new(WsRegistry::default()))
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
    let Some(count) = counts.get_mut(scope) else {
        return;
    };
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
pub fn ws_hibernatable(id: u64) -> Option<bool> {
    ws_registry()
        .lock()
        .unwrap()
        .metadata
        .get(&id)
        .map(|meta| meta.hibernatable)
}
pub fn ws_next_id() -> u64 {
    NEXT_WS_ID.fetch_add(1, Ordering::Relaxed)
}
pub fn ws_register(id: u64, tx: tokio::sync::mpsc::UnboundedSender<WsOut>) {
    ws_registry().lock().unwrap().register(id, tx);
}
pub fn ws_register_outbound(id: u64, scope: &str) {
    let inserted = {
        let mut registry = ws_registry().lock().unwrap();
        if let std::collections::hash_map::Entry::Vacant(entry) = registry.metadata.entry(id) {
            entry.insert(WsMeta {
                scope: scope.to_string(),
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
        increment_regular_ws(scope);
    }
}
pub fn ws_unregister(id: u64) {
    let meta = ws_registry().lock().unwrap().unregister(id);
    if let Some(meta) = meta.filter(|meta| !meta.hibernatable) {
        decrement_regular_ws(&meta.scope);
    }
}
/// Held for the duration of one cell event; pops on every exit path.
pub struct EgressGateScope;

impl Drop for EgressGateScope {
    fn drop(&mut self) {
        current_context().egress.lock().unwrap().pop();
    }
}

pub fn egress_gate_enter(cell: &str, position: Option<u64>) -> EgressGateScope {
    current_context()
        .egress
        .lock()
        .unwrap()
        .push((cell.to_string(), position.unwrap_or(0)));
    EgressGateScope
}

/// What an outbound effect must wait for, if the running handler has written
/// anything this event. `None` means there is nothing outstanding and the
/// effect may go straight out -- the ordinary read-only case, which must not
/// pay a durability round trip.
fn egress_gate_pending() -> Option<(String, u64)> {
    let context = current_context();
    let stack = context.egress.lock().unwrap();
    let (cell, before) = stack.last()?;
    let position = storage::write_position(cell)?;
    (position > *before).then(|| (cell.clone(), position))
}

/// Wait for the cell's outstanding write to be proven durable before an
/// outbound effect leaves the process.
///
/// This is the output gate applied to egress rather than to the response.
/// It cannot deadlock the handler that is awaiting it: the ticket is served by
/// `dispatch_gate` on the host's own loop and resolved by the replicator's
/// independent task, neither of which needs the isolate's event loop to run.
async fn await_egress_gate(pending: Option<(String, u64)>) -> std::result::Result<(), String> {
    let Some((cell, position)) = pending else {
        return Ok(());
    };
    let (tx, receive) = tokio::sync::oneshot::channel();
    let sent = GATE_TX
        .get()
        .map(|gate| {
            gate.send(GateReq {
                scope: cell,
                position,
                reply: tx,
            })
            .is_ok()
        })
        .unwrap_or(false);
    if !sent {
        return Err("no output-gate channel".into());
    }
    match receive.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(format!(
            "refusing to send: the write this request follows is not durable ({error:?})"
        )),
        Err(_) => Err("output gate dropped".into()),
    }
}

/// Hold an outbound request until the write it follows is durable, then hand
/// it to the host.
///
/// The send moves inside the future deliberately. These channels dispatch as
/// soon as `send` is called, so gating anywhere after it would let the effect
/// leave first -- the request would already be on its way while the caller
/// waited for a durability answer that no longer decides anything.
async fn gated_channel_send<T>(
    gate: Option<(String, u64)>,
    channel: &'static OnceLock<tokio::sync::mpsc::UnboundedSender<T>>,
    request: T,
    missing: &'static str,
) -> std::result::Result<(), String> {
    await_egress_gate(gate).await?;
    match channel.get() {
        Some(tx) if tx.send(request).is_ok() => Ok(()),
        _ => Err(missing.to_string()),
    }
}

fn ws_capture_begin() {
    current_context()
        .ws_capture
        .lock()
        .unwrap()
        .push(Vec::new());
}

fn ws_capture_take() -> Vec<(u64, WsOut)> {
    current_context()
        .ws_capture
        .lock()
        .unwrap()
        .pop()
        .unwrap_or_default()
}

/// Whether a socket is one the output gate may hold frames for: a hibernatable
/// transport, whose messages the host pushes into the cell.
///
/// A socket the isolate opened and polls itself is not. Its handler runs inside
/// the isolate's event loop, and that loop is what a held frame would be
/// waiting on: the reply to a frame the gate is withholding never arrives, so
/// the loop never finishes, so the frame is never released. Frames from those
/// sockets go straight out, as they did before the gate existed.
fn ws_gate_may_hold(id: u64) -> bool {
    let registry = ws_registry().lock().unwrap();
    registry
        .metadata
        .get(&id)
        .is_some_and(|meta| meta.hibernatable)
}

static WS_DEFERRED: OnceLock<std::sync::Mutex<HashMap<u64, Vec<WsOut>>>> = OnceLock::new();

/// Frames held back because the handler that produced them has written
/// something not yet durable, one queue per socket.
///
/// A socket with a queue has a flush already scheduled, and every later frame
/// for that socket joins the queue rather than overtaking it: a socket's
/// frames must arrive in the order the script sent them. Ordering is a
/// property of one socket, which is what the key says.
///
/// Process-wide, not thread-local. It is filled inside the isolate and
/// drained by an op, and an op runs on the host runtime — so a thread-local
/// queue was filled on one thread and taken, empty, on another. The frames
/// never left the process, and because the queue stayed non-empty every
/// later frame joined them.
fn ws_deferred() -> &'static std::sync::Mutex<HashMap<u64, Vec<WsOut>>> {
    WS_DEFERRED.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn ws_emit(id: u64, out: WsOut) {
    let context = current_context();
    let mut capture = context.ws_capture.lock().unwrap();
    if !capture.is_empty() && ws_gate_may_hold(id) {
        capture.last_mut().unwrap().push((id, out));
        return;
    }
    drop(capture);
    // A socket the isolate opened itself, which the capture above deliberately
    // will not hold: releasing captured frames waits for the handler to
    // return, and this handler may be awaiting a reply to the very frame being
    // held. Waiting on the DURABILITY ticket instead has no such cycle -- it
    // is resolved by the replicator, which does not need this event loop -- so
    // the frame can be held without deadlocking the script that sent it.
    let pending = egress_gate_pending();
    // Held until this frame is either queued or sent. A flush runs on another
    // thread, so releasing here would let it drain its queue between the test
    // below and the send, putting a later frame ahead of an earlier one.
    let mut deferred = ws_deferred().lock().unwrap();
    let already_deferring = deferred.contains_key(&id);
    if pending.is_some() || already_deferring {
        deferred.entry(id).or_default().push(out);
        if !already_deferring {
            // Detached onto the HOST runtime (`op_handle`) deliberately:
            // this flush exists precisely to outlive the dispatch that
            // produced the frames — a writing connect handler's ready frame,
            // an alarm broadcast — and it awaits a durability ticket that
            // resolves with no isolate involvement. Both region-owned homes
            // silently kill it: `asyncrt::enqueue`'s future is aborted when
            // the dispatch region closes, and the isolate thread's local
            // runtime (`asyncrt::handle`) stops being polled the moment the
            // dispatch returns. Either way the frames never left the
            // process.
            asyncrt::op_handle().spawn(async move {
                let held = await_egress_gate(pending).await;
                let mut deferred = ws_deferred().lock().unwrap();
                let frames = deferred.remove(&id).unwrap_or_default();
                match held {
                    // Unprovable: these frames describe a write the fleet may
                    // never have, so they must not be delivered. Dropping them
                    // and leaving the socket open is not an option -- a
                    // WebSocket is an ordered stream, and a peer cannot see a
                    // hole in one. It would read the frames on either side of
                    // the gap as consecutive.
                    //
                    // Close instead. A truncated stream is something the peer
                    // can detect and resynchronise from; a silently incomplete
                    // one is not. The cell is reset underneath this as well,
                    // but that is a separate path and this must not depend on
                    // its timing.
                    Err(_) => {
                        ws_emit_batch(vec![(
                            id,
                            WsOut::Close(
                                1011,
                                "celld could not prove the write behind this message durable"
                                    .to_string(),
                            ),
                        )]);
                    }
                    Ok(()) => {
                        ws_emit_batch(frames.into_iter().map(|out| (id, out)).collect());
                    }
                }
            });
        }
        return;
    }
    ws_registry().lock().unwrap().emit(id, out);
}

/// Flush frames the output gate held: send each to its socket's task. Called
/// from the actor thread once the gating write is proved durable.
pub fn ws_emit_batch(frames: Vec<(u64, WsOut)>) {
    let mut registry = ws_registry().lock().unwrap();
    for (id, out) in frames {
        registry.emit(id, out);
    }
}

/// Break a cell's sockets: the output gate could not prove a write durable, so
/// close every socket the cell owns rather than let a client keep a connection
/// whose acknowledged effects may not have persisted (a reset DO).
pub fn ws_close_scope(scope: &str, code: u16, reason: &str) {
    let mut registry = ws_registry().lock().unwrap();
    let ids: Vec<u64> = registry
        .metadata
        .iter()
        .filter(|(_, meta)| meta.scope == scope)
        .map(|(id, _)| *id)
        .collect();
    for id in ids {
        registry.emit(id, WsOut::Close(code, reason.to_string()));
    }
}

thread_local! {
    // One outbound HTTP client per JS thread — building it per fetch rebuilds
    // the TLS stack every call (async-op-hazards.md).
    static HTTP: reqwest::Client = reqwest::Client::new();
    static HTTP_MANUAL: reqwest::Client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none()).build().unwrap();
    static DO_ID_KEYS: RefCell<HashMap<String, [u8; 32]>> = RefCell::new(HashMap::new());
}

/// One `celld_logic::gate::InputGate` per cell.
///
/// The logic decides; this is only the map and the ids. It replaces the
/// promise chain that used to live in `harness.js`, which serialised blocks
/// against each other but did nothing about *delivery* — so a second event
/// could arrive mid-block, and under real concurrency that wedged the cell.
///
/// Keyed by cell scope rather than held on the isolate, because a gate
/// belongs to a cell and cells share isolates.
static CELL_GATES: OnceLock<Mutex<HashMap<String, celld_logic::gate::InputGate>>> = OnceLock::new();
static NEXT_GATE_EVENT: AtomicU64 = AtomicU64::new(1);

fn cell_gates() -> &'static Mutex<HashMap<String, celld_logic::gate::InputGate>> {
    CELL_GATES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What a waiting event is told when the gate finally opens: nothing, or
/// the reason the holder failed.
type GateWake = tokio::sync::oneshot::Sender<Result<(), String>>;

static GATE_WAITERS: OnceLock<Mutex<HashMap<String, Vec<GateWake>>>> = OnceLock::new();

/// Events waiting for a cell's input gate to open, in arrival order.
///
/// Step 6 deleted this queue, correctly at the time: an event the gate
/// refused stayed on the cell's job channel until a later delivery point
/// took it, so the channel *was* the queue and a second one could disagree
/// with it. Drives have no channel, so a refused event needs somewhere to
/// wait, and workerd keeps the same structure for the same reason
/// (`io-gate.h`, `kj::List<Waiter, &Waiter::link> waiters`).
///
/// In the shell rather than in `celld_logic::gate`, because what waits is a
/// tokio task and the core is sans-IO. The core still owns the decision —
/// `is_open` — and this owns only the waking.
fn gate_waiters() -> &'static Mutex<HashMap<String, Vec<GateWake>>> {
    GATE_WAITERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Take a ticket to be woken when `cell`'s gate opens, or `None` if it is
/// open now.
///
/// The gate's lock is held across the check and the enqueue, so a release
/// that lands between the two cannot leave an event waiting on a gate that
/// is already open.
pub fn cell_gate_wait(cell: &str) -> Option<tokio::sync::oneshot::Receiver<Result<(), String>>> {
    let gates = cell_gates().lock().unwrap();
    if gates.get(cell).is_none_or(|gate| gate.is_open()) {
        return None;
    }
    let (wake, waiter) = tokio::sync::oneshot::channel();
    gate_waiters()
        .lock()
        .unwrap()
        .entry(cell.to_string())
        .or_default()
        .push(wake);
    drop(gates);
    Some(waiter)
}

/// Wake everything waiting on `cell`'s gate. Each re-checks and re-queues if
/// another block took the gate first, so waking all of them is correct and
/// the order they resume in is theirs to lose, not this function's to keep.
fn wake_gate_waiters(cell: &str, outcome: Result<(), String>) {
    let waiters = gate_waiters().lock().unwrap().remove(cell);
    for wake in waiters.into_iter().flatten() {
        let _ = wake.send(outcome.clone());
    }
}

/// The event holding this cell's gate died without releasing it.
///
/// Only execution termination reaches here: every other exit from a block
/// runs the `finally` in `harness.js`. Without it a cell whose blocking
/// request was killed would refuse every later event forever.
fn cell_gate_abandon(scope: &str) {
    if let Some(gate) = cell_gates().lock().unwrap().get_mut(scope) {
        gate.abandon();
    }
    // The holder died without running its `finally`, so nobody can say why.
    // Refuse the waiters anyway: the cell it queued behind is gone.
    wake_gate_waiters(
        scope,
        Err("the cell's critical section ended without releasing".to_string()),
    );
}

/// JS promise resolvers awaiting an async op, keyed by the op's id.
///
/// **Process-wide, not per thread.** Under D1 a request's turns run on
/// whichever tokio worker picks them up, so a resolver registered on one
/// thread is resolved from another; a thread-local map loses it, and
/// `resolve_res` fails to find the resolver and returns silently, leaving the
/// handler awaiting a promise nothing will ever settle.
///
/// One map for every isolate is safe because op ids come from a single
/// process-wide counter (`asyncrt::NEXT_ID`), so an id names exactly one
/// resolver in exactly one isolate's heap, and only that isolate's holder
/// ever looks it up.
static PROMISES: OnceLock<Mutex<HashMap<u64, v8::Global<v8::PromiseResolver>>>> = OnceLock::new();

fn promises() -> &'static Mutex<HashMap<u64, v8::Global<v8::PromiseResolver>>> {
    PROMISES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Requests cancelled by a reentrant `AbortFetch`. Global for the same reason
/// as [`promises`]: the turn that observes a cancellation need not be on the
/// thread that recorded it.
static CANCELLED_REQUESTS: OnceLock<Mutex<HashSet<RequestId>>> = OnceLock::new();

fn cancelled_requests() -> &'static Mutex<HashSet<RequestId>> {
    CANCELLED_REQUESTS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn promise_store(id: u64, r: v8::Global<v8::PromiseResolver>) {
    promises().lock().unwrap().insert(id, r);
}

/// Resolve or reject op `id`'s promise with its outcome.
fn resolve_res(tc: &mut v8::PinScope, id: u64, res: Result<asyncrt::OpOut, String>) {
    let g = match promises().lock().unwrap().remove(&id) {
        Some(g) => g,
        None => return,
    };
    let r = v8::Local::new(tc, g);
    match res {
        Ok(asyncrt::OpOut::Str(v)) => {
            let s = v8::String::new(tc, &v).unwrap();
            r.resolve(tc, s.into());
        }
        Ok(asyncrt::OpOut::Bytes(b)) => {
            let v = bytes_value(tc, b);
            r.resolve(tc, v);
        }
        Err(e) => {
            let s = v8::String::new(tc, &e).unwrap();
            let ex = v8::Exception::error(tc, s);
            r.reject(tc, ex);
        }
    }
}

/// Move `bytes` into a `Uint8Array` without copying.
fn bytes_value<'s>(scope: &mut v8::PinScope<'s, '_>, bytes: Vec<u8>) -> v8::Local<'s, v8::Value> {
    let len = bytes.len();
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    v8::Uint8Array::new(scope, buffer, 0, len).unwrap().into()
}

pub fn handler_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        Duration::from_secs(
            std::env::var("CELLD_HANDLER_BUDGET_S")
                .ok()
                .and_then(|value| value.parse().ok())
                .filter(|seconds| *seconds > 0)
                .unwrap_or(300),
        )
    })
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
static PENDING_ABORT_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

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

pub fn take_request_cancellation(request_id: Option<RequestId>) -> bool {
    request_id.is_some_and(|request_id| {
        cancelled_requests().lock().unwrap().remove(&request_id) || take_pending_abort(request_id)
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
    let mut region: JoinSet<(u64, Result<asyncrt::OpOut, String>)> = JoinSet::new();
    ws_region_enter();
    // Paired with `ws_region_exit` on the close path below, which every exit
    // from this function reaches.
    struct WsRegionGuard;
    impl Drop for WsRegionGuard {
        fn drop(&mut self) {
            ws_region_exit();
        }
    }
    let _ws_region = WsRegionGuard;
    let mut idmap: HashMap<tokio::task::Id, u64> = HashMap::new();
    let started = Instant::now();
    let budget = handler_budget();
    let mut on_fulfilled = Some(on_fulfilled);
    let mut output = None;
    let mut background = None;
    let mut request_cancelled = false;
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
                v8::PromiseState::Rejected => {
                    break Err(anyhow!("rejected: {}", reject_reason(tc, promise)))
                }
                v8::PromiseState::Pending => {}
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
        if region.is_empty() {
            if request_cancelled {
                tracing::warn!("request-cancellation waitUntil stalled with no pending op");
                break Ok(RunLoopOutcome::RequestCancelled);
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
        let wait = if request_id.is_some() {
            remaining.min(Duration::from_millis(10))
        } else {
            remaining
        };
        let joined = asyncrt::block_on(async {
            tokio::time::timeout(wait, region.join_next_with_id()).await
        });
        match joined {
            Ok(Some(Ok((tid, (id, res))))) => {
                idmap.remove(&tid);
                resolve_res(tc, id, res);
            }
            Ok(Some(Err(je))) => {
                // op panicked/aborted → reject its promise
                if let Some(id) = idmap.remove(&je.id()) {
                    resolve_res(tc, id, Err("op aborted".into()));
                }
            }
            Ok(None) => {} // region drained concurrently; loop re-checks
            Err(_) if request_id.is_some() => continue,
            Err(_) => break Err(anyhow!("handler exceeded {}s budget", budget.as_secs())),
        }
    };
    // region close: `region` drops here (aborts survivors); purge resolvers for
    // anything still pending or enqueued-but-unspawned so PROMISES can't leak.
    {
        let mut promises = promises().lock().unwrap();
        for id in idmap.values() {
            promises.remove(id);
        }
        for (id, _) in asyncrt::drain_spawns() {
            promises.remove(&id);
        }
    }
    result
}

fn run_loop<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    promise: v8::Local<v8::Promise>,
) -> Result<v8::Local<'s, v8::Value>> {
    match run_loop_then(tc, promise, None, false, |_tc, value| Ok((value, None)))? {
        RunLoopOutcome::Complete(value) => Ok(value),
        RunLoopOutcome::RequestCancelled => Err(anyhow!("The client has disconnected")),
    }
}

fn resolved_promise<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    value: v8::Local<'s, v8::Value>,
) -> Result<v8::Local<'s, v8::Promise>> {
    let resolver =
        v8::PromiseResolver::new(tc).ok_or_else(|| anyhow!("could not create event promise"))?;
    resolver.resolve(tc, value);
    Ok(resolver.get_promise(tc))
}

/// Publish a fetch response when the handler settles, then keep driving the
/// event region so waitUntil work can complete without delaying headers or a
/// streaming body.
fn complete_fetch_event<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    ret: v8::Local<'s, v8::Value>,
    critical_scope: Option<&str>,
    // The cell's committed-write position sampled before the handler ran. The
    // response's `write_position` is set only if the handler advanced it, so
    // the output gate sees a per-request write and ignores celld's own
    // activation-time writes (the DO actor name, alarm bookkeeping).
    writes_before: Option<u64>,
    request_id: Option<RequestId>,
    reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
) {
    let promise = match ret.try_cast::<v8::Promise>() {
        Ok(promise) => Ok(promise),
        Err(_) => resolved_promise(tc, ret),
    };
    let mut reply = Some(reply);
    let result = promise.and_then(|promise| {
        run_loop_then(tc, promise, request_id, false, |tc, value| {
            if let Some(error) = critical_scope.and_then(storage::sql_critical_error) {
                return Err(anyhow!(error));
            }
            let mut response = read_response(tc, value)?;
            // Gate on durability only if this handler advanced the cell's
            // committed-write position past where it was before the handler
            // ran -- a per-request write, not celld's activation writes.
            response.write_position = write_delta(
                writes_before,
                critical_scope.and_then(storage::write_position),
            );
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
    request_id: Option<RequestId>,
) -> Result<v8::Local<'s, v8::Value>> {
    let promise = match ret.try_cast::<v8::Promise>() {
        Ok(promise) => promise,
        Err(_) => resolved_promise(tc, ret)?,
    };
    let result = run_loop_then(tc, promise, request_id, true, |tc, value| {
        Ok((value, end_event_context(tc)?))
    });
    match result {
        Ok(RunLoopOutcome::Complete(value)) => Ok(value),
        Ok(RunLoopOutcome::RequestCancelled) => Err(anyhow!("The client has disconnected")),
        Err(error) => {
            let _ = end_event_context(tc);
            Err(error)
        }
    }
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

/// The rejection reason of a settled-rejected promise, with a little stack.
fn reject_reason(tc: &mut v8::PinScope, p: v8::Local<v8::Promise>) -> String {
    let r = p.result(tc);
    let msg = r.to_rust_string_lossy(tc);
    let stk = r
        .to_object(tc)
        .and_then(|o| {
            let k = v8::String::new(tc, "stack")?;
            o.get(tc, k.into())
        })
        .map(|s| s.to_rust_string_lossy(tc))
        .unwrap_or_default();
    let tail = stk
        .lines()
        .skip(1)
        .take(3)
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join(" <- ");
    if tail.is_empty() {
        msg
    } else {
        format!("{msg} [{tail}]")
    }
}

pub struct Engine;
impl Engine {
    pub fn init() {
        // No `v8::icu::set_common_data_78` call: the rusty_v8 152 prebuilt
        // statically links the complete ICU data (full locale tables and
        // regex property-of-strings, e.g. /\p{RGI_Emoji}/v — verified
        // empirically), so overriding it with an embedded icudtl.dat only
        // duplicated 10.8 MB in the binary. A test pins that coverage, so a
        // future v8 bump that reduces the builtin data fails rather than
        // silently narrowing it; the fix would be to re-embed rusty_v8's
        // `third_party/icu/common/icudtl.dat`, 16-byte-aligned.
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
    /// `websocket_standard_binary_type`: `binaryType` defaults to `"blob"` and
    /// a binary message arrives as a `Blob`, per the WHATWG default. Without
    /// it celld keeps the historical `"arraybuffer"`.
    pub websocket_standard_binary_type: bool,
}

pub struct WorkerConfig {
    src: String,
    pub script_name: String,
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
    /// `env` name of the Worker Loader binding, if this Worker may spawn
    /// dynamic isolates.
    loader_binding: Option<String>,
    /// Ambient outbound authority. Loaded workers may be denied.
    egress: EgressPolicy,
    /// Extra `env` values a loaded worker was handed, as a JSON object string
    /// merged onto its `env`. Loader-only; empty for normal workers.
    loader_env: Option<String>,
    /// A loaded worker's non-main modules as (name, source), so the main module
    /// can import siblings. Loader-only; empty for normal single-file bundles.
    loader_modules: Vec<(String, String)>,
}

pub struct WorkerConfigOptions {
    pub src: String,
    pub script_name: String,
    pub do_classes: Vec<String>,
    pub bindings: Vec<(String, String)>,
    pub r2_bindings: Vec<String>,
    pub ai_binding: Option<String>,
    pub vars: Vec<(String, String)>,
    pub node: String,
    pub text: Vec<(String, String)>,
    pub compat: Compat,
}

impl WorkerConfig {
    pub fn new(options: WorkerConfigOptions) -> Self {
        let WorkerConfigOptions {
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
        } = options;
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
            loader_binding: None,
            egress: EgressPolicy::Allow,
            loader_env: None,
            loader_modules: Vec::new(),
        }
    }

    /// Grant this Worker a Worker Loader binding at `env` name `binding`.
    pub fn with_loader(mut self, binding: Option<String>) -> Self {
        self.loader_binding = binding;
        self
    }

    /// Set this Worker's ambient outbound authority (loaded workers only).
    fn with_egress(mut self, egress: EgressPolicy) -> Self {
        self.egress = egress;
        self
    }

    /// Merge `env` (a JSON object string) onto a loaded worker's `env`.
    fn with_loader_env(mut self, env: Option<String>) -> Self {
        self.loader_env = env;
        self
    }

    /// Non-main modules a loaded worker's main module may import.
    fn with_loader_modules(mut self, modules: Vec<(String, String)>) -> Self {
        self.loader_modules = modules;
        self
    }

    /// Declare the service bindings this Worker may call.
    pub fn with_services(mut self, services: Vec<(String, String, Option<String>)>) -> Self {
        self.services = services;
        self
    }

    pub fn with_asset_binding(mut self, binding: Option<String>) -> Self {
        self.asset_binding = binding;
        self
    }
}

pub struct Worker {
    inner: Option<WorkerIsolate>,
    config: Arc<WorkerConfig>,
    owned: Arc<[String]>,
}

pub struct WorkerIsolate {
    /// Shared rather than owned: under D1 an isolate belongs to no thread,
    /// and a worker enters it by taking its `v8::Locker`
    /// (wiki/designs/isolate-threading.md).
    ///
    /// Every `lock()` below blocks until the current holder releases. That is
    /// only safe because the pool takes an async permit for this isolate
    /// first, so the lock is uncontended by construction; a `lock()` reached
    /// without that permit would be a blocking call on a tokio worker.
    isolate: v8::SharedIsolate,
    /// The one realm this isolate has: its context, and the entry `fetch`
    /// that lives in it.
    ///
    /// It was a `HashMap` keyed by cell, on the premise that a cell needs a
    /// realm of its own. It does not, and nothing ever put a second one in.
    /// The harness already keys instances by scope (`__cell.instances`), and
    /// Durable Objects **share** a context per script rather than getting one
    /// each — a context per cell would also duplicate the compiled module per
    /// cell, which is most of what sharing an isolate saves.
    realm: Realm,
    original_heap_limit: usize,
    runtime_state: Arc<ActorRuntimeState>,
    /// The storage of the cells this isolate hosts.
    ///
    /// It lives here, and not in a thread-local, because a driven cell's
    /// turns run on whatever tokio worker holds the isolate. See
    /// `storage::Cells`.
    cells: storage::Cells,
}

/// An isolate's context and the entry `fetch` that lives in it.
///
/// `fetch` is here rather than beside the isolate because a function is a
/// value in the realm that created it.
struct Realm {
    context: v8::Global<v8::Context>,
    fetch: v8::Global<v8::Function>,
}

impl WorkerIsolate {
    /// Take the isolate for one turn, and make the cells it hosts reachable
    /// while it is held.
    ///
    /// The two belong together. The lock is what makes this thread the only
    /// one that can touch the isolate, and a cell's SQLite handles are part
    /// of what it may touch — so a locker taken without installing them
    /// would let a turn reach no storage at all, or another isolate's.
    /// Pairing them here is why no call site has to remember.
    fn lock(&self) -> (v8::Locker<'_>, storage::Installed) {
        (self.isolate.lock(), self.cells.install())
    }

    /// Localise the realm for one turn.
    ///
    /// **Taking the scope is the point.** Reaching a realm means touching
    /// `Global` handles, which on a shared isolate is only legal while its
    /// `Locker` is held — and there is no scope to pass until the isolate is
    /// locked. So the requirement is structural rather than a comment asking
    /// callers to remember it. It was a comment, and the one call site that
    /// forgot cloned two `Global`s a line too early; the panic happened
    /// inside a spawned request task, where tokio swallowed it and it
    /// surfaced only as a poisoned mutex on every later request.
    fn realm<'s>(&self, hs: &mut v8::PinScope<'s, '_, ()>) -> Entered<'s> {
        Entered {
            context: v8::Local::new(hs, &self.realm.context),
            fetch: v8::Local::new(hs, &self.realm.fetch),
        }
    }
}

/// One realm, entered. Valid only for the scope that produced it, which is
/// what ties it to the isolate being locked.
struct Entered<'s> {
    context: v8::Local<'s, v8::Context>,
    fetch: v8::Local<'s, v8::Function>,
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

/// Ambient outbound authority for an isolate. Normal workers keep `Allow`; a
/// Worker Loader can hand a loaded worker `Deny` (globalOutbound: null) so its
/// global `fetch()` throws and it must reach the world through `env`
/// capabilities.
#[derive(Clone, Copy, Default, PartialEq)]
enum EgressPolicy {
    #[default]
    Allow,
    Deny,
}

#[derive(Default)]
struct ActorRuntimeState {
    termination: std::sync::Mutex<Option<ExecutionTermination>>,
    pending_puts: std::sync::Mutex<PendingPuts>,
    worker_exit_requested: AtomicBool,
    egress: EgressPolicy,
}

struct ExecutionTermination {
    error: String,
    actor_scope: Option<String>,
}

fn finish_terminated_actor_event(scope: &mut v8::PinScope, actor_scope: &str) {
    // The one exit from a block that runs no JS, so the `finally` in
    // harness.js never releases. Leave it and the cell refuses everything
    // from here on.
    cell_gate_abandon(actor_scope);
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
    let termination = state.and_then(|state| state.termination.lock().ok()?.take());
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
    std::env::var("CELLD_V8_HEAP_LIMIT_MB")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .and_then(|megabytes| megabytes.checked_mul(1024 * 1024))
        .filter(|bytes| *bytes > 0)
        .unwrap_or(DEFAULT_V8_HEAP_LIMIT_BYTES)
}

impl Drop for WorkerIsolate {
    fn drop(&mut self) {
        let limit = self.original_heap_limit;
        let (mut locker, _cells) = self.lock();
        locker.remove_near_heap_limit_callback(near_heap_limit, limit);
    }
}

/// One in-flight request inside a shared isolate.
///
/// Owned by the request's own tokio task, which is why every field is
/// `Send`: the task suspends between turns and can resume on any worker,
/// then re-enters the isolate it is affiliated with.
/// Where a finished handler's result goes, and in what shape.
///
/// A fetch answers an `HttpResponse` and an entrypoint RPC answers bytes.
/// Everything between — the turn loop, the op region, cancellation, the
/// budget — is identical, so the difference lives here rather than in two
/// copies of `drive`.
pub enum Answer {
    Fetch(tokio::sync::oneshot::Sender<Result<HttpResponse>>),
    Rpc(tokio::sync::oneshot::Sender<Result<Vec<u8>>>),
    /// A DO method call, which answers a value rather than a response.
    CellRpc(tokio::sync::oneshot::Sender<Result<RpcOutcome>>),
    /// A `webSocketMessage`, which answers the frames the output gate held
    /// and the write they are gated on.
    WsMessage(tokio::sync::oneshot::Sender<Result<WsDispatch>>),
    /// An event whose result is that it finished: `webSocketOpen`,
    /// `webSocketClose`.
    Ack(tokio::sync::oneshot::Sender<Result<()>>),
    /// An alarm, which answers whatever alarm the handler left armed.
    Alarm(tokio::sync::oneshot::Sender<Result<(Option<i64>, Option<u64>)>>),
}

impl Answer {
    /// Send an error, whichever shape the caller is waiting for.
    fn fail(self, error: anyhow::Error) {
        match self {
            Answer::Fetch(reply) => drop(reply.send(Err(error))),
            Answer::Rpc(reply) => drop(reply.send(Err(error))),
            Answer::CellRpc(reply) => drop(reply.send(Err(error))),
            Answer::WsMessage(reply) => drop(reply.send(Err(error))),
            Answer::Ack(reply) => drop(reply.send(Err(error))),
            Answer::Alarm(reply) => drop(reply.send(Err(error))),
        }
    }
}

pub struct InFlight {
    /// The handler's promise. A `Global` because it outlives the turn that
    /// created it: Locals never cross a turn, exactly as workerd's
    /// `Worker::Lock` never does.
    promise: v8::Global<v8::Promise>,
    context: Arc<IoContext>,
    /// The cell this event belongs to, and `None` for stateless work.
    ///
    /// It is what the storage-shaped parts of settling — the durability
    /// position, a fatal SQL error — are read against.
    scope: Option<String>,
    /// The cell's committed-write position before the handler ran.
    ///
    /// The answer carries a write position only if the handler advanced it,
    /// so the output gate sees a write this event made and ignores celld's
    /// own activation writes (the actor name, alarm bookkeeping).
    writes_before: Option<u64>,
    request_id: Option<RequestId>,
    active_request_id: Option<RequestId>,
    reply: Option<Answer>,
    /// `waitUntil` work still running after the response was sent. The
    /// request stays in flight until it settles, as the single-request loop
    /// keeps driving it.
    background: Option<v8::Global<v8::Promise>>,
    /// Ops this request is waiting on, so a completion can be attributed to
    /// the request whose context must be current while its continuation runs.
    ops: std::collections::HashSet<u64>,
    /// The alarm bookkeeping this entry still owes, if it is one.
    alarm: Option<AlarmClaim>,
    started: Instant,
    /// The sampled trace this entry records into, `None` when telemetry
    /// is off or the trace was not sampled. Installed into the isolate's
    /// CPED slot for every turn, so promise continuations carry it.
    trace: Option<crate::telemetry::TraceIds>,
}

impl InFlight {
    /// Read the handler's settled value in the shape this entry answers, end
    /// the event, and reply.
    ///
    /// Every shape ends the event exactly once, whether it produced a value
    /// or an error — ending it is what yields the `waitUntil` work the entry
    /// keeps driving afterwards, and a shape that skipped it on the error
    /// path would leave the context open.
    fn answer_settled<'s>(
        &mut self,
        tc: &mut v8::PinScope<'s, '_>,
        value: v8::Local<'s, v8::Value>,
    ) {
        let Some(reply) = self.reply.take() else {
            return;
        };
        // A cell whose SQL failed fatally cannot answer whatever the handler
        // returned: the storage the handler read may not be what the cell
        // has.
        if let Some(error) = self.scope.as_deref().and_then(storage::sql_critical_error) {
            let _ = end_event_context(tc);
            reply.fail(anyhow!(error));
            return;
        }
        self.background = match reply {
            Answer::Fetch(reply) => {
                let read = read_response(tc, value).map(|mut response| {
                    response.write_position = self.write_delta();
                    response
                });
                send_and_end(tc, reply, read)
            }
            Answer::Rpc(reply) => {
                let read =
                    view_bytes(value).ok_or_else(|| anyhow!("entrypoint RPC answered non-bytes"));
                send_and_end(tc, reply, read)
            }
            Answer::CellRpc(reply) => {
                let outcome = RpcOutcome {
                    data: rpc_data_ret(tc, value),
                    write_position: self.write_delta(),
                };
                send_and_end(tc, reply, Ok(outcome))
            }
            Answer::WsMessage(reply) => {
                let dispatch = WsDispatch {
                    frames: ws_capture_take(),
                    write_position: self.write_delta(),
                };
                send_and_end(tc, reply, Ok(dispatch))
            }
            Answer::Ack(reply) => send_and_end(tc, reply, Ok(())),
            Answer::Alarm(reply) => {
                // The handler ran and returned, so close the claim as a
                // success. This is the only path that does: every other
                // `settle_alarm` call site records a failure, and without
                // this one a *successful* alarm was recorded as one to
                // retry — which re-armed it forever, kept the cell busy,
                // and meant an eviction waiting for the cell to go quiet
                // never got its turn.
                self.settle_alarm(true, false);
                // Read what stands *after* that cleanup, and take the delta
                // last so it covers the cleanup's own commit — which is the
                // write the core must prove durable before it settles the
                // alarm.
                let alarm = self
                    .scope
                    .as_deref()
                    .map(storage::get_alarm)
                    .unwrap_or(None);
                send_and_end(tc, reply, Ok((alarm, self.write_delta())))
            }
        };
    }

    /// The write position to gate this answer on: `None` unless the handler
    /// advanced the cell's committed writes past where they were.
    fn write_delta(&self) -> Option<u64> {
        write_delta(
            self.writes_before,
            self.scope.as_deref().and_then(storage::write_position),
        )
    }

    /// Fail whichever shape is waiting, without knowing which.
    ///
    /// An alarm that fails here failed for a reason that is not the
    /// handler's — a budget overrun, a disconnect — so it does not count
    /// against the retry limit. A handler that threw is recorded by
    /// `settle`, which knows that it did, before it reaches this.
    fn fail(&mut self, error: anyhow::Error) {
        if let Some(reply) = self.reply.take() {
            self.settle_alarm(false, false);
            reply.fail(error);
        }
    }

    /// Record how a claimed alarm ended. Runs once; later calls do nothing.
    fn settle_alarm(&mut self, ok: bool, counts_against_limit: bool) {
        let (Some(scope), Some(claim)) = (self.scope.as_deref(), self.alarm.take()) else {
            return;
        };
        if ok {
            storage::finish_alarm_handler(scope, true, claim.now_ms);
        } else {
            storage::finish_alarm_handler_with_retry_policy(
                scope,
                false,
                claim.now_ms,
                counts_against_limit,
            );
        }
    }

    /// Whether a claimed alarm's outcome is still unrecorded. True only
    /// where the event ended without ever entering the isolate again.
    pub fn owes_alarm(&self) -> bool {
        self.alarm.is_some()
    }

    /// Done when the response has been sent and nothing is left running.
    pub fn finished(&self) -> bool {
        self.reply.is_none() && self.background.is_none() && self.ops.is_empty()
    }

    /// How long this handler may still run, or `None` once it has answered.
    ///
    /// The budget bounds the *response*, not the request: `waitUntil` work
    /// continues after the client has been served and is not charged for the
    /// time the handler already spent.
    pub fn remaining(&self, budget: Duration) -> Option<Duration> {
        self.reply
            .is_some()
            .then(|| budget.saturating_sub(self.started.elapsed()))
    }

    /// Give up on a handler that will not settle.
    pub fn time_out(&mut self, budget: Duration) {
        self.fail(anyhow!("handler exceeded {}s budget", budget.as_secs()));
    }

    /// Nothing this request awaits can move it, so it will never settle on
    /// its own. Reachable when a handler awaits a promise only some *other*
    /// request could resolve — which the pump concealed, because it settled
    /// every entry on every turn whoever the turn belonged to.
    pub fn stuck(&mut self) {
        self.fail(anyhow!("handler is waiting on nothing"));
        self.background = None;
    }

    /// Has the client been answered? `waitUntil` work can still be running.
    pub fn answered(&self) -> bool {
        self.reply.is_none()
    }

    /// Whether a client can still disconnect from this request. A request
    /// with no id is internal and has no client to hang up.
    pub fn cancellable(&self) -> bool {
        self.reply.is_some() && self.request_id.is_some()
    }

    pub fn request_id(&self) -> Option<RequestId> {
        self.request_id
    }

    /// The request is over and its remaining ops are being dropped. Purge
    /// their resolvers.
    ///
    /// `promises()` is process-wide and an op that never completes would
    /// otherwise leave its `Global<PromiseResolver>` there for the life of
    /// the process. `run_loop_then` does the same when its region closes;
    /// a request that drives itself has to do it on its own way out.
    pub fn abandon(&mut self) {
        if self.ops.is_empty() {
            return;
        }
        let mut promises = promises().lock().unwrap();
        for id in self.ops.drain() {
            promises.remove(&id);
        }
    }
}

/// The CPED slot carries two riders in one immutable record: the
/// harness's async-context frame (`__als_get`/`__als_set` — ALS and
/// request-context confinement) and telemetry's trace context. Each
/// write builds a fresh two-element array preserving the other rider,
/// so V8's per-reaction snapshots restore both atomically and neither
/// feature can stomp the other — the collision the trace-join test
/// caught when telemetry first took the whole slot.
///
/// The empty state stays *empty*: when both riders are absent the slot
/// is undefined, which V8 fast-paths, and "off is structural" holds.
fn cped_parts<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> (v8::Local<'s, v8::Value>, v8::Local<'s, v8::Value>) {
    let data = scope.get_continuation_preserved_embedder_data();
    if let Ok(record) = v8::Local::<v8::Array>::try_from(data) {
        if record.length() == 2 {
            let undefined = v8::undefined(scope).into();
            return (
                record.get_index(scope, 0).unwrap_or(undefined),
                record.get_index(scope, 1).unwrap_or(undefined),
            );
        }
    }
    // Any non-record value is a bare frame from before this scheme, or
    // the empty slot.
    (data, v8::undefined(scope).into())
}

fn cped_frame<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
    cped_parts(scope).0
}

fn cped_trace<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
    cped_parts(scope).1
}

fn set_cped(scope: &mut v8::PinScope, frame: v8::Local<v8::Value>, trace: v8::Local<v8::Value>) {
    if frame.is_undefined() && trace.is_undefined() {
        let undefined = v8::undefined(scope).into();
        scope.set_continuation_preserved_embedder_data(undefined);
        return;
    }
    let record = v8::Array::new(scope, 2);
    record.set_index(scope, 0, frame);
    record.set_index(scope, 1, trace);
    scope.set_continuation_preserved_embedder_data(record.into());
}

/// Install a trace context into the isolate's CPED slot for one turn.
///
/// V8 snapshots continuation-preserved embedder data when a promise
/// reaction is registered and restores it while the reaction runs. That
/// is the exactness `console.log` correlation needs: a continuation
/// belonging to a *different* entry that runs during this turn's
/// microtask checkpoint carries its own context, not this turn's
/// (wiki/designs/otel.md). The layout is 16 trace-id bytes then 8
/// span-id bytes in one 24-byte ArrayBuffer, fresh per turn — cheap at
/// sampled rates, and nothing outlives V8's own snapshots.
///
/// Returns the previous slot value *only when something was installed*;
/// the caller restores it before releasing the isolate. An untraced
/// turn touches CPED not at all — every traced turn restores what it
/// found, so the ambient slot between turns is always empty, and "off
/// is structural" stays true at the V8 boundary too (the -13% the
/// always-read version cost at 1% sampling was measured, not guessed).
fn install_trace<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    trace: Option<&crate::telemetry::TraceIds>,
) -> Option<v8::Local<'s, v8::Value>> {
    let ids = trace?;
    let previous = scope.get_continuation_preserved_embedder_data();
    let buffer = v8::ArrayBuffer::new(scope, 24);
    let data = buffer.get_backing_store().data()?;
    let bytes = data.as_ptr() as *mut u8;
    // SAFETY: a freshly created 24-byte buffer, written before any JS
    // can see it.
    unsafe {
        std::ptr::copy_nonoverlapping(ids.trace_id.as_ptr(), bytes, 16);
        std::ptr::copy_nonoverlapping(ids.span_id.as_ptr(), bytes.add(16), 8);
    }
    let frame = cped_frame(scope);
    set_cped(scope, frame, buffer.into());
    Some(previous)
}

fn restore_trace(scope: &mut v8::PinScope, previous: Option<v8::Local<v8::Value>>) {
    if let Some(previous) = previous {
        scope.set_continuation_preserved_embedder_data(previous);
    }
}

/// The trace context current at this exact point of JS execution, read
/// from CPED — the running turn's, or the running continuation's if V8
/// restored one. `None` when telemetry is off, the trace was unsampled,
/// or execution is outside any entry.
pub(crate) fn current_trace_ids(scope: &mut v8::PinScope) -> Option<crate::telemetry::TraceIds> {
    if !crate::telemetry::active() {
        return None;
    }
    let data = cped_trace(scope);
    let buffer = v8::Local::<v8::ArrayBuffer>::try_from(data).ok()?;
    if buffer.byte_length() != 24 {
        return None;
    }
    let data = buffer.get_backing_store().data()?;
    let bytes = data.as_ptr() as *const u8;
    let mut trace_id = [0u8; 16];
    let mut span_id = [0u8; 8];
    // SAFETY: length checked; the buffer is alive for this scope.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes, trace_id.as_mut_ptr(), 16);
        std::ptr::copy_nonoverlapping(bytes.add(16), span_id.as_mut_ptr(), 8);
    }
    Some(crate::telemetry::TraceIds { trace_id, span_id })
}

/// The isolate, entered for one turn. Everything a request does to a shared
/// isolate goes through one of these, and none of them may be held across an
/// await: the caller takes the pool's async permit first, runs a turn, and
/// leaves. See `wiki/designs/isolate-threading.md`.
impl Worker {
    /// Run a request's first turn.
    ///
    /// Returns what is now in flight — `None` when nothing is, the reply
    /// already carrying the error — and the ops the handler enqueued, which
    /// the caller awaits with no isolate held.
    pub fn turn_begin(
        &mut self,
        job: crate::WorkerJob,
        trace: Option<crate::telemetry::TraceIds>,
    ) -> (Option<InFlight>, Vec<Op>) {
        let Some(inner) = self.inner.as_mut() else {
            return (None, Vec::new());
        };
        let (mut locker, _cells) = inner.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = inner.realm(hs);
        let context = realm.context;
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();

        let previous = install_trace(tc, trace.as_ref());
        let out = match begin(tc, realm.fetch, job) {
            Begun::Running(mut entry) => {
                entry.trace = trace;
                // A handler that returned an already-resolved promise is
                // finished before it ever suspends, and must not wait for an
                // op it will never start.
                let ops = finish_turn(tc, &mut entry);
                (Some(*entry), ops)
            }
            Begun::Threw(answer) => {
                answer.fail(anyhow!("fetch threw: {}", exc!(tc)));
                (None, Vec::new())
            }
            Begun::Nothing => (None, Vec::new()),
        };
        restore_trace(tc, previous);
        out
    }

    /// Enter the isolate solely to end a request whose client has hung up.
    ///
    /// A suspended request notices the disconnect without any isolate — the
    /// flag is host state — so this is reached only when it has actually
    /// fired, rather than on a timer as the blocking run loop did.
    pub fn turn_cancel(&mut self, entry: &mut InFlight) -> Vec<Op> {
        let Some(inner) = self.inner.as_mut() else {
            return Vec::new();
        };
        let (mut locker, _cells) = inner.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = inner.realm(hs);
        let context = realm.context;
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();

        let previous = install_trace(tc, entry.trace.as_ref());
        cancel(tc, entry);
        let ops = finish_turn(tc, entry);
        restore_trace(tc, previous);
        ops
    }

    /// Run a later turn: resolve one of this request's ops, drain the
    /// microtasks that follow, and answer if the handler settled.
    pub fn turn_deliver(
        &mut self,
        entry: &mut InFlight,
        op: u64,
        res: Result<asyncrt::OpOut, String>,
    ) -> Vec<Op> {
        let Some(inner) = self.inner.as_mut() else {
            return Vec::new();
        };
        let (mut locker, _cells) = inner.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = inner.realm(hs);
        let context = realm.context;
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();

        let previous = install_trace(tc, entry.trace.as_ref());
        deliver(tc, entry, op, res);
        cancelled(tc, entry);
        let ops = finish_turn(tc, entry);
        restore_trace(tc, previous);
        ops
    }
}

/// Close a turn, whatever the turn did.
///
/// Every step earns its place and the order is the whole point:
///
/// 1. **settle** — the handler's promise may have resolved, so marshal the
///    response and answer. Marshalling can start a JS-to-host body pump and
///    register it with `waitUntil`.
/// 2. **checkpoint** — that pump's native ops exist only once the microtasks
///    which create them run.
/// 3. **settle again** — the checkpoint may itself have settled the promise,
///    or the `waitUntil` aggregate.
/// 4. **adopt** — only now is the set of ops this request waits on complete.
///
/// Draining before step 2 is the bug that made a streaming handler answer
/// with nothing outstanding and conclude it was waiting on nothing.
/// `run_loop_then` does the same thing at `published_this_turn`.
fn finish_turn(tc: &mut v8::PinScope, entry: &mut InFlight) -> Vec<Op> {
    settle(tc, entry);
    tc.perform_microtask_checkpoint();
    // `abort()` and `process.exit()` terminate execution without settling
    // the handler's promise, so an entry that only watched the promise would
    // wait on it forever and then report that it was waiting on nothing.
    // The blocking loop broke out of its loop here; an entry fails here.
    if let Some(error) = take_execution_termination(tc) {
        entry.fail(error);
        entry.background = None;
        entry.abandon();
        return Vec::new();
    }
    settle(tc, entry);
    adopt(entry)
}

/// An op the JS enqueued, and the id whose promise it resolves.
pub type Op = (u64, asyncrt::OpFuture);

/// Take the ops this turn enqueued, recording them as the request's own.
///
/// Drained after `settle`, not before: ending an event runs JS, and anything
/// that starts there belongs to this request too. The pump drained first and
/// so could attribute those to whichever entry it settled next.
fn adopt(entry: &mut InFlight) -> Vec<Op> {
    let spawns = asyncrt::drain_spawns();
    for (id, _) in &spawns {
        entry.ops.insert(*id);
    }
    spawns
}

/// What starting a request produced.
enum Begun {
    /// In flight. Its ops must be adopted and its promise driven.
    Running(Box<InFlight>),
    /// The handler threw before it could suspend, so nothing is in flight.
    /// The exception belongs to the caller's `TryCatch` — an unnameable type
    /// no signature here can take — so the caller reads it and answers.
    Threw(Answer),
    /// Nothing started: the job was not a fetch, or the reply already
    /// carries the error.
    Nothing,
}

/// Start a request: build it, call the Worker's `fetch`, and hand back what
/// is now in flight.
///
/// The half of a turn that runs *before* anything can suspend.
fn begin<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    fetch: v8::Local<'s, v8::Function>,
    job: crate::WorkerJob,
) -> Begun {
    let job = match job {
        crate::WorkerJob::Rpc {
            entrypoint,
            method,
            args,
            reply,
        } => return begin_entrypoint_rpc(tc, &entrypoint, &method, args, reply),
        job => job,
    };
    let crate::WorkerJob::Fetch {
        url,
        method,
        body,
        headers,
        request_id,
        reply,
        ..
    } = job
    else {
        return Begun::Nothing;
    };

    let context = IoContext::new();
    let guard = CurrentGuard::enter(context.clone());
    let started = start_fetch(tc, fetch, &url, &method, &body, &headers, request_id);
    let promise = match started {
        Ok(Started::Running(ret, active)) => match ret.try_cast::<v8::Promise>() {
            Ok(promise) => Ok((promise, active)),
            Err(_) => resolved_promise(tc, ret).map(|promise| (promise, active)),
        },
        Ok(Started::Threw) => {
            drop(guard);
            return Begun::Threw(Answer::Fetch(reply));
        }
        Err(error) => Err(error),
    };
    match promise {
        Ok((promise, active_request_id)) => {
            tc.perform_microtask_checkpoint();
            let entry = InFlight {
                promise: v8::Global::new(tc, promise),
                context,
                scope: None,
                writes_before: None,
                request_id,
                active_request_id,
                reply: Some(Answer::Fetch(reply)),
                background: None,
                ops: std::collections::HashSet::new(),
                alarm: None,
                started: Instant::now(),
                trace: None,
            };
            drop(guard);
            Begun::Running(Box::new(entry))
        }
        Err(error) => {
            drop(guard);
            let _ = reply.send(Err(error));
            Begun::Nothing
        }
    }
}

/// Start an entrypoint RPC's first turn.
///
/// The same shape as a fetch and deliberately so: call the handler, keep the
/// promise, and let `drive` pump it with no isolate held across the awaits.
/// `dispatch_entrypoint_rpc` did this by blocking inside `run_event_value`,
/// which is why RPC needed a thread of its own and why `WorkerPool` outlived
/// the fetch path.
fn begin_entrypoint_rpc(
    tc: &mut v8::PinScope,
    entrypoint: &str,
    method: &str,
    args: Vec<u8>,
    reply: tokio::sync::oneshot::Sender<Result<Vec<u8>>>,
) -> Begun {
    let context = IoContext::new();
    let guard = CurrentGuard::enter(context.clone());
    let global = tc.get_current_context().global(tc);
    let started = (|| {
        let key = v8::String::new(tc, "__dispatchEntrypointRpc").unwrap();
        let f: v8::Local<v8::Function> = global
            .get(tc, key.into())
            .ok_or_else(|| anyhow!("no __dispatchEntrypointRpc"))?
            .try_into()
            .map_err(|_| anyhow!("__dispatchEntrypointRpc is not a function"))?;
        let entrypoint = v8::String::new(tc, entrypoint).unwrap();
        let method = v8::String::new(tc, method).unwrap();
        let args = bytes_value(tc, args);
        let recv = v8::undefined(tc).into();
        begin_event_context(tc)?;
        let ret = f
            .call(tc, recv, &[entrypoint.into(), method.into(), args])
            .ok_or_else(|| anyhow!("entrypoint RPC threw"))?;
        match ret.try_cast::<v8::Promise>() {
            Ok(promise) => Ok(promise),
            Err(_) => resolved_promise(tc, ret),
        }
    })();
    match started {
        Ok(promise) => {
            tc.perform_microtask_checkpoint();
            let entry = InFlight {
                promise: v8::Global::new(tc, promise),
                context,
                scope: None,
                writes_before: None,
                request_id: None,
                active_request_id: None,
                reply: Some(Answer::Rpc(reply)),
                background: None,
                ops: std::collections::HashSet::new(),
                alarm: None,
                started: Instant::now(),
                trace: None,
            };
            drop(guard);
            Begun::Running(Box::new(entry))
        }
        Err(error) => {
            let _ = end_event_context(tc);
            drop(guard);
            let _ = reply.send(Err(error));
            Begun::Nothing
        }
    }
}

/// for the JSON flavor, a `Uint8Array` for structured clone.
fn rpc_data_value<'s>(scope: &mut v8::PinScope<'s, '_>, data: RpcData) -> v8::Local<'s, v8::Value> {
    match data {
        RpcData::Json(json) => v8::String::new(scope, &json).unwrap().into(),
        RpcData::V8(bytes) => bytes_value(scope, bytes),
    }
}

/// The inverse: `__dispatchRpc` answers in the flavor it was asked in.
fn rpc_data_ret(scope: &mut v8::PinScope, ret: v8::Local<v8::Value>) -> RpcData {
    match view_bytes(ret) {
        Some(bytes) => RpcData::V8(bytes),
        None => RpcData::Json(ret.to_rust_string_lossy(scope)),
    }
}

fn unix_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

/// End the event, then answer with what the handler produced.
///
/// Ending it is what yields the `waitUntil` aggregate the entry keeps
/// driving after the caller has been served, so it happens for every answer
/// shape and on the error path too.
fn send_and_end<T>(
    tc: &mut v8::PinScope,
    reply: tokio::sync::oneshot::Sender<Result<T>>,
    value: Result<T>,
) -> Option<v8::Global<v8::Promise>> {
    let background = end_event_context(tc).ok().flatten();
    let _ = reply.send(value);
    background.map(|promise| v8::Global::new(tc, promise))
}

/// A committed-write position only counts when the handler advanced it; celld's
/// own activation writes are already below `before`.
pub(crate) fn write_delta(before: Option<u64>, after: Option<u64>) -> Option<u64> {
    match (before, after) {
        (Some(before), Some(after)) if after > before => Some(after),
        _ => None,
    }
}

/// What a Durable Object RPC method returned, plus the position its writes
/// reached, so the caller can hold the reply behind durability.
pub struct RpcOutcome {
    pub data: RpcData,
    pub write_position: Option<u64>,
}

/// What a claimed alarm still owes its bookkeeping.
///
/// `finish_alarm_handler` must run exactly once however the event ends, and
/// an event can now end without running JS at all — a budget overrun, a
/// handler waiting on nothing — so the entry carries the claim rather than
/// the caller that made it.
struct AlarmClaim {
    /// The instant the dispatch was judged due against, so the outcome is
    /// recorded against the same one.
    now_ms: i64,
}

/// Start one cell event: the half that runs before the handler can suspend.
///
/// Every cell event does the same four things — name the cell it belongs to,
/// sample the writes its answer will be gated on, open an event context, and
/// keep the promise the dispatcher returned. Only the call and the shape of
/// the answer differ, which is what the arguments say.
fn start_cell_event<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    scope: &str,
    answer: Answer,
    request_id: Option<RequestId>,
    capture_frames: bool,
    call: impl FnOnce(&mut v8::PinScope<'s, '_>) -> Result<v8::Local<'s, v8::Value>>,
) -> Begun {
    let context = IoContext::new();
    let guard = CurrentGuard::enter(context.clone());
    // Sampled before the handler runs so the output gate can tell a write
    // this event made from celld's own activation writes.
    let writes_before = storage::write_position(scope);
    // No guard: this frame is the context's outermost one and the context
    // ends with the event, so there is nothing to pop it before.
    context
        .egress
        .lock()
        .unwrap()
        .push((scope.to_string(), writes_before.unwrap_or(0)));
    if capture_frames {
        ws_capture_begin();
    }
    let started = (|| {
        begin_event_context(tc)?;
        let ret = call(tc)?;
        match ret.try_cast::<v8::Promise>() {
            Ok(promise) => Ok(promise),
            Err(_) => resolved_promise(tc, ret),
        }
    })();
    match started {
        Ok(promise) => {
            tc.perform_microtask_checkpoint();
            let entry = InFlight {
                promise: v8::Global::new(tc, promise),
                context,
                scope: Some(scope.to_string()),
                writes_before,
                request_id,
                // A cell's dispatcher registers the incoming request itself,
                // so there is nothing for the shell to finish; `cancel`
                // aborts by the job's own id.
                active_request_id: None,
                reply: Some(answer),
                background: None,
                ops: std::collections::HashSet::new(),
                alarm: None,
                started: Instant::now(),
                trace: None,
            };
            drop(guard);
            Begun::Running(Box::new(entry))
        }
        Err(error) => {
            let _ = end_event_context(tc);
            drop(guard);
            answer.fail(error);
            Begun::Nothing
        }
    }
}

/// Look one of the harness dispatchers up on the current realm's global.
fn dispatcher<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    name: &str,
) -> Result<v8::Local<'s, v8::Function>> {
    let global = tc.get_current_context().global(tc);
    let key = v8::String::new(tc, name).unwrap();
    global
        .get(tc, key.into())
        .ok_or_else(|| anyhow!("no {name}"))?
        .try_into()
        .map_err(|_| anyhow!("{name} is not a function"))
}

/// Start a cell event's first turn.
///
/// The counterpart of `begin` for the events a cell receives. Where the
/// blocking loop ran each of these to completion inside one call — and
/// serviced other cells' events inside *that* — each is now an entry a tokio
/// task drives, so two events of one cell interleave by suspending rather
/// than by nesting. See `wiki/designs/deleting-the-pump.md`.
fn begin_cell(tc: &mut v8::PinScope, job: CellJob) -> Begun {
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
            order: _,
        } => {
            if let Err(error) = register_actor_name(tc, &scope, name.as_deref()) {
                let _ = reply.send(Err(error));
                return Begun::Nothing;
            }
            start_cell_event(tc, &scope, Answer::Fetch(reply), request_id, false, |tc| {
                let f = dispatcher(tc, "__dispatchTo")?;
                let arguments = [
                    v8::String::new(tc, &scope).unwrap().into(),
                    v8::String::new(tc, &url).unwrap().into(),
                    v8::String::new(tc, &method).unwrap().into(),
                    bytes_value(tc, body),
                    v8::String::new(tc, &serde_json::to_string(&headers)?)
                        .unwrap()
                        .into(),
                    match request_id {
                        Some(id) => v8::String::new(tc, &request_id_string(id)).unwrap().into(),
                        None => v8::null(tc).into(),
                    },
                ];
                let recv = v8::undefined(tc).into();
                f.call(tc, recv, &arguments)
                    .ok_or_else(|| anyhow!("dispatchTo threw"))
            })
        }
        CellJob::Rpc {
            scope,
            name,
            method,
            args,
            reply,
        } => {
            if let Err(error) = register_actor_name(tc, &scope, name.as_deref()) {
                let _ = reply.send(Err(error));
                return Begun::Nothing;
            }
            start_cell_event(tc, &scope, Answer::CellRpc(reply), None, false, |tc| {
                let f = dispatcher(tc, "__dispatchRpc")?;
                let arguments = [
                    v8::String::new(tc, &scope).unwrap().into(),
                    v8::String::new(tc, &method).unwrap().into(),
                    rpc_data_value(tc, args),
                ];
                let recv = v8::undefined(tc).into();
                f.call(tc, recv, &arguments)
                    .ok_or_else(|| anyhow!("dispatchRpc threw"))
            })
        }
        CellJob::WsOpen {
            scope,
            ws_id,
            protocol,
            reply,
        } => start_cell_event(tc, &scope, Answer::Ack(reply), None, false, |tc| {
            let f = dispatcher(tc, "__wsOpen")?;
            let arguments = [
                v8::String::new(tc, &scope).unwrap().into(),
                v8::Number::new(tc, ws_id as f64).into(),
                v8::String::new(tc, &protocol).unwrap().into(),
            ];
            let recv = v8::undefined(tc).into();
            f.call(tc, recv, &arguments)
                .ok_or_else(|| anyhow!("wsOpen threw"))
        }),
        CellJob::WsMessage {
            scope,
            ws_id,
            data,
            reply,
        } => start_cell_event(tc, &scope, Answer::WsMessage(reply), None, true, |tc| {
            let (name, data) = match data {
                WsIn::Text(text) => ("__wsMessage", v8::String::new(tc, &text).unwrap().into()),
                WsIn::Binary(bytes) => ("__wsBinary", bytes_value(tc, bytes)),
            };
            let f = dispatcher(tc, name)?;
            let arguments = [
                v8::String::new(tc, &scope).unwrap().into(),
                v8::Number::new(tc, ws_id as f64).into(),
                data,
            ];
            let recv = v8::undefined(tc).into();
            f.call(tc, recv, &arguments)
                .ok_or_else(|| anyhow!("WebSocket message dispatch threw"))
        }),
        CellJob::WsClosed {
            scope,
            ws_id,
            code,
            reason,
            was_clean,
            reply,
        } => start_cell_event(tc, &scope, Answer::Ack(reply), None, false, |tc| {
            let f = dispatcher(tc, "__wsClosed")?;
            let arguments = [
                v8::String::new(tc, &scope).unwrap().into(),
                v8::Number::new(tc, ws_id as f64).into(),
                v8::Number::new(tc, f64::from(code)).into(),
                v8::String::new(tc, &reason).unwrap().into(),
                v8::Boolean::new(tc, was_clean).into(),
            ];
            let recv = v8::undefined(tc).into();
            f.call(tc, recv, &arguments)
                .ok_or_else(|| anyhow!("wsClosed threw"))
        }),
        CellJob::Alarm {
            scope,
            scheduled_ms,
            claim,
            reply,
        } => begin_alarm(tc, &scope, scheduled_ms, claim, reply),
    }
}

/// Start an alarm, claiming the due entry so nothing else fires it.
///
/// The claim is recorded on the entry rather than closed here, because the
/// handler has not run yet: the outcome is known only when the event ends,
/// which is now many turns away.
fn begin_alarm(
    tc: &mut v8::PinScope,
    scope: &str,
    scheduled_ms: i64,
    claim: AlarmDispatch,
    reply: tokio::sync::oneshot::Sender<Result<(Option<i64>, Option<u64>)>>,
) -> Begun {
    let now = unix_now_ms();
    if now < scheduled_ms {
        let _ = reply.send(Err(anyhow!("alarm dispatched before its deadline")));
        return Begun::Nothing;
    }
    if let AlarmDispatch::Claimed(retry) = claim {
        let Some(scheduled_at) = storage::active_alarm_scheduled_time(scope) else {
            let _ = reply.send(Err(anyhow!("alarm dispatched without a claim")));
            return Begun::Nothing;
        };
        return fire_alarm_handler(tc, scope, scheduled_at, retry, None, reply);
    }
    let due_by = match claim {
        AlarmDispatch::Armed => i64::MAX,
        _ => now,
    };
    let Some((scheduled_at, retry)) = storage::due_alarm_entry(scope, due_by) else {
        // Nothing is due: another dispatch already ran it, or the handler
        // that armed it cleared it. Answer what stands now, with no delta —
        // no handler ran, so there is nothing written to prove.
        let _ = reply.send(Ok((storage::get_alarm(scope), None)));
        return Begun::Nothing;
    };
    storage::begin_alarm_handler(scope, scheduled_at);
    fire_alarm_handler(
        tc,
        scope,
        scheduled_at,
        retry,
        Some(AlarmClaim { now_ms: now }),
        reply,
    )
}

/// Call `alarm()`, carrying whatever claim its outcome must close.
fn fire_alarm_handler(
    tc: &mut v8::PinScope,
    scope: &str,
    scheduled_at: i64,
    retry: i64,
    claim: Option<AlarmClaim>,
    reply: tokio::sync::oneshot::Sender<Result<(Option<i64>, Option<u64>)>>,
) -> Begun {
    let begun = start_cell_event(tc, scope, Answer::Alarm(reply), None, false, |tc| {
        let f = dispatcher(tc, "__fireAlarm")?;
        let arguments = [
            v8::String::new(tc, scope).unwrap().into(),
            v8::Number::new(tc, scheduled_at as f64).into(),
            v8::Number::new(tc, retry as f64).into(),
        ];
        let recv = v8::undefined(tc).into();
        f.call(tc, recv, &arguments)
            .ok_or_else(|| anyhow!("alarm threw"))
    });
    match begun {
        Begun::Running(mut entry) => {
            entry.alarm = claim;
            Begun::Running(entry)
        }
        // The dispatcher never ran, so nothing can have changed the alarm.
        // Give the claim back as a failure that does not count against the
        // retry limit: the handler is not what failed.
        begun => {
            if let Some(claim) = claim {
                storage::finish_alarm_handler_with_retry_policy(scope, false, claim.now_ms, false);
            }
            begun
        }
    }
}

/// Resolve one completed op and run the microtasks that follow, with the
/// owning request's context current.
///
/// The half of a turn that resumes a suspended request. It knows nothing
/// about any other request: the caller has already established that this op
/// is `entry`'s.
fn deliver(
    tc: &mut v8::PinScope,
    entry: &mut InFlight,
    op: u64,
    res: Result<asyncrt::OpOut, String>,
) {
    entry.ops.remove(&op);
    let guard = CurrentGuard::enter(entry.context.clone());
    resolve_res(tc, op, res);
    tc.perform_microtask_checkpoint();
    drop(guard);
}

/// End a request whose client has hung up, so its handler stops running.
fn cancelled(tc: &mut v8::PinScope, entry: &mut InFlight) {
    if entry.reply.is_none() || !take_request_cancellation(entry.request_id) {
        return;
    }
    cancel(tc, entry);
}

/// End a request whose cancellation has already been taken.
///
/// Split from [`cancelled`] because a suspended request observes the
/// cancellation *outside* the isolate — the flag is host state and costs no
/// V8 — and only then enters to act on it.
fn cancel(tc: &mut v8::PinScope, entry: &mut InFlight) {
    let guard = CurrentGuard::enter(entry.context.clone());
    // The id that names this request to the JS side. A stateless handler is
    // registered by the shell, and only once it suspends, so the shell holds
    // the id; a cell's dispatcher registers the request itself, so the job's
    // own id is the one to abort. Aborting the wrong one — or neither —
    // leaves the target's `request.signal` unfired while the caller is told
    // the client has gone.
    if let Some(id) = entry.active_request_id.or(entry.request_id) {
        let _ = abort_incoming_request(tc, id);
    }
    // Finishing is the shell's to undo only where the shell registered.
    if let Some(id) = entry.active_request_id {
        finish_incoming_request(tc, id);
    }
    let background = end_event_context(tc).ok().flatten();
    entry.background = background.map(|promise| v8::Global::new(tc, promise));
    drop(guard);
    entry.fail(anyhow!("The client has disconnected"));
}

/// Answer a request whose handler promise has settled, and retire its
/// `waitUntil` work once that settles too.
fn settle(tc: &mut v8::PinScope, entry: &mut InFlight) {
    if entry.reply.is_some() {
        let promise = v8::Local::new(tc, &entry.promise);
        match promise.state() {
            v8::PromiseState::Pending => {}
            v8::PromiseState::Fulfilled => {
                let guard = CurrentGuard::enter(entry.context.clone());
                let value = promise.result(tc);
                entry.answer_settled(tc, value);
                if let Some(request_id) = entry.active_request_id {
                    finish_incoming_request(tc, request_id);
                }
                drop(guard);
            }
            v8::PromiseState::Rejected => {
                let guard = CurrentGuard::enter(entry.context.clone());
                let reason = reject_reason(tc, promise);
                // The handler is what failed, so an alarm's failure here
                // counts against its retry limit — unlike a budget overrun
                // or a disconnect, which `fail` records as not counting.
                entry.settle_alarm(false, true);
                let _ = end_event_context(tc);
                if let Some(request_id) = entry.active_request_id {
                    finish_incoming_request(tc, request_id);
                }
                drop(guard);
                entry.fail(anyhow!("rejected: {reason}"));
            }
        }
    }
    if let Some(background) = &entry.background {
        let promise = v8::Local::new(tc, background);
        if !matches!(promise.state(), v8::PromiseState::Pending) {
            entry.background = None;
        }
    }
}

/// Begin a stateless request: build it, call the Worker's `fetch`, and hand
/// back the promise it returned.
///
/// The half of a request that runs *before* it can suspend. Split out from
/// driving it to completion so a caller can start several and drive them
/// together; the single-request path starts one and drives it immediately,
/// which is what it always did.
///
/// The caller owns the `IoContext` and must have it current: `__beginEvent`
/// runs here, and the frame it pushes belongs to this request.
fn start_fetch<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    fetch: v8::Local<'s, v8::Function>,
    url: &str,
    method: &str,
    body: &[u8],
    headers: &[(String, String)],
    request_id: Option<RequestId>,
) -> Result<Started<'s>> {
    let req = match request_id {
        Some(_) => make_incoming_request(tc, url, method, body, headers),
        None => make_request(tc, url, method, body, headers),
    }?;
    let env = harness_env(tc)?;
    let recv = v8::undefined(tc).into();
    let f = fetch;
    let execution_ctx = begin_event_context(tc)?;
    let Some(ret) = f.call(tc, recv, &[req, env, execution_ctx]) else {
        // The handler threw synchronously. Termination carries its own error;
        // otherwise the pending exception is on the caller's TryCatch, which
        // is the only scope that can read it, so it formats the message.
        let error = take_execution_termination(tc);
        let _ = end_event_context(tc);
        return match error {
            Some(error) => Err(error),
            None => Ok(Started::Threw),
        };
    };
    // A handler that suspends must be reachable by an abort: register it as an
    // incoming request so a client disconnect can cancel it. One that already
    // settled cannot be cancelled, so its registration is cleared instead.
    let active_request_id = match request_id {
        Some(request_id)
            if ret
                .try_cast::<v8::Promise>()
                .is_ok_and(|promise| promise.state() == v8::PromiseState::Pending) =>
        {
            if let Err(error) = register_incoming_request(tc, request_id, req) {
                clear_request_cancellation(request_id);
                let _ = end_event_context(tc);
                return Err(error);
            }
            Some(request_id)
        }
        Some(request_id) => {
            clear_request_cancellation(request_id);
            None
        }
        None => None,
    };
    Ok(Started::Running(ret, active_request_id))
}

/// What `start_fetch` produced: a running handler, or a synchronous throw
/// whose exception only the caller's `TryCatch` can read.
enum Started<'s> {
    Running(v8::Local<'s, v8::Value>, Option<RequestId>),
    Threw,
}

impl Worker {
    /// Compile the worker module, wire the DO harness, and extract the entry
    /// `fetch`. `do_classes` come from the manifest; `bindings` maps a binding
    /// name to a DO class name (from wrangler metadata).
    ///
    /// The runtime builds a `WorkerConfig` directly; this helper is
    /// test-only.
    #[cfg(test)]
    pub fn load(options: WorkerConfigOptions, owned: &[String]) -> Result<Worker> {
        let config = Arc::new(WorkerConfig::new(options));
        Self::load_config(config, owned)
    }

    pub fn load_config(config: Arc<WorkerConfig>, owned: &[String]) -> Result<Worker> {
        Self::load_config_owned(config, Arc::from(owned.to_vec()))
    }

    fn load_config_owned(config: Arc<WorkerConfig>, owned: Arc<[String]>) -> Result<Worker> {
        let src = config.src.as_str();
        let script_name = config.script_name.as_str();
        let do_classes = config.do_classes.as_slice();
        let node = config.node.as_str();
        let text = config.text.as_slice();
        let compat = config.compat;
        let params = v8::CreateParams::default().heap_limits(0, v8_heap_limit_bytes());
        let mut isolate = v8::Isolate::new(params);
        // Dynamic `import()` of builtin specifiers; per-import()-call only.
        isolate.set_host_import_module_dynamically_callback(host_import_module_dynamically);
        let original_heap_limit = isolate.get_heap_statistics().heap_size_limit();
        let heap_limit_state = Arc::new(HeapLimitState::default());
        let runtime_state = Arc::new(ActorRuntimeState {
            egress: config.egress,
            ..Default::default()
        });
        let heap_limit_state_ptr =
            Arc::as_ptr(&heap_limit_state) as *mut HeapLimitState as *mut std::ffi::c_void;
        isolate.set_slot(heap_limit_state);
        isolate.set_slot(runtime_state.clone());
        isolate.set_slot(Arc::new(ModuleRegistry::default()));
        isolate.add_near_heap_limit_callback(near_heap_limit, heap_limit_state_ptr);
        let (context, fetch) = {
            v8::scope!(let hs, &mut isolate);
            let context = v8::Context::new(hs, Default::default());
            let cs = &mut v8::ContextScope::new(hs, context);
            let tc = std::pin::pin!(v8::TryCatch::new(cs));
            let scope = &mut tc.init();

            install_ops(scope, context);
            install_prelude(scope)?; // Web Platform APIs
            install_harness(scope)?; // DO object model + minimal Response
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
            if !config.loader_modules.is_empty() {
                register_loader_modules(scope, &config.loader_modules);
            }
            module
                .instantiate_module(scope, resolve_external)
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
                    let stk = r
                        .to_object(scope)
                        .and_then(|o| {
                            let k = v8::String::new(scope, "stack")?;
                            o.get(scope, k.into())
                        })
                        .map(|s| s.to_rust_string_lossy(scope))
                        .unwrap_or_default();
                    return Err(anyhow!(
                        "top-level rejected: {} | {}",
                        r.to_rust_string_lossy(scope),
                        stk.lines().take(4).collect::<Vec<_>>().join(" <- ")
                    ));
                }
            }

            let ns = module
                .get_module_namespace()
                .to_object(scope)
                .ok_or_else(|| anyhow!("ns"))?;

            // register each exported DO class into the harness registry
            for cn in do_classes {
                let key = v8::String::new(scope, cn).unwrap();
                let cls = ns
                    .get(scope, key.into())
                    .ok_or_else(|| anyhow!("DO class {cn} not exported"))?;
                register_class(scope, cn, cls)?;
            }
            inject_namespace_keys(scope, script_name, do_classes)?;
            populate_cf_exports(scope, ns, do_classes)?;
            register_entrypoints(scope, ns)?;
            // build env from bindings and stash it in the harness
            build_env(scope, &config)?;
            // tell the harness which cells are local (route the rest cross-node)
            inject_routing(scope, owned.as_ref(), node)?;

            // entry fetch
            let dk = v8::String::new(scope, "default").unwrap();
            let default = ns
                .get(scope, dk.into())
                .ok_or_else(|| anyhow!("no default export"))?
                .to_object(scope)
                .ok_or_else(|| anyhow!("default not object"))?;
            let fk = v8::String::new(scope, "fetch").unwrap();
            let f: v8::Local<v8::Function> = default
                .get(scope, fk.into())
                .ok_or_else(|| anyhow!("no fetch"))?
                .try_into()
                .map_err(|_| anyhow!("fetch not fn"))?;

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
                            let key_ = v8::String::new(scope, "selfScheduled").unwrap();
                            cell.set(scope, key_.into(), handler);
                        }
                    }
                }
            }
            (v8::Global::new(scope, context), v8::Global::new(scope, f))
        };
        Ok(Worker {
            inner: Some(WorkerIsolate {
                // Every setup scope above has closed, so nothing is entered
                // on top of this isolate and it can be handed over.
                // SAFETY: `into_shared` requires every piece of embedder
                // state hanging off this isolate to be `Send`, because it
                // migrates between threads and is dropped on whichever one
                // holds the lock last. This isolate carries exactly:
                //
                // - three slots, whose types the assertion below pins as
                //   `Send + Sync`;
                // - `near_heap_limit`, a bare fn pointer whose only captured
                //   state is a raw pointer into the `HeapLimitState` above;
                // - `host_import_module_dynamically`, a bare fn pointer that
                //   captures nothing;
                // - a default `CreateParams` allocator, owned by V8.
                //
                // Nothing else is attached, and the assertion fails the build
                // if a slot type ever stops being thread-safe.
                isolate: unsafe { isolate.into_shared() },
                realm: Realm { context, fetch },
                original_heap_limit,
                runtime_state,
                cells: storage::Cells::default(),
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
    /// Record whether this isolate hosts `cell`, so the harness can dispatch
    /// to it in-isolate instead of going back out through the host.
    ///
    /// Baked in at load time until cells shared isolates, when an isolate
    /// served exactly one cell for its whole life and the list could not
    /// change. Now a cell arrives at an isolate that already exists, so the
    /// list has to move with placement.
    ///
    /// Getting this wrong is not symmetric. A cell missing from the list
    /// still works: the dispatch goes out to the host, which routes it
    /// straight back here, costing a round trip. A cell wrongly *in* the
    /// list is a cell this isolate would try to serve without hosting it, so
    /// the shell sets it when it takes a residency and clears it when the
    /// residency ends.
    pub fn own_cell(
        &mut self,
        cell: &str,
        db_path: Option<&str>,
        owned: bool,
    ) -> Result<Option<i64>> {
        let (mut locker, _cells) = self.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = self.realm(hs);
        let context = realm.context;
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        adopt_cell(&mut tc.init(), cell, db_path, owned)
    }

    /// Drain the alarm moves the last turn committed in this isolate.
    ///
    /// An alarm move is a turn output, exactly like the ops a turn starts:
    /// the drive that ran the turn reports it to the host, so a handler
    /// that arms an alarm and then awaits it is schedulable immediately,
    /// not when the request ends. A separate call rather than part of the
    /// turn methods' return because stateless turns cannot move an alarm
    /// and never pay for it.
    pub fn take_alarm_moves(&mut self) -> Vec<(String, i64)> {
        let Some(inner) = self.inner.as_mut() else {
            return Vec::new();
        };
        let (_locker, _cells) = inner.lock();
        storage::take_alarm_moves()
    }

    pub fn set_id_name(&mut self, scope: &str, name: &str) -> Result<()> {
        let (mut locker, _cells) = self.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = self.realm(hs);
        let context = realm.context;
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        register_actor_name(&mut tc.init(), scope, Some(name))
    }

    /// Start a cell event's first turn.
    ///
    /// The cell counterpart of `turn_begin`: it hands back what is now in
    /// flight for `runtime::drive_cell` to pump.
    pub fn turn_begin_cell(
        &mut self,
        job: CellJob,
        trace: Option<crate::telemetry::TraceIds>,
    ) -> (Option<InFlight>, Vec<Op>) {
        let Some(inner) = self.inner.as_mut() else {
            return (None, Vec::new());
        };
        let (mut locker, _cells) = inner.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = inner.realm(hs);
        let context = realm.context;
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();

        let previous = install_trace(tc, trace.as_ref());
        let out = match begin_cell(tc, job) {
            Begun::Running(mut entry) => {
                entry.trace = trace;
                let ops = finish_turn(tc, &mut entry);
                (Some(*entry), ops)
            }
            Begun::Threw(answer) => {
                answer.fail(anyhow!("cell event threw: {}", exc!(tc)));
                (None, Vec::new())
            }
            Begun::Nothing => (None, Vec::new()),
        };
        restore_trace(tc, previous);
        out
    }

    /// Enter the isolate solely to see whether another event settled this
    /// one's promise.
    ///
    /// A promise resolved by a different entry has no waker pointing here,
    /// so the driving task cannot be told and has to look. That is why this
    /// is a poll and not an event, and it is the same reason the blocking
    /// loop woke every 10 ms.
    pub fn turn_poll(&mut self, entry: &mut InFlight) -> Vec<Op> {
        let Some(inner) = self.inner.as_mut() else {
            return Vec::new();
        };
        let (mut locker, _cells) = inner.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = inner.realm(hs);
        let context = realm.context;
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();

        let previous = install_trace(tc, entry.trace.as_ref());
        let ops = finish_turn(tc, entry);
        restore_trace(tc, previous);
        ops
    }

    /// Enter the isolate solely to record how a claimed alarm ended.
    ///
    /// Reached only when the event ended without running JS again — a budget
    /// overrun, or a handler waiting on nothing. The bookkeeping is storage
    /// the isolate owns, so it cannot be done from the driving task.
    pub fn turn_finish_alarm(&mut self, entry: &mut InFlight) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        let (_locker, _cells) = inner.lock();
        entry.settle_alarm(false, false);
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
        let (mut locker, _cells) = self.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = self.realm(hs);
        let context = realm.context;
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
        let Some(ret) = f.call(tc, recv, &[entrypoint.into(), method.into(), args]) else {
            let _ = end_event_context(tc);
            return Err(anyhow!("entrypoint RPC threw: {}", exc!(tc)));
        };
        let ret = run_event_value(tc, ret, None)?;
        view_bytes(ret).ok_or_else(|| anyhow!("entrypoint RPC answered non-bytes"))
    }

    /// Run the worker `fetch` and reply on the oneshot. Test-only: it drives
    /// one request at a time and registers no signal, so the shipped binary
    /// never needs it.
    #[cfg(all(test, celld_internal_tests))]
    pub fn fetch_and_reply(
        &mut self,
        url: &str,
        method: &str,
        body: &[u8],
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
        body: &[u8],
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
        body: &[u8],
        headers: &[(String, String)],
        request_id: Option<RequestId>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    ) {
        let (mut locker, _cells) = self.lock();
        v8::scope!(let hs, &mut *locker);
        let realm = self.realm(hs);
        let context = realm.context;
        let cs = &mut v8::ContextScope::new(hs, context);
        let tc = std::pin::pin!(v8::TryCatch::new(cs));
        let tc = &mut tc.init();

        // This request's context, current for as long as its JS runs. Held
        // across the whole handler while a worker serves one request at a
        // time; the multiplexing pump installs it per turn instead.
        let _context = CurrentGuard::enter(IoContext::new());
        let (ret, active_request_id) =
            match start_fetch(tc, realm.fetch, url, method, body, headers, request_id) {
                Ok(Started::Running(ret, active_request_id)) => (ret, active_request_id),
                Ok(Started::Threw) => {
                    let _ = reply.send(Err(anyhow!("fetch threw: {}", exc!(tc))));
                    return;
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                    return;
                }
            };
        complete_fetch_event(tc, ret, None, None, active_request_id, reply);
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
        "__ws_send_binary" => op_ws_send_binary,
        "__ws_close" => op_ws_close,
        "__ws_alloc" => op_ws_alloc,
        "__ws_accept" => op_ws_accept,
        "__ws_accept_regular" => op_ws_accept_regular,
        "__ws_list" => op_ws_list,
        "__ws_attachment_set" => op_ws_attachment_set,
        "__ws_connect" => op_ws_connect,
        "__ws_next" => op_ws_next,
        "__ws_upgrade" => op_ws_upgrade,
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
        "__loader_load" => op_loader_load,
        "__loader_fetch" => op_loader_fetch,
        "__loader_rpc" => op_loader_rpc,
        "__loader_drop" => op_loader_drop,
        "__do_call" => op_do_call,
        "__writePosition" => op_write_position,
        "__gateWrite" => op_gate_write,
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
        "__gate_acquire" => op_gate_acquire,
        "__gate_wait" => op_gate_wait,
        "__gate_release" => op_gate_release,
        "__timer_cancel" => op_timer_cancel,
        "__crypto_operation" => crypto::op_crypto_operation,
        "$$randomValues" => crypto::op_webcrypto_random,
        "$$digest" => crypto::op_webcrypto_digest,
        "$$hmacSign" => crypto::op_webcrypto_hmac_sign,
        "$$hmacVerify" => crypto::op_webcrypto_hmac_verify,
        "$$aesEncrypt" => crypto::op_webcrypto_aes_encrypt,
        "$$aesDecrypt" => crypto::op_webcrypto_aes_decrypt,
        "$$pbkdf2" => crypto::op_node_pbkdf2,
        "$$hkdf" => crypto::op_node_hkdf,
        "__event_begin" => op_event_begin,
        "__event_end" => op_event_end,
        "__wait_until" => op_wait_until,
        "__event_depth" => op_event_depth,
        "__als_get" => op_als_get,
        "__als_set" => op_als_set,
        "__util_type_flags" => op_util_type_flags,
        "__util_constructor_name" => op_util_constructor_name,
        "__util_proxy_details" => op_util_proxy_details,
        "__util_promise_details" => op_util_promise_details,
        "__util_preview_entries" => op_util_preview_entries,
        "__builtin_module" => op_builtin_module,
        "__zlib" => zlib::op_zlib,
        "__zlib_stream_new" => zlib::op_zlib_stream_new,
        "__zlib_stream_push" => zlib::op_zlib_stream_push,
        "__zlib_stream_end" => zlib::op_zlib_stream_end,
        "__zlib_stream_drop" => zlib::op_zlib_stream_drop,
    }
    #[cfg(all(test, celld_internal_tests))]
    ops! { scope, global,
        "__test_gc" => op_test_gc,
        "__loader_count" => op_loader_count,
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
    let gate = egress_gate_pending();
    let request = SvcRpcReq {
        script,
        entrypoint,
        method,
        args: call_args,
        reply: tx,
    };
    let id = asyncrt::enqueue(async move {
        gated_channel_send(gate, &SVC_RPC_TX, request, "no service binding channel").await?;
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
    let body = view_bytes(args.get(3)).unwrap_or_default();
    let headers =
        serde_json::from_str(&args.get(4).to_rust_string_lossy(scope)).unwrap_or_default();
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
    let gate = egress_gate_pending();
    let request = SvcCallReq {
        cancel,
        script,
        url,
        method,
        body,
        headers,
        reply: tx,
    };
    let id = asyncrt::enqueue(async move {
        let _cancel_guard = cancel_guard;
        gated_channel_send(gate, &SVC_CALL_TX, request, "no service binding channel").await?;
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

// --- Worker Loader: dynamic isolates for Code Mode ---
// A running Worker spawns a fresh isolate from code it supplies at runtime and
// invokes it. Walking skeleton: `env.LOADER.load(code)` -> stub;
// `stub.getEntrypoint().fetch(req)` runs the loaded worker's default fetch,
// reusing the co-hosted-worker thread model and `__svc_call` response
// marshalling. Capability-scoped env, controlled outbound, named-entrypoint
// RPC, and memoized `get(name, getCode)` are not yet wired.

// Mirror the workerd dynamic-worker limits (worker-loader.c++): 64 MiB total
// module bytes, 1 MiB env. Messages match so the conformance cases pass.
const MAX_DYNAMIC_WORKER_CODE_SIZE: usize = 64 * 1024 * 1024;
const MAX_DYNAMIC_WORKER_ENV_SIZE: usize = 1024 * 1024;

enum LoaderJob {
    Fetch {
        url: String,
        method: String,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
        reply: tokio::sync::oneshot::Sender<Result<HttpResponse>>,
    },
    // Named-entrypoint RPC: args and result are V8 structured-clone bytes,
    // like the service-binding `__svc_rpc` path.
    Rpc {
        entrypoint: String,
        method: String,
        args: Vec<u8>,
        reply: tokio::sync::oneshot::Sender<Result<Vec<u8>>>,
    },
}

type LoaderRegistry = HashMap<u64, std::sync::mpsc::Sender<LoaderJob>>;
static LOADER_REGISTRY: OnceLock<std::sync::Mutex<LoaderRegistry>> = OnceLock::new();
static LOADER_NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn loader_registry() -> &'static std::sync::Mutex<LoaderRegistry> {
    LOADER_REGISTRY.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn loader_throw(scope: &mut v8::PinScope, message: &str) {
    let message = v8::String::new(scope, message).unwrap();
    let exception = v8::Exception::error(scope, message);
    scope.throw_exception(exception);
}

/// `__loader_load(codeJson)` -> stub id. Builds a WorkerConfig from the
/// supplied modules, spawns a fresh isolate on its own thread (isolates are
/// pinned per thread), and registers its job channel. The isolate compiles
/// asynchronously; jobs queue until it is ready, and a load failure drains
/// queued jobs with the error rather than dropping their reply channels.
fn op_loader_load(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let code_json = args.get(0).to_rust_string_lossy(scope);
    let code: serde_json::Value = match serde_json::from_str(&code_json) {
        Ok(code) => code,
        Err(e) => return loader_throw(scope, &format!("worker loader: {e}")),
    };
    let Some(main) = code.get("mainModule").and_then(|v| v.as_str()) else {
        return loader_throw(scope, "worker loader: missing mainModule");
    };
    let Some(src) = code
        .get("modules")
        .and_then(|m| m.get(main))
        .and_then(|v| v.as_str())
        .map(str::to_string)
    else {
        return loader_throw(
            scope,
            &format!("worker loader: module {main:?} missing or not a string"),
        );
    };
    // Every module other than the main one is a sibling the main module may
    // import.
    let loader_modules: Vec<(String, String)> = code
        .get("modules")
        .and_then(|m| m.as_object())
        .map(|m| {
            m.iter()
                .filter(|(name, _)| name.as_str() != main)
                .filter_map(|(name, v)| v.as_str().map(|s| (name.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    // Total module bytes, checked before compiling anything (the oversized
    // module is never parsed) — the extra modules are not yet loaded but do
    // count against the ceiling, as upstream.
    let code_size: usize = code
        .get("modules")
        .and_then(|m| m.as_object())
        .map(|m| m.values().filter_map(|v| v.as_str()).map(str::len).sum())
        .unwrap_or(0);
    if code_size > MAX_DYNAMIC_WORKER_CODE_SIZE {
        return loader_throw(
            scope,
            &format!(
                "Dynamic Worker code size ({code_size} bytes) exceeds the \
                 maximum allowed size of {MAX_DYNAMIC_WORKER_CODE_SIZE} bytes."
            ),
        );
    }
    // Plain JSON `env` values merge onto the loaded worker's env; capability
    // stubs are not yet supported and would fail to serialize upstream in JS.
    let loader_env = code
        .get("env")
        .filter(|v| !v.is_null())
        .map(|v| v.to_string());
    if let Some(env) = &loader_env {
        if env.len() > MAX_DYNAMIC_WORKER_ENV_SIZE {
            return loader_throw(
                scope,
                &format!(
                    "Dynamic Worker env size ({} bytes) exceeds the maximum \
                     allowed size of {MAX_DYNAMIC_WORKER_ENV_SIZE} bytes.",
                    env.len()
                ),
            );
        }
    }
    // globalOutbound: absent inherits the caller's authority, null denies
    // ambient egress, a Fetcher (broker) is not implemented yet.
    let egress = match code.get("globalOutbound") {
        None => actor_runtime_state(scope).egress,
        Some(v) if v.is_null() => EgressPolicy::Deny,
        Some(_) => {
            return loader_throw(
                scope,
                "worker loader: globalOutbound broker is not implemented yet",
            );
        }
    };
    // Bound live loaded workers so a runaway agent loop cannot exhaust
    // threads and isolates. Evicted workers (dropped stubs) free their slot.
    let max = std::env::var("CELLD_MAX_LOADED_WORKERS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(256);
    if loader_registry().lock().unwrap().len() >= max {
        return loader_throw(
            scope,
            &format!("worker loader: too many loaded workers (limit {max})"),
        );
    }
    // Honor the WorkerCode's declared compatibility (workerd worker_compat
    // reads snake_case keys); Code Mode workers keep RPC on regardless.
    let mut compat = crate::worker_compat(&serde_json::json!({
        "compatibility_date": code.get("compatibilityDate"),
        "compatibility_flags": code.get("compatibilityFlags"),
    }));
    compat.js_rpc = true;
    let id = LOADER_NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let config = Arc::new(
        WorkerConfig::new(WorkerConfigOptions {
            src,
            script_name: format!("__loader:{id}"),
            do_classes: Vec::new(),
            bindings: Vec::new(),
            r2_bindings: Vec::new(),
            ai_binding: None,
            vars: Vec::new(),
            node: String::new(),
            text: Vec::new(),
            compat,
        })
        .with_egress(egress)
        .with_loader_env(loader_env)
        .with_loader_modules(loader_modules),
    );
    let (tx, rx) = std::sync::mpsc::channel::<LoaderJob>();
    loader_registry().lock().unwrap().insert(id, tx);
    std::thread::spawn(move || {
        asyncrt::init();
        let mut w = match Worker::load_config(config, &[]) {
            Ok(w) => w,
            Err(e) => return drain_loader_load_error(rx, &format!("{e}")),
        };
        for job in rx {
            match job {
                LoaderJob::Fetch {
                    url,
                    method,
                    body,
                    headers,
                    reply,
                } => {
                    if w.fetch_and_reply_id(&url, &method, &body, &headers, None, reply)
                        .is_err()
                    {
                        break;
                    }
                }
                LoaderJob::Rpc {
                    entrypoint,
                    method,
                    args,
                    reply,
                } => {
                    let _ = reply.send(w.dispatch_entrypoint_rpc(&entrypoint, &method, args));
                }
            }
        }
    });
    rv.set(v8::Number::new(scope, id as f64).into());
}

/// Reply to every queued job with the load error, so a worker that failed to
/// compile rejects its callers cleanly instead of dropping their channels.
fn drain_loader_load_error(rx: std::sync::mpsc::Receiver<LoaderJob>, error: &str) {
    for job in rx {
        match job {
            LoaderJob::Fetch { reply, .. } => {
                let _ = reply.send(Err(anyhow!("{error}")));
            }
            LoaderJob::Rpc { reply, .. } => {
                let _ = reply.send(Err(anyhow!("{error}")));
            }
        }
    }
}

/// `__loader_fetch(id, url, method, body, headersJson)` -> Promise<json>. The
/// loaded-worker analog of `__svc_call`: encodes the response the same way.
fn op_loader_fetch(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let url = args.get(1).to_rust_string_lossy(scope);
    let method = args.get(2).to_rust_string_lossy(scope);
    let body = view_bytes(args.get(3)).unwrap_or_default();
    let headers =
        serde_json::from_str(&args.get(4).to_rust_string_lossy(scope)).unwrap_or_default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = loader_registry()
        .lock()
        .unwrap()
        .get(&id)
        .map(|s| {
            s.send(LoaderJob::Fetch {
                url,
                method,
                body,
                headers,
                reply: tx,
            })
            .is_ok()
        })
        .unwrap_or(false);
    let async_id = asyncrt::enqueue(async move {
        if !sent {
            return Err("worker loader: unknown worker".into());
        }
        match rx.await {
            Ok(Ok(response)) => Ok(encode_http_response(response, false)),
            Ok(Err(error)) => Err(format!("{error}")),
            Err(error) => Err(format!("loaded worker dropped: {error}")),
        }
    });
    rv.set(promise_for(scope, async_id));
}

/// `__loader_rpc(id, entrypoint, method, argsSc)` -> Promise<Uint8Array>. The
/// loaded-worker analog of `__svc_rpc`: a named-entrypoint method call whose
/// args and result are V8 structured-clone bytes.
fn op_loader_rpc(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let entrypoint = args.get(1).to_rust_string_lossy(scope);
    let method = args.get(2).to_rust_string_lossy(scope);
    let call_args = view_bytes(args.get(3)).unwrap_or_default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = loader_registry()
        .lock()
        .unwrap()
        .get(&id)
        .map(|s| {
            s.send(LoaderJob::Rpc {
                entrypoint,
                method,
                args: call_args,
                reply: tx,
            })
            .is_ok()
        })
        .unwrap_or(false);
    let async_id = asyncrt::enqueue(async move {
        if !sent {
            return Err("worker loader: unknown worker".into());
        }
        match rx.await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(error)) => Err(format!("{error}")),
            Err(error) => Err(format!("loaded worker dropped: {error}")),
        }
    });
    rv.set(promise_for(scope, async_id));
}

/// `__loader_drop(id)` — evict a loaded worker. Called from a
/// FinalizationRegistry when its stub is GC'd: removing the registry entry
/// drops the job-channel Sender, so the worker thread's receive loop ends and
/// the isolate is dropped on that thread. Without this every load() would leak
/// a thread and isolate.
fn op_loader_drop(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    loader_registry().lock().unwrap().remove(&id);
}

/// `__loader_count()` -> live loaded-worker count, for eviction tests.
#[cfg(all(test, celld_internal_tests))]
fn op_loader_count(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let n = loader_registry().lock().unwrap().len();
    rv.set(v8::Number::new(scope, n as f64).into());
}

/// `__writePosition(scope)` -> the cell's committed-write position (a number),
/// or `null` when the scope has no open connection. The co-hosted DO fast path
/// samples this around an inline `fetch` to tell a write from a read.
fn op_write_position(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    match storage::write_position(&cell) {
        Some(position) => rv.set(v8::Number::new(scope, position as f64).into()),
        None => rv.set(v8::null(scope).into()),
    }
}

/// `__gateWrite(scope, position)` -> a promise that resolves once the cell is
/// durable and rejects if durability cannot be proved. The co-hosted DO fast
/// path awaits this before returning an inline write's response, so the caller
/// never observes a write the node cannot prove durable — the routed output
/// gate, applied where the inline write actually happens.
fn op_gate_write(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let position = args
        .get(1)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let (tx, receive) = tokio::sync::oneshot::channel();
    let sent = GATE_TX
        .get()
        .map(|gate| {
            gate.send(GateReq {
                scope: cell,
                position,
                reply: tx,
            })
            .is_ok()
        })
        .unwrap_or(false);
    let id = asyncrt::enqueue(async move {
        if !sent {
            return Err("no output-gate channel".into());
        }
        match receive.await {
            Ok(Ok(())) => Ok(String::new()),
            Ok(Err(error)) => Err(format!("{error:?}")),
            Err(_) => Err("output gate dropped".into()),
        }
    });
    rv.set(promise_for(scope, id));
}

fn op_do_call(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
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
    let name = (!name_value.is_null_or_undefined()).then(|| name_value.to_rust_string_lossy(scope));
    let url = args.get(2).to_rust_string_lossy(scope);
    let method = args.get(3).to_rust_string_lossy(scope);
    let body = view_bytes(args.get(4)).unwrap_or_default();
    let headers =
        serde_json::from_str(&args.get(5).to_rust_string_lossy(scope)).unwrap_or_default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    // Taken here and nowhere later: this is the last point that still runs
    // in the order the script made the calls.
    let order = Some(enter_call_order(current_context(), &cell));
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
    let gate = egress_gate_pending();
    let request = DoCallReq {
        request_id,
        cancel,
        scope: cell,
        name,
        url,
        method,
        body,
        headers,
        reply: tx,
        order,
        parent: current_trace_ids(scope),
    };
    let id = asyncrt::enqueue(async move {
        let _cancel_guard = cancel_guard;
        gated_channel_send(gate, &DO_CALL_TX, request, "no proxy channel").await?;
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
    if let Some(cancel) = do_call_cancels().lock().unwrap().remove(&request_id) {
        let _ = cancel.send(());
    }
}

/// `__rpc_call(scope, name, method, argsSc)` -> Promise<Uint8Array>;
/// arguments and result are V8 structured-clone bytes.
fn op_rpc_call(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let name_value = args.get(1);
    let name = (!name_value.is_null_or_undefined()).then(|| name_value.to_rust_string_lossy(scope));
    let method = args.get(2).to_rust_string_lossy(scope);
    let args = RpcData::V8(view_bytes(args.get(3)).unwrap_or_default());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let gate = egress_gate_pending();
    let request = RpcCallReq {
        scope: cell,
        name,
        method,
        args,
        reply: tx,
    };
    let id = asyncrt::enqueue(async move {
        gated_channel_send(gate, &RPC_CALL_TX, request, "no RPC channel").await?;
        match rx.await {
            Ok(Ok(RpcData::V8(bytes))) => Ok(bytes),
            Ok(Ok(RpcData::Json(_))) => Err("RPC answered JSON to a structured-clone call".into()),
            Ok(Err(e)) => Err(format!("{e}")),
            Err(e) => Err(format!("RPC proxy dropped: {e}")),
        }
    });
    let p = promise_for(scope, id);
    rv.set(p);
}

/// Outbound `fetch` — the op behind the harness's `fetch()`. Resolves to a JSON
/// `{status, body, headers}` string. Streaming is a later layer.
fn op_fetch(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    // A loaded worker with globalOutbound: null has no ambient egress: it must
    // reach the world through `env` capabilities. Message matches workerd.
    if actor_runtime_state(scope).egress == EgressPolicy::Deny {
        return loader_throw(
            scope,
            "This worker is not permitted to access the internet via global \
             functions like fetch(). It must use capabilities (such as \
             bindings in 'env') to talk to the outside world.",
        );
    }
    let method = args.get(0).to_rust_string_lossy(scope);
    let url = args.get(1).to_rust_string_lossy(scope);
    let b = args.get(2);
    let body: Option<Vec<u8>> = if b.is_undefined() || b.is_null() {
        None
    } else {
        serde_json::from_str(&b.to_rust_string_lossy(scope)).ok()
    };
    let mut headers: Vec<(String, String)> =
        serde_json::from_str(&args.get(3).to_rust_string_lossy(scope)).unwrap_or_default();
    let redirect = args.get(4).to_rust_string_lossy(scope);
    let client = if redirect == "manual" {
        HTTP_MANUAL.with(|client| client.clone())
    } else {
        HTTP.with(|client| client.clone())
    };
    // The creating context, read here while JS is still running: the op
    // future resolves on whatever worker polls it, far from any CPED.
    let trace = current_trace_ids(scope);
    // The child's ids are minted before the request leaves so the
    // traceparent header carries them: whatever this fetch reaches can
    // join the trace celld is part of.
    let child = trace
        .as_ref()
        .map(crate::telemetry::child_ids);
    if let Some(child) = child.as_ref() {
        if !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("traceparent"))
        {
            headers.push(("traceparent".into(), crate::telemetry::traceparent(child)));
        }
    }
    let span_url = trace.as_ref().map(|_| url.clone());
    // Whatever this handler has written must be durable before the request
    // leaves: a third party that has acted on a write celld then loses cannot
    // be told to un-act.
    let gate = egress_gate_pending();
    let id = asyncrt::enqueue(async move {
        let span_started = trace.as_ref().map(|_| crate::telemetry::now_unix_us());
        let mut span = trace.as_ref().zip(child).map(|(parent, child)| {
            let mut span =
                crate::telemetry::Span::new(child, "fetch", crate::telemetry::KIND_CLIENT);
            span.parent_span_id = Some(parent.span_id);
            span.parent_remote = Some(false);
            span.url = span_url;
            span
        });
        let mut finish = |ok: bool, status: Option<u16>, error: Option<String>| {
            if let Some(mut span) = span.take() {
                span.start_unix_us = span_started.unwrap_or_default();
                span.duration_us = crate::telemetry::now_unix_us() - span.start_unix_us;
                span.ok = ok;
                span.http_status = status;
                span.error = error;
                crate::telemetry::record(span);
            }
        };
        await_egress_gate(gate).await.inspect_err(|error| {
            finish(false, None, Some(error.clone()));
        })?;
        let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
        // a timeout bounds a black-hole host: the future settles (Err) instead
        // of parking run_loop forever — the hang the Drop guard can't catch.
        let fetch_timeout = std::env::var("CELLD_FETCH_TIMEOUT_S")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|seconds| *seconds > 0)
            .unwrap_or(120);
        let mut rb = client
            .request(m, &url)
            .timeout(std::time::Duration::from_secs(fetch_timeout));
        for (name, value) in headers {
            rb = rb.header(name, value);
        }
        if let Some(b) = body {
            rb = rb.body(b);
        }
        match rb.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                finish(true, Some(status), None);
                let headers = resp
                    .headers()
                    .iter()
                    .map(|(name, value)| {
                        (
                            name.as_str().to_string(),
                            value.to_str().unwrap_or_default().to_string(),
                        )
                    })
                    .collect::<Vec<_>>();
                let stream_id = NEXT_HTTP_STREAM_ID.fetch_add(1, Ordering::Relaxed);
                register_http_stream(stream_id, HttpStreamSource::Response(resp));
                Ok(serde_json::json!({
                    "status": status, "streamId": stream_id, "headers": headers,
                })
                .to_string())
            }
            Err(e) => {
                finish(false, None, Some(format!("fetch: {e}")));
                Err(format!("fetch: {e}"))
            }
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
        HttpStreamSource::Stream(stream) => stream.next().await.transpose(),
    }
}

/// Move a host response source into a directly-polled stream. No pump task is
/// needed: the eventual HTTP or JS consumer supplies the backpressure.
fn http_chunk_stream(source: HttpStreamSource) -> HttpChunkStream {
    match source {
        HttpStreamSource::Response(response) => Box::pin(response.bytes_stream().map(|chunk| {
            chunk
                .map(|bytes| bytes.to_vec())
                .map_err(|error| format!("response stream: {error}"))
        })),
        HttpStreamSource::Receiver(receiver) => {
            Box::pin(tokio_stream::wrappers::ReceiverStream::new(receiver))
        }
        HttpStreamSource::Stream(stream) => stream,
    }
}

/// Host-native tee for an outbound response. Both branches are represented by
/// stream IDs, so one can be returned through Axum while JS independently
/// scans the other for observability or usage accounting.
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
                    if !first && !second {
                        break;
                    }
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

fn op_http_stream_read(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let stream_id = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let source = http_streams()
        .lock()
        .unwrap()
        .get_mut(&stream_id)
        .and_then(|stream| {
            stream
                .source
                .take()
                .map(|source| (source, stream.cancelled.subscribe()))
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

fn op_http_stream_cancel(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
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
    writers.insert(
        stream_id,
        ResponseStreamWriter {
            created: now,
            writer,
            finished,
        },
    );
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
        Ok(String::from(if cancelled {
            "cancelled"
        } else {
            "finished"
        }))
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
    let stream = response_stream_writers().lock().unwrap().remove(&stream_id);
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

pub fn reqwest_response_stream(response: reqwest::Response) -> HttpChunkStream {
    http_chunk_stream(HttpStreamSource::Response(response))
}

/// Timer op behind `setTimeout`: a promise resolving after `ms`.
fn op_timer(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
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

/// `__gate_acquire(scope)` — take the cell's input gate for a
/// `blockConcurrencyWhile`, waiting if another block holds it.
///
/// Answers a promise of the event id, not the id itself. It was synchronous,
/// and that was right while a cell's events came off one channel: only one
/// ran at a time, a delivery point had already found the gate open, and
/// yielding even one microtask reopened a window in which a nested delivery
/// could wait on a gate nothing would release. Neither half holds now —
/// events are independent tasks, several run at once, and nothing nests —
/// so two blocks can meet and the second must queue.
fn op_gate_acquire(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let event = NEXT_GATE_EVENT.fetch_add(1, Ordering::Relaxed);
    // Taken under the gates lock so the test and the take are one step: a
    // release landing between them would leave this block queued behind a
    // gate that is already open.
    let taken = cell_gates()
        .lock()
        .unwrap()
        .entry(cell.clone())
        .or_default()
        .acquire(event);
    if taken {
        let id = asyncrt::enqueue(async move { Ok(event.to_string()) });
        rv.set(promise_for(scope, id));
        return;
    }
    let id = asyncrt::enqueue(async move {
        loop {
            // Ask for a ticket first: `cell_gate_wait` tests and enqueues
            // under the gates lock, so a release landing between the two
            // cannot leave this waiter behind an open gate.
            let waiting = cell_gate_wait(&cell);
            let taken = cell_gates()
                .lock()
                .unwrap()
                .entry(cell.clone())
                .or_default()
                .acquire(event);
            if taken {
                return Ok(event.to_string());
            }
            match waiting {
                Some(open) => match open.await {
                    Ok(Ok(())) => {}
                    // The block ahead of this one failed and reset the cell,
                    // so this block has nothing left to guard.
                    Ok(Err(failure)) => return Err(failure),
                    Err(_) => {
                        return Err("cell stopped while waiting for its input gate".to_string())
                    }
                },
                // The gate was open when we asked and shut before we took
                // it: another block won the race. Yield rather than spin —
                // this runs on a tokio worker, and a bare `continue` here
                // starved the runtime.
                None => tokio::task::yield_now().await,
            }
        }
    });
    rv.set(promise_for(scope, id));
}

/// `__gate_wait(scope)` — settle when the cell's input gate is open.
///
/// The gate's other side. `op_gate_acquire` is for something that wants to
/// *hold* the gate; this is for something that only has to arrive after it,
/// which is every event the gate exists to hold back. A drive does this in
/// Rust before it begins a turn; an RPC stub op does it here, because it is
/// dispatched inside the isolate and never becomes a drive.
///
/// Rejecting matters as much as resolving: a critical section that failed
/// reset the cell, so what waited behind it is refused with the reason
/// rather than run against state that no longer exists.
fn op_gate_wait(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let id = asyncrt::enqueue(async move {
        loop {
            match cell_gate_wait(&cell) {
                None => return Ok(String::new()),
                Some(open) => match open.await {
                    Ok(Ok(())) => {}
                    Ok(Err(failure)) => return Err(failure),
                    Err(_) => {
                        return Err("cell stopped while waiting for its input gate".to_string())
                    }
                },
            }
        }
    });
    rv.set(promise_for(scope, id));
}

/// `__gate_release(scope, event)` — the block is over. The next delivery
/// point to run takes whatever queued behind it.
fn op_gate_release(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let event = args.get(1).number_value(scope).unwrap_or_default() as celld_logic::gate::EventId;
    // A third argument means the block failed and the actor was reset, so
    // what queued behind it is refused with that reason rather than
    // delivered to a cell whose state is gone.
    let failure = args.get(2);
    let outcome = if failure.is_null_or_undefined() {
        Ok(())
    } else {
        Err(failure.to_rust_string_lossy(scope))
    };
    if let Some(gate) = cell_gates().lock().unwrap().get_mut(&cell) {
        gate.release(event);
    }
    wake_gate_waiters(&cell, outcome);
}

fn op_timer_alloc(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = v8::Number::new(scope, NEXT_TIMER_ID.fetch_add(1, Ordering::Relaxed) as f64);
    rv.set(id.into());
}

fn op_timer_cancel(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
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

/// Ids already derived on this thread, keyed by namespace and name.
///
/// `getByName` costs two HMAC-SHA256 rounds, and a profile of `/c/hello`
/// found them among the largest terms the stateless path does not have —
/// the same name resolving to the same id, recomputed on every request.
///
/// Per thread and unsynchronised, which is sound because the derivation is
/// a pure function of its inputs: a worker that has not seen a name pays
/// for it once, and no answer can differ between threads. Bounded because
/// names come from the application, and cleared wholesale at the cap rather
/// than evicted one at a time — a cache this cheap to refill does not earn
/// an LRU.
const DO_ID_CACHE_MAX: usize = 4096;

fn durable_object_id_for_name(namespace_key: &str, name: &str) -> [u8; 32] {
    use hmac::Mac;

    thread_local! {
        static IDS: RefCell<HashMap<(String, String), [u8; 32]>> =
            RefCell::new(HashMap::new());
    }
    let cached = IDS.with(|ids| {
        ids.borrow()
            .get(&(namespace_key.to_string(), name.to_string()))
            .copied()
    });
    if let Some(id) = cached {
        return id;
    }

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

    IDS.with(|ids| {
        let mut ids = ids.borrow_mut();
        if ids.len() >= DO_ID_CACHE_MAX {
            ids.clear();
        }
        ids.insert((namespace_key.to_string(), name.to_string()), id);
    });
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
            rv.set(
                v8::String::new(scope, &durable_object_id_hex(&id))
                    .unwrap()
                    .into(),
            );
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
            rv.set(
                v8::String::new(scope, &input.to_ascii_lowercase())
                    .unwrap()
                    .into(),
            );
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
    rv.set(
        v8::String::new(scope, &durable_object_id_hex(&id))
            .unwrap()
            .into(),
    );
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
            std::slice::from_raw_parts_mut(store.data().unwrap().as_ptr() as *mut u8, bytes.len())
        };
        destination.copy_from_slice(bytes);
    }
    let view = v8::Uint8Array::new(scope, buffer, 0, bytes.len()).unwrap();
    rv.set(view.into());
}

mod crypto;
mod zlib;

fn op_ws_send(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let data = args.get(1).to_rust_string_lossy(scope);
    ws_emit(id, WsOut::Text(data));
}
fn op_ws_send_binary(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let data = view_bytes(args.get(1)).unwrap_or_default();
    ws_emit(id, WsOut::Binary(data));
}
fn op_ws_close(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let code = args.get(1).uint32_value(scope).unwrap_or(1000) as u16;
    let reason = args.get(2).to_rust_string_lossy(scope);
    ws_emit(id, WsOut::Close(code, reason));
}
fn op_ws_alloc(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(v8::Number::new(scope, ws_next_id() as f64).into());
}
/// `fetch(url, { headers: { Upgrade: "websocket" } })`. Returns a JSON
/// envelope: either an upgraded socket, or the ordinary response a server sent
/// instead, which the caller returns unchanged.
fn op_ws_upgrade(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    if actor_runtime_state(scope).egress == EgressPolicy::Deny {
        return loader_throw(
            scope,
            "This worker is not permitted to access the internet via global functions.",
        );
    }
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let cell = args.get(1).to_rust_string_lossy(scope);
    let url = args.get(2).to_rust_string_lossy(scope);
    let headers: Vec<(String, String)> =
        serde_json::from_str(&args.get(3).to_rust_string_lossy(scope)).unwrap_or_default();
    let protocols: Vec<String> = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-protocol"))
        .map(|(_, value)| value.split(',').map(|p| p.trim().to_string()).collect())
        .unwrap_or_default();
    let pull = cell.is_empty().then(|| {
        let (pull_tx, pull_rx) = tokio::sync::mpsc::unbounded_channel();
        ws_pull_register(id, pull_rx);
        ws_region_track(id);
        pull_tx
    });
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = OUTBOUND_WS_TX.get().is_some_and(|sender| {
        sender
            .send(OutboundWsReq {
                scope: cell,
                id,
                url,
                protocols,
                pull,
                headers,
                want_response: true,
                reply: tx,
            })
            .is_ok()
    });
    let async_id = asyncrt::enqueue(async move {
        if !sent {
            return Err("no outbound WebSocket channel".into());
        }
        let open = match rx.await {
            Ok(Ok(open)) => open,
            Ok(Err(error)) => return Err(format!("WebSocket upgrade failed: {error}")),
            Err(error) => return Err(format!("WebSocket connector dropped: {error}")),
        };
        Ok(match open.declined {
            Some(declined) => serde_json::json!({
                "upgraded": false,
                "status": declined.status,
                "headers": declined.headers,
                "body": declined.body,
            })
            .to_string(),
            None => serde_json::json!({
                "upgraded": true,
                "protocol": open.protocol.unwrap_or_default(),
            })
            .to_string(),
        })
    });
    rv.set(promise_for(scope, async_id));
}

/// Await the next inbound event on an isolate-polled socket. Resolves with a
/// tagged buffer; a closed queue resolves as a 1006 close so the JS pump always
/// terminates rather than hanging on a dropped sender.
fn op_ws_next(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let queue = ws_pull().lock().unwrap().get(&id).cloned();
    let async_id = asyncrt::enqueue(async move {
        let Some(queue) = queue else {
            return Ok(WsPull::Close(1006, "socket is not registered".into(), false).encode());
        };
        let mut queue = queue.lock().await;
        Ok(queue
            .recv()
            .await
            .unwrap_or_else(|| WsPull::Close(1006, String::new(), false))
            .encode())
    });
    rv.set(promise_for(scope, async_id));
}

fn op_ws_connect(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    if actor_runtime_state(scope).egress == EgressPolicy::Deny {
        return loader_throw(
            scope,
            "This worker is not permitted to access the internet via global functions.",
        );
    }
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let cell = args.get(1).to_rust_string_lossy(scope);
    let url = args.get(2).to_rust_string_lossy(scope);
    let protocols: Vec<String> =
        serde_json::from_str(&args.get(3).to_rust_string_lossy(scope)).unwrap_or_default();
    // No cell means a Worker socket: the isolate polls it, so register the
    // queue here on the JS thread and track it against the running region.
    let pull = cell.is_empty().then(|| {
        let (pull_tx, pull_rx) = tokio::sync::mpsc::unbounded_channel();
        ws_pull_register(id, pull_rx);
        ws_region_track(id);
        pull_tx
    });
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = OUTBOUND_WS_TX.get().is_some_and(|sender| {
        sender
            .send(OutboundWsReq {
                scope: cell,
                id,
                url,
                protocols,
                pull,
                headers: Vec::new(),
                want_response: false,
                reply: tx,
            })
            .is_ok()
    });
    let async_id = asyncrt::enqueue(async move {
        if !sent {
            return Err("no outbound WebSocket channel".into());
        }
        match rx.await {
            Ok(Ok(open)) => Ok(open.protocol.unwrap_or_default()),
            Ok(Err(error)) => Err(format!("WebSocket connection failed: {error}")),
            Err(error) => Err(format!("WebSocket connector dropped: {error}")),
        }
    });
    rv.set(promise_for(scope, async_id));
}
fn op_ws_accept(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let cell = args.get(1).to_rust_string_lossy(scope);
    let tags: Vec<String> =
        serde_json::from_str(&args.get(2).to_rust_string_lossy(scope)).unwrap_or_default();
    let replaced_regular_scope = {
        let mut registry = ws_registry().lock().unwrap();
        let sockets = &mut registry.metadata;
        let replaced_regular_scope = sockets
            .get(&id)
            .filter(|meta| !meta.hibernatable)
            .map(|meta| meta.scope.clone());
        sockets
            .entry(id)
            .and_modify(|meta| {
                meta.scope = cell.clone();
                meta.hibernatable = true;
                meta.tags = tags.clone();
            })
            .or_insert(WsMeta {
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
fn op_ws_accept_regular(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let cell = args.get(1).to_rust_string_lossy(scope);
    let inserted = {
        let mut registry = ws_registry().lock().unwrap();
        let sockets = &mut registry.metadata;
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
fn op_ws_list(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let tag = args.get(1);
    let tag = if tag.is_undefined() || tag.is_null() {
        None
    } else {
        Some(tag.to_rust_string_lossy(scope))
    };
    let rows = ws_registry()
        .lock()
        .unwrap()
        .metadata
        .iter()
        .filter(|(_, meta)| {
            meta.hibernatable
                && meta.scope == cell
                && tag.as_ref().is_none_or(|tag| meta.tags.contains(tag))
        })
        .map(|(id, meta)| {
            serde_json::json!({
                "id": id,
                "tags": meta.tags,
                "attachment": meta.attachment,
            })
        })
        .collect::<Vec<_>>();
    let json = serde_json::to_string(&rows).unwrap();
    rv.set(v8::String::new(scope, &json).unwrap().into());
}
fn op_ws_attachment_set(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = args
        .get(0)
        .to_integer(scope)
        .map(|n| n.value() as u64)
        .unwrap_or(0);
    let Some(attachment) = view_bytes(args.get(1)) else {
        let message = v8::String::new(scope, "__ws_attachment_set expects bytes").unwrap();
        let exception = v8::Exception::type_error(scope, message);
        scope.throw_exception(exception);
        return;
    };
    if let Some(meta) = ws_registry().lock().unwrap().metadata.get_mut(&id) {
        meta.attachment = Some(attachment.to_vec());
    }
}

#[cfg(all(test, celld_internal_tests))]
mod websocket_registry_private {
    include!(env!("CELLD_CONFORMANCE_WEBSOCKET_REGISTRY_TESTS"));
}

#[cfg(all(test, celld_internal_tests))]
mod call_order_private {
    include!(env!("CELLD_CONFORMANCE_CALL_ORDER_TESTS"));
}
fn op_storage_get(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let scope_s = args.get(0).to_rust_string_lossy(scope);
    let key = args.get(1).to_rust_string_lossy(scope);
    match storage::get_stored(&scope_s, &key) {
        Ok(Some(value)) => {
            if let Some((value, _)) = deserialize_stored(scope, value, args.get(2)) {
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
    match storage::get_many_stored(&cell, &keys) {
        Ok(entries) => {
            let sentinel = args.get(2);
            if let Some((map, tagged)) = storage_entries_map(scope, entries, sentinel) {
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
fn op_storage_put(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let k = args.get(1).to_rust_string_lossy(scope);
    let Some(value) = serialize_storage_value(scope, args.get(2)) else {
        return;
    };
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

fn queue_serialized_puts(scope: &mut v8::PinScope, cell: String, entries: Vec<(String, Vec<u8>)>) {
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
    *state.termination.lock().expect("termination lock poisoned") = Some(ExecutionTermination {
        error: format!("__CELLD_ACTOR_ABORT__:{reason}"),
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
        state.worker_exit_requested.store(true, Ordering::Relaxed);
    }
    *state.termination.lock().expect("termination lock poisoned") = Some(ExecutionTermination {
        error: format!("__CELLD_PROCESS_EXIT__:The Node.js process.exit({code}) API was called."),
        actor_scope,
    });
    scope.terminate_execution();
}

fn op_log(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let msg: Vec<String> = (0..args.length())
        .map(|i| args.get(i).to_rust_string_lossy(scope))
        .collect();
    let body = msg.join(" ");
    // Correlated by CPED, so a continuation logging after an await — or
    // another entry's continuation running in this turn's checkpoint —
    // lands on the trace that owns it, not on whoever holds the isolate.
    if crate::telemetry::active() {
        let ids = current_trace_ids(scope);
        crate::telemetry::record_log(crate::telemetry::Log {
            trace_id: ids.as_ref().map(|ids| ids.trace_id),
            span_id: ids.as_ref().map(|ids| ids.span_id),
            time_unix_us: crate::telemetry::now_unix_us(),
            body: body.clone(),
        });
    }
    tracing::info!(target: "cell_console", "{}", body);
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
#[cfg(all(test, celld_internal_tests))]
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
#[cfg(all(test, celld_internal_tests))]
fn op_test_gc(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    scope.request_garbage_collection_for_testing(v8::GarbageCollectionType::Full);
}
/// `ctx.storage.sql.exec(query, ...binds)` — args: scope, query, binds(JSON).
/// Returns a JSON `{columns, rows, rowsWritten}` (or `{error}`).
fn op_sql_exec(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let sc = args.get(0).to_rust_string_lossy(scope);
    let query = args.get(1).to_rust_string_lossy(scope);
    let binds: Vec<serde_json::Value> =
        serde_json::from_str(&args.get(2).to_rust_string_lossy(scope)).unwrap_or_default();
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
    match storage::sql_database_size(&cell) {
        Ok(bytes) => rv.set(v8::Number::new(scope, bytes as f64).into()),
        Err(error) => throw_storage_error(scope, "sql.databaseSize", error),
    }
}
#[cfg(all(test, celld_internal_tests))]
fn op_sql_set_max_page_count_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let pages = args.get(1).uint32_value(scope).unwrap_or(0);
    if let Err(error) = storage::set_max_page_count_for_test(&cell, pages) {
        throw_storage_error(scope, "sql.setMaxPageCountForTest", error);
    }
}
#[cfg(all(test, celld_internal_tests))]
fn op_sql_set_write_fault_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    storage::set_write_fault_for_test(args.get(0).boolean_value(scope));
}
#[cfg(all(test, celld_internal_tests))]
fn op_sql_set_cache_size_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let pages = args.get(1).int32_value(scope).unwrap_or(0);
    if let Err(error) = storage::set_cache_size_for_test(&cell, pages) {
        throw_storage_error(scope, "sql.setCacheSizeForTest", error);
    }
}
#[cfg(all(test, celld_internal_tests))]
fn op_sql_set_interrupt_fault_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let enabled = args.get(1).boolean_value(scope);
    if let Err(error) = storage::set_interrupt_fault_for_test(&cell, enabled) {
        throw_storage_error(scope, "sql.setInterruptFaultForTest", error);
    }
}
#[cfg(all(test, celld_internal_tests))]
fn op_sql_register_nomem_function_for_test(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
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
    match storage::transaction_control(&cell, &action, nested, &savepoint) {
        Err(error) => throw_storage_error(scope, "transaction", error),
        // An outermost commit published a dirty alarm: register its
        // wake-entry PUT against the cell's output gate.
        Ok(Some(at)) if at >= 0 => spawn_arm_gate(&cell, at),
        Ok(_) => {}
    }
}
fn op_storage_delete(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let k = args.get(1).to_rust_string_lossy(scope);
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
            if let Some((map, tagged)) = storage_entries_map(scope, entries, sentinel) {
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
            let Some((decoded, _)) = deserialize_stored(scope, value, args.get(1)) else {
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
    fn throw_data_clone_error(&self, scope: &mut v8::PinScope, message: v8::Local<v8::String>) {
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
        storage::StoredValue::V8(bytes) if bytes.first() == Some(&STORED_STUB_TAG) => {
            let tree =
                deserialize_storage_value(scope, storage::StoredValue::V8(bytes[1..].to_vec()))?;
            Some((wrap_stored(scope, sentinel, tree), true))
        }
        value => deserialize_storage_value(scope, value).map(|value| (value, false)),
    }
}

/// `__sc_encode(value)` -> Uint8Array: V8 structured clone, sharing the
/// storage serializer (same delegate, same pinned wire version). The RPC
/// marshalling seam — a failed clone leaves the delegate's throw pending.
fn op_sc_encode(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    if let Some(bytes) = serialize_storage_value(scope, args.get(0)) {
        rv.set(bytes_value(scope, bytes));
    }
}

/// `__sc_decode(bytes)` -> value: inverse of `__sc_encode`.
fn op_sc_decode(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Some(bytes) = view_bytes(args.get(0)) else {
        let message = v8::String::new(scope, "__sc_decode expects bytes").unwrap();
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

fn throw_storage_error(scope: &mut v8::PinScope, operation: &str, error: impl std::fmt::Display) {
    let message = v8::String::new(scope, &format!("storage.{operation}: {error}")).unwrap();
    let exception = v8::Exception::error(scope, message);
    scope.throw_exception(exception);
}
fn op_storage_delete_all(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let cell = args.get(0).to_rust_string_lossy(scope);
    let delete_alarm = args.get(1).boolean_value(scope);
    if let Err(error) = storage::delete_all_with_alarm(&cell, delete_alarm) {
        let message = v8::String::new(scope, &format!("deleteAll: {error}")).unwrap();
        let exception = v8::Exception::error(scope, message);
        scope.throw_exception(exception);
    }
}

/// $$urlParse(input, base?) -> {protocol,username,password,host,port,pathname,search,hash,href}
/// Backed by the WHATWG-conformant `url` crate.
fn op_url_parse(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let input = args.get(0).to_rust_string_lossy(scope);
    let base = args.get(1);
    let parsed = if base.is_undefined() {
        url::Url::parse(&input)
    } else {
        url::Url::options()
            .base_url(
                url::Url::parse(&base.to_rust_string_lossy(scope))
                    .ok()
                    .as_ref(),
            )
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
// execution stays in JS `RegExp` (src/js/url_pattern.js). JSON is the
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
    let base = (!base.is_undefined()).then(|| base.to_rust_string_lossy(scope));
    let options = urlpattern::UrlPatternOptions {
        ignore_case: args.get(2).boolean_value(scope),
    };
    let pattern = quirks::process_construct_pattern_input(input, base.as_deref())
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
    let base = (!base.is_undefined()).then(|| base.to_rust_string_lossy(scope));
    let null = v8::null(scope).into();
    let m = match quirks::process_match_input(input, base.as_deref()) {
        Ok(Some((input_, _inputs))) => match quirks::parse_match_input(input_) {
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
        m.protocol, m.username, m.password, m.hostname, m.port, m.pathname, m.search, m.hash,
    ]);
    rv.set(v8::String::new(scope, &out.to_string()).unwrap().into());
}

fn op_atob(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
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

/// The per-request context: everything a request owns while it is in flight.
///
/// Modelled on workerd's `IoContext`. The host owns it, not JS: a request's
/// event frames and the `waitUntil` promises inside them live here, and JS
/// reaches them only through ops that ask for the *current* context. That
/// inversion is the point. While an isolate serves one request at a time,
/// JS-side per-request state is indistinguishable from isolate-side state,
/// and the two silently diverge the moment requests interleave — one
/// request's `__endEvent` popping another's event, its `waitUntil` work
/// attributed to a request that never asked for it.
///
/// `current()` is a thread-local the host installs for the duration of a
/// turn and restores on the way out, exactly as `threadLocalRequest` is set
/// in `IoContext::runInContextScope` and restored by `SuppressIoContextScope`.
/// An op that needs a context and finds none is a bug in the host, not in
/// the script, so it says so rather than inventing one.
///
/// **It is `Send + Sync`, and that is load-bearing.** Under D1 a request is
/// a tokio task that suspends between turns and can resume on any worker, so
/// the context it carries has to cross threads with it. `Rc` and `RefCell`
/// would forbid that, and the alternative — parking every live context in a
/// map inside the isolate, keyed by request id — rebuilds the very
/// demultiplexing table (`idmap`) that deleting the pump exists to remove.
/// So the interiors are `Mutex` instead. The locks are uncontended by
/// construction, because only the isolate's holder can reach a context, and
/// they are taken about twice per request.
pub struct IoContext {
    /// This caller's delivery order for each cell it has called. See
    /// `CallOrder` — it is here rather than in a process-wide map because
    /// nothing outside this caller ever reads it.
    call_chains: Mutex<CallChains>,
    /// Event frames, innermost last. A frame collects the `waitUntil`
    /// promises registered while it is the innermost one.
    ///
    /// Nesting is per-request and strictly LIFO — a service-binding
    /// dispatch, an RPC entry, or a DO construction pushes its own frame so
    /// its `waitUntil` binds to that dispatch — and the conformance corpus
    /// pins that against workerd.
    events: Mutex<Vec<Vec<v8::Global<v8::Promise>>>>,
    /// Isolate-polled sockets opened by each nested run loop of this
    /// request, innermost last. `asyncrt` aborts a region's pending ops when
    /// it exits; these are host-side resources abort cannot reach, so the
    /// region closes them itself.
    sockets: Mutex<Vec<Vec<u64>>>,
    /// Sockets opened before any run loop exists. A handler runs
    /// synchronously to its first await before its loop is entered, so a
    /// socket built at the top of a handler has no frame yet; the loop
    /// adopts these when it starts.
    pending_sockets: Mutex<Vec<u64>>,
    /// Output-gate capture. While a `webSocketMessage` runs, the frames it
    /// sends are collected here instead of reaching the wire, so the shell
    /// can hold them until the message's write is durable. A stack, so a
    /// nested dispatch keeps its frames apart from the outer one's.
    ///
    /// On the event and not on the thread, because an event outlives the
    /// turn that began it: capture starts in one turn and is taken in a
    /// later one, which tokio may run on a different worker.
    ws_capture: Mutex<Vec<Vec<(u64, WsOut)>>>,
    /// Which cell an event belongs to, and the committed-write position it
    /// started at, innermost last. An outbound effect raised during the
    /// event consults this: if the handler has advanced the position, the
    /// effect waits for the output gate before it leaves the process.
    ///
    /// Empty for stateless Worker code, which owns no cell and gates
    /// nothing.
    egress: Mutex<Vec<(String, u64)>>,
}

impl IoContext {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            call_chains: Mutex::new(CallChains::default()),
            events: Mutex::new(Vec::new()),
            sockets: Mutex::new(Vec::new()),
            pending_sockets: Mutex::new(Vec::new()),
            ws_capture: Mutex::new(Vec::new()),
            egress: Mutex::new(Vec::new()),
        })
    }

    fn begin_event(&self) {
        self.events.lock().unwrap().push(Vec::new());
    }

    /// Pop the innermost frame and hand back what it collected. `None` when
    /// there is no frame, which is a script calling `waitUntil` outside any
    /// event; the harness turns that into workerd's global-scope error.
    fn end_event(&self) -> Option<Vec<v8::Global<v8::Promise>>> {
        self.events.lock().unwrap().pop()
    }

    fn register_wait_until(&self, promise: v8::Global<v8::Promise>) {
        if let Some(frame) = self.events.lock().unwrap().last_mut() {
            frame.push(promise);
        }
    }

    fn depth(&self) -> usize {
        self.events.lock().unwrap().len()
    }
}

/// What `OwnedIsolate::into_shared` demands of us: every slot value on a
/// shared isolate is reachable, and droppable, from whichever thread holds
/// the lock. The type system cannot check it at the call site, so it is
/// checked here instead.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<HeapLimitState>();
    assert_send_sync::<ActorRuntimeState>();
    assert_send_sync::<ModuleRegistry>();
};

/// A request must be able to carry its own context across a suspension. A
/// compile-time check, because losing it would surface as an unrelated
/// `Send` error wherever the request task is spawned.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Arc<IoContext>>();
};

thread_local! {
    /// The request whose turn is running on this thread, or none between
    /// turns. Never set by JS.
    static CURRENT: RefCell<Option<Arc<IoContext>>> =
        const { RefCell::new(None) };
}

/// Install `context` for the duration of a turn, restoring whatever was
/// current when the guard drops.
///
/// Restoring rather than clearing is what makes nested host dispatch safe: a
/// service binding runs a second handler inside the first one's turn, and the
/// outer request must still be current when it returns.
pub struct CurrentGuard(Option<Arc<IoContext>>);

impl CurrentGuard {
    pub fn enter(context: Arc<IoContext>) -> Self {
        CurrentGuard(CURRENT.with(|current| current.borrow_mut().replace(context)))
    }
}

impl Drop for CurrentGuard {
    fn drop(&mut self) {
        CURRENT.with(|current| *current.borrow_mut() = self.0.take());
    }
}

/// The context this turn belongs to.
///
/// A thread that has not had one installed gets a default: every path that
/// runs JS without an explicit request context — a cell isolate, which the
/// DO contract already serializes, an RPC entry, a DO constructor — keeps
/// exactly the semantics it had when the stack lived in JS, one per isolate.
/// Isolation is a property of *installing* a context, so it arrives with the
/// paths that need it rather than being retrofitted to every caller at once.
fn current_context() -> Arc<IoContext> {
    CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        current.get_or_insert_with(IoContext::new).clone()
    })
}

fn op_event_begin(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let _ = scope;
    current_context().begin_event();
}

/// Pop the innermost event and return the aggregate of its `waitUntil`
/// promises, or null when it collected none. The aggregate is built here
/// rather than in JS because the promises live here: the host holds them for
/// the request, and the request is what the frame belongs to.
fn op_event_end<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let Some(frame) = current_context().end_event() else {
        rv.set_null();
        return;
    };
    if frame.is_empty() {
        rv.set_null();
        return;
    }
    let promises: Vec<v8::Local<v8::Value>> = frame
        .iter()
        .map(|promise| v8::Local::new(scope, promise).into())
        .collect();
    let array = v8::Array::new_with_elements(scope, &promises);
    match all_settled(scope, array.into()) {
        Some(aggregate) => rv.set(aggregate),
        None => rv.set_null(),
    }
}

fn op_wait_until<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let value = args.get(0);
    let promise = match value.try_cast::<v8::Promise>() {
        Ok(promise) => promise,
        Err(_) => match resolved_promise(scope, value) {
            Ok(promise) => promise,
            Err(_) => return,
        },
    };
    current_context().register_wait_until(v8::Global::new(scope, promise));
}

/// How many events are open on the current request. The harness uses it for
/// workerd's global-scope error, which fires when `waitUntil` is imported and
/// called with no event in progress.
fn op_event_depth(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let depth = current_context().depth();
    rv.set(v8::Integer::new(scope, depth as i32).into());
}

/// `Promise.allSettled(values)`, from the context's own realm.
fn all_settled<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    values: v8::Local<'s, v8::Value>,
) -> Option<v8::Local<'s, v8::Value>> {
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "Promise").unwrap();
    let promise_ctor: v8::Local<v8::Object> = global.get(scope, key.into())?.try_into().ok()?;
    let key = v8::String::new(scope, "allSettled").unwrap();
    let all_settled: v8::Local<v8::Function> =
        promise_ctor.get(scope, key.into())?.try_into().ok()?;
    all_settled.call(scope, promise_ctor.into(), &[values])
}

fn op_als_get(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    rv.set(cped_frame(scope));
}

fn op_als_set(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let trace = cped_trace(scope);
    set_cped(scope, args.get(0), trace);
}

// node:util prelude calls these; registration is the sole per-isolate cost.

/// Type-check bitmask. Bit order must match `T` in src/js/node_util.js.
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
        if *hit {
            flags |= 1 << i;
        }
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
    let flag: v8::Local<v8::Value> = v8::Boolean::new(scope, is_key_value).into();
    rv.set(v8::Array::new_with_elements(scope, &[entries.into(), flag]).into());
}

fn op_alarm_set(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let s = args.get(0).to_rust_string_lossy(scope);
    let at = args.get(1).number_value(scope).unwrap_or(0.0) as i64;
    match storage::set_alarm(&s, at) {
        Err(error) => throw_storage_error(scope, "setAlarm", error),
        // Committed immediately: register the wake-entry PUT against the
        // cell's output gate. Inside an explicit transaction (`Ok(None)`)
        // the gate registers at that transaction's commit instead.
        Ok(Some(committed)) if committed >= 0 => spawn_arm_gate(&s, committed),
        Ok(_) => {}
    }
}
fn op_alarm_get(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let s = args.get(0).to_rust_string_lossy(scope);
    match storage::get_alarm(&s) {
        Some(at) => rv.set(v8::Number::new(scope, at as f64).into()),
        None => rv.set(v8::null(scope).into()),
    }
}
fn op_alarm_delete(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let s = args.get(0).to_rust_string_lossy(scope);
    if let Err(error) = storage::delete_alarm(&s) {
        throw_storage_error(scope, "deleteAlarm", error);
    }
}

fn op_btoa(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    use base64::Engine;
    let input = args.get(0).to_rust_string_lossy(scope);
    let bytes: Vec<u8> = input.chars().map(|c| c as u8).collect();
    let s = base64::engine::general_purpose::STANDARD.encode(bytes);
    rv.set(v8::String::new(scope, &s).unwrap().into());
}

// ---- WHATWG legacy text decoders (encoding_rs) ----
//
// TextDecoder's utf-8/utf-16 hot path stays pure JS in
// src/js/text_encoding.js; these ops back every other WHATWG label
// (windows-1252, Big5, GBK/GB18030, ISO-2022-JP, x-user-defined, …).
// Streaming decoders live in a thread-local table keyed by id; JS frees
// one on the final decode (last=true), on a fatal error (encoding_rs
// poisons an errored decoder), or via FinalizationRegistry when a
// mid-stream decoder is abandoned. Ids are never reused, so a late
// finalizer free of an already-closed id is a no-op.

/// Live streaming decoders, keyed by an id JS holds across awaits.
///
/// Process-wide for the same reason as [`zlib_streams`]: a `TextDecoder` in
/// streaming mode outlives the turn that made it, and under D1 the next turn
/// can run on a different tokio worker. A per-thread counter would also hand
/// the same id to two requests.
static TEXT_DECODERS: OnceLock<Mutex<HashMap<u64, encoding_rs::Decoder>>> = OnceLock::new();
static TEXT_DECODER_NEXT: AtomicU64 = AtomicU64::new(1);

fn text_decoders() -> &'static Mutex<HashMap<u64, encoding_rs::Decoder>> {
    TEXT_DECODERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `$$textDecoderLabel(label)` -> canonical lowercase name, or undefined
/// for unknown labels and the replacement encoding (RangeError in JS).
fn op_text_decoder_label(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let label = args.get(0).to_rust_string_lossy(scope);
    if let Some(enc) = encoding_rs::Encoding::for_label_no_replacement(label.as_bytes()) {
        let name = enc.name().to_ascii_lowercase();
        rv.set(v8::String::new(scope, &name).unwrap().into());
    }
}

/// `$$textDecoderNew(name, ignoreBOM)` -> id.
fn op_text_decoder_new(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let name = args.get(0).to_rust_string_lossy(scope);
    let ignore_bom = args.get(1).boolean_value(scope);
    let enc = encoding_rs::Encoding::for_label(name.as_bytes()).expect("JS resolved the label");
    let dec = if ignore_bom {
        enc.new_decoder_without_bom_handling()
    } else {
        enc.new_decoder_with_bom_removal()
    };
    let id = TEXT_DECODER_NEXT.fetch_add(1, Ordering::Relaxed);
    text_decoders().lock().unwrap().insert(id, dec);
    rv.set(v8::Number::new(scope, id as f64).into());
}

/// `$$textDecoderDecode(id, view, fatal, last)` -> string. Frees the
/// decoder when `last` is true or on a fatal malformed sequence
/// (TypeError).
fn op_text_decoder_decode(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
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
    let mut dec = text_decoders()
        .lock()
        .unwrap()
        .remove(&id)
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
        let msg = v8::String::new(scope, "The encoded data was not valid.").unwrap();
        let exc = v8::Exception::type_error(scope, msg);
        scope.throw_exception(exc);
        return;
    }
    if !last {
        text_decoders().lock().unwrap().insert(id, dec);
    }
    rv.set(v8::String::new(scope, &out).unwrap().into());
}

/// `$$textDecoderFree(id)` — FinalizationRegistry cleanup for a decoder
/// abandoned mid-stream.
fn op_text_decoder_free(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue<v8::Value>,
) {
    let id = args.get(0).integer_value(scope).unwrap_or(0) as u64;
    text_decoders().lock().unwrap().remove(&id);
}

// ---- the JS harness: Web API + the DO object model ----

mod bootstrap;
mod modules;
use bootstrap::{
    adopt_cell, begin_event_context, build_env, end_event_context, harness_env,
    inject_compatibility_flags, inject_namespace_keys, inject_routing,
    inject_storage_compatibility, install_harness, install_prelude, populate_cf_exports,
    register_class, register_entrypoints,
};
use modules::{
    compile_module, host_import_module_dynamically, install_lazy_globals, op_builtin_module,
    register_loader_modules, register_stubs, resolve_external, ModuleRegistry,
};
/// Like `make_request`, but marks the request as incoming. Its signal is
/// registered only if the handler actually suspends, preserving the
/// synchronous request path.
fn make_incoming_request<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    url: &str,
    method: &str,
    body: &[u8],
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
    let body = bytes_value(tc, body.to_vec());
    let headers = v8::String::new(
        tc,
        &serde_json::to_string(headers).unwrap_or_else(|_| "[]".into()),
    )
    .unwrap();
    let recv = v8::undefined(tc).into();
    f.call(tc, recv, &[url.into(), method.into(), body, headers.into()])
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

fn make_request<'s>(
    tc: &mut v8::PinScope<'s, '_>,
    url: &str,
    method: &str,
    body: &[u8],
    headers: &[(String, String)],
) -> Result<v8::Local<'s, v8::Value>> {
    let g = tc.get_current_context().global(tc);
    let k = v8::String::new(tc, "__makeRequest").unwrap();
    let f: v8::Local<v8::Function> = g.get(tc, k.into()).unwrap().try_into().unwrap();
    let u = v8::String::new(tc, url).unwrap();
    let m = v8::String::new(tc, method).unwrap();
    let b = bytes_value(tc, body.to_vec());
    let h = v8::String::new(tc, &serde_json::to_string(headers)?).unwrap();
    let recv = v8::undefined(tc).into();
    f.call(tc, recv, &[u.into(), m.into(), b, h.into()])
        .ok_or_else(|| anyhow!("makeRequest threw"))
}

fn read_response(scope: &mut v8::PinScope, ret: v8::Local<v8::Value>) -> Result<HttpResponse> {
    let ctx = scope.get_current_context();
    let global = ctx.global(scope);
    let key = v8::String::new(scope, "__readResponse").unwrap();
    let f: v8::Local<v8::Function> = global
        .get(scope, key.into())
        .ok_or_else(|| anyhow!("no __readResponse"))?
        .try_into()
        .map_err(|_| anyhow!("not fn"))?;
    let recv = v8::undefined(scope).into();
    let out = f
        .call(scope, recv, &[ret])
        .ok_or_else(|| anyhow!("readResponse threw"))?;
    let out = if let Ok(promise) = out.try_cast::<v8::Promise>() {
        run_loop(scope, promise)?
    } else {
        out
    };
    let out = out.to_object(scope).ok_or_else(|| anyhow!("not object"))?;
    let sk = v8::String::new(scope, "status").unwrap();
    let bk = v8::String::new(scope, "bodyBytes").unwrap();
    let tk = v8::String::new(scope, "bodyStreamId").unwrap();
    let hk = v8::String::new(scope, "headersJson").unwrap();
    let wk = v8::String::new(scope, "wsTargetJson").unwrap();
    let status = out
        .get(scope, sk.into())
        .and_then(|v| v.uint32_value(scope))
        .unwrap_or(200) as u16;
    // Body bytes cross as a Uint8Array copied directly out of V8 — no JSON
    // number array (which was ~4x the bytes to serialize + parse per response).
    let body = out
        .get(scope, bk.into())
        .and_then(|v| v8::Local::<v8::ArrayBufferView>::try_from(v).ok())
        .map(|view| {
            let mut buf = vec![0u8; view.byte_length()];
            view.copy_contents(&mut buf);
            buf
        })
        .unwrap_or_default();
    let stream_id = out
        .get(scope, tk.into())
        .and_then(|value| value.integer_value(scope))
        .unwrap_or(0)
        .max(0) as u64;
    let stream = if stream_id == 0 {
        None
    } else {
        http_streams()
            .lock()
            .unwrap()
            .remove(&stream_id)
            .and_then(|stream| stream.source)
            .map(http_chunk_stream)
    };
    if stream_id != 0 && stream.is_none() {
        return Err(anyhow!(
            "response stream {stream_id} is no longer available"
        ));
    }
    let headers = out
        .get(scope, hk.into())
        .and_then(|v| serde_json::from_str(&v.to_rust_string_lossy(scope)).ok())
        .unwrap_or_default();
    let ws_json = out
        .get(scope, wk.into())
        .map(|v| v.to_rust_string_lossy(scope))
        .unwrap_or_else(|| "null".into());
    let ws = serde_json::from_str(&ws_json).ok();
    if status == 101 {
        tracing::info!(%ws_json, has_target = ws.is_some(), "JS WebSocket response");
    }
    Ok(HttpResponse {
        status,
        body,
        stream,
        headers,
        ws,
        write_position: None,
    })
}

#[cfg(all(test, celld_internal_tests))]
fn init_engine_for_tests() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        v8::V8::set_flags_from_string("--expose-gc");
        Engine::init();
    });
}

/// Externally injected Web-platform tests.
#[cfg(all(test, celld_internal_tests))]
mod conformance_runtime_tests {
    include!(env!("CELLD_CONFORMANCE_JS_RUNTIME_TESTS"));
}

#[cfg(all(test, celld_internal_tests))]
mod conformance_web_platform_tests {
    include!(env!("CELLD_CONFORMANCE_WEB_PLATFORM_TESTS"));
}
