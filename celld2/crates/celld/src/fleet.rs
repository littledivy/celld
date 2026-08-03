//! Production bucket deployment adapters reused by the clean-sheet host.

use crate::deploy;
use crate::js::WorkerConfigOptions;
use crate::protocol::{DeployPointer, Manifest};
use anyhow::{bail, Context};
use aws_sdk_s3::Client;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

pub async fn s3_client(endpoint: Option<&str>, region: &str) -> Client {
    s3_client_with_credentials(endpoint, region, None).await
}

pub async fn s3_client_with_credentials(
    endpoint: Option<&str>,
    region: &str,
    managed: Option<&crate::control_plane::ManagedStorageConfig>,
) -> Client {
    let timeouts = aws_config::timeout::TimeoutConfig::builder()
        .connect_timeout(Duration::from_secs(3))
        .read_timeout(Duration::from_secs(10))
        .operation_attempt_timeout(Duration::from_secs(15))
        .operation_timeout(Duration::from_secs(30))
        .build();
    let mut loader = aws_config::defaults(aws_config::BehaviorVersion::latest())
        .timeout_config(timeouts)
        .region(aws_config::Region::new(region.to_string()));
    if let Some(endpoint) = endpoint {
        loader = loader.endpoint_url(endpoint);
    }
    if let Some(managed) = managed {
        loader = loader.credentials_provider(aws_credential_types::Credentials::new(
            managed.access_key_id.clone(),
            managed.secret_access_key.clone(),
            managed.session_token.clone(),
            None,
            "managed-installation",
        ));
    }
    let shared = loader.load().await;
    let config = aws_sdk_s3::config::Builder::from(&shared)
        .force_path_style(endpoint.is_some())
        .build();
    Client::from_conf(config)
}

pub async fn validate_bucket(client: &Client, bucket: &str) -> anyhow::Result<()> {
    client
        .head_bucket()
        .bucket(bucket)
        .send()
        .await
        .with_context(|| format!("bucket unavailable or inaccessible: s3://{bucket}"))?;
    Ok(())
}

#[derive(Deserialize)]
struct DiagnosticNode {
    node: String,
    expires_ms: u64,
    addr: String,
    #[serde(default)]
    peer_protocol: u16,
    #[serde(default)]
    load: crate::ownership_store::NodeLoadWire,
}

pub async fn diagnose(client: &Client, bucket: &str) -> anyhow::Result<()> {
    validate_bucket(client, bucket).await?;
    let listed = client
        .list_objects_v2()
        .bucket(bucket)
        .prefix("nodes/")
        .send()
        .await
        .context("enumerate node leases")?;
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(5))
        .build()?;
    let now = crate::ownership_store::now_ms();
    let mut live = 0_usize;
    for object in listed.contents() {
        let Some(key) = object.key() else {
            continue;
        };
        let node: DiagnosticNode = serde_json::from_str(&get_string(client, bucket, key).await?)
            .with_context(|| format!("decode s3://{bucket}/{key}"))?;
        if node.expires_ms <= now {
            continue;
        }
        let response = http
            .get(format!("http://{}/__celld/health", node.addr))
            .send()
            .await
            .with_context(|| format!("probe peer {} at {}", node.node, node.addr))?;
        if !response.status().is_success() {
            bail!(
                "peer {} at {} failed health probe with {}",
                node.node,
                node.addr,
                response.status()
            );
        }
        let load_age_ms = now.saturating_sub(node.load.sampled_ms);
        println!(
            "ok peer {} at {} (celld2 direct probe) protocol={} resident_cells={} \
             websockets={} rss_bytes={} cpu_percent={:.2} fds={}/{} pressured={} \
             shed_cells={} load_age_ms={}",
            node.node,
            node.addr,
            node.peer_protocol,
            node.load.resident_cells,
            node.load.host_websockets,
            node.load.rss_bytes,
            node.load.cpu_percent_x100 as f64 / 100.0,
            node.load.open_fds,
            node.load.fd_limit,
            node.load.pressured,
            node.load.shed_cells,
            load_age_ms,
        );
        live += 1;
    }
    if live == 0 {
        bail!("fleet contains no live node leases");
    }
    Ok(())
}

