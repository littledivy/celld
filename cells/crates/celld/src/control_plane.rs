use anyhow::{anyhow, Context};
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client as S3Client;
use cells_protocol::{DeployPointer, Manifest};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

const DEFAULT_CONTROL_URL: &str = "https://celld.dev";
const DEFAULT_ENVIRONMENT: &str = "prod";

#[derive(Clone, Debug, PartialEq, Eq)]
struct ConnectOptions {
    control_url: String,
    environment: String,
    force: bool,
}

#[derive(Clone, Deserialize, Serialize)]
struct CloudConfig {
    instance_id: String,
    instance_token: Option<String>,
    fleet_id: Option<String>,
    environment_id: Option<String>,
    control_url: String,
    environment: String,
}

#[derive(Serialize)]
struct CreateClaimRequest<'a> {
    instance_id: &'a str,
    instance_name: &'a str,
    environment: &'a str,
    version: &'static str,
    platform: String,
}

#[derive(Deserialize)]
struct CreateClaimResponse {
    device_code: String,
    verification_uri_complete: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Serialize)]
struct PollClaimRequest<'a> {
    device_code: &'a str,
}

#[derive(Deserialize)]
struct PollClaimResponse {
    status: String,
    instance_token: Option<String>,
    fleet_id: Option<String>,
    environment_id: Option<String>,
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct AgentCommandEnvelope {
    command: AgentCommand,
}

#[derive(Deserialize)]
struct AgentCommand {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    deployment: AgentDeployment,
}

#[derive(Deserialize)]
struct AgentDeployment {
    script_name: String,
    version: String,
    manifest: Manifest,
    pointer: DeployPointer,
    modules: Vec<AgentModule>,
}

#[derive(Deserialize)]
struct AgentModule {
    name: String,
    sha256: String,
    download_url: String,
}

#[derive(Serialize)]
struct CompleteCommandRequest<'a> {
    success: bool,
    error: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Run { control_plane: bool },
    Help,
    Connect(ConnectOptions),
    ConnectHelp,
}

pub enum Startup {
    Exit,
    Run { control_plane: bool },
}

pub async fn handle_command() -> anyhow::Result<Startup> {
    match parse_command(
        std::env::args().skip(1),
        control_plane_enabled_from_env(),
        options_from_env()?,
    )? {
        Command::Run { control_plane } => Ok(Startup::Run { control_plane }),
        Command::Help => {
            print_help();
            Ok(Startup::Exit)
        }
        Command::ConnectHelp => {
            print_connect_help();
            Ok(Startup::Exit)
        }
        Command::Connect(options) => {
            connect(options, true).await?;
            Ok(Startup::Exit)
        }
    }
}

fn parse_command(
    arguments: impl IntoIterator<Item = String>,
    control_plane: bool,
    mut options: ConnectOptions,
) -> anyhow::Result<Command> {
    let mut args = arguments.into_iter();
    let Some(command) = args.next() else {
        return Ok(Command::Run { control_plane });
    };
    if command == "--help" || command == "-h" {
        if let Some(argument) = args.next() {
            return Err(anyhow!("unexpected argument after {command}: {argument}"));
        }
        return Ok(Command::Help);
    }
    if command == "--no-control-plane" || command == "--no-control-pane" {
        if let Some(argument) = args.next() {
            return Err(anyhow!("unexpected argument after {command}: {argument}"));
        }
        return Ok(Command::Run {
            control_plane: false,
        });
    }
    if command != "connect" {
        return Err(anyhow!(
            "unknown command or option: {command}; run `celld --help` for usage"
        ));
    }

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--env" => {
                options.environment = args.next().context("--env requires a value")?;
            }
            "--control-url" => {
                options.control_url = args.next().context("--control-url requires a value")?;
            }
            "--force" => options.force = true,
            "--help" | "-h" => {
                if let Some(argument) = args.next() {
                    return Err(anyhow!(
                        "unexpected argument after connect --help: {argument}"
                    ));
                }
                return Ok(Command::ConnectHelp);
            }
            _ => return Err(anyhow!("unknown connect option: {argument}")),
        }
    }
    validate_environment(&options.environment)?;
    Ok(Command::Connect(options))
}

pub async fn connect_on_startup() -> anyhow::Result<()> {
    let options = options_from_env()?;
    validate_environment(&options.environment)?;
    connect(options, true).await
}

fn control_plane_enabled_from_env() -> bool {
    !std::env::var("CELLD_CLOUD").is_ok_and(|value| value.eq_ignore_ascii_case("off"))
}

