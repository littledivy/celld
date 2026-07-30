//! `celld deploy` — build a Wrangler project and write it to the fleet bucket.
//!
//! Bundling is esbuild's job; this module does config, identity, and the four
//! object writes. Nothing here shells out to wrangler or speaks a
//! Cloudflare-shaped API. Config keys are an allowlist: anything we do not
//! model is refused, never silently dropped.
use crate::protocol::{DeployPointer, Manifest, ModuleRef, Rollout};
use anyhow::{anyhow, bail, Context};
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;
use serde_json::{json, Map, Value};
use sha2::Digest;
use sha2::Sha256;
use flate2::write::GzEncoder;
use flate2::Compression;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Config keys we understand. Anything else is an error: refusing is
/// compat-safe, guessing produces confusing activation failures later.
const SUPPORTED_KEYS: &[&str] = &[
    "$schema",
    "name",
    "main",
    "compatibility_date",
    "compatibility_flags",
    "durable_objects",
    "migrations",
];

pub struct Options {
    pub config: Option<PathBuf>,
    pub bucket: Option<String>,
    pub endpoint: Option<String>,
    pub region: Option<String>,
    pub dry_run: bool,
}

pub fn print_help() {
    println!(
        "celld deploy — build a Worker with esbuild and write it to the fleet bucket\n\n\
USAGE:\n  celld deploy [PROJECT] --bucket s3://NAME [OPTIONS]\n\n\
PROJECT is a directory or a Wrangler config; it defaults to the working\n\
directory, where celld looks for wrangler.jsonc or wrangler.json.\n\n\
OPTIONS:\n  --config PATH          Same as passing PROJECT positionally\n  --bucket s3://NAME     Fleet bucket; defaults to CELLD_BUCKET\n  --endpoint URL         S3-compatible endpoint; defaults to S3_ENDPOINT\n  --region REGION        Storage region; defaults to AWS_REGION\n  --dry-run              Bundle and print the version without writing\n  -h, --help             Show this help\n\n\
Credentials come from the standard AWS credential chain.\n\n\
Requires `esbuild` on PATH. Assets, routes, and vars are not supported here;\n\
deploy those with Wrangler. Nodes load a deployment at startup, so an existing\n\
node keeps serving the old version until it restarts."
    );
}

pub fn options_from_arguments(
    arguments: impl IntoIterator<Item = String>,
) -> anyhow::Result<Option<Options>> {
    let mut options = Options {
        config: None,
        bucket: None,
        endpoint: None,
        region: None,
        dry_run: false,
    };
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--help" | "-h" => return Ok(None),
            "--dry-run" => options.dry_run = true,
            "--config" => {
                options.config =
                    Some(PathBuf::from(arguments.next().context("--config requires a value")?));
            }
            "--bucket" => {
                let value = arguments.next().context("--bucket requires a value")?;
                options.bucket = Some(value.trim_start_matches("s3://").to_string());
            }
            "--endpoint" => {
                options.endpoint = Some(arguments.next().context("--endpoint requires a value")?);
            }
            "--region" => {
                options.region = Some(arguments.next().context("--region requires a value")?);
            }
            other if other.starts_with('-') => {
                bail!("unknown argument for `celld deploy`: {other}")
            }
            other if options.config.is_none() => options.config = Some(PathBuf::from(other)),
            other => bail!("`celld deploy` takes one project path, and already has one: {other}"),
        }
    }
    Ok(Some(options))
}

/// What a config resolves to once the allowlist has been applied.
struct Project {
    script_name: String,
    /// Entry relative to the project root. esbuild stamps this path into the
    /// bundle, so it must not depend on the working directory celld was
    /// invoked from — identical source would otherwise hash two ways.
    entry: String,
    metadata: Value,
    do_classes: Vec<String>,
    sqlite_classes: Vec<String>,
}

/// The built deployment, before anything is written.
pub struct Built {
    pub script_name: String,
    pub version: String,
    pub prefix: String,
    pub manifest: Manifest,
    pub modules: Vec<(String, Vec<u8>)>,
    pub bundled_in: Duration,
}

impl Built {
    pub fn bytes(&self) -> usize {
        self.modules.iter().map(|(_, body)| body.len()).sum()
    }

    /// What the deployment weighs, the bindings it will have, and nothing we
    /// cannot stand behind: no URL, because celld routes nothing, and no
    /// startup time, because deploying does not start an isolate.
    pub fn report(&self) {
        println!(" celld {}", env!("CARGO_PKG_VERSION"));
        println!("{}", "─".repeat(47));
        println!(
            "Total Upload: {} / gzip: {}",
            kib(self.bytes()),
            kib(gzipped(&self.modules)),
        );
        let bindings = self.bindings();
        if bindings.is_empty() {
            println!("Your Worker has no bindings.");
        } else {
            let width = bindings
                .iter()
                .map(|(binding, _)| binding.len())
                .chain(std::iter::once("Binding".len()))
                .max()
                .unwrap_or_default()
                + 6;
            println!("Your Worker has access to the following bindings:");
            println!("{:width$}Resource", "Binding");
            for (binding, resource) in bindings {
                println!("{binding:width$}{resource}");
            }
        }
        println!(
            "Bundled {} ({})",
            self.script_name,
            seconds(self.bundled_in)
        );
    }

