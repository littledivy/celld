// Copyright 2026 Deno Land Inc. Apache-2.0 license.

//! V8 runtime materialization behind core-authorized lifecycle effects.
//!
//! The manager owns handles and filesystem paths, never lifecycle policy.
//! StartRuntime, Publish, and StopRuntime decide when a cell handle moves from
//! starting to externally dispatchable to closed.

use crate::asyncrt;
use crate::js::{
    self, CellJob, FetchRequest, HttpResponse, Worker, WorkerConfig, WorkerConfigOptions,
};
use crate::ltx_repl::LtxRepl;
use crate::replication::{ActivationOptions, StorageCredentials, SyncWait};
use crate::storage;
use crate::wake::WakeFlusher;
use anyhow::{anyhow, Context};
use futures_util::StreamExt as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::time::{Duration, Instant};

const REMOTE_ABORT_TTL: Duration = Duration::from_secs(600);

/// How often the isolate pool gives back what it no longer needs.
const REAP_INTERVAL: Duration = Duration::from_secs(30);

/// How often a suspended request re-reads its cancellation flag. Matches the
/// blocking run loop's own cap, which exists for the same reason: a client
/// disconnect is raised on another thread and has nothing to wake this one.
const CANCELLATION_TICK: Duration = Duration::from_millis(10);

fn prune_remote_aborts(aborts: &mut HashMap<js::RequestId, Instant>) {
    aborts.retain(|_, created| created.elapsed() < REMOTE_ABORT_TTL);
}

/// The isolate pool's limits, built from the environment here because the
/// decision core never reads it (wiki/designs/isolate-threading.md).
///
/// `max_requests` stays `None` until the pool is wired: nothing yet reports
/// affiliated requests, so a ceiling would be checked against a figure the
/// shell cannot measure.
pub fn pool_limits() -> celld_logic::isolate::PoolLimits {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    celld_logic::isolate::PoolLimits {
        grow_at: env_usize("CELLD_ISOLATE_GROW_AT").unwrap_or(2),
        shrink_under: env_usize("CELLD_ISOLATE_SHRINK_UNDER").unwrap_or(1),
        max_stateless: env_usize("CELLD_MAX_STATELESS_ISOLATES").unwrap_or(cores),
        max_requests: env_usize("CELLD_MAX_REQUESTS"),
        max_cells: env_usize("CELLD_MAX_CELLS_PER_ISOLATE").unwrap_or(32),
        // Not core count: cell isolates hold memory rather than use CPU, and
        // a node serving ten thousand cells needs far more than it has
        // cores. 32 x 512 is 16k cells before the ceiling starts cramming.
        max_cell_isolates: env_usize("CELLD_MAX_CELL_ISOLATES").unwrap_or(512),
    }
}

fn env_usize(name: &str) -> Option<usize> {
    std::env::var(name)
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|v| *v > 0)
}

/// In-flight requests one multiplexed isolate may hold, or `None` for the
/// single-request loop. `CELLD_WORKER_MULTIPLEX=1` takes a default bound;
/// a number sets it explicitly.
///
/// The bound is what keeps in-flight memory finite once the thread count
/// stops being an accidental limit — the reason `celld_logic::isolate`
/// carries an admission predicate at all.
fn multiplex_limit() -> Option<usize> {
    let value = std::env::var("CELLD_WORKER_MULTIPLEX").ok()?;
    match value.trim() {
        "" | "0" | "off" => None,
        "1" | "on" => Some(DEFAULT_MULTIPLEX_IN_FLIGHT),
        other => other.parse().ok().filter(|limit| *limit > 0),
    }
}

const DEFAULT_MULTIPLEX_IN_FLIGHT: usize = 256;

#[derive(Clone)]
struct StatelessRuntime {
    /// The worker threads and their job channel. Still here for RPC, which
    /// has not been moved onto the isolate pool yet; fetch no longer uses it.
    pool: Arc<crate::WorkerPool>,
    node: Arc<str>,
    region: Arc<str>,
    /// The isolates fetch runs on, entered one turn at a time from whichever
    /// tokio worker is driving the request (wiki/designs/isolate-threading.md).
    isolates: Arc<crate::pool::Pool>,
}

/// One isolate serving cells, and the thread that runs its loop.
///
/// Cells get their own isolates rather than joining the stateless pool
/// because the two are *entered* differently: a stateless turn takes an
/// isolate and gives it back, a cell's blocking run loop holds it for the
/// event. Step 7 merges them when the pump goes.
struct CellIsolate {
    tx: mpsc::Sender<CellJob>,
    /// Cells placed here. Not a count of live work — a cell stays until it
    /// is evicted or handed to another node.
    cells: AtomicUsize,
}

impl CellIsolate {
    fn observe(&self) -> celld_logic::isolate::IsolateLoad {
        celld_logic::isolate::IsolateLoad {
            cells: self.cells.load(Ordering::Relaxed),
            ..Default::default()
        }
    }
}

/// The isolates one Worker script's cells run on.
struct CellIsolates {
    config: Arc<WorkerConfig>,
    isolates: Mutex<Vec<Arc<CellIsolate>>>,
    limits: celld_logic::isolate::PoolLimits,
}

impl CellIsolates {
    fn new(config: Arc<WorkerConfig>) -> Self {
        Self {
            config,
            isolates: Mutex::new(Vec::new()),
            limits: pool_limits(),
        }
    }

    /// Choose the isolate that will host a cell, growing the set if the
    /// decision core says to. Consulted once per cell.
    async fn place(&self) -> anyhow::Result<Arc<CellIsolate>> {
        let load = celld_logic::isolate::PoolLoad {
            isolates: self
                .isolates
                .lock()
                .expect("cell isolates poisoned")
                .iter()
                .map(|isolate| isolate.observe())
                .collect(),
            limits: self.limits,
        };
        match celld_logic::isolate::place_cell(&load) {
            celld_logic::isolate::Placement::Existing(id) => {
                let isolate = self.isolates.lock().expect("cell isolates poisoned")[id].clone();
                isolate.cells.fetch_add(1, Ordering::Relaxed);
                Ok(isolate)
            }
            celld_logic::isolate::Placement::Grow => self.grow().await,
        }
    }

    /// Start an isolate and its loop. Awaited, so a script that does not
    /// load fails the cell that asked for it rather than every later one.
    async fn grow(&self) -> anyhow::Result<Arc<CellIsolate>> {
        let (tx, rx) = mpsc::channel::<CellJob>();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let config = self.config.clone();
        let name = config.script_name.clone();
        std::thread::Builder::new()
            .name(format!("celld-cells-{name}"))
            .spawn(move || run_cell_isolate(config, rx, ready_tx))
            .with_context(|| format!("spawn cell isolate for {name}"))?;
        ready_rx
            .await
            .context("cell isolate exited during startup")??;
        let isolate = Arc::new(CellIsolate {
            tx,
            cells: AtomicUsize::new(1),
        });
        let mut isolates = self.isolates.lock().expect("cell isolates poisoned");
        isolates.push(isolate.clone());
        tracing::info!(script = %name, total = isolates.len(), "cell isolate started");
        Ok(isolate)
    }
}

