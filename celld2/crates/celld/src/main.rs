//! Runnable celld2 vertical slice.
//!
//! One actor serializes every event through `celld-logic`; the actor polls its
//! mailbox, timers, and in-flight effect futures together. This is the
//! execution shape required for monotonic lease ticks to fence the node even
//! when a storage operation remains hung, without spawning a task per effect.

use celld2::ownership_store::{now_ms, S3Ownership};
use celld2::runtime::StatelessRuntime;
use celld_logic::{
    on_event, CasGuard, CasOutcome, Config, Effect, Event, Failure, LeaseCasOutcome,
    NodeLeaseRecord, NodeLeaseSpec, OwnerRecord, RequestError, Route, State,
};
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Mutex};

struct MemoryOwnership {
    node: String,
    owners: BTreeMap<String, OwnerRecord>,
    leases: BTreeMap<String, NodeLeaseRecord>,
    next_etag: u64,
}

#[derive(Clone)]
enum Ownership {
    Memory(Arc<Mutex<MemoryOwnership>>),
    S3(Arc<S3Ownership>),
}

impl Ownership {
    async fn read_owner(&self, cell: &str) -> Result<Option<OwnerRecord>, Failure> {
        match self {
            Self::Memory(memory) => Ok(memory.lock().await.owners.get(cell).cloned()),
            Self::S3(s3) => s3.read_owner(cell).await.map_err(|error| {
                eprintln!("celld2 ownership read failed: {error:#}");
                Failure::Definite
            }),
        }
    }

    async fn read_node_lease(&self, owner: &str) -> Result<Option<NodeLeaseRecord>, Failure> {
        match self {
            Self::Memory(memory) => Ok(memory.lock().await.leases.get(owner).cloned()),
            Self::S3(s3) => s3.read_node_lease(owner).await.map_err(|error| {
                eprintln!("celld2 node lease read failed: {error:#}");
                Failure::Definite
            }),
        }
    }

    async fn cas_owner(
        &self,
        cell: &str,
        guard: CasGuard,
        epoch: u64,
    ) -> Result<CasOutcome, Failure> {
        match self {
            Self::Memory(memory) => {
                let mut memory = memory.lock().await;
                let allowed = match guard {
                    CasGuard::Absent => !memory.owners.contains_key(cell),
                    CasGuard::Match(expected) => memory
                        .owners
                        .get(cell)
                        .is_some_and(|owner| owner.etag == expected),
                };
                if allowed {
                    let etag = format!("e{}", memory.next_etag);
                    memory.next_etag += 1;
                    let node = memory.node.clone();
                    memory.owners.insert(
                        cell.into(),
                        OwnerRecord {
                            node: Some(node),
                            epoch,
                            etag,
                        },
                    );
                }
                Ok(if allowed {
                    CasOutcome::Applied
                } else {
                    CasOutcome::Rejected
                })
            }
            Self::S3(s3) => s3.cas_owner(cell, guard, epoch).await.map_err(|error| {
                // Any transport or 5xx failure may have happened after S3
                // committed. The core reconciles by reading the owner again.
                eprintln!("celld2 ownership CAS ambiguous: {error:#}");
                Failure::Ambiguous
            }),
        }
    }

    async fn cas_node_lease(
        &self,
        guard: CasGuard,
        mut record: NodeLeaseRecord,
    ) -> Result<LeaseCasOutcome, Failure> {
        match self {
            Self::Memory(memory) => {
                let mut memory = memory.lock().await;
                let current = memory.leases.get(&record.node);
                let allowed = match guard {
                    CasGuard::Absent => current.is_none(),
                    CasGuard::Match(expected) => {
                        current.is_some_and(|lease| lease.etag == expected)
                    }
                };
                if !allowed {
                    return Ok(LeaseCasOutcome::Rejected);
                }
                let etag = format!("e{}", memory.next_etag);
                memory.next_etag += 1;
                record.etag = etag.clone();
                memory.leases.insert(record.node.clone(), record);
                Ok(LeaseCasOutcome::Applied { etag })
            }
            Self::S3(s3) => s3.cas_node_lease(guard, &record).await.map_err(|error| {
                eprintln!("celld2 node-lease CAS ambiguous: {error:#}");
                Failure::Ambiguous
            }),
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Memory(_) => "memory",
            Self::S3(_) => "s3",
        }
    }
}