    /// `env.NAME (Class)` against the resource it resolves to, the way
    /// Wrangler renders it.
    fn bindings(&self) -> Vec<(String, String)> {
        self.manifest
            .raw_metadata
            .get("bindings")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|binding| {
                let name = binding.get("name").and_then(Value::as_str)?;
                let class = binding.get("class_name").and_then(Value::as_str)?;
                let sqlite = self.manifest.sqlite_classes.iter().any(|c| c == class);
                Some((
                    format!("env.{name} ({class})"),
                    match sqlite {
                        true => "Durable Object (SQLite)".to_string(),
                        false => "Durable Object".to_string(),
                    },
                ))
            })
            .collect()
    }
}

fn kib(bytes: usize) -> String {
    format!("{:.2} KiB", bytes as f64 / 1024.0)
}

fn seconds(elapsed: Duration) -> String {
    format!("{:.2} sec", elapsed.as_secs_f64())
}

fn gzipped(modules: &[(String, Vec<u8>)]) -> usize {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    for (_, body) in modules {
        encoder.write_all(body).ok();
    }
    encoder.finish().map(|out| out.len()).unwrap_or_default()
}

pub fn build(options: &Options) -> anyhow::Result<Built> {
    let config_path = resolve_config(options.config.clone())?;
    let root = config_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let project = read_project(&config_path, &root)?;
    let started = Instant::now();
    let bundle = run_esbuild(&root, &project.entry)?;
    let bundled_in = started.elapsed();

    // esbuild emits one module, so the graph is always a single entry.
    let module_name = "index.js".to_string();
    let modules = vec![(module_name.clone(), bundle)];
    // Identity is over the exact metadata bytes the manifest retains, so the
    // serialization happens once and is reused for both.
    let metadata_json = serde_json::to_vec(&project.metadata)?;
    let version = crate::protocol::deployment_version(&modules, &metadata_json, None);
    let prefix = format!("deploy/{}/{}", project.script_name, version);
    let manifest = Manifest {
        schema_version: 1,
        version: version.clone(),
        script_name: project.script_name.clone(),
        main_module: Some(module_name.clone()),
        do_classes: project.do_classes,
        sqlite_classes: project.sqlite_classes,
        modules: modules
            .iter()
            .map(|(name, bytes)| ModuleRef {
                name: name.clone(),
                bytes: bytes.len(),
                sha256: format!("{:x}", Sha256::digest(bytes))[..16].to_string(),
            })
            .collect(),
        assets: None,
        required_features: Vec::new(),
        raw_metadata: project.metadata,
    };
    Ok(Built {
        script_name: project.script_name,
        version,
        prefix,
        manifest,
        modules,
        bundled_in,
    })
}

pub async fn write(client: &Client, bucket: &str, built: &Built) -> anyhow::Result<()> {
    for (name, bytes) in &built.modules {
        put(client, bucket, &format!("{}/{name}", built.prefix), bytes.clone()).await?;
    }
    put(
        client,
        bucket,
        &format!("{}/manifest.json", built.prefix),
        serde_json::to_vec_pretty(&built.manifest)?,
    )
    .await?;
    let pointer = DeployPointer {
        script_name: Some(built.script_name.clone()),
        version: built.version.clone(),
        prefix: built.prefix.clone(),
        rollout: Rollout { percent: 100 },
    };
    let encoded = serde_json::to_vec_pretty(&pointer)?;
    // The named pointer resolves service-binding components; the fleet-wide
    // one is the sole application selector, so it moves last. A concurrent
    // deploy must produce a loser, not a lost write.
    put_pointer(
        client,
        bucket,
        &format!("deploy/{}/current.json", built.script_name),
        encoded.clone(),
    )
    .await?;
    put_pointer(client, bucket, "deploy/current.json", encoded).await?;
    Ok(())
}

/// Compare-and-swap on a pointer: create it if absent, otherwise replace
/// exactly the value we read.
async fn put_pointer(
    client: &Client,
    bucket: &str,
    key: &str,
    body: Vec<u8>,
) -> anyhow::Result<()> {
    let existing = client.head_object().bucket(bucket).key(key).send().await.ok();
    let request = client.put_object().bucket(bucket).key(key);
    let request = match existing.as_ref().and_then(|head| head.e_tag()) {
        Some(etag) => request.if_match(etag),
        None => request.if_none_match("*"),
    };
    request
        .body(ByteStream::from(body))
        .send()
        .await
        .map_err(|error| {
            anyhow!(
                "write s3://{bucket}/{key}: {error}\n\
                 Another deploy may have landed first; re-run `celld deploy`."
            )
        })?;
    Ok(())
}

async fn put(client: &Client, bucket: &str, key: &str, body: Vec<u8>) -> anyhow::Result<()> {
    client
        .put_object()
        .bucket(bucket)
        .key(key)
        .body(ByteStream::from(body))
        .send()
        .await
        .with_context(|| format!("write s3://{bucket}/{key}"))?;
    Ok(())
}