struct CellHandle {
    epoch: u64,
    startup_us: u64,
    tx: mpsc::Sender<CellJob>,
    /// The isolate hosting this cell, so stopping it gives the placement
    /// back. Shared with every other cell placed there.
    isolate: Arc<CellIsolate>,
    next_alarm_ms: Arc<AtomicI64>,
}

pub type AlarmObserver = Arc<dyn Fn(String, Option<i64>) + Send + Sync>;

#[derive(Default)]
struct CellRegistry {
    starting: HashMap<String, CellHandle>,
    published: HashMap<String, CellHandle>,
}

#[derive(Clone)]
pub struct RuntimeManager {
    stateless: StatelessRuntime,
    services: Arc<HashMap<String, StatelessRuntime>>,
    cell_configs: Arc<HashMap<String, Arc<WorkerConfig>>>,
    /// Cell isolates per Worker script. Cells of one script share them, so
    /// cells of one class share module scope exactly when they are
    /// colocated — which is what Durable Objects do.
    cell_isolates: Arc<HashMap<String, Arc<CellIsolates>>>,
    cells: Arc<Mutex<CellRegistry>>,
    /// A peer abort can arrive before the forwarded fetch. The tombstone and
    /// cell enqueue share this lock so neither ordering can lose cancellation.
    remote_aborts: Arc<Mutex<HashMap<js::RequestId, Instant>>>,
    data_dir: Arc<PathBuf>,
    default_do_class: Option<Arc<str>>,
    replication: Option<Replication>,
    wake: Option<Arc<WakeFlusher>>,
    alarm_observer: AlarmObserver,
    node: Arc<str>,
    region: Arc<str>,
}

pub struct CohostedWorker {
    pub options: WorkerConfigOptions,
    pub services: Vec<(String, String, Option<String>)>,
    pub asset_binding: Option<String>,
    pub workers: usize,
}

pub struct RuntimeOptions {
    pub worker: WorkerConfigOptions,
    pub services: Vec<(String, String, Option<String>)>,
    pub asset_binding: Option<String>,
    pub loader_binding: Option<String>,
    pub cohosted: Vec<CohostedWorker>,
    pub workers: usize,
    pub data_dir: PathBuf,
    pub replication: Option<Replication>,
    pub wake: Option<Arc<WakeFlusher>>,
    pub alarm_observer: AlarmObserver,
    pub node: String,
    pub region: String,
}

/// Owned HTTP request crossing from the async shell into a V8 executor.
pub struct RuntimeFetch {
    pub url: String,
    pub method: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
    pub request_id: Option<js::RequestId>,
}

/// The node's replication engine: the in-process `celld-ltx` replicator,
/// hidden behind this wrapper so nothing else touches the backend directly.
#[derive(Clone)]
pub struct Replication {
    ltx: Arc<LtxRepl>,
}

impl Replication {
    pub fn start(
        bucket: crate::bucket::Bucket,
        watch: &Path,
        endpoint: Option<String>,
        region: String,
        credentials: Option<StorageCredentials>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            ltx: Arc::new(LtxRepl::start(
                watch,
                bucket.name,
                endpoint,
                region,
                credentials,
            )?),
        })
    }

    async fn restore(
        &self,
        cell: &str,
        spec: &celld_logic::RestoreSpec,
    ) -> anyhow::Result<(PathBuf, bool)> {
        let options = ActivationOptions {
            cell,
            epoch: spec.epoch,
            fresh: spec.fresh,
            took_over: spec.took_over,
        };
        let activated = self.ltx.activate(options).await?;
        Ok((activated.path, activated.restored))
    }

    /// Drive/observe this cell's durability, the primitive shared by the two
    /// durability gates and the refusal check.
    async fn sync_wait(&self, cell: &str, epoch: u64) -> SyncWait {
        self.ltx
            .sync_wait(cell, epoch, Duration::from_secs(10))
            .await
    }

    /// True when the replicator actively refused to prove durability (as opposed
    /// to a cell it does not track). Drives the consumed-alarm reconciliation.
    pub async fn sync_refused(&self, cell: &str, epoch: u64) -> bool {
        matches!(self.sync_wait(cell, epoch).await, SyncWait::Failed)
    }

    pub fn process_status(&self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.ltx.process_status()
    }

    /// Enforce the byte ceiling on preserved eviction snapshots.
    ///
    /// The directory walk is synchronous, so callers must run this on a
    /// blocking executor rather than the runtime's serving thread.
    pub fn prune_local_cache(&self, max_bytes: u64) -> (usize, usize, u64) {
        self.ltx.prune_local_cache(max_bytes)
    }

    /// Copy the exact published epoch into a private read-only snapshot.
    pub fn snapshot_active(
        &self,
        cell: &str,
        epoch: u64,
    ) -> anyhow::Result<Option<crate::replication::RestoredSnapshot>> {
        self.ltx.snapshot_active(cell, epoch)
    }

    /// Restore the newest completed replica without claiming or activating it.
    pub async fn restore_snapshot(
        &self,
        cell: &str,
    ) -> anyhow::Result<Option<crate::replication::RestoredSnapshot>> {
        self.ltx.restore_snapshot(cell).await
    }

    async fn ensure_durable(&self, cell: &str, epoch: u64) -> anyhow::Result<()> {
        match self.sync_wait(cell, epoch).await {
            SyncWait::Durable => {}
            SyncWait::Unsupported | SyncWait::Failed => {
                return Err(anyhow!(
                    "replica durability could not be proved for {cell} epoch {epoch}"
                ))
            }
        }
        // Then ask the bucket, because these are not the same question.
        // `sync_wait` asks the replicator about a path it must have registered;
        // registration is not guaranteed to cover every published cell.
        // Hibernation deletes the only local copy, so the last thing checked
        // before it goes has to be the artifact itself rather than a report.
        let replicated = self.ltx.epoch_replicated(cell, epoch).await;
        if !replicated {
            return Err(anyhow!(
                "no replica objects for {cell} epoch {epoch}; refusing to \
                 evict state the bucket cannot restore"
            ));
        }
        Ok(())
    }

    /// The output-gate durability wait: return the committed-write position the
    /// replica has proved durable, at least covering `position`. The replicator
    /// batches concurrent writes to one cell behind a background sync and
    /// reports the real durable position.
    async fn await_durable(&self, cell: &str, epoch: u64, position: u64) -> anyhow::Result<u64> {
        self.ltx.await_durable(cell, epoch, position).await
    }

    async fn evict(&self, cell: &str, epoch: u64, preserve_local: bool) {
        self.ltx.evict(cell, epoch, preserve_local).await
    }
}

