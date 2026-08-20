// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// This module is the only execution-domain backend and therefore owns the
// ambient production primitives which the boundary lint prohibits elsewhere.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
#![warn(clippy::disallowed_macros)]

//! The execution domain for one celld incarnation.
//!
//! Production delegates to Tokio and the host process. A private conformance
//! build can install a deterministic domain whose tasks and timers advance only
//! when its caller selects their stable identities.

use crate::host_services::HostServices;
#[cfg(all(test, celld_internal_tests))]
use futures_util::FutureExt as _;
use rand::{CryptoRng, RngCore};
use serde::{Deserialize, Serialize};
#[cfg(all(test, celld_internal_tests))]
use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
#[cfg(all(test, celld_internal_tests))]
use std::collections::HashMap;
use std::fmt;
use std::future::{poll_fn, Future};
#[cfg(all(test, celld_internal_tests))]
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
#[cfg(all(test, celld_internal_tests))]
use std::sync::atomic::{AtomicBool, AtomicI64};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(all(test, celld_internal_tests))]
use std::sync::Weak;
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
#[cfg(all(test, celld_internal_tests))]
use std::task::{Wake, Waker};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static PROCESS_DOMAIN: OnceLock<Domain> = OnceLock::new();
static FALLBACK_SERVICES: OnceLock<Arc<HostServices>> = OnceLock::new();
// A library-test Tokio runtime ends after each `#[tokio::test]`. Cache one
// ambient domain per runtime so later tests never reuse a closed handle. An
// anchor task owns the domain only for that runtime's lifetime, and the map is
// weak because Tokio can reuse an ID after its runtime ends.
#[cfg(all(test, celld_internal_tests))]
static TEST_RUNTIME_DOMAINS: OnceLock<Mutex<HashMap<tokio::runtime::Id, Weak<DomainInner>>>> =
    OnceLock::new();

thread_local! {
    static CURRENT_DOMAINS: RefCell<Vec<Domain>> = const { RefCell::new(Vec::new()) };
    static CURRENT_TASKS: RefCell<Vec<TaskId>> = const { RefCell::new(Vec::new()) };
    static SPAWNS: RefCell<Vec<(u64, OpFuture)>> = const { RefCell::new(Vec::new()) };
    #[cfg(all(test, celld_internal_tests))]
    static CURRENT_LANE: RefCell<Option<LaneContext>> = const { RefCell::new(None) };
}

/// The identity of one process incarnation in a deterministic World.
///
/// An incarnation is one run of a node's engine, from start to exit. A
/// restart begins a new incarnation of the same node and never continues the
/// old one. The log tier already uses the word this way — a record an
/// earlier run CASed open belongs to a "previous incarnation", and a
/// fragment outlives "a reopened incarnation" — and there the node lease
/// generation carries the identity on the wire, as the `<node>/<generation>`
/// session string every self record, bundle, and fragment hangs off.
/// `IncarnationId` is that same subject named in-process: `node` is the
/// node, and `ordinal` counts its runs.
///
/// The incarnation is the isolation unit because it is the widest scope a
/// replay can reproduce. Task and timer identities are namespaced by it
/// (`<node>/i<ordinal>/…`), each domain derives its RNG streams from it, and
/// the simulated clock and `HostServices` belong to it. A World therefore
/// co-hosts several nodes inside one OS process without their schedules,
/// random draws, or host counters mixing.
///
/// Production is a single incarnation, `("process", 0)`. The S0 World builds
/// each node at ordinal 0 and does not simulate a restart yet, so no two
/// incarnations of one node meet there; the domain tests do use higher
/// ordinals, to pin that two runs of one node draw disjoint RNG streams.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct IncarnationId {
    pub node: String,
    pub ordinal: u64,
}

impl IncarnationId {
    pub fn new(node: impl Into<String>, ordinal: u64) -> Self {
        Self {
            node: node.into(),
            ordinal,
        }
    }

    fn production() -> Self {
        Self::new("process", 0)
    }
}

/// A stable source coordinate for one task or timer creation site.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SpawnSite {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

impl SpawnSite {
    fn from_location(location: &'static std::panic::Location<'static>) -> Self {
        Self {
            file: location.file().to_string(),
            line: location.line(),
            column: location.column(),
        }
    }
}

/// One hierarchical edge in a task identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TaskCoordinate {
    pub site: SpawnSite,
    pub ordinal: u64,
}

/// A task identity stable under unrelated task insertion and tape edits.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TaskId {
    pub incarnation: IncarnationId,
    pub root: String,
    pub path: Vec<TaskCoordinate>,
}

impl fmt::Display for TaskId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}/i{}/{}",
            self.incarnation.node, self.incarnation.ordinal, self.root
        )?;
        for coordinate in &self.path {
            write!(
                formatter,
                "/{}:{}:{}#{}",
                coordinate.site.file,
                coordinate.site.line,
                coordinate.site.column,
                coordinate.ordinal
            )?;
        }
        Ok(())
    }
}

/// A deterministic free-standing timer identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TimerId {
    pub task: TaskId,
    pub site: SpawnSite,
    pub ordinal: u64,
}

/// A normalized task panic returned by a typed task handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskPanic {
    pub message: String,
}

impl TaskPanic {
    #[cfg(all(test, celld_internal_tests))]
    fn payload(payload: Box<dyn Any + Send>) -> Self {
        let message = match payload.downcast::<String>() {
            Ok(message) => *message,
            Err(payload) => match payload.downcast::<&'static str>() {
                Ok(message) => (*message).to_string(),
                Err(_) => "task panicked with a non-string payload".to_string(),
            },
        };
        Self { message }
    }

    #[cfg(all(test, celld_internal_tests))]
    fn cancelled() -> Self {
        Self {
            message: "task was cancelled before it completed".to_string(),
        }
    }
}

impl fmt::Display for TaskPanic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for TaskPanic {}

enum TaskHandleInner<T> {
    Production(tokio::task::JoinHandle<T>),
    #[cfg(all(test, celld_internal_tests))]
    Simulation(tokio::sync::oneshot::Receiver<Result<T, TaskPanic>>),
}

/// A typed join handle which also carries its stable task identity.
pub struct TaskHandle<T> {
    id: TaskId,
    inner: TaskHandleInner<T>,
}

impl<T> Unpin for TaskHandle<T> {}

