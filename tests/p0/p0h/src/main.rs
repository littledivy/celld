//! p0h — a real wrangler deploy receiver.
//!
//! Proves the control-plane deploy path end to end: accept the multipart PUT
//! that `wrangler deploy` sends, parse the metadata (DO classes, bindings,
//! migrations) and the JS modules, and land a versioned bundle + a CAS'd
//! `deploy/current.json` pointer in the bucket — the model in wiki/deployments.md.
//!
//! It implements the 9-endpoint wrangler surface (p0/p0g proved which), but this
//! time the PUT does real work instead of returning a stub.
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;

struct App {
    s3: Client,
    bucket: String,
}

fn envelope(result: Value) -> Json<Value> {
    Json(json!({"success": true, "errors": [], "messages": [], "result": result}))
}

/// The one endpoint that does real work.
async fn upload_script(
    State(app): State<Arc<App>>,
    Path((_acct, name)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let ct = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let boundary = ct.split("boundary=").nth(1).unwrap_or("").to_string();
    if boundary.is_empty() {
        return (StatusCode::BAD_REQUEST, "no multipart boundary").into_response();
    }

    // parse the multipart body by hand (small, no framework needed)
    let parts = split_multipart(&body, &boundary);
    let mut metadata: Option<Value> = None;
    let mut modules: Vec<(String, Vec<u8>)> = Vec::new();
    for (disp, ctype, data) in parts {
        let pname = param(&disp, "name");
        let fname = param(&disp, "filename");
        if pname.as_deref() == Some("metadata") {
            metadata = serde_json::from_slice(&data).ok();
        } else if let Some(fname) = fname {
            let _ = ctype;
            modules.push((fname, data));
        }
    }

    let meta = match metadata {
        Some(m) => m,
        None => return (StatusCode::BAD_REQUEST, "no metadata part").into_response(),
    };

    // extract what celld actually needs to run this deployment
    let main_module = meta
        .get("main_module")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let do_classes: Vec<&str> = meta
        .get("bindings")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter(|b| {
                    b.get("type").and_then(|t| t.as_str()) == Some("durable_object_namespace")
                })
                .filter_map(|b| b.get("class_name").and_then(|c| c.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let sqlite_classes: Vec<String> = meta
        .pointer("/migrations/steps")
        .and_then(|v| v.as_array())
        .map(|steps| {
            steps
                .iter()
                .filter_map(|s| s.get("new_sqlite_classes").and_then(|c| c.as_array()))
                .flatten()
                .filter_map(|c| c.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    // content-addressed version = hash of the whole upload
    let version = {
        let mut h = Sha256::new();
        h.update(&body);
        format!("{:x}", h.finalize())[..16].to_string()
    };

    // ---- land the bundle in the bucket ----
    let prefix = format!("deploy/{}/{}", name, version);
    for (fname, data) in &modules {
        let key = format!("{}/{}", prefix, fname);
        if let Err(e) = put_obj(&app, &key, data.clone()).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("put module: {e}"),
            )
                .into_response();
        }
    }
    // a normalised manifest celld reads on activation
    let manifest = json!({
        "version": version,
        "script_name": name,
        "main_module": main_module,
        "do_classes": do_classes,
        "sqlite_classes": sqlite_classes,
        "modules": modules.iter().map(|(f, d)| json!({"name": f, "bytes": d.len()})).collect::<Vec<_>>(),
        "raw_metadata": meta,
    });
    let mkey = format!("{}/manifest.json", prefix);
    if let Err(e) = put_obj(&app, &mkey, serde_json::to_vec_pretty(&manifest).unwrap()).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("put manifest: {e}"),
        )
            .into_response();
    }
    // CAS the pointer (create-or-overwrite; a real impl fences on the current etag)
    let pkey = "deploy/current.json";
    let pointer = json!({"version": version, "prefix": prefix, "rollout": {"percent": 100}});
    if let Err(e) = put_obj(&app, pkey, serde_json::to_vec_pretty(&pointer).unwrap()).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("put pointer: {e}"),
        )
            .into_response();
    }

    eprintln!(
        "DEPLOYED {} version={} do_classes={:?} sqlite={:?} modules={} -> s3://{}/{}",
        name,
        version,
        do_classes,
        sqlite_classes,
        modules.len(),
        app.bucket,
        prefix
    );

    envelope(json!({
        "id": name, "etag": version, "deployment_id": version,
        "tag": meta.get("migrations").and_then(|m| m.get("new_tag")),
        "startup_time_ms": 1, "available_on_subdomain": false, "handlers": ["fetch"],
    }))
    .into_response()
}