/// A path may name the config itself or the directory holding it; with no
/// path at all, the working directory.
fn resolve_config(given: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    let directory = match given {
        Some(path) if path.is_dir() => path,
        Some(path) if path.exists() => return Ok(path),
        Some(path) => bail!("no Wrangler config or project directory at {}", path.display()),
        None => PathBuf::from("."),
    };
    for candidate in ["wrangler.jsonc", "wrangler.json"] {
        let path = directory.join(candidate);
        if path.exists() {
            return Ok(path);
        }
    }
    if directory.join("wrangler.toml").exists() {
        bail!("wrangler.toml is not supported; convert it to wrangler.jsonc");
    }
    bail!("no wrangler.jsonc or wrangler.json in {}", directory.display())
}

fn read_project(path: &Path, root: &Path) -> anyhow::Result<Project> {
    let source = std::fs::read_to_string(path)
        .with_context(|| format!("read {}", path.display()))?;
    let config: Value = serde_json::from_str(&strip_jsonc(&source))
        .with_context(|| format!("parse {}", path.display()))?;
    let object = config
        .as_object()
        .ok_or_else(|| anyhow!("{} is not a JSON object", path.display()))?;

    let unsupported = object
        .keys()
        .filter(|key| !SUPPORTED_KEYS.contains(&key.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    if !unsupported.is_empty() {
        bail!(
            "`celld deploy` does not support these config keys: {}.\n\
             Deploy this project with Wrangler instead, or remove them.",
            unsupported.join(", ")
        );
    }

    let script_name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("config has no `name`"))?
        .to_string();
    let main = object
        .get("main")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("config has no `main`"))?
        .trim_start_matches("./");
    if !root.join(main).exists() {
        bail!("entry point {} does not exist", root.join(main).display());
    }

    let sqlite_classes = object
        .get("migrations")
        .and_then(Value::as_array)
        .map(|migrations| {
            migrations
                .iter()
                .filter_map(|migration| {
                    migration.get("new_sqlite_classes").and_then(Value::as_array)
                })
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    // Wrangler-shaped upload metadata, so a manifest written here and one
    // written by the control plane describe a deployment the same way.
    let mut bindings = Vec::new();
    let mut do_classes = Vec::new();
    for binding in object
        .get("durable_objects")
        .and_then(|value| value.get("bindings"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let name = binding
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("durable object binding has no `name`"))?;
        let class_name = binding
            .get("class_name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("durable object binding {name} has no `class_name`"))?;
        do_classes.push(class_name.to_string());
        bindings.push(json!({
            "type": "durable_object_namespace",
            "name": name,
            "class_name": class_name,
        }));
    }
    let mut metadata = Map::new();
    metadata.insert("main_module".into(), json!("index.js"));
    if let Some(date) = object.get("compatibility_date") {
        metadata.insert("compatibility_date".into(), date.clone());
    }
    if let Some(flags) = object.get("compatibility_flags") {
        metadata.insert("compatibility_flags".into(), flags.clone());
    }
    metadata.insert("bindings".into(), Value::Array(bindings));
    if !sqlite_classes.is_empty() {
        metadata.insert(
            "migrations".into(),
            json!({ "new_sqlite_classes": sqlite_classes }),
        );
    }

    Ok(Project {
        script_name,
        entry: main.to_string(),
        metadata: Value::Object(metadata),
        do_classes,
        sqlite_classes,
    })
}

fn run_esbuild(root: &Path, entry: &str) -> anyhow::Result<Vec<u8>> {
    // node: builtins stay external. Wrangler polyfills them with unenv; celld
    // implements the workerd `nodejs_compat` subset itself, so the runtime
    // provides them.
    let binary = std::env::var("CELLD_ESBUILD").unwrap_or_else(|_| "esbuild".to_string());
    let output = Command::new(&binary)
        .current_dir(root)
        .arg(entry)
        .arg("--bundle")
        .arg("--format=esm")
        .arg("--platform=browser")
        .arg("--target=es2024")
        .arg("--conditions=workerd,worker,browser")
        .arg("--external:node:*")
        .output()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                anyhow!(
                    "esbuild not found ({binary}).\n\
                     `celld deploy` bundles with esbuild; install it and retry,\n\
                     or set CELLD_ESBUILD to its path."
                )
            } else {
                anyhow!("run esbuild: {error}")
            }
        })?;
    if !output.status.success() {
        bail!(
            "esbuild failed:\n{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

/// Minimal JSONC support: line and block comments, and trailing commas.
/// String contents are preserved verbatim.
fn strip_jsonc(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = '\0';
                for c in chars.by_ref() {
                    if previous == '*' && c == '/' {
                        break;
                    }
                    previous = c;
                }
            }
            '}' | ']' => {
                // The comma this closes is trailing; drop it, keep the layout.
                let trimmed = out.trim_end().len();
                if out[..trimmed].ends_with(',') {
                    out.remove(trimmed - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}