impl<T> TaskHandle<T> {
    pub fn id(&self) -> &TaskId {
        &self.id
    }

    /// Detach the task while retaining its registered identity in the domain.
    pub fn detach(self) {}
}

impl<T> Future for TaskHandle<T> {
    type Output = Result<T, TaskPanic>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        match &mut this.inner {
            TaskHandleInner::Production(handle) => Pin::new(handle).poll(context).map(|result| {
                result.map_err(|error| TaskPanic {
                    message: error.to_string(),
                })
            }),
            #[cfg(all(test, celld_internal_tests))]
            TaskHandleInner::Simulation(receiver) => Pin::new(receiver)
                .poll(context)
                .map(|result| result.unwrap_or_else(|_| Err(TaskPanic::cancelled()))),
        }
    }
}

#[derive(Clone)]
pub struct Domain {
    inner: Arc<DomainInner>,
}

struct DomainInner {
    incarnation: IncarnationId,
    backend: Backend,
    services: Arc<HostServices>,
    filesystem: Arc<dyn celld_ltx::FileSystem>,
    spawn_ordinals: Mutex<BTreeMap<(Option<TaskId>, SpawnSite), u64>>,
    #[cfg(all(test, celld_internal_tests))]
    timer_ordinals: Mutex<BTreeMap<(TaskId, SpawnSite), u64>>,
    #[cfg(all(test, celld_internal_tests))]
    rng_streams: Mutex<BTreeMap<String, Arc<Mutex<rng::SplitMix64>>>>,
    #[cfg(all(test, celld_internal_tests))]
    rng_seed: u64,
    next_core_request: AtomicU64,
    next_async_op: AtomicU64,
    process_tag: u64,
}

enum Backend {
    Production(ProductionBackend),
    #[cfg(all(test, celld_internal_tests))]
    Simulation(SimulationBackend),
}

struct ProductionBackend {
    handle: tokio::runtime::Handle,
    started_at: Instant,
}

#[cfg(all(test, celld_internal_tests))]
struct SimulationBackend {
    tasks: TaskTable,
    timers: TimerTable,
    quarantined: Arc<AtomicBool>,
    wall_ms: AtomicI64,
    mono_ms: AtomicU64,
}