impl RuntimeManager {
    pub fn node(&self) -> &str {
        &self.node
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    /// A deployment with no Durable Object classes can never land a Worker fetch
    /// on a cell, so the core's round-robin routing always returns `None`. Lets
    /// the request path skip the core round-trip entirely for stateless workers.
    pub fn has_cell_classes(&self) -> bool {
        !self.cell_configs.is_empty()
    }

    pub fn start(options: RuntimeOptions) -> anyhow::Result<Self> {
        let RuntimeOptions {
            worker,
            services,
            asset_binding,
            loader_binding,
            cohosted,
            workers,
            data_dir,
            replication,
            wake,
            alarm_observer,
            node,
            region,
        } = options;
        if workers == 0 {
            return Err(anyhow!("stateless runtime requires at least one worker"));
        }
        static V8_INIT: Once = Once::new();
        V8_INIT.call_once(js::Engine::init);

        let node: Arc<str> = Arc::from(node);
        let region: Arc<str> = Arc::from(region);
        let primary_script = worker.script_name.clone();
        let primary_classes = worker.do_classes.clone();
        let default_do_class =
            (worker.do_classes.len() == 1).then(|| Arc::from(worker.do_classes[0].as_str()));
        let config = Arc::new(
            WorkerConfig::new(worker)
                .with_services(services)
                .with_asset_binding(asset_binding)
                .with_loader(loader_binding),
        );
        let stateless =
            StatelessRuntime::start(config.clone(), workers, node.clone(), region.clone())?;
        let mut service_pools = HashMap::from([(primary_script, stateless.clone())]);
        let mut cell_configs = HashMap::new();
        for class in primary_classes {
            if cell_configs.insert(class.clone(), config.clone()).is_some() {
                return Err(anyhow!("duplicate Durable Object class {class}"));
            }
        }
        for target in cohosted {
            let script = target.options.script_name.clone();
            let target_classes = target.options.do_classes.clone();
            let config = Arc::new(
                WorkerConfig::new(target.options)
                    .with_services(target.services)
                    .with_asset_binding(target.asset_binding),
            );
            let pool = StatelessRuntime::start(
                config.clone(),
                target.workers,
                node.clone(),
                region.clone(),
            )?;
            if service_pools.insert(script.clone(), pool).is_some() {
                return Err(anyhow!("duplicate co-hosted Worker script {script}"));
            }
            for class in target_classes {
                if cell_configs.insert(class.clone(), config.clone()).is_some() {
                    return Err(anyhow!(
                        "Durable Object class {class} is exported by more than one co-hosted script"
                    ));
                }
            }
        }
        Ok(Self {
            stateless,
            services: Arc::new(service_pools),
            cell_isolates: Arc::new(
                cell_configs
                    .values()
                    .map(|config| {
                        (
                            config.script_name.clone(),
                            Arc::new(CellIsolates::new(config.clone())),
                        )
                    })
                    .collect(),
            ),
            cell_configs: Arc::new(cell_configs),
            cells: Arc::new(Mutex::new(CellRegistry::default())),
            remote_aborts: Arc::new(Mutex::new(HashMap::new())),
            data_dir: Arc::new(data_dir),
            default_do_class,
            replication,
            wake,
            alarm_observer,
            node,
            region,
        })
    }

    pub fn cell_scope(&self, id: &str) -> anyhow::Result<String> {
        if id.contains(':') {
            return Ok(id.to_string());
        }
        let class = self.default_do_class.as_deref().ok_or_else(|| {
            anyhow!("a bare cell id requires exactly one configured Durable Object class")
        })?;
        Ok(format!("{class}:{id}"))
    }

    pub async fn fetch_worker(
        &self,
        url: String,
        method: String,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
    ) -> anyhow::Result<HttpResponse> {
        self.stateless.fetch(url, method, body, headers, None).await
    }

    /// Dispatch a cancellable top-level Worker request to the stateless pool.
    pub async fn fetch_worker_pool(
        &self,
        url: String,
        method: String,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
        request_id: js::RequestId,
    ) -> anyhow::Result<HttpResponse> {
        self.stateless
            .fetch(url, method, body, headers, Some(request_id))
            .await
    }

    /// Dispatch a top-level Worker request on the exact resident runtime the
    /// decision core reserved. The activity token pins that lifecycle choice
    /// until the queued event has completely left the isolate loop.
    pub async fn fetch_worker_on_cell(
        &self,
        cell: String,
        epoch: u64,
        request: RuntimeFetch,
        inline_activity: crate::CellActivityGuard,
    ) -> anyhow::Result<HttpResponse> {
        let RuntimeFetch {
            url,
            method,
            body,
            headers,
            request_id,
        } = request;
        let request_id = request_id.context("resident Worker fetch requires a request id")?;
        let tx = self
            .cells
            .lock()
            .expect("cell registry poisoned")
            .published
            .get(&cell)
            .filter(|handle| handle.epoch == epoch)
            .map(|handle| handle.tx.clone())
            .ok_or_else(|| anyhow!("cell runtime is not published at epoch {epoch}: {cell}"))?;
        let (reply, receive) = tokio::sync::oneshot::channel();
        tx.send(CellJob::WorkerFetch {
            request_id,
            url,
            method,
            body,
            headers,
            inline_activity,
            fallback_workers: self.stateless.pool.clone(),
            reply,
        })
        .map_err(|_| anyhow!("cell isolate stopped"))?;
        receive
            .await
            .context("cell isolate dropped Worker response")?
    }

    pub async fn fetch_service(
        &self,
        script: &str,
        url: String,
        method: String,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> anyhow::Result<HttpResponse> {
        let pool = self
            .services
            .get(script)
            .cloned()
            .ok_or_else(|| anyhow!("no service Worker for script {script}"))?;
        let request_id = js::next_request_id();
        let response = pool.fetch(url, method, body, headers, Some(request_id));
        match cancel {
            Some(mut cancel) => tokio::select! {
                response = response => response,
                _ = &mut cancel => {
                    js::abort_request(request_id);
                    Err(anyhow!("service-binding caller disconnected"))
                }
            },
            None => response.await,
        }
    }

    pub async fn rpc_service(
        &self,
        script: &str,
        entrypoint: String,
        method: String,
        args: Vec<u8>,
    ) -> anyhow::Result<Vec<u8>> {
        self.services
            .get(script)
            .cloned()
            .ok_or_else(|| anyhow!("no service Worker for script {script}"))?
            .rpc(entrypoint, method, args)
            .await
    }

    pub async fn restore_cell(
        &self,
        cell: &str,
        spec: &celld_logic::RestoreSpec,
    ) -> anyhow::Result<celld_logic::RestoreOutcome> {
        let path = self.db_path(cell, spec.epoch);
        if let Some(replication) = &self.replication {
            let (restored_path, restored) = replication.restore(cell, spec).await?;
            if restored_path != path {
                return Err(anyhow!(
                    "replication restored {} instead of {}",
                    restored_path.display(),
                    path.display()
                ));
            }
            return Ok(celld_logic::RestoreOutcome {
                restored,
                alarm: self.restored_alarm(cell, &path),
            });
        }
        let parent = path.parent().context("cell database has no parent")?;
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("create cell data directory {}", parent.display()))?;
        Ok(celld_logic::RestoreOutcome {
            restored: false,
            alarm: self.restored_alarm(cell, &path),
        })
    }

    /// The alarm the restored database already had armed, read directly by
    /// path. Read-only, and the connection is dropped here -- the isolate
    /// opens the same file moments later through `spawn_cell`.
    fn restored_alarm(
        &self,
        cell: &str,
        path: &std::path::Path,
    ) -> Option<celld_logic::RestoredAlarm> {
        let (at_ms, ..) = crate::storage::persisted_alarm(&path.to_string_lossy(), cell)?;
        // The entry this alarm already has in the bucket was written by
        // whoever armed it, which is not this process once the cell has
        // inactive. Claim it now, while the alarm is in hand.
        crate::js::adopt_wake_entry(cell, at_ms);
        (at_ms >= 0).then(|| celld_logic::RestoredAlarm {
            at_ms,
            covered: self.alarm_covered(cell, Some(at_ms)),
        })
    }

    pub fn replication(&self) -> Option<Replication> {
        self.replication.clone()
    }

    pub fn replication_status(&self) -> std::io::Result<Option<std::process::ExitStatus>> {
        match &self.replication {
            Some(replication) => replication.process_status(),
            None => Ok(None),
        }
    }

    /// Did the replicator refuse to prove this commit durable? Distinct from
    /// `ensure_durable`: an absent control socket is not a refusal here, it is
    /// the historical ungated behaviour.
    pub async fn sync_refused(&self, cell: &str, epoch: u64) -> bool {
        match &self.replication {
            Some(replication) => replication.sync_refused(cell, epoch).await,
            None => false,
        }
    }

    pub async fn ensure_durable(&self, cell: &str, epoch: u64) -> anyhow::Result<()> {
        match &self.replication {
            Some(replication) => replication.ensure_durable(cell, epoch).await,
            None => Ok(()),
        }
    }

    /// The output-gate durability wait (see `Replication::await_durable`).
    /// Returns the proved durable position; with no replicator every position is
    /// trivially durable.
    pub async fn await_durable(
        &self,
        cell: &str,
        epoch: u64,
        position: u64,
    ) -> anyhow::Result<u64> {
        match &self.replication {
            Some(replication) => replication.await_durable(cell, epoch, position).await,
            None => Ok(position),
        }
    }

    /// Materialize an isolate and retain it as non-routable until publication.
    pub async fn start_cell(&self, cell: String, epoch: u64, fresh: bool) -> anyhow::Result<()> {
        let db_path = self.db_path(&cell, epoch);
        let class = cell
            .split_once(':')
            .map(|(class, _)| class)
            .ok_or_else(|| anyhow!("cell scope has no class: {cell}"))?;
        let config = self
            .cell_configs
            .get(class)
            .cloned()
            .ok_or_else(|| anyhow!("no Worker exports Durable Object class {class}"))?;
        let next_alarm_ms = Arc::new(AtomicI64::new(-1));
        let startup_timing = CellIsolateStartupTiming {
            started: Instant::now(),
            scope: cell.clone(),
            node: self.node.clone(),
            region: self.region.clone(),
            epoch,
            fresh,
        };

        let isolates = self
            .cell_isolates
            .get(&config.script_name)
            .cloned()
            .ok_or_else(|| anyhow!("no cell isolates for script {}", config.script_name))?;
        let isolate = match isolates.place().await {
            Ok(isolate) => isolate,
            Err(error) => {
                startup_timing.emit("error", "worker_load");
                return Err(error);
            }
        };

        // Everything the cell needs, run on the isolate's thread: its SQLite
        // (whose connection is thread-local), its persisted id name, its
        // alarm watch, and the `__cell.owned` entry that lets the harness
        // dispatch to it without a host round trip.
        let (adopted_tx, adopted_rx) = tokio::sync::oneshot::channel();
        let adopt = CellJob::Adopt {
            scope: cell.clone(),
            db_path: Some(path_text(&db_path).to_string()),
            alarm_watcher: Some(next_alarm_ms.clone()),
            owned: true,
            reply: adopted_tx,
        };
        let thread_tx = isolate.tx.clone();
        let adopted = match thread_tx.send(adopt) {
            Ok(()) => adopted_rx
                .await
                .unwrap_or(Err(anyhow!("cell isolate stopped"))),
            Err(_) => Err(anyhow!("cell isolate stopped")),
        };
        let alarm = match adopted {
            Ok(alarm) => alarm,
            Err(error) => {
                startup_timing.emit("error", "storage_open");
                isolate.cells.fetch_sub(1, Ordering::Relaxed);
                return Err(error);
            }
        };
        (self.alarm_observer)(cell.clone(), alarm);
        let startup_us = startup_timing.emit("ready", "");

        {
            let mut cells = self.cells.lock().expect("cell registry poisoned");
            if cells.starting.contains_key(&cell) || cells.published.contains_key(&cell) {
                return Err(anyhow!("cell runtime already exists: {cell}"));
            }
            cells.starting.insert(
                cell.clone(),
                CellHandle {
                    epoch,
                    startup_us,
                    tx: thread_tx,
                    isolate,
                    next_alarm_ms,
                },
            );
            Ok(())
        }
    }

    /// Make the exact started generation visible to request dispatch.
    pub fn publish_cell(&self, cell: &str, epoch: u64) -> anyhow::Result<()> {
        let mut cells = self.cells.lock().expect("cell registry poisoned");
        if !cells
            .starting
            .get(cell)
            .is_some_and(|handle| handle.epoch == epoch)
        {
            return Err(anyhow!("no started cell runtime for {cell} epoch {epoch}"));
        }
        let handle = cells
            .starting
            .remove(cell)
            .expect("checked started runtime");
        let startup_us = handle.startup_us;
        if let Some(replaced) = cells.published.insert(cell.to_string(), handle) {
            let _ = replaced.tx.send(CellJob::Shutdown);
            return Err(anyhow!("replaced published cell runtime for {cell}"));
        }
        drop(cells);
        tracing::info!(
            event = "cell_runtime_publication",
            outcome = "published",
            scope = %cell,
            node = %self.node,
            region = %self.region,
            runtime_version = env!("CARGO_PKG_VERSION"),
            epoch,
            isolate_startup_us = startup_us,
            "cell runtime published"
        );
        Ok(())
    }

    pub async fn stop_cell(&self, cell: &str, epoch: u64, evict: bool, preserve_local: bool) {
        let mut stopped = Vec::new();
        {
            let mut cells = self.cells.lock().expect("cell registry poisoned");
            if cells
                .starting
                .get(cell)
                .is_some_and(|handle| handle.epoch == epoch)
            {
                if let Some(handle) = cells.starting.remove(cell) {
                    stopped.push(handle);
                }
            }
            if cells
                .published
                .get(cell)
                .is_some_and(|handle| handle.epoch == epoch)
            {
                if let Some(handle) = cells.published.remove(cell) {
                    stopped.push(handle);
                }
            }
        }
        let stopped_runtime = !stopped.is_empty();
        for handle in stopped {
            // Give the cell back rather than shutting the isolate down: it
            // serves other cells. The reply is the barrier a per-cell
            // thread's exit used to be — `Adopt` is deferred out of
            // reentrant dispatch, so it runs only between events, and by the
            // time it answers no handler for this cell can run again. Only
            // then is closing its SQLite safe.
            let (released_tx, released_rx) = tokio::sync::oneshot::channel();
            let sent = handle.tx.send(CellJob::Adopt {
                scope: cell.to_string(),
                db_path: None,
                alarm_watcher: None,
                owned: false,
                reply: released_tx,
            });
            if sent.is_ok() {
                let _ = released_rx.await;
            }
            handle.isolate.cells.fetch_sub(1, Ordering::Relaxed);
        }
        if stopped_runtime && evict {
            if let Some(replication) = &self.replication {
                replication.evict(cell, epoch, preserve_local).await;
            }
        }
    }

    pub async fn fetch_cell(
        &self,
        cell: String,
        name: Option<String>,
        request: RuntimeFetch,
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> anyhow::Result<HttpResponse> {
        let RuntimeFetch {
            url,
            method,
            body,
            headers,
            request_id,
        } = request;
        let tx = self
            .cells
            .lock()
            .expect("cell registry poisoned")
            .published
            .get(&cell)
            .map(|handle| handle.tx.clone())
            .ok_or_else(|| anyhow!("cell runtime is not published: {cell}"))?;
        let (reply, mut receive) = tokio::sync::oneshot::channel();
        let scope = cell.clone();
        let send = || {
            tx.send(CellJob::Fetch {
                request_id,
                scope: cell,
                name,
                url,
                method,
                body,
                headers,
                reply,
            })
            .map_err(|_| anyhow!("cell isolate stopped"))
        };
        if let Some(request_id) = request_id {
            let mut aborts = self.remote_aborts.lock().expect("abort registry poisoned");
            prune_remote_aborts(&mut aborts);
            if aborts.remove(&request_id).is_some() {
                return Err(anyhow!("the client disconnected before dispatch"));
            }
            send()?;
        } else {
            send()?;
        }
        let result = match (request_id, cancel) {
            (Some(request_id), Some(mut cancel)) => tokio::select! {
                result = &mut receive => result,
                cancelled = &mut cancel => {
                    if cancelled.is_ok() {
                        let _ = tx.send(CellJob::AbortFetch { request_id });
                    }
                    receive.await
                }
            },
            _ => receive.await,
        }
        .context("cell isolate dropped response")?;
        if let Some(request_id) = request_id {
            self.remote_aborts
                .lock()
                .expect("abort registry poisoned")
                .remove(&request_id);
        }
        js::drain_arm_gates(&scope)
            .await
            .map_err(|error| anyhow!(error))?;
        result
    }

    /// Tell a cell to abandon a fetch, by name.
    ///
    /// `fetch_cell`'s own cancellation needs someone still awaiting it, which
    /// is exactly what a dropped connection does not leave behind: the future
    /// carrying the `select!` dies in the same instant as the signal. A caller
    /// that learns about the hang-up in a destructor has to say so directly.
    pub fn abort_fetch(&self, cell: &str, request_id: js::RequestId) {
        let mut aborts = self.remote_aborts.lock().expect("abort registry poisoned");
        prune_remote_aborts(&mut aborts);
        aborts.insert(request_id, Instant::now());
        let tx = self
            .cells
            .lock()
            .expect("cell registry poisoned")
            .published
            .get(cell)
            .map(|handle| handle.tx.clone());
        if let Some(tx) = tx {
            let _ = tx.send(CellJob::AbortFetch { request_id });
        }
    }

    pub fn published_epoch(&self, cell: &str) -> Option<u64> {
        self.cells
            .lock()
            .expect("cell registry poisoned")
            .published
            .get(cell)
            .map(|handle| handle.epoch)
    }

    pub fn alarm(&self, cell: &str) -> Option<i64> {
        let cells = self.cells.lock().expect("cell registry poisoned");
        let at_ms = cells
            .published
            .get(cell)
            .or_else(|| cells.starting.get(cell))?
            .next_alarm_ms
            .load(Ordering::Acquire);
        (at_ms >= 0).then_some(at_ms)
    }

    pub fn alarm_covered(&self, cell: &str, at_ms: Option<i64>) -> bool {
        match (at_ms, &self.wake) {
            (None, _) => true,
            (Some(at_ms), Some(wake)) if self.replication.is_some() => wake.covered(cell, at_ms),
            (Some(_), None) => false,
            (Some(_), Some(_)) => false,
        }
    }

    pub async fn fire_alarm(
        &self,
        cell: String,
        scheduled_ms: i64,
    ) -> anyhow::Result<(Option<i64>, bool)> {
        let tx = self
            .cells
            .lock()
            .expect("cell registry poisoned")
            .published
            .get(&cell)
            .map(|handle| handle.tx.clone())
            .ok_or_else(|| anyhow!("cell runtime is not published: {cell}"))?;
        let (reply, receive) = tokio::sync::oneshot::channel();
        tx.send(CellJob::Alarm {
            scope: cell.clone(),
            scheduled_ms,
            reply,
        })
        .map_err(|_| anyhow!("cell isolate stopped"))?;
        let at_ms = receive
            .await
            .context("cell isolate dropped alarm result")??;
        js::drain_arm_gates(&cell)
            .await
            .map_err(|error| anyhow!(error))?;
        Ok((at_ms, self.alarm_covered(&cell, at_ms)))
    }

    pub async fn ws_open(&self, cell: String, ws_id: u64, protocol: String) -> anyhow::Result<()> {
        let tx = self.cell_sender(&cell)?;
        let (reply, receive) = tokio::sync::oneshot::channel();
        tx.send(CellJob::WsOpen {
            scope: cell,
            ws_id,
            protocol,
            reply,
        })
        .map_err(|_| anyhow!("cell isolate stopped"))?;
        receive
            .await
            .context("cell isolate dropped WebSocket open")?
    }

    pub async fn rpc(
        &self,
        cell: String,
        name: Option<String>,
        method: String,
        args: js::RpcData,
    ) -> anyhow::Result<js::RpcOutcome> {
        let tx = self.cell_sender(&cell)?;
        let (reply, receive) = tokio::sync::oneshot::channel();
        tx.send(CellJob::Rpc {
            scope: cell,
            name,
            method,
            args,
            reply,
        })
        .map_err(|_| anyhow!("cell isolate stopped"))?;
        receive.await.context("cell isolate dropped RPC result")?
    }

    pub async fn ws_message(
        &self,
        cell: String,
        ws_id: u64,
        data: js::WsIn,
    ) -> anyhow::Result<js::WsDispatch> {
        let tx = self.cell_sender(&cell)?;
        let (reply, receive) = tokio::sync::oneshot::channel();
        tx.send(CellJob::WsMessage {
            scope: cell,
            ws_id,
            data,
            reply,
        })
        .map_err(|_| anyhow!("cell isolate stopped"))?;
        receive
            .await
            .context("cell isolate dropped WebSocket message")?
    }

    pub async fn ws_closed(
        &self,
        cell: String,
        ws_id: u64,
        code: u16,
        reason: String,
        was_clean: bool,
    ) -> anyhow::Result<()> {
        let tx = self.cell_sender(&cell)?;
        let (reply, receive) = tokio::sync::oneshot::channel();
        tx.send(CellJob::WsClosed {
            scope: cell,
            ws_id,
            code,
            reason,
            was_clean,
            reply,
        })
        .map_err(|_| anyhow!("cell isolate stopped"))?;
        receive
            .await
            .context("cell isolate dropped WebSocket close")?
    }

    fn cell_sender(&self, cell: &str) -> anyhow::Result<mpsc::Sender<CellJob>> {
        self.cells
            .lock()
            .expect("cell registry poisoned")
            .published
            .get(cell)
            .map(|handle| handle.tx.clone())
            .ok_or_else(|| anyhow!("cell runtime is not published: {cell}"))
    }

    fn db_path(&self, cell: &str, epoch: u64) -> PathBuf {
        self.data_dir
            .join(cell)
            .join("ltx")
            .join(format!("e{epoch}"))
            .join("db.sqlite")
    }
}

/// An op in flight, carrying the id of the promise it will resolve.
type PendingOp = std::pin::Pin<
    Box<dyn std::future::Future<Output = (u64, Result<asyncrt::OpOut, String>)> + Send>,
>;

/// The ops one request is waiting on. Per request, not per isolate: that is
/// what deleting the pump means, and it is why no attribution table exists.
type Ops = futures_util::stream::FuturesUnordered<PendingOp>;

fn adopt(ops: &mut Ops, started: Vec<js::Op>) {
    for (id, future) in started {
        ops.push(Box::pin(async move { (id, future.await) }));
    }
}

/// Drive one stateless request to completion, one turn at a time.
///
/// The loop the pump used to run, owned by the request instead. Between turns
/// it holds no isolate — only its affiliation, which is memory rather than
/// CPU — so a handler awaiting I/O stops nothing else in that isolate.
async fn drive(
    slot: Arc<crate::pool::Slot>,
    job: crate::WorkerJob,
    node: Arc<str>,
    region: Arc<str>,
) {
    let mut timing = FetchTiming::start(&job, slot.id, node, region);
    // Held for the request's whole life, suspended or running: its promise
    // lives in this isolate's heap and every later turn must come back here.
    let _affiliation = slot.affiliate();
    let budget = js::handler_budget();
    let mut ops = Ops::new();

    let begun = {
        let mut turn = slot.enter().await;
        let (entry, started) = turn.turn_begin(job);
        adopt(&mut ops, started);
        entry
    };
    // Nothing is in flight; the reply already carries the error.
    let Some(mut entry) = begun else {
        return;
    };
    timing.answered(&entry);

    while !entry.finished() {
        let started = match wake(&mut ops, &entry, budget).await {
            Wake::Op(op, result) => {
                let mut turn = slot.enter().await;
                turn.turn_deliver(&mut entry, op, result)
            }
            Wake::Cancelled => {
                let mut turn = slot.enter().await;
                turn.turn_cancel(&mut entry)
            }
            Wake::Expired => {
                entry.time_out(budget);
                break;
            }
            Wake::Idle => {
                entry.stuck();
                break;
            }
        };
        adopt(&mut ops, started);
        timing.answered(&entry);
    }

    // Dropping `ops` aborts whatever is still pending, which is what a region
    // does on every exit path; their resolvers have to go with them.
    entry.abandon();
}

/// What next moves a suspended request.
enum Wake {
    /// One of its own ops finished.
    Op(u64, Result<asyncrt::OpOut, String>),
    /// Its client hung up.
    Cancelled,
    /// It ran past the handler budget without answering.
    Expired,
    /// Nothing outstanding could ever move it.
    Idle,
}

/// Wait for whichever comes first, holding no isolate.
///
/// This is the whole of what a request does between turns, and it is
/// deliberately the only place that waits: everything else in `drive` either
/// holds the isolate or is arithmetic.
async fn wake(ops: &mut Ops, entry: &js::InFlight, budget: Duration) -> Wake {
    loop {
        if ops.is_empty() {
            return Wake::Idle;
        }
        let Some(left) = entry.remaining(budget) else {
            // Answered already, so this is `waitUntil` work: not charged the
            // handler budget, and with no client left to hang up.
            return match ops.next().await {
                Some((op, result)) => Wake::Op(op, result),
                None => Wake::Idle,
            };
        };
        // A disconnect is raised on another thread with nothing to wake this
        // one, so the wait is capped and the flag re-read — as the blocking
        // run loop capped its own. The difference is that reading it costs no
        // isolate, so a request enters V8 only once the client has really gone.
        let capped = if entry.cancellable() {
            left.min(CANCELLATION_TICK)
        } else {
            left
        };
        match tokio::time::timeout(capped, ops.next()).await {
            Ok(Some((op, result))) => return Wake::Op(op, result),
            Ok(None) => return Wake::Idle,
            Err(_) if js::take_request_cancellation(entry.request_id()) => return Wake::Cancelled,
            // The wait was the whole remaining budget, so it is spent.
            Err(_) if capped == left => return Wake::Expired,
            // Only a cancellation tick elapsed; keep waiting.
            Err(_) => continue,
        }
    }
}

/// One stateless request's canonical timing event.
///
/// The phases still mean what they always did, but what they measure has
/// moved: `queue_wait_us` was the wait for a free worker thread and is now
/// the wait for admission and the isolate's async gate, and `execution_us`
/// spans every turn the request took rather than one uninterrupted run.
struct FetchTiming {
    queued_at: Instant,
    request_id: Option<js::RequestId>,
    node: Arc<str>,
    region: Arc<str>,
    isolate: usize,
    admitted: Instant,
    emitted: bool,
}

impl FetchTiming {
    fn start(job: &crate::WorkerJob, isolate: usize, node: Arc<str>, region: Arc<str>) -> Self {
        let (queued_at, request_id) = match job {
            crate::WorkerJob::Fetch {
                queued_at,
                request_id,
                ..
            } => (*queued_at, *request_id),
            _ => (Instant::now(), None),
        };
        FetchTiming {
            queued_at,
            request_id,
            node,
            region,
            isolate,
            admitted: Instant::now(),
            emitted: false,
        }
    }

    /// Emit once, the first time the client has been answered. `waitUntil`
    /// work continues afterwards and is not part of the response's timing.
    fn answered(&mut self, entry: &js::InFlight) {
        if self.emitted || !entry.answered() {
            return;
        }
        self.emitted = true;
        self.emit();
    }

    fn emit(&self) {
        // An info!-per-request costs real throughput on the hot path, so the
        // `enabled!` guard skips the elapsed math and the formatting when the
        // target is off. The lab turns it on with RUST_LOG=info,timing=debug.
        let Some(request_id) = self
            .request_id
            .filter(|_| tracing::enabled!(target: "timing", tracing::Level::DEBUG))
        else {
            return;
        };
        tracing::debug!(
            target: "timing",
            event = "worker_fetch_timing",
            outcome = "completed",
            request_id = %js::request_id_string(request_id),
            node = %self.node,
            region = %self.region,
            runtime_version = env!("CARGO_PKG_VERSION"),
            total_us = self.queued_at.elapsed().as_micros() as u64,
            queue_wait_us = self.admitted.duration_since(self.queued_at).as_micros() as u64,
            execution_us = self.admitted.elapsed().as_micros() as u64,
            isolate = self.isolate,
            "stateless Worker fetch completed"
        );
    }
}

impl StatelessRuntime {
    fn start(
        config: Arc<WorkerConfig>,
        workers: usize,
        node: Arc<str>,
        region: Arc<str>,
    ) -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::channel::<crate::WorkerJob>();
        let arrived = Arc::new(tokio::sync::Notify::new());
        let pool = Arc::new(crate::WorkerPool::new(tx, arrived.clone()));
        let rx = Arc::new(Mutex::new(rx));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

        for worker_index in 0..workers {
            let config = config.clone();
            let jobs = rx.clone();
            let arrived = arrived.clone();
            let ready = ready_tx.clone();
            let node = node.clone();
            let region = region.clone();
            std::thread::Builder::new()
                .name(format!("celld-worker-{worker_index}"))
                .spawn(move || {
                    asyncrt::init();
                    let mut worker = match Worker::load_config(config, &[]) {
                        Ok(worker) => {
                            let _ = ready.send(Ok(()));
                            worker
                        }
                        Err(error) => {
                            let _ = ready.send(Err(format!("{error:#}")));
                            return;
                        }
                    };
                    // Multiplexed: one isolate serves many requests, entered
                    // one turn at a time, so an awaiting handler holds no
                    // isolate. Opt-in until a fleet proves it; the loop below
                    // is the single-request path it replaces.
                    if let Some(max_in_flight) = multiplex_limit() {
                        worker.pump_stateless(&jobs, &arrived, max_in_flight);
                        return;
                    }
                    loop {
                        let job = {
                            let receiver = jobs.lock().expect("stateless worker queue poisoned");
                            receiver.recv()
                        };
                        let Ok(job) = job else {
                            break;
                        };
                        match job {
                            crate::WorkerJob::Fetch {
                                queued_at,
                                url,
                                method,
                                body,
                                headers,
                                request_id,
                                reply,
                            } => {
                                let execution_started = Instant::now();
                                let result = worker.fetch_and_reply_id(
                                    &url,
                                    &method,
                                    &body,
                                    &headers,
                                    request_id,
                                    reply,
                                );
                                // Per-request timing rides the off-by-default
                                // `timing` target: an info!-per-request costs real
                                // throughput on the hot path, and the `enabled!`
                                // guard skips the elapsed math and formatting when
                                // the target is off. The lab turns it on with
                                // RUST_LOG=info,timing=debug.
                                if let Some(request_id) = request_id.filter(|_| {
                                    tracing::enabled!(target: "timing", tracing::Level::DEBUG)
                                }) {
                                    let queue_wait_us = queued_at.elapsed().as_micros() as u64;
                                    let execution_us =
                                        execution_started.elapsed().as_micros() as u64;
                                    tracing::debug!(
                                        target: "timing",
                                        event = "worker_fetch_timing",
                                        outcome = if result.is_ok() {
                                            "completed"
                                        } else {
                                            "reload_error"
                                        },
                                        request_id = %js::request_id_string(request_id),
                                        node = %node,
                                        region = %region,
                                        runtime_version = env!("CARGO_PKG_VERSION"),
                                        total_us = queued_at.elapsed().as_micros() as u64,
                                        queue_wait_us,
                                        execution_us,
                                        worker_index,
                                        "stateless Worker fetch completed"
                                    );
                                }
                                if let Err(error) = result {
                                    tracing::warn!(%error, worker_index, "stateless Worker reload failed");
                                }
                            }
                            crate::WorkerJob::Rpc {
                                entrypoint,
                                method,
                                args,
                                reply,
                            } => {
                                let _ = reply.send(
                                    worker.dispatch_entrypoint_rpc(&entrypoint, &method, args),
                                );
                            }
                        }
                    }
                })
                .with_context(|| format!("spawn stateless worker {worker_index}"))?;
        }
        drop(ready_tx);
        for _ in 0..workers {
            match ready_rx
                .recv()
                .context("stateless Worker exited during startup")?
            {
                Ok(()) => {}
                Err(error) => return Err(anyhow!("stateless Worker failed to load: {error}")),
            }
        }
        let build = {
            let config = config.clone();
            move || Worker::load_config(config.clone(), &[])
        };
        let isolates = Arc::new(crate::pool::Pool::new(pool_limits(), Box::new(build)));
        // Eagerly, so a script that does not load fails here rather than on
        // every request, and so the first request does not pay for compiling
        // it. Growth past this one stays lazy.
        isolates.warm().context("stateless Worker failed to load")?;
        // Give isolates back when the burst that grew them is over. Without
        // this the pool only grows, and every heap a burst created is held
        // for the life of the process. Long relative to a request, because
        // retiring is not urgent and a short period would thrash a pool that
        // is about to be busy again.
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let reaping = isolates.clone();
            handle.spawn(async move {
                let mut tick = tokio::time::interval(REAP_INTERVAL);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    tick.tick().await;
                    reaping.reap();
                }
            });
        }
        Ok(Self {
            pool,
            isolates,
            node,
            region,
        })
    }

    /// Serve one stateless request, entering an isolate once per turn.
    ///
    /// The request drives itself: it is admitted and placed, runs its first
    /// turn, then awaits its *own* ops with no isolate held, re-entering for
    /// each completion. Nothing multiplexes and nothing demultiplexes, which
    /// is what deleting the pump buys (wiki/designs/deleting-the-pump.md).
    async fn fetch(
        &self,
        url: String,
        method: String,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
        request_id: Option<js::RequestId>,
    ) -> anyhow::Result<HttpResponse> {
        let shedding = crate::ownership_store::node_is_shedding();
        let slot = self.isolates.admit(shedding)?;
        let (reply, receive) = tokio::sync::oneshot::channel();
        let job = crate::WorkerJob::Fetch {
            queued_at: Instant::now(),
            url,
            method,
            body,
            headers,
            request_id,
            reply,
        };
        // Spawned rather than awaited inline, because the response and the
        // request are not the same event: `waitUntil` work outlives the
        // answer, and the driver keeps turning until it settles.
        let driving = tokio::spawn(drive(slot, job, self.node.clone(), self.region.clone()));
        match receive.await {
            Ok(response) => response,
            // The driver dropped the reply without sending. Joining it here —
            // and only here — turns a bare "channel closed" into the panic
            // that actually caused it, at no cost on the path that works.
            Err(_) => match driving.await {
                Err(error) => Err(anyhow!("stateless request task died: {error}")),
                Ok(()) => Err(anyhow!("stateless Worker dropped response")),
            },
        }
    }

    /// An entrypoint RPC, on the isolate pool like fetch.
    ///
    /// It used to go to the worker threads, because `dispatch_entrypoint_rpc`
    /// blocked inside `run_event_value` while the handler awaited — and a
    /// blocking call cannot hold a pool slot without parking a tokio worker
    /// on V8. Turning it into `begin`/`drive` removes the blocking, and with
    /// it the last reason `WorkerPool` existed.
    async fn rpc(
        &self,
        entrypoint: String,
        method: String,
        args: Vec<u8>,
    ) -> anyhow::Result<Vec<u8>> {
        let shedding = crate::ownership_store::node_is_shedding();
        let slot = self.isolates.admit(shedding)?;
        let (reply, receive) = tokio::sync::oneshot::channel();
        let job = crate::WorkerJob::Rpc {
            entrypoint,
            method,
            args,
            reply,
        };
        let driving = tokio::spawn(drive(slot, job, self.node.clone(), self.region.clone()));
        match receive.await {
            Ok(result) => result,
            Err(_) => match driving.await {
                Err(error) => Err(anyhow!("stateless RPC task died: {error}")),
                Ok(()) => Err(anyhow!("stateless Worker dropped RPC result")),
            },
        }
    }
}

