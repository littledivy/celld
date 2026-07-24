//! celld — the cell runtime. A stateless **Worker pool** (round-robin isolates)
//! fronts a registry of **per-cell DO isolates**: `env.DO.get(id).fetch()` routes
//! through the host (`__do_call`), which activates the cell in its own isolate
//! (local) or proxies to the owning peer (remote). Cells hibernate when idle
//! (isolate thread exits + replication released) and wake on the next request.
//! The bucket is the deploy channel; the per-node lease is the only heartbeat.
mod js;
mod asyncrt;
mod storage;
mod ownership;
mod replication;

use aws_sdk_s3::Client;
use axum::body::Body;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Router;
use cells_protocol::{DeployPointer, Manifest};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use tracing::{info, warn};

/// A request for one Worker isolate (stateless; any isolate serves any request).
enum WorkerJob {
    Fetch { url: String, method: String, body: String,
            reply: tokio::sync::oneshot::Sender<anyhow::Result<(u16, String)>> },
}

/// A request for one cell's DO isolate. The cell thread also self-polls its own
/// alarms between jobs, so there is no `Alarm` variant and no central scheduler.
enum CellJob {
    Fetch { url: String, method: String, body: String,
            reply: tokio::sync::oneshot::Sender<anyhow::Result<(u16, String)>> },
    WsMessage { ws_id: u64, msg: String,
                reply: tokio::sync::oneshot::Sender<anyhow::Result<()>> },
    Shutdown,
}

static NEXT_WS_ID: AtomicUsize = AtomicUsize::new(1);

struct Cell {
    tx: mpsc::Sender<CellJob>,
}

/// Round-robin pool of stateless Worker isolates (scale via `CELLS_WORKERS`).
struct WorkerPool {
    txs: Vec<mpsc::Sender<WorkerJob>>,
    next: AtomicUsize,
}

impl WorkerPool {
    fn pick(&self) -> &mpsc::Sender<WorkerJob> {
        &self.txs[self.next.fetch_add(1, Ordering::Relaxed) % self.txs.len()]
    }
}

/// Everything the router needs, shared (Arc) across tasks.
struct Ctx {
    c: Client,
    repl: Arc<replication::NodeRepl>,
    http: reqwest::Client,
    registry: Mutex<HashMap<String, Cell>>,
    epochs: Mutex<HashMap<String, u64>>,
    owner_cache: Mutex<HashMap<String, String>>,
    // per-scope activation latch: concurrent cold-starts of the SAME cell
    // serialize on it (one activates, the rest wait then find it resident);
    // different cells activate concurrently.
    activating: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    bucket: String,
    endpoint: String,
    litestream: String,
    node: String,
    advertise: String,
    src: String,
    do_classes: Vec<String>,
    bindings: Vec<(String, String)>,
    text: Vec<(String, String)>,
}

#[derive(Clone)]
struct AppState {
    workers: Arc<WorkerPool>,
    cx: Arc<Ctx>,
}

enum CellRoute { Local(mpsc::Sender<CellJob>), Remote(String) }

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap().as_millis() as i64
}

/// Spawn a stateless Worker isolate on its own thread (holds no cells).
fn spawn_worker(cx: &Arc<Ctx>) -> mpsc::Sender<WorkerJob> {
    let (tx, rx) = mpsc::channel::<WorkerJob>();
    let (src, doc, bind, node, text) =
        (cx.src.clone(), cx.do_classes.clone(), cx.bindings.clone(), cx.node.clone(), cx.text.clone());
    thread::spawn(move || {
        asyncrt::init();
        let mut w = match js::Worker::load(&src, &doc, &bind, &[], &node, &text) {
            Ok(w) => w,
            Err(e) => { warn!(%e, "worker isolate load failed"); return; }
        };
        for WorkerJob::Fetch { url, method, body, reply } in rx {
            let _ = reply.send(w.fetch(&url, &method, &body));
        }
    });
    tx
}

