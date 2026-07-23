//! celld — the cell runtime. This first slice: read a deploy from the bucket
//! (written by the control plane), load the worker into a rusty_v8 isolate, and
//! serve its `fetch` handler over HTTP. One worker, one isolate, one thread.
//!
//! Optionally connects to nothing external beyond the bucket — the bucket IS the
//! deploy channel (wiki/deployments.md: nodes read the CAS pointer on
//! activation). `--control-plane <url>` is accepted for later; unused for now.
mod js;
mod asyncrt;
mod storage;
mod ownership;
mod replication;
mod alarmdb;

use aws_sdk_s3::Client;
use axum::body::Body;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Router};
use cells_protocol::{DeployPointer, Manifest};
use std::sync::mpsc;
use std::thread;
use tracing::{info, warn};

/// Work handed to the single JS thread.
enum Job {
    Fetch { url: String, method: String, body: String, reply: tokio::sync::oneshot::Sender<anyhow::Result<(u16, String)>> },
    Alarm { scope: String, retry: i64, reply: tokio::sync::oneshot::Sender<anyhow::Result<()>> },
    DoFetch { scope: String, url: String, method: String, body: String, reply: tokio::sync::oneshot::Sender<anyhow::Result<(u16, String)>> },
    // Drop a cell's isolate instance + close its storage (the JS-thread half of
    // hibernation; the replication half runs on the async side).
    Hibernate { scope: String, reply: tokio::sync::oneshot::Sender<()> },
    // On-demand router: open a freshly-activated cell's storage / mark a scope
    // as living on a peer. Both are the JS-thread half; the routing decision
    // (acquire/activate vs proxy) is made on the async side by `route_cell`.
    Activate { scope: String, db_path: String, reply: tokio::sync::oneshot::Sender<()> },
    MarkRemote { scope: String, reply: tokio::sync::oneshot::Sender<()> },
}

#[derive(Clone)]
struct AppState {
    tx: mpsc::Sender<Job>,
    c: Client,
    repl: std::sync::Arc<replication::NodeRepl>,
    epochs: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, u64>>>,
    bucket: String,
    endpoint: String,
    litestream: String,
    node: String,
    advertise: String,
}

/// Where a cell should run. `route_cell` resolves this on a cold-cell miss.
enum Route { Local(String), Remote }

/// On-demand routing: decide whether `scope` runs on THIS node (acquire/wake +
/// activate, returning its db path) or on a peer. Reused by the ingress retry
/// loop; the cross-node `/__do` path activates via `ensure_resident` instead.
async fn route_cell(st: &AppState, scope: &str) -> anyhow::Result<Route> {
    if let Some(addr) = ownership::resolve_owner(&st.c, &st.bucket, scope).await? {
        if addr != st.advertise {
            return Ok(Route::Remote); // a live peer owns it
        }
    }
    // unowned or ours: claim a FRESH epoch (new prefix) and activate locally.
    let had = st.epochs.lock().unwrap().get(scope).is_some();
    let epoch = if had {
        ownership::bump_epoch(&st.c, &st.bucket, scope, &st.node).await?
    } else {
        match ownership::acquire_cell(&st.c, &st.bucket, scope, &st.node).await? {
            Some(e) => e,
            None => return Ok(Route::Remote), // lost the race to a live node
        }
    };
    st.epochs.lock().unwrap().insert(scope.to_string(), epoch);
    let db = st.repl.activate(&st.c, &st.litestream, &st.bucket, scope, epoch, &st.endpoint)
        .await?.to_string_lossy().into_owned();
    Ok(Route::Local(db))
}