pub async fn run_deploy(arguments: Vec<String>) -> anyhow::Result<()> {
    let Some(mut options) = deploy::options_from_arguments(arguments)? else {
        deploy::print_help();
        return Ok(());
    };
    let env = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    };
    if options.bucket.is_none() {
        options.bucket =
            env("CELLD_BUCKET").map(|value| value.trim_start_matches("s3://").to_string());
    }
    if options.endpoint.is_none() {
        options.endpoint = env("S3_ENDPOINT");
    }
    if !options.dry_run && options.bucket.is_none() {
        bail!("celld deploy requires --bucket s3://NAME (or CELLD_BUCKET)");
    }
    let built = deploy::build(&options)?;
    built.report();
    if options.dry_run {
        println!(
            "Current Version ID: {} (dry run; nothing written)",
            built.version
        );
        return Ok(());
    }

    let bucket = options.bucket.expect("validated deployment bucket");
    let region = options
        .region
        .or_else(|| env("AWS_REGION"))
        .or_else(|| env("AWS_DEFAULT_REGION"))
        .unwrap_or_else(|| "us-east-1".to_string());
    let client = s3_client(options.endpoint.as_deref(), &region).await;
    validate_bucket(&client, &bucket).await?;
    let started = std::time::Instant::now();
    deploy::write(&client, &bucket, &built).await?;
    println!(
        "Uploaded {} ({:.2} sec)",
        built.script_name,
        started.elapsed().as_secs_f64()
    );
    println!("  s3://{bucket}/{}", built.prefix);
    println!("Current Version ID: {}", built.version);
    println!("Nodes load a deployment at startup; restart them to serve this version.");
    Ok(())
}

async fn get_string(client: &Client, bucket: &str, key: &str) -> anyhow::Result<String> {
    let object = client
        .get_object()
        .bucket(bucket)
        .key(key)
        .send()
        .await
        .with_context(|| format!("read s3://{bucket}/{key}"))?;
    let bytes = object
        .body
        .collect()
        .await
        .with_context(|| format!("read body s3://{bucket}/{key}"))?
        .into_bytes();
    String::from_utf8(bytes.to_vec()).context("deployment module is not UTF-8")
}

pub async fn load_current_worker(
    client: &Client,
    bucket: &str,
    node: String,
) -> anyhow::Result<LoadedDeployment> {
    load_worker_from_pointer(client, bucket, "deploy/current.json", node).await
}

pub async fn load_named_worker(
    client: &Client,
    bucket: &str,
    script: &str,
    node: String,
) -> anyhow::Result<LoadedDeployment> {
    load_worker_from_pointer(
        client,
        bucket,
        &format!("deploy/{script}/current.json"),
        node,
    )
    .await
}