/// Spawn a cell's DO isolate on its own thread. It serves `dispatch_to` for its
/// one scope and self-polls its alarm every 500ms between jobs. Thread exit
/// (Shutdown / channel close) drops the isolate — that IS hibernation.
fn spawn_cell(scope: &str, db_path: &str, cx: &Arc<Ctx>) -> Cell {
    let (tx, rx) = mpsc::channel::<CellJob>();
    let (sc, db, src, doc, bind, node, text) = (scope.to_string(), db_path.to_string(),
        cx.src.clone(), cx.do_classes.clone(), cx.bindings.clone(), cx.node.clone(), cx.text.clone());
    thread::spawn(move || {
        asyncrt::init();
        if let Err(e) = storage::open(&sc, &db) { warn!(%e, cell = %sc, "storage open"); return; }
        js::touch(&sc);
        let mut w = match js::Worker::load(&src, &doc, &bind, &[sc.clone()], &node, &text) {
            Ok(w) => w,
            Err(e) => { warn!(%e, cell = %sc, "cell isolate load failed"); return; }
        };
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(CellJob::Fetch { url, method, body, reply }) =>
                    { let _ = reply.send(w.dispatch_to(&sc, &url, &method, &body)); }
                Ok(CellJob::WsMessage { ws_id, msg, reply }) =>
                    { let _ = reply.send(w.dispatch_ws(&sc, ws_id, &msg)); }
                Ok(CellJob::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let now = now_ms();
                    if let Some(retry) = storage::due_alarm(&sc, now) {
                        match w.fire_alarm(&sc, retry) {
                            Ok(()) => { info!(cell = %sc, "alarm fired"); storage::clear_alarm_if_due(&sc, now); }
                            Err(e) => { warn!(%e, cell = %sc, "alarm failed; backing off"); storage::bump_alarm(&sc, now); }
                        }
                    }
                }
            }
        }
        storage::close(&sc);
    });
    Cell { tx }
}

async fn resolve_owner_cached(cx: &Ctx, scope: &str) -> anyhow::Result<Option<String>> {
    if let Some(a) = cx.owner_cache.lock().unwrap().get(scope).cloned() {
        return Ok(Some(a));
    }
    let o = ownership::resolve_owner(&cx.c, &cx.bucket, scope).await?;
    if let Some(a) = &o { cx.owner_cache.lock().unwrap().insert(scope.into(), a.clone()); }
    Ok(o)
}

/// Ensure `scope` runs somewhere: resident here → its cell tx; owned by a live
/// peer → that address; otherwise acquire/wake (fresh epoch) + restore + spawn
/// its isolate locally. Activation runs OUTSIDE the registry lock.
async fn ensure_cell(cx: &Arc<Ctx>, scope: &str) -> anyhow::Result<CellRoute> {
    if let Some(tx) = cx.registry.lock().unwrap().get(scope).map(|c| c.tx.clone()) {
        return Ok(CellRoute::Local(tx));
    }
    // serialize activation of THIS scope (no thundering herd of self-proxies)
    let latch = cx.activating.lock().unwrap()
        .entry(scope.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))).clone();
    let _guard = latch.lock().await;
    // recheck: a prior holder of the latch may have activated it already
    if let Some(tx) = cx.registry.lock().unwrap().get(scope).map(|c| c.tx.clone()) {
        return Ok(CellRoute::Local(tx));
    }
    if let Some(addr) = resolve_owner_cached(cx, scope).await? {
        if addr != cx.advertise { return Ok(CellRoute::Remote(addr)); }
    }
    // ours (or unowned): claim a FRESH epoch and activate a local isolate
    let had = cx.epochs.lock().unwrap().get(scope).is_some();
    let epoch = if had {
        ownership::bump_epoch(&cx.c, &cx.bucket, scope, &cx.node).await?
    } else {
        match ownership::acquire_cell(&cx.c, &cx.bucket, scope, &cx.node).await? {
            Some(e) => e,
            None => { // lost the create race; whoever won owns it (maybe us)
                let addr = resolve_owner_cached(cx, scope).await?
                    .unwrap_or_else(|| cx.advertise.clone());
                return Ok(CellRoute::Remote(addr));
            }
        }
    };
    cx.epochs.lock().unwrap().insert(scope.to_string(), epoch);
    let db = cx.repl.activate(&cx.c, &cx.litestream, &cx.bucket, scope, epoch, &cx.endpoint)
        .await?.to_string_lossy().into_owned();
    let cell = spawn_cell(scope, &db, cx);
    let tx = cell.tx.clone();
    let mut reg = cx.registry.lock().unwrap();
    if let Some(existing) = reg.get(scope) { // concurrent activation won
        let t = existing.tx.clone();
        let _ = cell.tx.send(CellJob::Shutdown);
        return Ok(CellRoute::Local(t));
    }
    reg.insert(scope.to_string(), cell);
    info!(%scope, epoch, "activated cell isolate");
    Ok(CellRoute::Local(tx))
}