impl Domain {
    fn production(handle: tokio::runtime::Handle) -> Self {
        Self {
            inner: Arc::new(DomainInner {
                incarnation: IncarnationId::production(),
                backend: Backend::Production(ProductionBackend {
                    handle,
                    started_at: Instant::now(),
                }),
                services: Arc::new(HostServices::production()),
                filesystem: Arc::new(celld_ltx::DirectFileSystem),
                spawn_ordinals: Mutex::new(BTreeMap::new()),
                #[cfg(all(test, celld_internal_tests))]
                timer_ordinals: Mutex::new(BTreeMap::new()),
                #[cfg(all(test, celld_internal_tests))]
                rng_streams: Mutex::new(BTreeMap::new()),
                #[cfg(all(test, celld_internal_tests))]
                rng_seed: 0,
                next_core_request: AtomicU64::new(1),
                next_async_op: AtomicU64::new(1),
                process_tag: u64::from(std::process::id()),
            }),
        }
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn simulation(incarnation: IncarnationId, seed: u64, wall_ms: i64, mono_ms: u64) -> Self {
        Self::simulation_with_services(
            incarnation,
            seed,
            wall_ms,
            mono_ms,
            Arc::new(HostServices::scripted()),
        )
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn simulation_with_services(
        incarnation: IncarnationId,
        seed: u64,
        wall_ms: i64,
        mono_ms: u64,
        services: Arc<HostServices>,
    ) -> Self {
        Self::simulation_with_services_and_filesystem(
            incarnation,
            seed,
            wall_ms,
            mono_ms,
            services,
            Arc::new(celld_ltx::DirectFileSystem),
        )
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn simulation_with_filesystem(
        incarnation: IncarnationId,
        seed: u64,
        wall_ms: i64,
        mono_ms: u64,
        filesystem: Arc<dyn celld_ltx::FileSystem>,
    ) -> Self {
        Self::simulation_with_services_and_filesystem(
            incarnation,
            seed,
            wall_ms,
            mono_ms,
            Arc::new(HostServices::scripted()),
            filesystem,
        )
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn simulation_with_services_and_filesystem(
        incarnation: IncarnationId,
        seed: u64,
        wall_ms: i64,
        mono_ms: u64,
        services: Arc<HostServices>,
        filesystem: Arc<dyn celld_ltx::FileSystem>,
    ) -> Self {
        let process_tag = rng::Tree::new(seed)
            .derive(&format!(
                "node/{}/i{}/process",
                incarnation.node, incarnation.ordinal
            ))
            .stream()
            .next_u64();
        let quarantined = Arc::new(AtomicBool::new(false));
        Self {
            inner: Arc::new(DomainInner {
                incarnation,
                backend: Backend::Simulation(SimulationBackend {
                    tasks: TaskTable::new(quarantined.clone()),
                    timers: TimerTable::new(quarantined.clone()),
                    quarantined,
                    wall_ms: AtomicI64::new(wall_ms),
                    mono_ms: AtomicU64::new(mono_ms),
                }),
                services,
                filesystem,
                spawn_ordinals: Mutex::new(BTreeMap::new()),
                timer_ordinals: Mutex::new(BTreeMap::new()),
                rng_streams: Mutex::new(BTreeMap::new()),
                rng_seed: seed,
                next_core_request: AtomicU64::new(1),
                next_async_op: AtomicU64::new(1),
                process_tag,
            }),
        }
    }

    pub fn incarnation(&self) -> &IncarnationId {
        &self.inner.incarnation
    }

    pub fn services(&self) -> Arc<HostServices> {
        self.inner.services.clone()
    }

    pub fn filesystem(&self) -> Arc<dyn celld_ltx::FileSystem> {
        self.inner.filesystem.clone()
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn arm_sabotage(&self, sabotage: crate::host_services::EngineSabotage) {
        self.inner.services.arm_sabotage(sabotage);
    }

    /// Set this domain as current for one synchronous World operation.
    pub fn enter<R>(&self, operation: impl FnOnce() -> R) -> R {
        CURRENT_DOMAINS.with(|domains| domains.borrow_mut().push(self.clone()));
        struct Pop;
        impl Drop for Pop {
            fn drop(&mut self) {
                CURRENT_DOMAINS.with(|domains| {
                    domains.borrow_mut().pop();
                });
            }
        }
        let pop = Pop;
        let result = operation();
        drop(pop);
        result
    }

    #[cfg(all(test, celld_internal_tests))]
    fn enter_task<R>(&self, task: TaskId, operation: impl FnOnce() -> R) -> R {
        self.enter(|| {
            CURRENT_TASKS.with(|tasks| tasks.borrow_mut().push(task));
            struct Pop;
            impl Drop for Pop {
                fn drop(&mut self) {
                    CURRENT_TASKS.with(|tasks| {
                        tasks.borrow_mut().pop();
                    });
                }
            }
            let pop = Pop;
            let result = operation();
            drop(pop);
            result
        })
    }

    fn task_id(&self, site: SpawnSite, root: Option<String>) -> TaskId {
        let parent = current_task_id();
        let key = (parent.clone(), site.clone());
        let ordinal = {
            let mut ordinals = self.inner.spawn_ordinals.lock().unwrap();
            let next = ordinals.entry(key).or_default();
            let ordinal = *next;
            *next = next.saturating_add(1);
            ordinal
        };
        match parent {
            Some(parent) => {
                let mut path = parent.path;
                path.push(TaskCoordinate { site, ordinal });
                TaskId {
                    incarnation: self.inner.incarnation.clone(),
                    root: parent.root,
                    path,
                }
            }
            None => TaskId {
                incarnation: self.inner.incarnation.clone(),
                root: root.unwrap_or_else(|| "domain".to_string()),
                path: vec![TaskCoordinate { site, ordinal }],
            },
        }
    }

    fn spawn_at<T, F>(&self, site: SpawnSite, root: Option<String>, future: F) -> TaskHandle<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let id = self.task_id(site, root);
        match &self.inner.backend {
            Backend::Production(production) => TaskHandle {
                id,
                inner: TaskHandleInner::Production(production.handle.spawn(future)),
            },
            #[cfg(all(test, celld_internal_tests))]
            Backend::Simulation(simulation) => {
                let (send, receive) = tokio::sync::oneshot::channel();
                let wrapped = async move {
                    let result = AssertUnwindSafe(future)
                        .catch_unwind()
                        .await
                        .map_err(TaskPanic::payload);
                    let _ = send.send(result);
                };
                simulation.tasks.insert_async(id.clone(), Box::pin(wrapped));
                TaskHandle {
                    id,
                    inner: TaskHandleInner::Simulation(receive),
                }
            }
        }
    }

    #[track_caller]
    pub fn spawn_root<T, F>(&self, root: impl Into<String>, future: F) -> TaskHandle<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        self.spawn_at(
            SpawnSite::from_location(std::panic::Location::caller()),
            Some(root.into()),
            future,
        )
    }

    fn blocking_at<T, F>(&self, site: SpawnSite, operation: F) -> TaskHandle<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let id = self.task_id(site, None);
        match &self.inner.backend {
            Backend::Production(production) => TaskHandle {
                id,
                inner: TaskHandleInner::Production(production.handle.spawn_blocking(operation)),
            },
            #[cfg(all(test, celld_internal_tests))]
            Backend::Simulation(simulation) => {
                let (send, receive) = tokio::sync::oneshot::channel();
                simulation.tasks.insert_blocking(
                    id.clone(),
                    BlockingLane::new(self.clone(), id.clone(), operation, send),
                );
                TaskHandle {
                    id,
                    inner: TaskHandleInner::Simulation(receive),
                }
            }
        }
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn tasks(&self) -> TaskTable {
        match &self.inner.backend {
            Backend::Simulation(simulation) => simulation.tasks.clone(),
            Backend::Production(_) => {
                panic!("the production domain has no deterministic task table")
            }
        }
    }

    /// Remove a simulated incarnation from every scheduling view without
    /// dropping any task or timer. The simulation retains this domain until
    /// every observable result is final.
    #[cfg(all(test, celld_internal_tests))]
    pub fn quarantine(&self) -> DomainQuarantine {
        match &self.inner.backend {
            Backend::Simulation(simulation) => {
                simulation.quarantined.store(true, Ordering::SeqCst);
                DomainQuarantine {
                    tasks: simulation.tasks.all(),
                    timers: simulation.timers.all(),
                }
            }
            Backend::Production(_) => panic!("the production domain cannot be quarantined"),
        }
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn is_quarantined(&self) -> bool {
        match &self.inner.backend {
            Backend::Simulation(simulation) => simulation.quarantined.load(Ordering::SeqCst),
            Backend::Production(_) => false,
        }
    }

    /// Drop a quarantined incarnation after the simulation has finalized every
    /// observable result. This is teardown, not part of crash semantics.
    #[cfg(all(test, celld_internal_tests))]
    pub fn teardown_quarantined(&self) {
        match &self.inner.backend {
            Backend::Simulation(simulation) => {
                assert!(simulation.quarantined.load(Ordering::SeqCst));
                simulation.tasks.clear();
                simulation.timers.clear();
            }
            Backend::Production(_) => panic!("the production domain cannot be torn down"),
        }
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn poll_task(&self, id: &TaskId) -> Result<TaskPoll, Inapplicable> {
        match &self.inner.backend {
            Backend::Simulation(simulation) if simulation.quarantined.load(Ordering::SeqCst) => {
                Err(Inapplicable {
                    reason: format!("incarnation {:?} is quarantined", self.incarnation()),
                })
            }
            Backend::Simulation(simulation) => simulation.tasks.poll(self, id),
            Backend::Production(_) => panic!("the production domain is scheduled by Tokio"),
        }
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn due_timers(&self) -> Vec<TimerId> {
        let now = self.mono_ms();
        match &self.inner.backend {
            Backend::Simulation(simulation) => simulation.timers.due(now),
            Backend::Production(_) => Vec::new(),
        }
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn fire_timer(&self, id: &TimerId) -> Result<(), Inapplicable> {
        let now = self.mono_ms();
        match &self.inner.backend {
            Backend::Simulation(simulation) if simulation.quarantined.load(Ordering::SeqCst) => {
                Err(Inapplicable {
                    reason: format!("incarnation {:?} is quarantined", self.incarnation()),
                })
            }
            Backend::Simulation(simulation) => simulation.timers.fire(id, now),
            Backend::Production(_) => panic!("the production domain is scheduled by Tokio"),
        }
    }

    #[cfg(all(test, celld_internal_tests))]
    pub fn set_clock(&self, wall_ms: i64, mono_ms: u64) {
        match &self.inner.backend {
            Backend::Simulation(simulation) => {
                simulation.wall_ms.store(wall_ms, Ordering::SeqCst);
                simulation.mono_ms.store(mono_ms, Ordering::SeqCst);
            }
            Backend::Production(_) => panic!("the production clock follows the host"),
        }
    }

    fn wall_ms(&self) -> i64 {
        match &self.inner.backend {
            Backend::Production(_) => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64,
            #[cfg(all(test, celld_internal_tests))]
            Backend::Simulation(simulation) => simulation.wall_ms.load(Ordering::SeqCst),
        }
    }

    fn mono_ms(&self) -> u64 {
        match &self.inner.backend {
            Backend::Production(production) => production.started_at.elapsed().as_millis() as u64,
            #[cfg(all(test, celld_internal_tests))]
            Backend::Simulation(simulation) => simulation.mono_ms.load(Ordering::SeqCst),
        }
    }

    fn stream(&self, consumer: &'static str) -> rng::Stream {
        #[cfg(not(all(test, celld_internal_tests)))]
        let _ = consumer;
        match &self.inner.backend {
            Backend::Production(_) => rng::Stream::production(),
            #[cfg(all(test, celld_internal_tests))]
            Backend::Simulation(_) => {
                let label = format!(
                    "node/{}/i{}/{}",
                    self.inner.incarnation.node, self.inner.incarnation.ordinal, consumer
                );
                let mut streams = self.inner.rng_streams.lock().unwrap();
                let stream = streams
                    .entry(label.clone())
                    .or_insert_with(|| {
                        Arc::new(Mutex::new(
                            rng::Tree::new(self.inner.rng_seed)
                                .derive(&label)
                                .stream_state(),
                        ))
                    })
                    .clone();
                rng::Stream::deterministic(stream)
            }
        }
    }

    #[cfg(all(test, celld_internal_tests))]
    fn register_timer(
        &self,
        task: TaskId,
        site: SpawnSite,
        deadline_ms: u64,
        waker: Waker,
    ) -> TimerId {
        let ordinal = {
            let mut ordinals = self.inner.timer_ordinals.lock().unwrap();
            let next = ordinals.entry((task.clone(), site.clone())).or_default();
            let ordinal = *next;
            *next = next.saturating_add(1);
            ordinal
        };
        let id = TimerId {
            task,
            site,
            ordinal,
        };
        let Backend::Simulation(simulation) = &self.inner.backend else {
            unreachable!();
        };
        simulation.timers.insert(id.clone(), deadline_ms, waker);
        id
    }

    #[cfg(all(test, celld_internal_tests))]
    fn poll_timer(&self, id: &TimerId, waker: Waker) -> bool {
        let Backend::Simulation(simulation) = &self.inner.backend else {
            unreachable!();
        };
        simulation.timers.poll(id, waker)
    }

    #[cfg(all(test, celld_internal_tests))]
    fn cancel_timer(&self, id: &TimerId) {
        let Backend::Simulation(simulation) = &self.inner.backend else {
            return;
        };
        simulation.timers.cancel(id);
    }
}

fn current_domain() -> Domain {
    if let Some(domain) = CURRENT_DOMAINS.with(|domains| domains.borrow().last().cloned()) {
        return domain;
    }
    if let Some(domain) = PROCESS_DOMAIN.get() {
        return domain.clone();
    }
    #[cfg(all(test, celld_internal_tests))]
    {
        let host_handle = tokio::runtime::Handle::current();
        let mut domains = TEST_RUNTIME_DOMAINS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap();
        if let Some(inner) = domains.get(&host_handle.id()).and_then(Weak::upgrade) {
            return Domain { inner };
        }
        let domain = Domain::production(host_handle.clone());
        let anchor = domain.clone();
        host_handle.spawn(async move {
            std::future::pending::<()>().await;
            drop(anchor);
        });
        domains.insert(host_handle.id(), Arc::downgrade(&domain.inner));
        domain
    }
    #[cfg(not(all(test, celld_internal_tests)))]
    {
        PROCESS_DOMAIN
            .get_or_init(|| Domain::production(tokio::runtime::Handle::current()))
            .clone()
    }
}

pub fn current_task_id() -> Option<TaskId> {
    CURRENT_TASKS.with(|tasks| tasks.borrow().last().cloned())
}

/// A wake handle for one parked deterministic blocking lane.
#[cfg(all(test, celld_internal_tests))]
#[derive(Clone)]
pub(crate) struct BlockingLaneWake(Arc<TaskWake>);

#[cfg(all(test, celld_internal_tests))]
impl BlockingLaneWake {
    pub(crate) fn wake(&self) {
        self.0.wake_by_ref();
    }
}

/// Returns a wake handle when the caller runs on a deterministic blocking lane.
#[cfg(all(test, celld_internal_tests))]
pub(crate) fn current_blocking_lane_wake() -> Option<BlockingLaneWake> {
    CURRENT_LANE.with(|current| {
        current
            .borrow()
            .as_ref()
            .map(|lane| BlockingLaneWake(lane.wake.clone()))
    })
}

/// Parks the current deterministic blocking lane at a storage-operation edge.
#[cfg(all(test, celld_internal_tests))]
pub(crate) fn park_current_blocking_lane() {
    CURRENT_LANE.with(|current| {
        let mut current = current.borrow_mut();
        let lane = current
            .as_mut()
            .expect("a filesystem rendezvous requires a deterministic blocking lane");
        lane.event_tx
            .send(LaneEvent::Parked)
            .expect("World dropped a filesystem blocking lane rendezvous");
        if lane.resume_rx.recv().is_err() {
            std::panic::resume_unwind(Box::new(
                "deterministic blocking lane shut down at a filesystem rendezvous",
            ));
        }
    });
}

/// Whether the calling thread currently belongs to a deterministic World.
/// SQLite's private host-callback VFS uses this without constructing the
/// process domain when a callback arrives on a blocking lane.
#[cfg(all(test, celld_internal_tests))]
pub(crate) fn simulation_active() -> bool {
    CURRENT_DOMAINS.with(|domains| {
        domains
            .borrow()
            .last()
            .is_some_and(|domain| matches!(&domain.inner.backend, Backend::Simulation(_)))
    })
}

/// Query one test-only engine tooth without constructing an ambient production
/// domain. Hooks are inert unless their current poll belongs to a simulation.
#[cfg(all(test, celld_internal_tests))]
pub(crate) fn sabotage_active(sabotage: crate::host_services::EngineSabotage) -> bool {
    CURRENT_DOMAINS.with(|domains| {
        domains
            .borrow()
            .last()
            .is_some_and(|domain| domain.inner.services.sabotage_active(sabotage))
    })
}

/// Install the process domain. The set-once lifecycle matches the old host
/// runtime handle exactly.
pub fn set_host_handle(handle: tokio::runtime::Handle) {
    let _ = PROCESS_DOMAIN.set(Domain::production(handle));
}

/// The raw Tokio handle for the V8 arm, which is outside the World boundary.
pub fn op_handle() -> tokio::runtime::Handle {
    match &current_domain().inner.backend {
        Backend::Production(production) => production.handle.clone(),
        #[cfg(all(test, celld_internal_tests))]
        Backend::Simulation(_) => {
            panic!("a World task reached the V8-only ambient runtime handle")
        }
    }
}

#[track_caller]
pub fn spawn<T, F>(future: F) -> TaskHandle<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    current_domain().spawn_at(
        SpawnSite::from_location(std::panic::Location::caller()),
        None,
        future,
    )
}

#[track_caller]
pub fn blocking<T, F>(operation: F) -> TaskHandle<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    current_domain().blocking_at(
        SpawnSite::from_location(std::panic::Location::caller()),
        operation,
    )
}

pub fn block_on<F>(future: F) -> F::Output
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let domain = current_domain();
    match &domain.inner.backend {
        Backend::Production(production) => production.handle.block_on(future),
        #[cfg(all(test, celld_internal_tests))]
        Backend::Simulation(_) => block_on_lane(future),
    }
}

/// Returns the local filesystem for the current process incarnation.
pub fn fs() -> Arc<dyn celld_ltx::FileSystem> {
    if let Some(domain) = CURRENT_DOMAINS.with(|domains| domains.borrow().last().cloned()) {
        return domain.filesystem();
    }
    if let Some(domain) = PROCESS_DOMAIN.get() {
        return domain.filesystem();
    }
    #[cfg(all(test, celld_internal_tests))]
    {
        if tokio::runtime::Handle::try_current().is_err() {
            return Arc::new(celld_ltx::DirectFileSystem);
        }
    }
    current_domain().filesystem()
}

pub fn wall_ms() -> i64 {
    current_domain().wall_ms()
}

pub fn mono_ms() -> u64 {
    current_domain().mono_ms()
}

pub fn rng(consumer: &'static str) -> rng::Stream {
    current_domain().stream(consumer)
}

pub fn process_tag() -> u64 {
    current_domain().inner.process_tag
}

pub fn next_core_request() -> u64 {
    current_domain()
        .inner
        .next_core_request
        .fetch_add(1, Ordering::Relaxed)
}

pub fn services() -> Arc<HostServices> {
    if let Some(domain) = CURRENT_DOMAINS.with(|domains| domains.borrow().last().cloned()) {
        return domain.services();
    }
    if let Some(domain) = PROCESS_DOMAIN.get() {
        return domain.services();
    }
    FALLBACK_SERVICES
        .get_or_init(|| Arc::new(HostServices::production()))
        .clone()
}

pub type Sleep = Pin<Box<dyn Future<Output = ()> + Send>>;

#[track_caller]
pub fn sleep_until(deadline_ms: u64) -> Sleep {
    let domain = current_domain();
    match &domain.inner.backend {
        Backend::Production(_) => {
            let wait = Duration::from_millis(deadline_ms.saturating_sub(domain.mono_ms()));
            Box::pin(tokio::time::sleep(wait))
        }
        #[cfg(all(test, celld_internal_tests))]
        Backend::Simulation(_) => Box::pin(SimSleep {
            domain,
            deadline_ms,
            site: SpawnSite::from_location(std::panic::Location::caller()),
            id: None,
        }),
    }
}

#[track_caller]
pub fn sleep(duration: Duration) -> Sleep {
    sleep_until(mono_ms().saturating_add(duration.as_millis() as u64))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Elapsed;

impl fmt::Display for Elapsed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("deadline elapsed")
    }
}

impl std::error::Error for Elapsed {}

pub async fn timeout_at<F>(deadline_ms: u64, future: F) -> Result<F::Output, Elapsed>
where
    F: Future,
{
    let mut future = Box::pin(future);
    let mut deadline = sleep_until(deadline_ms);
    poll_fn(move |context| {
        // Poll the value first, because `tokio::time::timeout_at` does. A
        // result that lands on the deadline therefore wins. Then test the
        // domain clock without consuming Tokio's cooperative budget. The
        // value future can exhaust that budget before the deadline future is
        // polled, so the clock test keeps an expired bound from starving.
        if let Poll::Ready(output) = future.as_mut().poll(context) {
            return Poll::Ready(Ok(output));
        }
        if mono_ms() >= deadline_ms {
            return Poll::Ready(Err(Elapsed));
        }
        if deadline.as_mut().poll(context).is_ready() {
            return Poll::Ready(Err(Elapsed));
        }
        Poll::Pending
    })
    .await
}

pub async fn timeout<F>(duration: Duration, future: F) -> Result<F::Output, Elapsed>
where
    F: Future,
{
    timeout_at(
        mono_ms().saturating_add(duration.as_millis() as u64),
        future,
    )
    .await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissedTickBehavior {
    Burst,
    Delay,
    Skip,
}

pub struct Interval {
    next_ms: u64,
    period_ms: u64,
    behavior: MissedTickBehavior,
}

impl Interval {
    pub fn set_missed_tick_behavior(&mut self, behavior: MissedTickBehavior) {
        self.behavior = behavior;
    }

    pub async fn tick(&mut self) {
        sleep_until(self.next_ms).await;
        let now = mono_ms();
        self.next_ms = match self.behavior {
            MissedTickBehavior::Burst => self.next_ms.saturating_add(self.period_ms),
            MissedTickBehavior::Delay => now.saturating_add(self.period_ms),
            MissedTickBehavior::Skip => {
                let missed = now.saturating_sub(self.next_ms) / self.period_ms.max(1);
                self.next_ms
                    .saturating_add(missed.saturating_add(1).saturating_mul(self.period_ms))
            }
        };
    }
}

pub fn interval(period: Duration) -> Interval {
    Interval {
        next_ms: mono_ms(),
        period_ms: period.as_millis().max(1) as u64,
        behavior: MissedTickBehavior::Burst,
    }
}

pub fn interval_at(start_ms: u64, period: Duration) -> Interval {
    Interval {
        next_ms: start_ms,
        period_ms: period.as_millis().max(1) as u64,
        behavior: MissedTickBehavior::Burst,
    }
}

/// What an async JavaScript op resolves its promise with.
pub enum OpOut {
    Str(String),
    Bytes(Vec<u8>),
}

impl From<String> for OpOut {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}

impl From<Vec<u8>> for OpOut {
    fn from(value: Vec<u8>) -> Self {
        Self::Bytes(value)
    }
}

pub type OpFuture = Pin<Box<dyn Future<Output = Result<OpOut, String>> + Send>>;

/// Register an async op future. The request driver still owns its polling.
pub fn enqueue<T: Into<OpOut>>(
    future: impl Future<Output = Result<T, String>> + Send + 'static,
) -> u64 {
    let id = current_domain()
        .inner
        .next_async_op
        .fetch_add(1, Ordering::Relaxed);
    let future: OpFuture = Box::pin(async move { future.await.map(Into::into) });
    SPAWNS.with(|spawns| spawns.borrow_mut().push((id, future)));
    id
}

pub fn drain_spawns() -> Vec<(u64, OpFuture)> {
    SPAWNS.with(|spawns| spawns.borrow_mut().drain(..).collect())
}

#[macro_export]
macro_rules! __celld_domain_select {
    (
        $first_pattern:pat = $first_future:expr => $first_output:expr,
        $second_pattern:pat = $second_future:expr => $second_output:expr $(,)?
    ) => {{
        let mut first = std::pin::pin!($first_future);
        let mut second = std::pin::pin!($second_future);
        let selected = std::future::poll_fn(|context| {
            if let std::task::Poll::Ready(value) =
                std::future::Future::poll(first.as_mut(), context)
            {
                return std::task::Poll::Ready(futures_util::future::Either::Left(value));
            }
            if let std::task::Poll::Ready(value) =
                std::future::Future::poll(second.as_mut(), context)
            {
                return std::task::Poll::Ready(futures_util::future::Either::Right(value));
            }
            std::task::Poll::Pending
        })
        .await;
        match selected {
            futures_util::future::Either::Left($first_pattern) => $first_output,
            futures_util::future::Either::Right($second_pattern) => $second_output,
        }
    }};
}

pub use crate::__celld_domain_select as select;

pub mod rng {
    use super::*;

    /// One stable derivation node for deterministic consumer streams.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Tree {
        key: u64,
    }

    impl Tree {
        pub fn new(key: u64) -> Self {
            Self { key }
        }

        pub fn derive(&self, label: &str) -> Self {
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            for byte in label.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            Self {
                key: mix(self.key ^ hash),
            }
        }

        pub fn stream(&self) -> Stream {
            Stream::deterministic(Arc::new(Mutex::new(self.stream_state())))
        }

        pub(crate) fn stream_state(&self) -> SplitMix64 {
            SplitMix64 { state: self.key }
        }
    }

    fn mix(mut value: u64) -> u64 {
        value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    #[derive(Debug)]
    pub(crate) struct SplitMix64 {
        state: u64,
    }

    impl SplitMix64 {
        fn next(&mut self) -> u64 {
            self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            mix(self.state)
        }
    }

    enum StreamBackend {
        Production,
        Deterministic(Arc<Mutex<SplitMix64>>),
    }

    /// An RNG stream owned by one labeled domain consumer.
    pub struct Stream {
        backend: StreamBackend,
    }

    impl Stream {
        pub(crate) fn production() -> Self {
            Self {
                backend: StreamBackend::Production,
            }
        }

        pub(crate) fn deterministic(state: Arc<Mutex<SplitMix64>>) -> Self {
            Self {
                backend: StreamBackend::Deterministic(state),
            }
        }
    }

    impl RngCore for Stream {
        fn next_u32(&mut self) -> u32 {
            self.next_u64() as u32
        }

        fn next_u64(&mut self) -> u64 {
            match &self.backend {
                StreamBackend::Production => rand::rngs::OsRng.next_u64(),
                StreamBackend::Deterministic(state) => state.lock().unwrap().next(),
            }
        }

        fn fill_bytes(&mut self, destination: &mut [u8]) {
            match &self.backend {
                StreamBackend::Production => rand::rngs::OsRng.fill_bytes(destination),
                StreamBackend::Deterministic(_) => {
                    let mut offset = 0;
                    while offset < destination.len() {
                        let value = self.next_u64().to_le_bytes();
                        let count = (destination.len() - offset).min(value.len());
                        destination[offset..offset + count].copy_from_slice(&value[..count]);
                        offset += count;
                    }
                }
            }
        }

        fn try_fill_bytes(&mut self, destination: &mut [u8]) -> Result<(), rand::Error> {
            self.fill_bytes(destination);
            Ok(())
        }
    }

    impl CryptoRng for Stream {}
}

#[cfg(all(test, celld_internal_tests))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inapplicable {
    pub reason: String,
}

#[cfg(all(test, celld_internal_tests))]
impl fmt::Display for Inapplicable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.reason)
    }
}