pub fn start_deploy_agent(s3: S3Client, bucket: String, runtime_ready: Arc<AtomicBool>) -> bool {
    let config = match connected_config() {
        Ok(Some(config)) => config,
        Ok(None) => return false,
        Err(error) => {
            warn!(event = "control_plane_agent_configuration_error", %error);
            return false;
        }
    };
    tokio::spawn(async move {
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
        {
            Ok(client) => client,
            Err(error) => {
                warn!(event = "control_plane_agent_client_error", %error);
                return;
            }
        };
        loop {
            match poll_and_apply(&client, &config, &s3, &bucket).await {
                Ok(Some(deployment_id)) => {
                    if runtime_ready.load(Ordering::SeqCst)
                        && !std::env::var("CELLD_CLOUD_RESTART_ON_DEPLOY")
                            .is_ok_and(|value| value.eq_ignore_ascii_case("off"))
                    {
                        info!(
                            event = "control_plane_restart_for_deploy",
                            %deployment_id,
                            "deployment applied; restarting celld to load it"
                        );
                        std::process::exit(75);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    warn!(event = "control_plane_agent_poll_failed", %error);
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
    true
}

fn connected_config() -> anyhow::Result<Option<CloudConfig>> {
    let path = config_path()?;
    if !path.exists() {
        return Ok(None);
    }
    let contents =
        std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let config: CloudConfig =
        serde_json::from_str(&contents).with_context(|| format!("decode {}", path.display()))?;
    if config.instance_token.is_some() {
        Ok(Some(config))
    } else {
        Ok(None)
    }
}

async fn poll_and_apply(
    client: &reqwest::Client,
    config: &CloudConfig,
    s3: &S3Client,
    bucket: &str,
) -> anyhow::Result<Option<String>> {
    let token = config
        .instance_token
        .as_deref()
        .context("cloud config has no instance token")?;
    let response = client
        .post(format!("{}/api/agent/commands/next", config.control_url))
        .bearer_auth(token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .context("poll deployment command")?;
    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!("deployment poll returned {status}: {body}"));
    }
    let envelope: AgentCommandEnvelope =
        response.json().await.context("decode deployment command")?;
    let command = envelope.command;
    if command.kind != "deploy" {
        return Err(anyhow!(
            "unsupported control-plane command: {}",
            command.kind
        ));
    }

    let result = apply_deployment(client, token, s3, bucket, &command.deployment).await;
    let failure = result.as_ref().err().map(|error| format!("{error:#}"));
    let completion = client
        .post(format!(
            "{}/api/agent/commands/{}/complete",
            config.control_url, command.id
        ))
        .bearer_auth(token)
        .json(&CompleteCommandRequest {
            success: result.is_ok(),
            error: failure.as_deref(),
        })
        .send()
        .await
        .context("report deployment completion")?;
    if !completion.status().is_success() {
        let status = completion.status();
        let body = completion.text().await.unwrap_or_default();
        return Err(anyhow!("deployment completion returned {status}: {body}"));
    }
    result?;
    Ok(Some(command.id))
}

async fn apply_deployment(
    client: &reqwest::Client,
    token: &str,
    s3: &S3Client,
    bucket: &str,
    deployment: &AgentDeployment,
) -> anyhow::Result<()> {
    if deployment.pointer.version != deployment.version
        || deployment.manifest.version != deployment.version
        || deployment.manifest.script_name != deployment.script_name
    {
        return Err(anyhow!("control-plane deployment metadata is inconsistent"));
    }

    for module in &deployment.modules {
        let response = client
            .get(&module.download_url)
            .bearer_auth(token)
            .send()
            .await
            .with_context(|| format!("download module {}", module.name))?;
        if !response.status().is_success() {
            return Err(anyhow!(
                "module {} download returned {}",
                module.name,
                response.status()
            ));
        }
        let bytes = response.bytes().await?;
        let hash = format!("{:x}", Sha256::digest(&bytes));
        if hash != module.sha256 {
            return Err(anyhow!("module {} checksum mismatch", module.name));
        }
        put_bucket_object(
            s3,
            bucket,
            &format!("{}/{}", deployment.pointer.prefix, module.name),
            bytes.to_vec(),
        )
        .await?;
    }
    put_bucket_object(
        s3,
        bucket,
        &format!("{}/manifest.json", deployment.pointer.prefix),
        serde_json::to_vec_pretty(&deployment.manifest)?,
    )
    .await?;
    put_bucket_object(
        s3,
        bucket,
        &format!("deploy/{}/current.json", deployment.script_name),
        serde_json::to_vec_pretty(&deployment.pointer)?,
    )
    .await?;
    info!(
        event = "control_plane_deployment_applied",
        script_name = %deployment.script_name,
        version = %deployment.version,
        modules = deployment.modules.len(),
        bucket,
        "deployment artifacts written to fleet bucket"
    );
    Ok(())
}

async fn put_bucket_object(
    s3: &S3Client,
    bucket: &str,
    key: &str,
    body: Vec<u8>,
) -> anyhow::Result<()> {
    s3.put_object()
        .bucket(bucket)
        .key(key)
        .body(ByteStream::from(body))
        .send()
        .await
        .with_context(|| format!("write s3://{bucket}/{key}"))?;
    Ok(())
}

async fn connect(options: ConnectOptions, wait: bool) -> anyhow::Result<()> {
    let path = config_path()?;
    let mut config = load_or_create_config(&path, &options)?;
    if config.instance_token.is_some() && !options.force {
        info!(
            event = "control_plane_already_connected",
            instance_id = %config.instance_id,
            environment = %config.environment,
            control_url = %config.control_url,
            "celld is already connected to Cells Cloud"
        );
        return Ok(());
    }

    config.control_url = normalized_control_url(&options.control_url)?;
    config.environment = options.environment.clone();
    config.instance_token = None;
    config.fleet_id = None;
    config.environment_id = None;
    save_config(&path, &config)?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(if wait { 15 } else { 3 }))
        .build()?;
    let claim_url = format!("{}/api/instances/claims", config.control_url);
    let instance_name = instance_name();
    let response = client
        .post(claim_url)
        .json(&CreateClaimRequest {
            instance_id: &config.instance_id,
            instance_name: &instance_name,
            environment: &config.environment,
            version: env!("CARGO_PKG_VERSION"),
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        })
        .send()
        .await
        .context("request activation link")?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!("activation endpoint returned {status}: {body}"));
    }
    let claim: CreateClaimResponse = response.json().await.context("decode activation link")?;

    info!(
        event = "control_plane_claim_pending",
        instance_id = %config.instance_id,
        environment = %config.environment,
        verification_url = %claim.verification_uri_complete,
        expires_in_seconds = claim.expires_in,
        "authenticate to connect this celld instance"
    );
    println!(
        "\nConnect this celld instance to Cells Cloud:\n\n  {}\n\nEnvironment: {}\n",
        claim.verification_uri_complete, config.environment
    );

    if wait {
        wait_for_approval(client, path, config, claim).await
    } else {
        tokio::spawn(async move {
            if let Err(error) = wait_for_approval(client, path, config, claim).await {
                warn!(event = "control_plane_claim_failed", %error);
            }
        });
        Ok(())
    }
}

async fn wait_for_approval(
    client: reqwest::Client,
    path: PathBuf,
    mut config: CloudConfig,
    claim: CreateClaimResponse,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(claim.expires_in);
    let poll_url = format!("{}/api/instances/claims/token", config.control_url);
    let mut interval = claim.interval.max(1);
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(interval)).await;
        let response = client
            .post(&poll_url)
            .json(&PollClaimRequest {
                device_code: &claim.device_code,
            })
            .send()
            .await
            .context("poll activation")?;
        if response.status() == reqwest::StatusCode::GONE {
            return Err(anyhow!("activation link expired"));
        }
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(anyhow!("activation poll returned {status}: {body}"));
        }
        let result: PollClaimResponse =
            response.json().await.context("decode activation status")?;
        if result.status == "pending" {
            interval = result.interval.unwrap_or(interval).max(1);
            continue;
        }
        if result.status != "connected" {
            return Err(anyhow!("unexpected activation status: {}", result.status));
        }
        config.instance_token = Some(
            result
                .instance_token
                .context("activation response omitted instance token")?,
        );
        config.fleet_id = Some(
            result
                .fleet_id
                .context("activation response omitted fleet")?,
        );
        config.environment_id = Some(
            result
                .environment_id
                .context("activation response omitted environment")?,
        );
        save_config(&path, &config)?;
        info!(
            event = "control_plane_connected",
            instance_id = %config.instance_id,
            fleet_id = %config.fleet_id.as_deref().unwrap_or_default(),
            environment_id = %config.environment_id.as_deref().unwrap_or_default(),
            environment = %config.environment,
            "celld connected to Cells Cloud"
        );
        println!("Connected to Cells Cloud ({})", config.environment);
        return Ok(());
    }
    Err(anyhow!("activation link expired"))
}