/// Extract the scope from a `__ACTIVATE__:<scope>` handler rejection, if any.
fn activate_scope(e: &anyhow::Error) -> Option<String> {
    e.to_string().split("__ACTIVATE__:").nth(1).map(|s| s.trim().to_string())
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
async fn load_deploy(c: &Client, bucket: &str, script: &str) -> anyhow::Result<(Manifest, String)> {
    let ptr: DeployPointer =
        serde_json::from_str(&get_string(c, bucket, &format!("deploy/{script}/current.json")).await?)?;
    let manifest: Manifest =
        serde_json::from_str(&get_string(c, bucket, &format!("{}/manifest.json", ptr.prefix)).await?)?;
    let src = get_string(c, bucket, &format!("{}/{}", ptr.prefix, manifest.main_module)).await?;
    Ok((manifest, src))
}

async fn handle(State(st): State<AppState>, req: axum::extract::Request) -> Response {
    let url = format!("http://cell{}", req.uri());
    let method = req.method().to_string();
    let body = axum::body::to_bytes(req.into_body(), usize::MAX).await
        .map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    // On-demand router: the Worker throws `__ACTIVATE__:<scope>` when it
    // dispatches to a cell that is not resident here. We activate it (or mark
    // it remote) and retry. One retry per distinct cold cell the request hits.
    for _ in 0..8 {
        let (reply, rx) = tokio::sync::oneshot::channel();
        if st.tx.send(Job::Fetch { url: url.clone(), method: method.clone(), body: body.clone(), reply }).is_err() {
            return (StatusCode::INTERNAL_SERVER_ERROR, "worker gone").into_response();
        }
        match rx.await {
            Ok(Ok((status, body))) => return Response::builder()
                .status(status).body(Body::from(body)).unwrap(),
            Ok(Err(e)) => {
                let Some(scope) = activate_scope(&e) else {
                    warn!(%e, "handler error");
                    return (StatusCode::INTERNAL_SERVER_ERROR, format!("cell error: {e}")).into_response();
                };
                let (jtx, jrx) = tokio::sync::oneshot::channel();
                let job = match route_cell(&st, &scope).await {
                    Ok(Route::Local(db)) => Job::Activate { scope, db_path: db, reply: jtx },
                    Ok(Route::Remote) => Job::MarkRemote { scope, reply: jtx },
                    Err(re) => return (StatusCode::INTERNAL_SERVER_ERROR, format!("route error: {re}")).into_response(),
                };
                if st.tx.send(job).is_err() {
                    return (StatusCode::INTERNAL_SERVER_ERROR, "worker gone").into_response();
                }
                let _ = jrx.await; // apply on the JS thread before retrying
            }
            Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, "no reply").into_response(),
        }
    }
    (StatusCode::INTERNAL_SERVER_ERROR, "too many activations").into_response()
}

/// Internal cross-node endpoint: a peer proxies here to run a DO instance we
/// own. Path carries the scope; body is JSON `{url, method}` (the original
/// request line). Returns the object's response verbatim.
async fn do_handle(
    State(st): State<AppState>,
    axum::extract::Path(scope): axum::extract::Path<String>,
    body: String,
) -> Response {
    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
    let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("http://cell/").to_string();
    let method = v.get("method").and_then(|x| x.as_str()).unwrap_or("GET").to_string();
    let body = v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let (reply, rx) = tokio::sync::oneshot::channel();
    if st.tx.send(Job::DoFetch { scope, url, method, body, reply }).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "worker gone").into_response();
    }
    match rx.await {
        Ok(Ok((status, body))) => Response::builder().status(status).body(Body::from(body)).unwrap(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("do error: {e}")).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "no reply").into_response(),
    }
}