async fn load_worker_from_pointer(
    client: &Client,
    bucket: &str,
    pointer_key: &str,
    node: String,
) -> anyhow::Result<LoadedDeployment> {
    let pointer: DeployPointer =
        serde_json::from_str(&get_string(client, bucket, pointer_key).await?)
            .with_context(|| format!("decode {pointer_key}"))?;
    let manifest: Manifest = serde_json::from_str(
        &get_string(client, bucket, &format!("{}/manifest.json", pointer.prefix)).await?,
    )
    .context("decode deployment manifest")?;
    let src = match manifest.main_module.as_deref() {
        Some(main) => get_string(client, bucket, &format!("{}/{main}", pointer.prefix)).await?,
        None if manifest.assets.is_some() => {
            // Ingress is handled by the immutable asset resolver. Keeping a
            // synthetic Worker makes the runtime construction path uniform
            // and is a fail-closed guard if an asset-only request escapes it.
            "export default { fetch() { return new Response('Not found', { status: 404 }); } };"
                .to_string()
        }
        None => bail!("deployment has neither a main module nor assets"),
    };
    let mut text = Vec::new();
    for module in &manifest.modules {
        if manifest.main_module.as_deref() == Some(module.name.as_str()) {
            continue;
        }
        let source = get_string(
            client,
            bucket,
            &format!("{}/{}", pointer.prefix, module.name),
        )
        .await?;
        text.push((format!("./{}", module.name), source));
    }
    let do_bindings = bindings(&manifest, "durable_object_namespace")
        .filter_map(|binding| {
            Some((
                binding.get("name")?.as_str()?.to_string(),
                binding.get("class_name")?.as_str()?.to_string(),
            ))
        })
        .collect();
    let r2_bindings = bindings(&manifest, "r2_bucket")
        .filter_map(|binding| binding.get("name")?.as_str().map(str::to_string))
        .collect();
    let ai_binding = bindings(&manifest, "ai")
        .find_map(|binding| binding.get("name")?.as_str().map(str::to_string));
    let services = service_bindings(&manifest);
    let vars = worker_vars(&manifest)?;
    let compat = crate::worker_compat(&manifest.raw_metadata);
    let assets = match &manifest.assets {
        Some(reference) => Some(
            crate::assets::AssetResolver::load(
                client,
                bucket,
                &pointer.prefix,
                reference,
                manifest.main_module.is_none(),
            )
            .await?,
        ),
        None => None,
    };
    let asset_binding = assets
        .as_ref()
        .and_then(crate::assets::AssetResolver::binding_name)
        .map(str::to_string);
    let script_name = manifest.script_name.clone();
    Ok(LoadedDeployment {
        options: WorkerConfigOptions {
            src,
            script_name: script_name.clone(),
            do_classes: manifest.do_classes,
            bindings: do_bindings,
            r2_bindings,
            ai_binding,
            vars,
            node,
            text,
            compat,
        },
        script_name,
        asset_binding,
        assets,
        services,
    })
}

pub struct LoadedDeployment {
    pub options: WorkerConfigOptions,
    pub script_name: String,
    pub asset_binding: Option<String>,
    pub assets: Option<crate::assets::AssetResolver>,
    pub services: Vec<(String, String, Option<String>)>,
}

fn bindings<'a>(
    manifest: &'a Manifest,
    kind: &'a str,
) -> impl Iterator<Item = &'a serde_json::Value> {
    manifest
        .raw_metadata
        .get("bindings")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(move |binding| {
            binding.get("type").and_then(serde_json::Value::as_str) == Some(kind)
        })
}

fn service_bindings(manifest: &Manifest) -> Vec<(String, String, Option<String>)> {
    bindings(manifest, "service")
        .filter_map(|binding| {
            Some((
                binding.get("name")?.as_str()?.to_string(),
                binding.get("service")?.as_str()?.to_string(),
                binding
                    .get("entrypoint")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
            ))
        })
        .collect()
}

fn worker_vars(manifest: &Manifest) -> anyhow::Result<Vec<(String, String)>> {
    let mut vars = BTreeMap::new();
    for binding in bindings(manifest, "plain_text") {
        if let (Some(name), Some(value)) = (
            binding.get("name").and_then(serde_json::Value::as_str),
            binding.get("text").and_then(serde_json::Value::as_str),
        ) {
            vars.insert(name.to_string(), value.to_string());
        }
    }
    if let Ok(path) = std::env::var("CELLD_VARS_FILE") {
        let contents = std::fs::read_to_string(&path)
            .with_context(|| format!("read Worker vars file {path}"))?;
        for line in contents.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((name, raw)) = line.split_once('=') else {
                continue;
            };
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let raw = raw.trim();
            let value = raw
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .or_else(|| {
                    raw.strip_prefix('\'')
                        .and_then(|value| value.strip_suffix('\''))
                })
                .unwrap_or(raw);
            vars.insert(name.to_string(), value.to_string());
        }
    }
    for (name, value) in std::env::vars() {
        if let Some(name) = name
            .strip_prefix("CELLD_VAR_")
            .filter(|name| !name.is_empty())
        {
            vars.insert(name.to_string(), value);
        }
    }
    Ok(vars.into_iter().collect())
}