/// Route one DO call: run it in the local cell isolate, or proxy to the owner.
async fn run_do(cx: &Arc<Ctx>, scope: &str, url: &str, method: &str, body: &str)
    -> anyhow::Result<(u16, String)>
{
    match ensure_cell(cx, scope).await? {
        CellRoute::Local(tx) => {
            let (reply, rx) = tokio::sync::oneshot::channel();
            tx.send(CellJob::Fetch { url: url.into(), method: method.into(), body: body.into(), reply })
                .map_err(|_| anyhow::anyhow!("cell channel closed"))?;
            rx.await.map_err(|_| anyhow::anyhow!("cell dropped"))?
        }
        CellRoute::Remote(addr) => {
            let r = proxy(&cx.http, &addr, scope, url, method, body).await;
            if r.is_err() { cx.owner_cache.lock().unwrap().remove(scope); }
            r
        }
    }
}

async fn proxy(http: &reqwest::Client, addr: &str, scope: &str, url: &str, method: &str, body: &str)
    -> anyhow::Result<(u16, String)>
{
    let b = serde_json::json!({ "url": url, "method": method, "body": body }).to_string();
    let r = http.post(format!("http://{addr}/__do/{scope}")).body(b).send().await?;
    let status = r.status().as_u16();
    Ok((status, r.text().await.unwrap_or_default()))
}

async fn s3(endpoint: &str) -> Client {
    let cfg = aws_config::from_env()
        .endpoint_url(endpoint)
        .region(aws_config::Region::new("us-east-1"))
        .credentials_provider(aws_credential_types::Credentials::new(
            std::env::var("AWS_ACCESS_KEY_ID").unwrap_or("minioadmin".into()),
            std::env::var("AWS_SECRET_ACCESS_KEY").unwrap_or("minioadmin".into()),
            None, None, "static"))
        .load().await;
    let c = aws_sdk_s3::config::Builder::from(&cfg).force_path_style(true).build();
    Client::from_conf(c)
}

async fn get_string(c: &Client, bucket: &str, key: &str) -> anyhow::Result<String> {
    let o = c.get_object().bucket(bucket).key(key).send().await?;
    let b = o.body.collect().await?.into_bytes();
    Ok(String::from_utf8_lossy(&b).to_string())
}

/// Resolve the current deploy for `script` and return (manifest, main module src).
async fn load_deploy(c: &Client, bucket: &str, script: &str)
    -> anyhow::Result<(Manifest, String, Vec<(String, String)>)>
{
    let ptr: DeployPointer =
        serde_json::from_str(&get_string(c, bucket, &format!("deploy/{script}/current.json")).await?)?;
    let manifest: Manifest =
        serde_json::from_str(&get_string(c, bucket, &format!("{}/manifest.json", ptr.prefix)).await?)?;
    let src = get_string(c, bucket, &format!("{}/{}", ptr.prefix, manifest.main_module)).await?;
    // Non-main modules are wrangler Text/Data siblings (e.g. `import md from
    // './x.md'`). Fetch each; the worker imports it as `./<name>`.
    let mut text = Vec::new();
    for m in &manifest.modules {
        if m.name == manifest.main_module { continue; }
        let content = get_string(c, bucket, &format!("{}/{}", ptr.prefix, m.name)).await?;
        text.push((format!("./{}", m.name), content));
    }
    Ok((manifest, src, text))
}

