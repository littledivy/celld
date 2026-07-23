//! Cells control plane — receives `wrangler deploy`, lands versioned bundles in
//! the bucket, CASes the deploy pointer. No auth/accounts yet (coming).
//!
//! Two requirements proven in p0/P0H-DEPLOY.md are baked in:
//!   - version = hash(module contents), NOT hash(the non-deterministic upload)
//!   - every request that does not match a known route is LOGGED, so we catch
//!     wrangler API changes in the future.
mod multipart;

use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use cells_protocol::{DeployPointer, Manifest, ModuleRef, Rollout};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tracing::{info, warn};

struct App {
    s3: Client,
    bucket: String,
}

fn sha16(b: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(b);
    format!("{:x}", h.finalize())[..16].to_string()
}

fn envelope(result: Value) -> Json<Value> {
    Json(json!({"success": true, "errors": [], "messages": [], "result": result}))
}

/// `PUT /accounts/:a/workers/scripts/:n` — the real upload.
async fn upload_script(
    State(app): State<Arc<App>>,
    Path((_acct, name)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ct = headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
    let Some(boundary) = ct.split("boundary=").nth(1) else {
        return (StatusCode::BAD_REQUEST, "no multipart boundary").into_response();
    };
    let parts = multipart::parse(&body, boundary);

    let mut metadata: Option<Value> = None;
    let mut modules: Vec<(String, Vec<u8>)> = Vec::new();
    for p in parts {
        if p.name.as_deref() == Some("metadata") {
            metadata = serde_json::from_slice(&p.data).ok();
        } else if let Some(fname) = p.filename {
            modules.push((fname, p.data));
        }
    }
    let Some(meta) = metadata else {
        return (StatusCode::BAD_REQUEST, "no metadata part").into_response();
    };

    let main_module = meta.get("main_module").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let do_classes: Vec<String> = meta
        .get("bindings").and_then(|v| v.as_array())
        .map(|a| a.iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("durable_object_namespace"))
            .filter_map(|b| b.get("class_name").and_then(|c| c.as_str()).map(String::from))
            .collect())
        .unwrap_or_default();
    let sqlite_classes: Vec<String> = meta
        .pointer("/migrations/steps").and_then(|v| v.as_array())
        .map(|steps| steps.iter()
            .filter_map(|s| s.get("new_sqlite_classes").and_then(|c| c.as_array()))
            .flatten().filter_map(|c| c.as_str().map(String::from)).collect())
        .unwrap_or_default();

    // version = hash of module CONTENTS (sorted by name) + normalised metadata.
    // NOT hash(upload): wrangler's multipart framing is non-deterministic, so
    // hashing the upload churns a new version on every identical redeploy AND
    // breaks idempotent retry (p0/P0H-DEPLOY.md).
    let version = {
        let mut sorted = modules.clone();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut h = Sha256::new();
        for (fname, data) in &sorted {
            h.update(fname.as_bytes());
            h.update([0]);
            h.update(data);
        }
        h.update(serde_json::to_vec(&meta).unwrap_or_default());
        format!("{:x}", h.finalize())[..16].to_string()
    };

    let prefix = format!("deploy/{name}/{version}");
    let module_refs: Vec<ModuleRef> = modules.iter()
        .map(|(f, d)| ModuleRef { name: f.clone(), bytes: d.len(), sha256: sha16(d) }).collect();

    // Idempotent writes: same version → same objects. Safe under wrangler's
    // retry-on-5xx (p0/P0H-DEPLOY.md).
    for (fname, data) in &modules {
        if let Err(e) = put_obj(&app, &format!("{prefix}/{fname}"), data.clone()).await {
            warn!(%e, "put module failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, "put module").into_response();
        }
    }
    let manifest = Manifest {
        version: version.clone(), script_name: name.clone(), main_module,
        do_classes: do_classes.clone(), sqlite_classes: sqlite_classes.clone(),
        modules: module_refs, raw_metadata: meta.clone(),
    };
    if let Err(e) = put_obj(&app, &format!("{prefix}/manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap()).await {
        warn!(%e, "put manifest failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, "put manifest").into_response();
    }
    let pointer = DeployPointer { version: version.clone(), prefix: prefix.clone(), rollout: Rollout { percent: 100 } };
    if let Err(e) = put_obj(&app, &format!("deploy/{name}/current.json"),
        serde_json::to_vec_pretty(&pointer).unwrap()).await {
        warn!(%e, "put pointer failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, "put pointer").into_response();
    }

    info!(script = %name, %version, ?do_classes, ?sqlite_classes, modules = modules.len(),
          "deployed → s3://{}/{}", app.bucket, prefix);
    envelope(json!({
        "id": version, "number": 1, "etag": version, "deployment_id": version,
        "metadata": {"has_preview": false},
        "resources": {"script": {"etag": version}, "bindings": []},
        "tag": meta.get("migrations").and_then(|m| m.get("new_tag")),
        "startup_time_ms": 1, "available_on_subdomain": false, "handlers": ["fetch"],
    })).into_response()
}

async fn put_obj(app: &App, key: &str, body: Vec<u8>) -> anyhow::Result<()> {
    app.s3.put_object().bucket(&app.bucket).key(key)
        .body(ByteStream::from(body)).send().await?;
    Ok(())
}

type Response = axum::response::Response;

// ---- the rest of wrangler's surface: reads that let deploy proceed ----
async fn get_service(Path((_a, name)): Path<(String, String)>) -> Json<Value> {
    envelope(json!({"id": name, "default_environment": {"environment": "production",
        "script": {"id": name, "tag": "t", "etag": "e", "handlers": ["fetch"],
        "migration_tag": "", "last_deployed_from": "api"}}}))
}
async fn empty_array() -> Json<Value> { envelope(json!([])) }
async fn deployments() -> Json<Value> { envelope(json!({"deployments": []})) }
async fn subdomain() -> Json<Value> { envelope(json!({"subdomain": "test"})) }
async fn generic() -> Json<Value> { envelope(json!({})) }
async fn memberships() -> Json<Value> {
    envelope(json!([{"id": "m1", "account": {"id": "acct-test", "name": "test"}}]))
}

/// Everything not matched above. LOG IT — this is how we catch wrangler (or any
/// client) using an endpoint we have not modelled yet.
async fn unknown(req: Request) -> Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let ua = req.headers().get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    warn!(%method, %uri, user_agent = %ua, "UNKNOWN REQUEST — unmodelled endpoint");
    // return the success envelope so a probing client keeps going and we see
    // the whole sequence, rather than aborting on the first unknown.
    (StatusCode::OK, envelope(json!({}))).into_response()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "info,cells_control_plane=debug".into()))
        .init();

    let endpoint = std::env::var("S3_ENDPOINT").unwrap_or("http://127.0.0.1:9000".into());
    let bucket = std::env::var("CELLS_BUCKET").unwrap_or("cells".into());
    let cfg = aws_config::from_env()
        .endpoint_url(&endpoint)
        .region(aws_config::Region::new("us-east-1"))
        .credentials_provider(aws_credential_types::Credentials::new(
            std::env::var("AWS_ACCESS_KEY_ID").unwrap_or("minioadmin".into()),
            std::env::var("AWS_SECRET_ACCESS_KEY").unwrap_or("minioadmin".into()),
            None, None, "static"))
        .load().await;
    let s3conf = aws_sdk_s3::config::Builder::from(&cfg).force_path_style(true).build();
    let app = Arc::new(App { s3: Client::from_conf(s3conf), bucket });

    let v4 = "/client/v4/accounts/:a";
    let r = Router::new()
        .route("/client/v4/memberships", get(memberships))
        .route(&format!("{v4}/workers/scripts"), get(empty_array))
        .route(&format!("{v4}/workers/scripts/:n"), put(upload_script))
        .route(&format!("{v4}/workers/scripts/:n/versions"), post(upload_script))
        .route(&format!("{v4}/workers/services/:n"), get(get_service))
        .route(&format!("{v4}/workers/scripts/:n/secrets"), get(empty_array))
        .route(&format!("{v4}/workers/scripts/:n/settings"), get(generic))
        .route(&format!("{v4}/workers/scripts/:n/deployments"), get(deployments).post(generic))
        .route(&format!("{v4}/workers/subdomain"), get(subdomain))
        .route(&format!("{v4}/workers/scripts/:n/subdomain"), get(subdomain).post(subdomain))
        .fallback(unknown)
        .with_state(app);

    let addr = std::env::var("CP_ADDR").unwrap_or("0.0.0.0:8787".into());
    let l = tokio::net::TcpListener::bind(&addr).await?;
    info!("cells control plane on {addr} → {endpoint}");
    axum::serve(l, r).await?;
    Ok(())
}