#[cfg(all(test, celld_internal_tests))]
impl std::error::Error for Inapplicable {}

#[cfg(all(test, celld_internal_tests))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskPoll {
    Pending,
    Complete,
}

#[cfg(all(test, celld_internal_tests))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainQuarantine {
    pub tasks: Vec<TaskId>,
    pub timers: Vec<TimerId>,
}

#[cfg(all(test, celld_internal_tests))]
#[derive(Clone)]
pub struct TaskTable {
    inner: Arc<Mutex<BTreeMap<TaskId, TaskEntry>>>,
    quarantined: Arc<AtomicBool>,
}

#[cfg(all(test, celld_internal_tests))]
enum TaskEntry {
    Async {
        future: Pin<Box<dyn Future<Output = ()> + Send>>,
        wake: Arc<TaskWake>,
    },
    Blocking {
        lane: BlockingLane,
        wake: Arc<TaskWake>,
    },
}

#[cfg(all(test, celld_internal_tests))]
impl TaskEntry {
    fn wake(&self) -> &Arc<TaskWake> {
        match self {
            Self::Async { wake, .. } | Self::Blocking { wake, .. } => wake,
        }
    }
}

#[cfg(all(test, celld_internal_tests))]
impl TaskTable {
    fn new(quarantined: Arc<AtomicBool>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(BTreeMap::new())),
            quarantined,
        }
    }

    fn insert_async(&self, id: TaskId, future: Pin<Box<dyn Future<Output = ()> + Send>>) {
        assert!(!self.quarantined.load(Ordering::SeqCst));
        let entry = TaskEntry::Async {
            future,
            wake: Arc::new(TaskWake::ready()),
        };
        assert!(self.inner.lock().unwrap().insert(id, entry).is_none());
    }

    fn insert_blocking(&self, id: TaskId, lane: BlockingLane) {
        assert!(!self.quarantined.load(Ordering::SeqCst));
        let wake = lane.wake.clone().unwrap();
        let entry = TaskEntry::Blocking { lane, wake };
        assert!(self.inner.lock().unwrap().insert(id, entry).is_none());
    }

    pub fn contains(&self, id: &TaskId) -> bool {
        self.inner.lock().unwrap().contains_key(id)
    }

    pub fn is_ready(&self, id: &TaskId) -> bool {
        if self.quarantined.load(Ordering::SeqCst) {
            return false;
        }
        self.inner
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|entry| entry.wake().ready.load(Ordering::SeqCst))
    }

    pub fn ready(&self) -> Vec<TaskId> {
        if self.quarantined.load(Ordering::SeqCst) {
            return Vec::new();
        }
        self.inner
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, entry)| entry.wake().ready.load(Ordering::SeqCst))
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn cancel(&self, id: &TaskId) -> bool {
        if self.quarantined.load(Ordering::SeqCst) {
            return false;
        }
        self.inner.lock().unwrap().remove(id).is_some()
    }

    fn all(&self) -> Vec<TaskId> {
        self.inner.lock().unwrap().keys().cloned().collect()
    }

    fn clear(&self) {
        let entries = std::mem::take(&mut *self.inner.lock().unwrap());
        drop(entries);
    }

    fn poll(&self, domain: &Domain, id: &TaskId) -> Result<TaskPoll, Inapplicable> {
        let mut entry = {
            let mut tasks = self.inner.lock().unwrap();
            let Some(entry) = tasks.remove(id) else {
                return Err(Inapplicable {
                    reason: format!("task {id} does not exist"),
                });
            };
            if !entry.wake().ready.swap(false, Ordering::SeqCst) {
                tasks.insert(id.clone(), entry);
                return Err(Inapplicable {
                    reason: format!("task {id} is not ready"),
                });
            }
            entry
        };

        let outcome = match &mut entry {
            TaskEntry::Async { future, wake } => {
                let waker = Waker::from(wake.clone());
                let mut context = Context::from_waker(&waker);
                domain.enter_task(id.clone(), || future.as_mut().poll(&mut context))
            }
            TaskEntry::Blocking { lane, .. } => match lane.resume()? {
                LaneEvent::Parked => Poll::Pending,
                LaneEvent::Complete => Poll::Ready(()),
            },
        };

        match outcome {
            Poll::Ready(()) => Ok(TaskPoll::Complete),
            Poll::Pending => {
                self.inner.lock().unwrap().insert(id.clone(), entry);
                Ok(TaskPoll::Pending)
            }
        }
    }
}