enum Message {
    Request {
        cell: String,
        reply: oneshot::Sender<Result<Route, RequestError>>,
    },
    Evict {
        cell: String,
        reply: oneshot::Sender<()>,
    },
    Snapshot {
        reply: oneshot::Sender<String>,
    },
    Health {
        reply: oneshot::Sender<bool>,
    },
}

type EffectFuture = Pin<Box<dyn Future<Output = Event> + Send>>;
type ConnectionFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

#[derive(Clone)]
struct AppHandle {
    tx: mpsc::UnboundedSender<Message>,
    runtime: Option<StatelessRuntime>,
}

impl AppHandle {
    async fn request(&self, cell: String) -> Result<Route, RequestError> {
        let (reply, receive) = oneshot::channel();
        if self.tx.send(Message::Request { cell, reply }).is_err() {
            return Err(RequestError::NodeFenced);
        }
        receive.await.unwrap_or(Err(RequestError::NodeFenced))
    }

    async fn evict(&self, cell: String) {
        let (reply, receive) = oneshot::channel();
        if self.tx.send(Message::Evict { cell, reply }).is_ok() {
            let _ = receive.await;
        }
    }

    async fn snapshot(&self) -> String {
        let (reply, receive) = oneshot::channel();
        if self.tx.send(Message::Snapshot { reply }).is_err() {
            return "{\"error\":\"actor_stopped\"}".into();
        }
        receive
            .await
            .unwrap_or_else(|_| "{\"error\":\"actor_stopped\"}".into())
    }

    async fn healthy(&self) -> bool {
        let (reply, receive) = oneshot::channel();
        if self.tx.send(Message::Health { reply }).is_err() {
            return false;
        }
        receive.await.unwrap_or(false)
    }
}

struct Actor {
    state: State,
    ownership: Ownership,
    pending: BTreeMap<u64, oneshot::Sender<Result<Route, RequestError>>>,
    published: BTreeSet<String>,
    next_request: u64,
    fail_publish_once: bool,
    publishes: u64,
    stops: u64,
    lease_spec: NodeLeaseSpec,
    started_at: Instant,
    fence: mpsc::UnboundedSender<i32>,
}

impl Actor {
    async fn from_environment(
        max_resident: usize,
        fail_publish_once: bool,
        advertise: String,
        fence: mpsc::UnboundedSender<i32>,
    ) -> anyhow::Result<Self> {
        let node = std::env::var("CELLD2_NODE")
            .ok()
            .or_else(|| std::env::var("CELLD_NODE").ok())
            .unwrap_or_else(|| "celld2-local".into());
        let bucket = std::env::var("CELLD2_BUCKET")
            .ok()
            .or_else(|| std::env::var("CELLD_BUCKET").ok());
        let ownership = if let Some(bucket) = bucket {
            Ownership::S3(Arc::new(
                S3Ownership::from_environment(bucket, node.clone()).await?,
            ))
        } else {
            Ownership::Memory(Arc::new(Mutex::new(MemoryOwnership {
                node: node.clone(),
                owners: BTreeMap::new(),
                leases: BTreeMap::new(),
                next_etag: 1,
            })))
        };
        let ttl_ms = std::env::var("CELLD2_TTL_MS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(10_000);
        let lease_spec = NodeLeaseSpec {
            addr: std::env::var("CELLD2_ADVERTISE").unwrap_or(advertise),
            peer_protocol: 2,
            generation: std::env::var("CELLD2_GENERATION")
                .unwrap_or_else(|_| format!("{node}-generation")),
            ttl_ms,
        };
        Ok(Self {
            state: State::new(
                node,
                Config {
                    max_resident,
                    require_node_lease: true,
                },
            ),
            ownership,
            pending: BTreeMap::new(),
            published: BTreeSet::new(),
            next_request: 1,
            fail_publish_once,
            publishes: 0,
            stops: 0,
            lease_spec,
            started_at: Instant::now(),
            fence,
        })
    }

    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Message>) {
        let mut in_flight = FuturesUnordered::new();
        self.drive(
            Event::StartNodeLease {
                now_ms: now_ms(),
                spec: self.lease_spec.clone(),
            },
            &mut in_flight,
        );
        loop {
            tokio::select! {
                message = rx.recv() => {
                    let Some(message) = message else {
                        break;
                    };
                    self.handle_message(message, &mut in_flight);
                }
                Some(event) = in_flight.next(), if !in_flight.is_empty() => {
                    self.drive(event, &mut in_flight);
                }
            }
        }
    }