/// Ingress: hand the request to any Worker isolate (round-robin). The Worker's
/// `env.DO.get(id).fetch()` routes to a cell via `__do_call`/`run_do`.
async fn handle(State(st): State<AppState>, req: axum::extract::Request) -> Response {
    let url = format!("http://cell{}", req.uri());
    let method = req.method().to_string();
    let body = axum::body::to_bytes(req.into_body(), usize::MAX).await
        .map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let (reply, rx) = tokio::sync::oneshot::channel();
    if st.workers.pick().send(WorkerJob::Fetch { url, method, body, reply }).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "worker gone").into_response();
    }
    match rx.await {
        Ok(Ok((status, body))) => Response::builder().status(status).body(Body::from(body)).unwrap(),
        Ok(Err(e)) => { warn!(%e, "worker error"); (StatusCode::INTERNAL_SERVER_ERROR, format!("worker error: {e}")).into_response() }
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "no reply").into_response(),
    }
}

/// Internal cross-node endpoint: a peer proxies a DO call here. We own (or will
/// activate) the scope; run it locally via the same `run_do` router.
async fn do_handle(
    State(st): State<AppState>,
    axum::extract::Path(scope): axum::extract::Path<String>,
    body: String,
) -> Response {
    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
    let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("http://cell/");
    let method = v.get("method").and_then(|x| x.as_str()).unwrap_or("GET");
    let body = v.get("body").and_then(|x| x.as_str()).unwrap_or("");
    match run_do(&st.cx, &scope, url, method, body).await {
        Ok((status, body)) => Response::builder().status(status).body(Body::from(body)).unwrap(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("do error: {e}")).into_response(),
    }
}

/// WebSocket upgrade for `scope`. The socket is held by a host task decoupled
/// from the cell isolate — so the cell can hibernate while the socket lives,
/// and an incoming message re-activates it. (Slice: host binds the socket to
/// the scope directly; the CF `acceptWebSocket`/101 handshake is a later
/// refinement. Outbound is drained after each inbound message — server-push
/// without an inbound message is a follow-up needing a split reader/writer.)
async fn ws_handle(
    State(st): State<AppState>,
    axum::extract::Path(scope): axum::extract::Path<String>,
    incoming: fastwebsockets::upgrade::IncomingUpgrade,
) -> Response {
    let (response, fut) = match incoming.upgrade() {
        Ok(x) => x,
        Err(e) => return (StatusCode::BAD_REQUEST, format!("ws upgrade: {e}")).into_response(),
    };
    let cx = st.cx.clone();
    let ws_id = NEXT_WS_ID.fetch_add(1, Ordering::Relaxed) as u64;
    tokio::spawn(async move {
        let ws = match fut.await { Ok(ws) => ws, Err(e) => { warn!(%e, "ws upgrade fut"); return; } };
        ws_task(cx, scope, ws_id, ws).await;
    });
    response.map(axum::body::Body::new)
}

async fn ws_task<S>(cx: Arc<Ctx>, scope: String, ws_id: u64, ws: fastwebsockets::WebSocket<S>)
where S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin
{
    use fastwebsockets::{Frame, OpCode};
    let mut ws = fastwebsockets::FragmentCollector::new(ws);
    let (otx, mut orx) = tokio::sync::mpsc::unbounded_channel::<js::WsOut>();
    js::ws_register(ws_id, otx);
    info!(%scope, ws_id, "ws open");
    loop {
        let frame = match ws.read_frame().await { Ok(f) => f, Err(_) => break };
        match frame.opcode {
            OpCode::Text | OpCode::Binary => {
                let msg = String::from_utf8_lossy(&frame.payload).into_owned();
                if run_ws_message(&cx, &scope, ws_id, msg).await.is_err() { break; }
                // drain anything the DO's ws.send queued while handling it
                let mut closed = false;
                while let Ok(out) = orx.try_recv() {
                    match out {
                        js::WsOut::Text(t) => {
                            if ws.write_frame(Frame::text(t.into_bytes().into())).await.is_err() { closed = true; break; }
                        }
                        js::WsOut::Close => { closed = true; break; }
                    }
                }
                if closed { break; }
            }
            OpCode::Close => break,
            _ => {}
        }
    }
    js::ws_unregister(ws_id);
    info!(%scope, ws_id, "ws closed");
}