fn options_from_env() -> anyhow::Result<ConnectOptions> {
    Ok(ConnectOptions {
        control_url: std::env::var("CELLD_CONTROL_URL")
            .unwrap_or_else(|_| DEFAULT_CONTROL_URL.to_string()),
        environment: std::env::var("CELLD_ENV").unwrap_or_else(|_| DEFAULT_ENVIRONMENT.to_string()),
        force: false,
    })
}

fn config_path() -> anyhow::Result<PathBuf> {
    let base = if let Some(path) = std::env::var_os("CELLD_CONFIG_DIR") {
        PathBuf::from(path)
    } else if let Some(path) = std::env::var_os("XDG_CONFIG_HOME") {
        PathBuf::from(path).join("celld")
    } else if let Some(path) = std::env::var_os("HOME") {
        PathBuf::from(path).join(".config").join("celld")
    } else {
        std::env::current_dir()?.join(".celld")
    };
    Ok(base.join("cloud.json"))
}

fn load_or_create_config(path: &Path, options: &ConnectOptions) -> anyhow::Result<CloudConfig> {
    if path.exists() {
        let contents =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        return serde_json::from_str(&contents)
            .with_context(|| format!("decode {}", path.display()));
    }
    let config = CloudConfig {
        instance_id: random_instance_id(),
        instance_token: None,
        fleet_id: None,
        environment_id: None,
        control_url: normalized_control_url(&options.control_url)?,
        environment: options.environment.clone(),
    };
    save_config(path, &config)?;
    Ok(config)
}