    fn handle_message(&mut self, message: Message, in_flight: &mut FuturesUnordered<EffectFuture>) {
        match message {
            Message::Request { cell, reply } => {
                let request = self.next_request;
                self.next_request += 1;
                self.pending.insert(request, reply);
                self.drive(Event::Request { request, cell }, in_flight);
            }
            Message::Evict { cell, reply } => {
                self.drive(Event::Evict { cell }, in_flight);
                let _ = reply.send(());
            }
            Message::Snapshot { reply } => {
                let _ = reply.send(self.state_json());
            }
            Message::Health { reply } => {
                let _ = reply.send(self.state.node_authoritative());
            }
        }
    }

    fn drive(&mut self, first: Event, in_flight: &mut FuturesUnordered<EffectFuture>) {
        let mut events = VecDeque::from([first]);
        while let Some(event) = events.pop_front() {
            for effect in on_event(&mut self.state, event) {
                self.execute(effect, &mut events, in_flight);
            }
            self.state.validate().expect("celld2 core invariant");
        }
    }

    fn execute(
        &mut self,
        effect: Effect,
        immediate: &mut VecDeque<Event>,
        in_flight: &mut FuturesUnordered<EffectFuture>,
    ) {
        match effect {
            Effect::ScheduleTimer { timer, at_mono_ms } => {
                let started_at = self.started_at;
                in_flight.push(Box::pin(async move {
                    let current = started_at.elapsed().as_millis() as u64;
                    tokio::time::sleep(std::time::Duration::from_millis(
                        at_mono_ms.saturating_sub(current),
                    ))
                    .await;
                    Event::TimerFired {
                        timer,
                        now_ms: now_ms(),
                        now_mono_ms: started_at.elapsed().as_millis() as u64,
                    }
                }));
            }
            Effect::ReadSelfNodeLease { op } => {
                let ownership = self.ownership.clone();
                let node = self.state.node().to_string();
                let started_at = self.started_at;
                in_flight.push(Box::pin(async move {
                    let result = ownership.read_node_lease(&node).await;
                    Event::SelfNodeLeaseRead {
                        op,
                        now_ms: now_ms(),
                        now_mono_ms: started_at.elapsed().as_millis() as u64,
                        result,
                    }
                }));
            }
            Effect::CasNodeLease { op, guard, record } => {
                let ownership = self.ownership.clone();
                let started_at = self.started_at;
                in_flight.push(Box::pin(async move {
                    let result = ownership.cas_node_lease(guard, record).await;
                    Event::NodeLeaseCasCompleted {
                        op,
                        now_mono_ms: started_at.elapsed().as_millis() as u64,
                        result,
                    }
                }));
            }
            Effect::ReadOwner { op, cell } => {
                let ownership = self.ownership.clone();
                in_flight.push(Box::pin(async move {
                    let result = ownership.read_owner(&cell).await;
                    Event::OwnerRead { op, result }
                }));
            }
            Effect::ReadNodeLease { op, owner, .. } => {
                let ownership = self.ownership.clone();
                in_flight.push(Box::pin(async move {
                    let result = ownership.read_node_lease(&owner).await;
                    Event::NodeLeaseRead {
                        op,
                        now_ms: now_ms(),
                        result,
                    }
                }));
            }
            Effect::CasOwner {
                op,
                cell,
                guard,
                epoch,
                ..
            } => {
                let ownership = self.ownership.clone();
                in_flight.push(Box::pin(async move {
                    let result = ownership.cas_owner(&cell, guard, epoch).await;
                    Event::OwnerCasCompleted { op, result }
                }));
            }
            Effect::Restore { op, .. } => {
                immediate.push_back(Event::RestoreCompleted { op, result: Ok(()) });
            }
            Effect::StartRuntime { op, .. } => {
                immediate.push_back(Event::RuntimeStarted { op, result: Ok(()) });
            }
            Effect::Publish { op, cell, .. } => {
                self.publishes += 1;
                let result = if self.fail_publish_once {
                    self.fail_publish_once = false;
                    Err(Failure::Ambiguous)
                } else {
                    self.published.insert(cell);
                    Ok(())
                };
                immediate.push_back(Event::Published { op, result });
            }
            Effect::StopRuntime { op, cell, .. } => {
                self.stops += 1;
                self.published.remove(&cell);
                immediate.push_back(Event::RuntimeStopped { op });
            }
            Effect::Complete { request, result } => {
                if let Some(reply) = self.pending.remove(&request) {
                    let _ = reply.send(result);
                }
            }
            Effect::Halt { code } => {
                let _ = self.fence.send(code);
            }
        }
    }