async fn put_obj(app: &App, key: &str, body: Vec<u8>) -> Result<(), String> {
    app.s3
        .put_object()
        .bucket(&app.bucket)
        .key(key)
        .body(ByteStream::from(body))
        .send()
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn split_multipart(body: &[u8], boundary: &str) -> Vec<(String, String, Vec<u8>)> {
    let delim = format!("--{}", boundary);
    let text = String::from_utf8_lossy(body);
    let mut out = Vec::new();
    for chunk in text.split(&delim) {
        let chunk = chunk.trim_start_matches("\r\n");
        if chunk.is_empty() || chunk.starts_with("--") {
            continue;
        }
        let split = chunk.find("\r\n\r\n");
        if let Some(i) = split {
            let head = &chunk[..i];
            let data = &chunk[i + 4..];
            let data = data.strip_suffix("\r\n").unwrap_or(data);
            let mut disp = String::new();
            let mut ctype = String::new();
            for line in head.lines() {
                if line.to_lowercase().starts_with("content-disposition") {
                    disp = line.to_string();
                } else if line.to_lowercase().starts_with("content-type") {
                    ctype = line.to_string();
                }
            }
            out.push((disp, ctype, data.as_bytes().to_vec()));
        }
    }
    out
}

fn param(header: &str, key: &str) -> Option<String> {
    header.split(';').find_map(|p| {
        let p = p.trim();
        p.strip_prefix(&format!("{}=", key))
            .map(|v| v.trim_matches('"').to_string())
    })
}

// ---- the rest of the wrangler surface: reads that let deploy proceed ----
async fn get_service(Path((_a, name)): Path<(String, String)>) -> Json<Value> {
    envelope(json!({
        "id": name, "default_environment": {"environment": "production",
        "script": {"id": name, "tag": "t", "etag": "e", "handlers": ["fetch"],
        "migration_tag": "", "last_deployed_from": "api"}}}))
}
async fn list_scripts() -> Json<Value> {
    envelope(json!([]))
}
async fn empty_array() -> Json<Value> {
    envelope(json!([]))
}
async fn deployments() -> Json<Value> {
    envelope(json!({"deployments": []}))
}
async fn subdomain() -> Json<Value> {
    envelope(json!({"subdomain": "test"}))
}
async fn generic() -> Json<Value> {
    envelope(json!({}))
}
async fn memberships() -> Json<Value> {
    envelope(json!([{"id": "m1", "account": {"id": "acct-test", "name": "test"}}]))
}

#[tokio::main]
async fn main() {
    let endpoint = std::env::var("S3_ENDPOINT").unwrap_or("http://127.0.0.1:9500".into());
    let cfg = aws_config::from_env()
        .endpoint_url(&endpoint)
        .region(aws_config::Region::new("us-east-1"))
        .credentials_provider(aws_credential_types::Credentials::new(
            "minioadmin",
            "minioadmin",
            None,
            None,
            "static",
        ))
        .load()
        .await;
    let s3conf = aws_sdk_s3::config::Builder::from(&cfg)
        .force_path_style(true)
        .build();
    let app = Arc::new(App {
        s3: Client::from_conf(s3conf),
        bucket: "cells".into(),
    });

    let r = Router::new()
        .route("/client/v4/memberships", get(memberships))
        .route("/client/v4/accounts/:a/workers/scripts", get(list_scripts))
        .route(
            "/client/v4/accounts/:a/workers/scripts/:n",
            put(upload_script),
        )
        .route(
            "/client/v4/accounts/:a/workers/services/:n",
            get(get_service),
        )
        .route(
            "/client/v4/accounts/:a/workers/scripts/:n/secrets",
            get(empty_array),
        )
        .route(
            "/client/v4/accounts/:a/workers/scripts/:n/settings",
            get(generic),
        )
        .route(
            "/client/v4/accounts/:a/workers/scripts/:n/deployments",
            get(deployments).post(generic),
        )
        .route("/client/v4/accounts/:a/workers/subdomain", get(subdomain))
        .route(
            "/client/v4/accounts/:a/workers/scripts/:n/subdomain",
            get(subdomain).post(subdomain),
        )
        .fallback(post(generic))
        .with_state(app);

    let l = tokio::net::TcpListener::bind("0.0.0.0:8787").await.unwrap();
    eprintln!("p0h deploy receiver on :8787 -> {}", endpoint);
    axum::serve(l, r).await.unwrap();
}