fn save_config(path: &Path, config: &CloudConfig) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .context("cloud config has no parent directory")?;
    std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(config)?)
        .with_context(|| format!("write {}", temporary.display()))?;
    restrict_permissions(&temporary)?;
    std::fs::rename(&temporary, path).with_context(|| format!("replace {}", path.display()))?;
    Ok(())
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> anyhow::Result<()> {
    Ok(())
}

fn random_instance_id() -> String {
    let mut bytes = [0_u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let suffix = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("inst_{suffix}")
}

fn normalized_control_url(value: &str) -> anyhow::Result<String> {
    let value = value.trim_end_matches('/');
    let url = url::Url::parse(value).context("invalid control plane URL")?;
    if url.scheme() != "https"
        && !(url.scheme() == "http" && matches!(url.host_str(), Some("localhost" | "127.0.0.1")))
    {
        return Err(anyhow!("control plane URL must use HTTPS"));
    }
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return Err(anyhow!(
            "control plane URL must not contain a path, query, or fragment"
        ));
    }
    Ok(value.to_string())
}

fn validate_environment(value: &str) -> anyhow::Result<()> {
    if value.is_empty() || value.len() > 32 {
        return Err(anyhow!("environment must be 1–32 characters"));
    }
    let mut characters = value.chars();
    if !characters
        .next()
        .is_some_and(|character| character.is_ascii_lowercase())
        || !characters.all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
    {
        return Err(anyhow!(
            "environment must start with a lowercase letter and contain only lowercase letters, numbers, and hyphens"
        ));
    }
    Ok(())
}

fn instance_name() -> String {
    std::env::var("CELLD_INSTANCE_NAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "celld".to_string())
}

fn print_help() {
    println!(
        "celld — self-hosted Durable Objects\n\nUSAGE:\n  celld [--no-control-plane]\n  celld connect [OPTIONS]\n\nOPTIONS:\n  --no-control-plane  Start without connecting to Cells Cloud\n\nRun `celld connect --help` for enrollment options."
    );
}

fn print_connect_help() {
    println!(
        "Connect this celld installation to Cells Cloud.\n\nUSAGE:\n  celld connect [--env prod] [--control-url https://celld.dev] [--force]"
    );
}

#[cfg(test)]
mod tests {
    use super::{
        normalized_control_url, parse_command, validate_environment, Command, ConnectOptions,
    };

    fn options() -> ConnectOptions {
        ConnectOptions {
            control_url: "https://celld.dev".into(),
            environment: "prod".into(),
            force: false,
        }
    }

    #[test]
    fn startup_connects_to_control_plane_by_default() {
        assert_eq!(
            parse_command(Vec::new(), true, options()).unwrap(),
            Command::Run {
                control_plane: true
            }
        );
        assert_eq!(
            parse_command(vec!["--no-control-plane".into()], true, options()).unwrap(),
            Command::Run {
                control_plane: false
            }
        );
    }

    #[test]
    fn unknown_startup_options_fail_instead_of_starting_the_runtime() {
        assert!(parse_command(vec!["connectt".into()], true, options()).is_err());
        assert!(parse_command(
            vec!["--no-control-plane".into(), "extra".into()],
            true,
            options()
        )
        .is_err());
    }

    #[test]
    fn environment_names_are_safe_slugs() {
        assert!(validate_environment("prod").is_ok());
        assert!(validate_environment("preview-12").is_ok());
        assert!(validate_environment("Production").is_err());
        assert!(validate_environment("../prod").is_err());
    }

    #[test]
    fn control_url_requires_https_except_local_development() {
        assert_eq!(
            normalized_control_url("https://celld.dev/").unwrap(),
            "https://celld.dev"
        );
        assert!(normalized_control_url("http://localhost:5173").is_ok());
        assert!(normalized_control_url("http://celld.dev").is_err());
        assert!(normalized_control_url("https://celld.dev/path").is_err());
    }
}