/// Route a WS message into the (re-activated if hibernated) cell isolate.
async fn run_ws_message(cx: &Arc<Ctx>, scope: &str, ws_id: u64, msg: String) -> anyhow::Result<()> {
    match ensure_cell(cx, scope).await? {
        CellRoute::Local(tx) => {
            let (reply, rx) = tokio::sync::oneshot::channel();
            tx.send(CellJob::WsMessage { ws_id, msg, reply })
                .map_err(|_| anyhow::anyhow!("cell channel closed"))?;
            rx.await.map_err(|_| anyhow::anyhow!("cell dropped"))?
        }
        CellRoute::Remote(_) => Ok(()), // WS to a non-owner: out of scope for now
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "info,celld=debug".into()))
        .init();

    let endpoint = std::env::var("S3_ENDPOINT").unwrap_or("http://127.0.0.1:9000".into());
    let bucket = std::env::var("CELLS_BUCKET").unwrap_or("cells".into());
    let script = std::env::var("CELLS_SCRIPT").unwrap_or("cells-do-test".into());
    let c = s3(&endpoint).await;

    // --- per-node lease (the only heartbeat) ---
    let node = std::env::var("CELLS_NODE").unwrap_or_else(|_| format!("node-{}", std::process::id()));
    let cell = std::env::var("CELLS_CELL").unwrap_or_else(|_| script.clone());
    let ttl_ms: u64 = std::env::var("CELLS_TTL_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(10_000);
    let listen = std::env::var("CELLD_ADDR").unwrap_or("0.0.0.0:8080".into());
    let advertise = std::env::var("CELLS_ADVERTISE")
        .unwrap_or_else(|_| listen.replace("0.0.0.0", "127.0.0.1"));
    let mut node_lease = {
        let mut attempt = 0;
        loop {
            match ownership::NodeLease::acquire(&c, &bucket, &node, &advertise, ttl_ms).await {
                Ok(l) => break l,
                Err(e) if attempt < 30 => {
                    attempt += 1;
                    warn!(%e, attempt, "node-lease acquire failed; retrying (bucket not ready?)");
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(e) => return Err(e),
            }
        }
    };
    info!(%node, "acquired node lease");

    let litestream = std::env::var("LITESTREAM_BIN").unwrap_or_else(|_| "litestream".into());
    let watch = std::env::var("CELLS_WATCH").unwrap_or_else(|_| "/tmp/celld-watch".into());
    let repl = Arc::new(replication::NodeRepl::start(&litestream, &watch, &bucket, &endpoint)?);

    let (manifest, src, text) = load_deploy(&c, &bucket, &script).await?;
    info!(script = %script, version = %manifest.version, main = %manifest.main_module,
          do_classes = ?manifest.do_classes, text_modules = text.len(), "loaded deploy from bucket");
    let bindings: Vec<(String, String)> = manifest.raw_metadata
        .get("bindings").and_then(|v| v.as_array())
        .map(|a| a.iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("durable_object_namespace"))
            .filter_map(|b| Some((
                b.get("name")?.as_str()?.to_string(),
                b.get("class_name")?.as_str()?.to_string())))
            .collect())
        .unwrap_or_default();

    js::Engine::init(); // V8 global init — ONCE per process, before any isolate

    let cx = Arc::new(Ctx {
        c: c.clone(), repl: repl.clone(), http: reqwest::Client::new(),
        registry: Mutex::new(HashMap::new()), epochs: Mutex::new(HashMap::new()),
        owner_cache: Mutex::new(HashMap::new()), activating: Mutex::new(HashMap::new()),
        bucket: bucket.clone(), endpoint: endpoint.clone(), litestream: litestream.clone(),
        node: node.clone(), advertise: advertise.clone(),
        src, do_classes: manifest.do_classes.clone(), bindings, text,
    });

    // Worker pool (stateless tier — scale with CELLS_WORKERS).
    let n_workers: usize = std::env::var("CELLS_WORKERS").ok()
        .and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(2);
    let workers = Arc::new(WorkerPool {
        txs: (0..n_workers).map(|_| spawn_worker(&cx)).collect(),
        next: AtomicUsize::new(0),
    });
    info!(n_workers, "worker pool up");

    // Pre-activate the configured cell set (CELLS_CELLS; empty ⇒ pure on-demand).
    let cells: Vec<String> = std::env::var("CELLS_CELLS")
        .map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
        .unwrap_or_else(|_| vec![cell.clone()]);
    for sc in &cells {
        let epoch = loop {
            match ownership::acquire_cell(&c, &bucket, sc, &node).await? {
                Some(e) => break e,
                None => {
                    info!(cell = %sc, "owned by a live node; waiting for its lease to lapse");
                    tokio::time::sleep(Duration::from_millis(ttl_ms / 2)).await;
                }
            }
        };
        let db = repl.activate(&c, &litestream, &bucket, sc, epoch, &endpoint)
            .await?.to_string_lossy().into_owned();
        cx.epochs.lock().unwrap().insert(sc.clone(), epoch);
        cx.registry.lock().unwrap().insert(sc.clone(), spawn_cell(sc, &db, &cx));
        info!(%node, cell = %sc, epoch, "acquired + activated");
    }

    // DO-call router: the Worker isolates' `__do_call` op hands off here.
    let (dtx, mut drx) = tokio::sync::mpsc::unbounded_channel::<js::DoCallReq>();
    js::set_do_call_tx(dtx);
    let rcx = cx.clone();
    tokio::spawn(async move {
        while let Some(req) = drx.recv().await {
            let cx_ = rcx.clone();
            tokio::spawn(async move {
                let res = run_do(&cx_, &req.scope, &req.url, &req.method, &req.body).await;
                let _ = req.reply.send(res);
            });
        }
    });

    // Eviction sweep: hibernate cells idle past the threshold — shut the isolate
    // thread, release replication. A later request re-activates (fresh epoch).
    let idle_evict_s: u64 = std::env::var("CELLS_IDLE_EVICT_S")
        .ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let scx = cx.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tick.tick().await;
            let scopes: Vec<String> = scx.registry.lock().unwrap().keys().cloned().collect();
            for scope in scopes {
                let idle = js::idle_secs(&scope).unwrap_or(0);
                if idle < idle_evict_s { continue; }
                let epoch = scx.epochs.lock().unwrap().get(&scope).copied().unwrap_or(1);
                let Some(cell) = scx.registry.lock().unwrap().remove(&scope) else { continue };
                let _ = cell.tx.send(CellJob::Shutdown);
                if let Err(e) = scx.repl.hibernate(&scope, epoch).await {
                    warn!(%e, %scope, "hibernate replication release failed");
                }
                info!(%scope, idle_s = idle, "hibernated (idle)");
            }
        }
    });

    // node-lease heartbeat + self-fence (evaluate more often than we renew).
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(ttl_ms / 5));
        let mut since_renew = std::time::Instant::now();
        loop {
            tick.tick().await;
            if node_lease.should_fence() {
                warn!("SELF-FENCE: node lease not renewed within TTL — halting (drops all cells)");
                std::process::exit(3);
            }
            if since_renew.elapsed().as_millis() as u64 >= ttl_ms / 3 {
                since_renew = std::time::Instant::now();
                match node_lease.renew().await {
                    Ok(true) => {}
                    Ok(false) => { warn!("node id taken by another process — halting"); std::process::exit(3); }
                    Err(e) => warn!(%e, "node-lease renew failed (transient); fence fires if it persists"),
                }
            }
        }
    });

    let app = Router::new()
        .route("/__ws/:scope", any(ws_handle))
        .route("/__do/:scope", any(do_handle))
        .fallback(any(handle))
        .with_state(AppState { workers, cx });
    let l = tokio::net::TcpListener::bind(&listen).await?;
    info!("celld serving {script} on {listen} (advertise {advertise})");
    let _keep = repl; // its Drop kills the node litestream
    axum::serve(l, app).await?;
    Ok(())
}
