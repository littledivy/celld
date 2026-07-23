//! celld — the cell runtime. This first slice: read a deploy from the bucket
//! (written by the control plane), load the worker into a rusty_v8 isolate, and
//! serve its `fetch` handler over HTTP. One worker, one isolate, one thread.
//!
//! Optionally connects to nothing external beyond the bucket — the bucket IS the
//! deploy channel (wiki/deployments.md: nodes read the CAS pointer on
//! activation). `--control-plane <url>` is accepted for later; unused for now.
mod js;
mod storage;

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

/// A request handed to the JS thread, with a channel to send the reply back.
struct Job {
    url: String,
    method: String,
    reply: tokio::sync::oneshot::Sender<anyhow::Result<(u16, String)>>,
}

#[derive(Clone)]
struct AppState {
    tx: mpsc::Sender<Job>,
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
    let (reply, rx) = tokio::sync::oneshot::channel();
    if st.tx.send(Job { url, method, reply }).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "worker gone").into_response();
    }
    match rx.await {
        Ok(Ok((status, body))) => Response::builder()
            .status(status).body(Body::from(body)).unwrap(),
        Ok(Err(e)) => {
            warn!(%e, "handler error");
            (StatusCode::INTERNAL_SERVER_ERROR, format!("cell error: {e}")).into_response()
        }
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "no reply").into_response(),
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
    let db_path = std::env::var("CELLS_DB").unwrap_or_else(|_| format!("/tmp/{script}.db"));

    thread::spawn(move || {
        js::Engine::init();
        if let Err(e) = storage::open(&db_path) { warn!(%e, "storage open failed"); return; }
        let mut worker = match js::Worker::load(&src, &do_classes, &bindings) {
            Ok(w) => w,
            Err(e) => { warn!(%e, "worker failed to load"); return; }
        };
        info!("worker loaded; serving fetch");
        for job in rx {
            let r = worker.fetch(&job.url, &job.method);
            let _ = job.reply.send(r);
        }
    });

    let app = Router::new().fallback(any(handle)).with_state(AppState { tx });
    let addr = std::env::var("CELLD_ADDR").unwrap_or("0.0.0.0:8080".into());
    let l = tokio::net::TcpListener::bind(&addr).await?;
    info!("celld serving {script} on {addr}");
    axum::serve(l, app).await?;
    Ok(())
}