struct CellIsolateStartupTiming {
    started: Instant,
    scope: String,
    node: Arc<str>,
    region: Arc<str>,
    epoch: u64,
    fresh: bool,
}

impl CellIsolateStartupTiming {
    fn emit(&self, outcome: &str, failure_phase: &str) -> u64 {
        let total_us = self.started.elapsed().as_micros() as u64;
        tracing::info!(
            event = "cell_isolate_startup_timing",
            outcome,
            failure_phase,
            scope = %self.scope,
            node = %self.node,
            region = %self.region,
            runtime_version = env!("CARGO_PKG_VERSION"),
            epoch = self.epoch,
            fresh = self.fresh,
            total_us,
            "cell isolate startup completed"
        );
        total_us
    }
}

/// One isolate serving every cell placed on it.
///
/// What used to be `run_cell`, minus everything that belonged to a single
/// cell. Opening SQLite, watching an alarm and reading a persisted id name
/// are per-cell and touch no isolate, so they moved to `start_cell`; what
/// is left here is per-isolate and happens once.
fn run_cell_isolate(
    config: Arc<WorkerConfig>,
    rx: mpsc::Receiver<CellJob>,
    ready: tokio::sync::oneshot::Sender<anyhow::Result<()>>,
) {
    asyncrt::init();
    #[cfg(debug_assertions)]
    if let Ok(barrier) = std::env::var("CELLD_TEST_CELL_STARTUP_BARRIER") {
        while !Path::new(&barrier).exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[cfg(debug_assertions)]
    if std::env::var("CELLD_TEST_CELL_STARTUP_FAILURE").as_deref() == Ok("1") {
        let _ = ready.send(Err(anyhow!("injected cell isolate startup failure")));
        return;
    }
    // No cells yet: `__cell.owned` is filled in by `CellJob::Adopt` as each
    // one is placed here, because this isolate outlives any of them.
    let mut worker = match Worker::load_config(config, &[]) {
        Ok(worker) => worker,
        Err(error) => {
            let _ = ready.send(Err(error.context("cell isolate load failed")));
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        return;
    }

    loop {
        // Lifecycle jobs a reentrant dispatch took off the channel and could
        // not safely run. Drained here, between events, which is the whole
        // point of deferring them — see `js::take_deferred_cell_job`.
        let job = match js::take_deferred_cell_job() {
            Some(job) => job,
            None => match rx.recv() {
                Ok(job) => job,
                Err(_) => break,
            },
        };
        // The outermost handler's cell, so a release deferred by a nested
        // dispatch can tell whether that cell is the one still running.
        let _in_flight = js::enter_cell_job(&job);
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
                if let Some(name) = name {
                    if let Err(error) = worker.set_id_name(&scope, &name) {
                        let _ = reply.send(Err(error));
                        continue;
                    }
                }
                worker.dispatch_to_and_reply(
                    &scope,
                    FetchRequest {
                        url: &url,
                        method: &method,
                        body: &body,
                        headers: &headers,
                        request_id,
                    },
                    &rx,
                    reply,
                );
            }
            CellJob::WorkerFetch {
                request_id,
                url,
                method,
                body,
                headers,
                inline_activity: _inline_activity,
                fallback_workers: _fallback_workers,
                reply,
            } => {
                if let Err(error) = worker.worker_fetch_and_reply(
                    FetchRequest {
                        url: &url,
                        method: &method,
                        body: &body,
                        headers: &headers,
                        request_id: Some(request_id),
                    },
                    &rx,
                    reply,
                ) {
                    tracing::warn!(%error, "cell Worker isolate reload failed");
                    break;
                }
            }
            // An abort observed by the outer loop arrived after the request
            // stopped pumping. The cross-thread pending-abort registry has
            // already made it visible while the handler was live.
            CellJob::AbortFetch { .. } => {}
            CellJob::Alarm {
                scope,
                scheduled_ms,
                reply,
            } => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64;
                let result = if now < scheduled_ms {
                    Err(anyhow!("alarm dispatched before its deadline"))
                } else {
                    if let Some((scheduled_at, retry)) = storage::due_alarm_entry(&scope, now) {
                        storage::begin_alarm_handler(&scope, scheduled_at);
                        match worker.fire_alarm(&scope, retry, &rx) {
                            Ok(()) => storage::finish_alarm_handler(&scope, true, now),
                            Err(error) => storage::finish_alarm_handler_with_retry_policy(
                                &scope,
                                false,
                                now,
                                error.counts_against_limit(),
                            ),
                        }
                    }
                    Ok(storage::get_alarm(&scope))
                };
                let _ = reply.send(result);
            }
            CellJob::WsOpen {
                scope,
                ws_id,
                protocol,
                reply,
            } => {
                let result = worker.dispatch_ws_open(&scope, ws_id, &protocol, &rx);
                let _ = reply.send(result);
            }
            CellJob::Rpc {
                scope,
                name,
                method,
                args,
                reply,
            } => {
                let result = name
                    .as_deref()
                    .map_or(Ok(()), |name| worker.set_id_name(&scope, name))
                    .and_then(|()| worker.dispatch_rpc_data(&scope, &method, args, &rx));
                let _ = reply.send(result);
            }
            CellJob::WsMessage {
                scope,
                ws_id,
                data,
                reply,
            } => {
                let result = worker.dispatch_ws(&scope, ws_id, data, &rx);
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
                    worker.dispatch_ws_closed(&scope, ws_id, code, &reason, was_clean, &rx);
                let _ = reply.send(result);
            }
            CellJob::Adopt {
                scope,
                db_path,
                alarm_watcher,
                owned,
                reply,
            } => {
                let _ =
                    reply.send(worker.own_cell(&scope, db_path.as_deref(), alarm_watcher, owned));
            }
            CellJob::Shutdown => break,
        }
    }
    // Nothing to close: a cell's SQLite belongs to the cell, and `stop_cell`
    // closes it when the cell leaves. This isolate may have hosted many and
    // may still hold none.
}

fn path_text(path: &Path) -> &str {
    path.to_str().expect("celld data path must be UTF-8")
}