/// Resolve `scope`'s owner and proxy the fetch there. Caches scope→addr; on a
/// proxy failure it evicts and re-resolves once (the owner may have moved).
async fn proxy_one(
    http: &reqwest::Client, c: &Client, bucket: &str,
    cache: &mut std::collections::HashMap<String, String>, req: &js::ProxyReq,
) -> anyhow::Result<(u16, String)> {
    let body = serde_json::json!({ "url": req.url, "method": req.method, "body": req.body }).to_string();
    for attempt in 0..2 {
        let addr = match cache.get(&req.scope) {
            Some(a) => a.clone(),
            None => match ownership::resolve_owner(c, bucket, &req.scope).await? {
                Some(a) => { cache.insert(req.scope.clone(), a.clone()); a }
                None => return Err(anyhow::anyhow!("no owner for {}", req.scope)),
            },
        };
        let url = format!("http://{addr}/__do/{}", req.scope);
        match http.post(&url).body(body.clone()).send().await {
            Ok(r) => {
                let status = r.status().as_u16();
                return Ok((status, r.text().await.unwrap_or_default()));
            }
            Err(e) if attempt == 0 => { cache.remove(&req.scope); warn!(%e, "proxy failed; re-resolving"); }
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!()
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
    // the address peers proxy to: explicit, else the listen addr with a routable host.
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
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Err(e) => return Err(e),
            }
        }
    };
    info!(%node, "acquired node lease");

    // The set of cells this node hosts (comma-sep). One node lease is the only
    // heartbeat for all of them; the self-fence drops the whole set together.
    let cells: Vec<String> = std::env::var("CELLS_CELLS").ok()
        .map(|s| s.split(',').map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty()).collect())
        .unwrap_or_else(|| vec![cell.clone()]);

    // One litestream per node in directory-watch mode. For each owned cell:
    // acquire (own.json, not renewed per-cell), then restore + activate into
    // the watched tree — the epoch-in-prefix is the data-path fence.
    let litestream = std::env::var("LITESTREAM_BIN").unwrap_or_else(|_| "litestream".into());
    let watch = std::env::var("CELLS_WATCH").unwrap_or_else(|_| "/tmp/celld-watch".into());
    let repl = std::sync::Arc::new(
        replication::NodeRepl::start(&litestream, &watch, &bucket, &endpoint)?);
    let mut resident: Vec<(String, u64, String)> = Vec::new();
    for sc in &cells {
        let epoch = loop {
            match ownership::acquire_cell(&c, &bucket, sc, &node).await? {
                Some(e) => break e,
                None => {
                    info!(cell = %sc, "owned by a live node; waiting for its lease to lapse");
                    tokio::time::sleep(std::time::Duration::from_millis(ttl_ms / 2)).await;
                }
            }
        };
        let db = repl.activate(&c, &litestream, &bucket, sc, epoch, &endpoint)
            .await?.to_string_lossy().into_owned();
        info!(%node, cell = %sc, epoch, "acquired + activated");
        resident.push((sc.clone(), epoch, db));
    }
    // scope -> current epoch. Each wake bumps it (fresh prefix), so it is shared
    // mutable state between the wake task (writer) and the sweep (reader).
    let epochs = std::sync::Arc::new(std::sync::Mutex::new(
        resident.iter().map(|(s, e, _)| (s.clone(), *e))
            .collect::<std::collections::HashMap<String, u64>>()));

    let (manifest, src) = load_deploy(&c, &bucket, &script).await?;
    info!(script = %script, version = %manifest.version, main = %manifest.main_module,
          do_classes = ?manifest.do_classes, "loaded deploy from bucket");

    // The isolate is !Send: run all JS on one dedicated OS thread, fed by a
    // channel. This is the shape a real cell host takes (one thread per cell,
    // or a small pool), so it is worth establishing now.
    let (tx, rx) = mpsc::channel::<Job>();
    // binding name -> DO class name, from wrangler metadata
    let bindings: Vec<(String, String)> = manifest.raw_metadata
        .get("bindings").and_then(|v| v.as_array())
        .map(|a| a.iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("durable_object_namespace"))
            .filter_map(|b| Some((
                b.get("name")?.as_str()?.to_string(),
                b.get("class_name")?.as_str()?.to_string())))
            .collect())
        .unwrap_or_default();
    let do_classes = manifest.do_classes.clone();
    let resident_ = resident.clone();
    let owned: Vec<String> = resident.iter().map(|(s, _, _)| s.clone()).collect();
    let node_ = node.clone();

    thread::spawn(move || {
        js::Engine::init();
        asyncrt::init(); // host async runtime for fetch/timers/proxy on this thread
        for (sc, _, db) in &resident_ {
            if let Err(e) = storage::open(sc, db) {
                warn!(%e, cell = %sc, "storage open failed"); return;
            }
            js::touch(sc); js::mark_resident(sc, true);
        }
        let mut worker = match js::Worker::load(&src, &do_classes, &bindings, &owned, &node_) {
            Ok(w) => w,
            Err(e) => { warn!(%e, "worker failed to load"); return; }
        };
        info!(cells = ?owned, "worker loaded; serving fetch");
        for job in rx {
            match job {
                Job::Fetch { url, method, body, reply } => { let _ = reply.send(worker.fetch(&url, &method, &body)); }
                Job::Alarm { scope, retry, reply } => { let _ = reply.send(worker.fire_alarm(&scope, retry)); }
                Job::DoFetch { scope, url, method, body, reply } => { let _ = reply.send(worker.dispatch_to(&scope, &url, &method, &body)); }
                Job::Hibernate { scope, reply } => { worker.evict(&scope); storage::close(&scope); js::mark_resident(&scope, false); let _ = reply.send(()); }
                Job::Activate { scope, db_path, reply } => { let _ = storage::open(&scope, &db_path); js::touch(&scope); js::mark_resident(&scope, true); let _ = reply.send(()); }
                Job::MarkRemote { scope, reply } => { worker.mark_remote(&scope); let _ = reply.send(()); }
            }
        }
    });

    // cross-node proxy task: the JS thread's __remote_fetch op hands off here.
    // Resolves the owner from the bucket (cached) and HTTP-proxies the fetch.
    let (ptx, mut prx) = tokio::sync::mpsc::unbounded_channel::<js::ProxyReq>();
    js::set_proxy_tx(ptx);
    let pc = c.clone();
    let pbucket = bucket.clone();
    tokio::spawn(async move {
        let http = reqwest::Client::new();
        let mut cache = std::collections::HashMap::new();
        while let Some(req) = prx.recv().await {
            let res = proxy_one(&http, &pc, &pbucket, &mut cache, &req).await;
            let _ = req.reply.send(res);
        }
    });

    // wake task: the JS thread's ensure_resident hands a hibernated scope here.
    // Restore into the (retained) epoch prefix and reply with the db path; the
    // JS thread reopens storage. litestream re-registers the file on its own.
    let (atx, mut arx) = tokio::sync::mpsc::unbounded_channel::<js::ActivateReq>();
    js::set_activate_tx(atx);
    let (ac, arepl, abucket, aep, alts, anode) =
        (c.clone(), repl.clone(), bucket.clone(), endpoint.clone(),
         litestream.clone(), node.clone());
    let aepochs = epochs.clone();
    tokio::spawn(async move {
        while let Some(req) = arx.recv().await {
            // bump to a fresh epoch so litestream registers a brand-new prefix
            let ep = match ownership::bump_epoch(&ac, &abucket, &req.scope, &anode).await {
                Ok(e) => { aepochs.lock().unwrap().insert(req.scope.clone(), e); e }
                Err(e) => { warn!(%e, scope = %req.scope, "wake: epoch bump failed"); let _ = req.reply.send(Err(e.to_string())); continue; }
            };
            let res = arepl.activate(&ac, &alts, &abucket, &req.scope, ep, &aep).await
                .map(|p| p.to_string_lossy().into_owned())
                .map_err(|e| e.to_string());
            if res.is_ok() { info!(scope = %req.scope, epoch = ep, "woke cell"); }
            let _ = req.reply.send(res);
        }
    });

    // eviction sweep: hibernate cells idle past the threshold — drop the isolate
    // instance + storage (via the JS thread), then release replication. Ownership
    // is retained, so a later request wakes the cell via the task above. This is
    // what turns the ~2.5MB/active-db wall into the sheet's hibernated density.
    let idle_evict_s: u64 = std::env::var("CELLS_IDLE_EVICT_S")
        .ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let (sweep_tx, srepl, sepochs) = (tx.clone(), repl.clone(), epochs.clone());
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            tick.tick().await;
            let scopes: Vec<(String, u64)> =
                sepochs.lock().unwrap().iter().map(|(s, e)| (s.clone(), *e)).collect();
            for (scope, epoch) in scopes {
                let idle = js::idle_secs(&scope).unwrap_or(0);
                if idle < idle_evict_s || !js::resident_hint(&scope) { continue; }
                let (reply, rx) = tokio::sync::oneshot::channel();
                if sweep_tx.send(Job::Hibernate { scope: scope.clone(), reply }).is_err() { break; }
                let _ = rx.await;
                if let Err(e) = srepl.hibernate(&scope, epoch).await {
                    warn!(%e, %scope, "hibernate replication release failed");
                }
                info!(%scope, idle_s = idle, "hibernated (idle)");
            }
        }
    });

    // renew/fence loop — evaluate the fence more often than we renew
    // (p0/P0D-PROTOCOL.md: overshoot is bounded by the eval interval)
    // node-lease heartbeat + self-fence. Evaluate the fence more often than we
    // renew (overshoot bounded by the eval interval, p0/P0D-PROTOCOL.md).
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(ttl_ms / 5));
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
        .route("/__do/:scope", any(do_handle))
        .fallback(any(handle))
        .with_state(AppState {
            tx: tx.clone(), c: c.clone(), repl: repl.clone(), epochs: epochs.clone(),
            bucket: bucket.clone(), endpoint: endpoint.clone(),
            litestream: litestream.clone(), node: node.clone(), advertise: advertise.clone(),
        });
    let l = tokio::net::TcpListener::bind(&listen).await?;
    info!("celld serving {script} on {listen} (advertise {advertise})");
    // alarm scheduler: poll the cell's SQLite for a due alarm, dispatch alarm()
    // to the JS thread; on success delete it (unless the handler re-armed), on
    // failure retry with backoff (DO's at-least-once contract). The owner node
    // is the only one running this, so no cross-node double-fire.
    let alarm_tx = tx.clone();
    let adbs: Vec<(String, alarmdb::AlarmDb)> = resident.iter()
        .map(|(sc, _, db)| Ok((sc.clone(), alarmdb::AlarmDb::open(db)?)))
        .collect::<anyhow::Result<_>>()?;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(500));
        loop {
            tick.tick().await;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
            for (_, adb) in &adbs {
                if let Some((scope, retry)) = adb.next_due(now) {
                    let (reply, rx) = tokio::sync::oneshot::channel();
                    if alarm_tx.send(Job::Alarm { scope: scope.clone(), retry, reply }).is_ok() {
                        match rx.await {
                            Ok(Ok(())) => { info!(%scope, "alarm fired"); adb.clear_if_due(&scope, now); }
                            _ => { warn!(%scope, retry, "alarm failed; backing off"); adb.bump(&scope, now); }
                        }
                    }
                }
            }
        }
    });

    // repl must outlive serving (its Drop kills the node litestream)
    let _keep = repl;
    axum::serve(l, app).await?;
    Ok(())
}