#[cfg(all(test, celld_internal_tests))]
struct TaskWake {
    ready: AtomicBool,
}

#[cfg(all(test, celld_internal_tests))]
impl TaskWake {
    fn ready() -> Self {
        Self {
            ready: AtomicBool::new(true),
        }
    }
}

#[cfg(all(test, celld_internal_tests))]
impl Wake for TaskWake {
    fn wake(self: Arc<Self>) {
        self.ready.store(true, Ordering::SeqCst);
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.ready.store(true, Ordering::SeqCst);
    }
}

#[cfg(all(test, celld_internal_tests))]
struct BlockingLane {
    resume_tx: Option<std::sync::mpsc::SyncSender<()>>,
    event_rx: Option<std::sync::mpsc::Receiver<LaneEvent>>,
    thread: Option<std::thread::JoinHandle<()>>,
    wake: Option<Arc<TaskWake>>,
}

#[cfg(all(test, celld_internal_tests))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LaneEvent {
    Parked,
    Complete,
}

#[cfg(all(test, celld_internal_tests))]
struct LaneContext {
    resume_rx: std::sync::mpsc::Receiver<()>,
    event_tx: std::sync::mpsc::SyncSender<LaneEvent>,
    wake: Arc<TaskWake>,
}

#[cfg(all(test, celld_internal_tests))]
impl BlockingLane {
    fn new<T, F>(
        domain: Domain,
        id: TaskId,
        operation: F,
        result: tokio::sync::oneshot::Sender<Result<T, TaskPanic>>,
    ) -> Self
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let (resume_tx, resume_rx) = std::sync::mpsc::sync_channel(0);
        let (event_tx, event_rx) = std::sync::mpsc::sync_channel(0);
        let wake = Arc::new(TaskWake::ready());
        let lane_wake = wake.clone();
        let thread = std::thread::Builder::new()
            .name(format!("celld-world-lane-{id}"))
            .spawn(move || {
                let first = resume_rx.recv();
                if first.is_err() {
                    return;
                }
                CURRENT_LANE.with(|current| {
                    *current.borrow_mut() = Some(LaneContext {
                        resume_rx,
                        event_tx: event_tx.clone(),
                        wake: lane_wake,
                    });
                });
                let output =
                    std::panic::catch_unwind(AssertUnwindSafe(|| domain.enter_task(id, operation)))
                        .map_err(TaskPanic::payload);
                let _ = result.send(output);
                let _ = event_tx.send(LaneEvent::Complete);
                CURRENT_LANE.with(|current| {
                    current.borrow_mut().take();
                });
            })
            .expect("spawn deterministic blocking lane");
        Self {
            resume_tx: Some(resume_tx),
            event_rx: Some(event_rx),
            thread: Some(thread),
            wake: Some(wake),
        }
    }

    fn resume(&mut self) -> Result<LaneEvent, Inapplicable> {
        let wake = self.wake.as_ref().unwrap().clone();
        CURRENT_LANE.with(|_| {});
        self.resume_tx
            .as_ref()
            .ok_or_else(|| Inapplicable {
                reason: "blocking lane has already shut down".to_string(),
            })?
            .send(())
            .map_err(|_| Inapplicable {
                reason: "blocking lane stopped before resume".to_string(),
            })?;
        let event = self
            .event_rx
            .as_ref()
            .ok_or_else(|| Inapplicable {
                reason: "blocking lane has already shut down".to_string(),
            })?
            .recv()
            .map_err(|_| Inapplicable {
                reason: "blocking lane stopped without a rendezvous".to_string(),
            })?;
        if event == LaneEvent::Complete {
            if let Some(thread) = self.thread.take() {
                thread.join().map_err(|payload| Inapplicable {
                    reason: TaskPanic::payload(payload).message,
                })?;
            }
        } else {
            wake.ready.store(false, Ordering::SeqCst);
        }
        Ok(event)
    }
}