    fn state_json(&self) -> String {
        let residents = self
            .state
            .residents()
            .into_iter()
            .map(|cell| format!("{cell:?}"))
            .collect::<Vec<_>>()
            .join(",");
        let published = self
            .published
            .iter()
            .map(|cell| format!("{cell:?}"))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"ownership\":{:?},\"occupied\":{},\"residents\":[{}],\"published\":[{}],\"publishes\":{},\"stops\":{}}}",
            self.ownership.name(),
            self.state.occupied(),
            residents,
            published,
            self.publishes,
            self.stops
        )
    }
}

async fn response(stream: &mut TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    stream
        .write_all(
            format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
}

async fn runtime_response(
    stream: &mut TcpStream,
    worker_response: celld2::js::HttpResponse,
) -> std::io::Result<()> {
    if worker_response.stream.is_some() {
        return response(stream, "501 Not Implemented", "streaming is not wired").await;
    }
    let reason = match worker_response.status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Worker Response",
    };
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\ncontent-length: {}\r\nconnection: close\r\n",
        worker_response.status,
        worker_response.body.len()
    );
    for (name, value) in worker_response.headers {
        head.push_str(&name);
        head.push_str(": ");
        head.push_str(&value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&worker_response.body).await
}

async fn handle(
    mut stream: TcpStream,
    app: AppHandle,
    shutdown: mpsc::UnboundedSender<()>,
) -> std::io::Result<()> {
    let mut input = [0_u8; 8192];
    let read = stream.read(&mut input).await?;
    let request = String::from_utf8_lossy(&input[..read]);
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");

    match path {
        "/js" if app.runtime.is_some() => {
            let runtime = app.runtime.as_ref().expect("checked runtime");
            match runtime
                .fetch(
                    "http://celld2.local/js".into(),
                    "GET".into(),
                    Vec::new(),
                    Vec::new(),
                )
                .await
            {
                Ok(worker_response) => runtime_response(&mut stream, worker_response).await?,
                Err(error) => {
                    response(
                        &mut stream,
                        "500 Internal Server Error",
                        &format!("Worker failed: {error:#}"),
                    )
                    .await?;
                }
            }
        }
        "/health" if app.healthy().await => {
            response(&mut stream, "200 OK", "{\"ok\":true}").await?;
        }
        "/health" => {
            response(&mut stream, "503 Service Unavailable", "{\"ok\":false}").await?;
        }
        "/state" => response(&mut stream, "200 OK", &app.snapshot().await).await?,
        "/shutdown" => {
            response(&mut stream, "200 OK", "{\"ok\":true}").await?;
            let _ = shutdown.send(());
        }
        _ if path.starts_with("/cell/") => {
            let cell = path[6..].to_string();
            match app.request(cell.clone()).await {
                Ok(Route::Local) => {
                    response(
                        &mut stream,
                        "200 OK",
                        &format!("{{\"route\":\"local\",\"cell\":{cell:?}}}"),
                    )
                    .await?;
                }
                Ok(Route::Remote {
                    node,
                    addr,
                    epoch,
                    peer_protocol,
                }) => {
                    response(
                        &mut stream,
                        "307 Temporary Redirect",
                        &format!(
                            "{{\"route\":\"remote\",\"node\":{node:?},\"addr\":{addr:?},\"epoch\":{epoch},\"peer_protocol\":{peer_protocol}}}"
                        ),
                    )
                    .await?;
                }
                Err(error) => {
                    response(
                        &mut stream,
                        "503 Service Unavailable",
                        &format!("{{\"error\":\"{error:?}\"}}"),
                    )
                    .await?;
                }
            }
        }
        _ if path.starts_with("/evict/") => {
            app.evict(path[7..].to_string()).await;
            response(&mut stream, "200 OK", "{\"ok\":true}").await?;
        }
        _ => response(&mut stream, "404 Not Found", "{\"error\":\"not_found\"}").await?,
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let addr = std::env::var("CELLD2_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".into());
    let max_resident = std::env::var("CELLD2_MAX_RESIDENT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(8);
    let fail_publish_once = std::env::var_os("CELLD2_FAIL_PUBLISH_ONCE").is_some();
    let listener = TcpListener::bind(&addr).await?;
    let advertise = listener.local_addr()?.to_string();
    let (tx, rx) = mpsc::unbounded_channel();
    let (fence_tx, mut fence_rx) = mpsc::unbounded_channel();
    let actor =
        Actor::from_environment(max_resident, fail_publish_once, advertise, fence_tx).await?;
    let ownership_name = actor.ownership.name();
    let runtime = if let Ok(script_path) = std::env::var("CELLD2_SCRIPT_PATH") {
        let source = std::fs::read_to_string(&script_path)?;
        let workers = std::env::var("CELLD2_WORKERS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(usize::from)
                    .unwrap_or(1)
            });
        Some(StatelessRuntime::start(
            source,
            workers,
            std::env::var("CELLD2_NODE").unwrap_or_else(|_| "celld2-local".into()),
        )?)
    } else {
        None
    };
    let app = AppHandle { tx, runtime };
    tokio::spawn(actor.run(rx));

    println!(
        "celld2 listening on {} (ownership={ownership_name})",
        listener.local_addr()?
    );
    let (shutdown_tx, mut shutdown_rx) = mpsc::unbounded_channel();
    let mut connections: FuturesUnordered<ConnectionFuture> = FuturesUnordered::new();
    loop {
        tokio::select! {
            connection = listener.accept() => {
                let (stream, _) = connection?;
                let app = app.clone();
                let shutdown = shutdown_tx.clone();
                connections.push(Box::pin(async move {
                    if let Err(error) = handle(stream, app, shutdown).await {
                        eprintln!("celld2 connection failed: {error}");
                    }
                }));
            }
            Some(()) = connections.next(), if !connections.is_empty() => {}
            _ = shutdown_rx.recv() => break,
            code = fence_rx.recv() => {
                std::process::exit(code.unwrap_or(3));
            }
        }
    }
    Ok(())
}