#[cfg(all(test, celld_internal_tests))]
impl Drop for BlockingLane {
    fn drop(&mut self) {
        // Close both sides before joining. A parked block_on lane then leaves
        // its rendezvous, unwinds its operation, and completes every destructor
        // before the deterministic incarnation teardown returns.
        self.event_rx.take();
        self.resume_tx.take();
        if let Some(thread) = self.thread.take() {
            if let Err(payload) = thread.join() {
                std::panic::resume_unwind(payload);
            }
        }
    }
}

#[cfg(all(test, celld_internal_tests))]
fn block_on_lane<F>(future: F) -> F::Output
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    CURRENT_LANE.with(|current| {
        let mut current = current.borrow_mut();
        let lane = current
            .as_mut()
            .expect("simulation block_on must run inside a deterministic blocking lane");
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let wake = lane.wake.clone();
        spawn(async move {
            let output = future.await;
            let _ = send.send(output);
            wake.wake_by_ref();
        })
        .detach();
        lane.event_tx
            .send(LaneEvent::Parked)
            .expect("World dropped a blocking lane rendezvous");
        if lane.resume_rx.recv().is_err() {
            std::panic::resume_unwind(Box::new(
                "deterministic blocking lane shut down while parked",
            ));
        }
        receive
            .recv()
            .expect("block_on child stopped without an output")
    })
}

#[cfg(all(test, celld_internal_tests))]
#[derive(Clone)]
struct TimerTable {
    inner: Arc<Mutex<BTreeMap<TimerId, TimerEntry>>>,
    quarantined: Arc<AtomicBool>,
}

#[cfg(all(test, celld_internal_tests))]
struct TimerEntry {
    deadline_ms: u64,
    fired: bool,
    waker: Waker,
}

#[cfg(all(test, celld_internal_tests))]
impl TimerTable {
    fn new(quarantined: Arc<AtomicBool>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(BTreeMap::new())),
            quarantined,
        }
    }

    fn insert(&self, id: TimerId, deadline_ms: u64, waker: Waker) {
        assert!(!self.quarantined.load(Ordering::SeqCst));
        assert!(self
            .inner
            .lock()
            .unwrap()
            .insert(
                id,
                TimerEntry {
                    deadline_ms,
                    fired: false,
                    waker,
                },
            )
            .is_none());
    }

    fn poll(&self, id: &TimerId, waker: Waker) -> bool {
        let mut timers = self.inner.lock().unwrap();
        let Some(timer) = timers.get_mut(id) else {
            return true;
        };
        if timer.fired {
            timers.remove(id);
            true
        } else {
            timer.waker = waker;
            false
        }
    }

    fn due(&self, now_ms: u64) -> Vec<TimerId> {
        if self.quarantined.load(Ordering::SeqCst) {
            return Vec::new();
        }
        self.inner
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, timer)| !timer.fired && timer.deadline_ms <= now_ms)
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn fire(&self, id: &TimerId, now_ms: u64) -> Result<(), Inapplicable> {
        let mut timers = self.inner.lock().unwrap();
        let Some(timer) = timers.get_mut(id) else {
            return Err(Inapplicable {
                reason: "timer is not armed".to_string(),
            });
        };
        if timer.deadline_ms > now_ms {
            return Err(Inapplicable {
                reason: format!(
                    "timer is due at {}, but monotonic time is {now_ms}",
                    timer.deadline_ms
                ),
            });
        }
        if timer.fired {
            return Err(Inapplicable {
                reason: "timer already fired".to_string(),
            });
        }
        timer.fired = true;
        timer.waker.wake_by_ref();
        Ok(())
    }

    fn cancel(&self, id: &TimerId) {
        if self.quarantined.load(Ordering::SeqCst) {
            return;
        }
        self.inner.lock().unwrap().remove(id);
    }

    fn all(&self) -> Vec<TimerId> {
        self.inner.lock().unwrap().keys().cloned().collect()
    }

    fn clear(&self) {
        let entries = std::mem::take(&mut *self.inner.lock().unwrap());
        drop(entries);
    }
}

#[cfg(all(test, celld_internal_tests))]
struct SimSleep {
    domain: Domain,
    deadline_ms: u64,
    site: SpawnSite,
    id: Option<TimerId>,
}

#[cfg(all(test, celld_internal_tests))]
impl Future for SimSleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        if self.domain.mono_ms() >= self.deadline_ms && self.id.is_none() {
            return Poll::Ready(());
        }
        let id = match &self.id {
            Some(id) => id.clone(),
            None => {
                let task = current_task_id().expect("a World sleep must belong to a task");
                let id = self.domain.register_timer(
                    task,
                    self.site.clone(),
                    self.deadline_ms,
                    context.waker().clone(),
                );
                self.id = Some(id.clone());
                id
            }
        };
        if self.domain.poll_timer(&id, context.waker().clone()) {
            self.id = None;
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

#[cfg(all(test, celld_internal_tests))]
impl Drop for SimSleep {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            self.domain.cancel_timer(&id);
        }
    }
}
