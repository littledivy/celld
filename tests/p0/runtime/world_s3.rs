// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// S3 runs three shipping node executors in one deterministic World. The peer
// transport is the frozen node-log POST seam. It dispatches the shipping
// codecs and FollowerStore handlers, but it does not model HTTP or PeerAuth.

use crate::actor::{
    Actor, ActivityGuard, ActorIdentity, ActorInput, AdmissionLimits, AppHandle, CompletedEffect,
    Message, DrainPinRegistry, StepOutput, TimerArm, TimerSlot, WebSocketFuture,
};
use crate::asyncrt::{self, Domain, IncarnationId, TaskHandle};
use crate::bucket::{Bucket, StorageBackend};
use crate::conformance_sim_cell_host::{CellOp, ScriptEffect, SimCellHost};
use crate::conformance_sim_store::{OperationClass, SimStore, StoreOpId, StoreStage};
use crate::dead_node_gc::DeadNodeGc;
use crate::host_services::EngineSabotage;
use crate::ltx_repl::{BundleSink as _, LtxRepl, ShipEntry, Shipper as _};
use crate::machine::DEFAULT_MAX_OUTBOUND_WEBSOCKETS;
use crate::node_log::{
    decode_append, encode_tail_resp, AppendReq, AppendResp, Entry, FollowerStore, LogTransport,
    NodeLogManager, OwnLog, SealReq, TailReq,
};
use crate::ownership_store::BucketOwnership;
use crate::peer_auth::PeerAuth;
use crate::wake::{due_scan, WakeFlusher};
use celld_logic::{CasGuard, NodeLeaseRecord, ProofSource, RestoreSpec, Route};
use futures_util::FutureExt as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const WALL_START: i64 = 1_609_459_200_100;
const MONO_START: u64 = 1_000;
const CELL_LOCAL: &str = "Counter:fleet";
const CELL_REMOTE: &str = "Counter:remote";
const CELL_NEW_EPOCH: &str = "Counter:new-epoch";
const DEAD_SESSION: &str = "dead/generation-dead";
const MAX_POLLS: usize = 100_000;
const DESIGN_SHA: &str = "5fb495b07fcfb808ca865a6c0d08cc5f388e2a8b";

fn copy_tree(source: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    for item in std::fs::read_dir(source)? {
        let item = item?;
        let destination = target.join(item.file_name());
        if item.file_type()?.is_dir() {
            copy_tree(&item.path(), &destination)?;
        } else {
            std::fs::copy(item.path(), destination)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Delivery {
    Deliver,
    Duplicate,
    Refuse,
    RateLimited,
    Loss,
    Timeout,
    Delay { ms: u64 },
}

struct PendingPost {
    id: u64,
    origin: String,
    target: String,
    addr: String,
    path: String,
    body: Vec<u8>,
    deadline: Option<Duration>,
    reply: oneshot::Sender<anyhow::Result<bytes::Bytes>>,
}

#[derive(Default)]
struct NetworkState {
    next_id: u64,
    pending: VecDeque<PendingPost>,
    script: VecDeque<Delivery>,
    partitions: BTreeSet<(String, String)>,
    trace: Vec<serde_json::Value>,
}

#[derive(Default)]
struct SimLogNetwork {
    state: Mutex<NetworkState>,
}

impl SimLogNetwork {
    fn script(&self, actions: impl IntoIterator<Item = Delivery>) {
        self.state.lock().unwrap().script.extend(actions);
    }

    fn partition(&self, origin: &str, target: &str) {
        self.state
            .lock()
            .unwrap()
            .partitions
            .insert((origin.to_string(), target.to_string()));
    }

    fn heal(&self, origin: &str, target: &str) {
        self.state
            .lock()
            .unwrap()
            .partitions
            .remove(&(origin.to_string(), target.to_string()));
    }

    fn take_pending(&self) -> Option<(PendingPost, Delivery)> {
        let mut state = self.state.lock().unwrap();
        let post = state.pending.pop_front()?;
        let action = if state
            .partitions
            .contains(&(post.origin.clone(), post.target.clone()))
        {
            Delivery::Loss
        } else {
            state.script.pop_front().unwrap_or(Delivery::Deliver)
        };
        Some((post, action))
    }

    fn record(&self, event: serde_json::Value) {
        self.state.lock().unwrap().trace.push(event);
    }

    fn trace(&self) -> Vec<serde_json::Value> {
        self.state.lock().unwrap().trace.clone()
    }
}

struct SimLogTransport {
    origin: String,
    network: Arc<SimLogNetwork>,
}

impl LogTransport for SimLogTransport {
    fn post<'a>(
        &'a self,
        node: &'a str,
        addr: &'a str,
        path: &'a str,
        body: Vec<u8>,
        deadline: Option<Duration>,
    ) -> std::pin::Pin<Box<dyn Future<Output = anyhow::Result<bytes::Bytes>> + Send + 'a>> {
        let (reply, receive) = oneshot::channel();
        {
            let mut state = self.network.state.lock().unwrap();
            let id = state.next_id;
            state.next_id = state.next_id.saturating_add(1);
            state.pending.push_back(PendingPost {
                id,
                origin: self.origin.clone(),
                target: node.to_string(),
                addr: addr.to_string(),
                path: path.to_string(),
                body,
                deadline,
                reply,
            });
        }
        Box::pin(async move {
            receive
                .await
                .map_err(|_| anyhow::anyhow!("simulation log transport dropped response"))?
        })
    }
}

struct SimNode {
    name: String,
    incarnation: u64,
    alive: bool,
    process_generation: String,
    _directory: Arc<tempfile::TempDir>,
    domain: Domain,
    bucket: Bucket,
    ownership: Arc<BucketOwnership>,
    host: SimCellHost,
    ltx: Arc<LtxRepl>,
    manager: Arc<NodeLogManager>,
    follower: Arc<FollowerStore>,
    actor: Actor,
    actor_out: StepOutput,
    actor_rx: mpsc::UnboundedReceiver<Message>,
    app: AppHandle,
    actor_timers: Vec<TimerArm>,
}

struct FleetWorld {
    seed: u64,
    store: Arc<SimStore>,
    network: Arc<SimLogNetwork>,
    nodes: Vec<SimNode>,
    trace: Vec<serde_json::Value>,
}

impl FleetWorld {
    fn session(&self, index: usize) -> String {
        format!(
            "{}/{}",
            self.nodes[index].name, self.nodes[index].process_generation
        )
    }

    fn new(seed: u64) -> Result<Self, String> {
        Self::new_config(seed, None, false, true, 3)
    }

    fn new_with_sabotage(
        seed: u64,
        sabotage: Option<(usize, EngineSabotage)>,
    ) -> Result<Self, String> {
        Self::new_config(seed, sabotage, false, true, 3)
    }

    fn new_bundle(seed: u64, sabotage: Option<(usize, EngineSabotage)>) -> Result<Self, String> {
        Self::new_config(seed, sabotage, true, true, 3)
    }

    fn new_unstarted(seed: u64) -> Result<Self, String> {
        Self::new_config(seed, None, false, false, 3)
    }

    fn new_sweep(seed: u64, node_count: usize) -> Result<Self, String> {
        Self::new_config(seed, None, false, true, node_count)
    }

    fn new_config(
        seed: u64,
        sabotage: Option<(usize, EngineSabotage)>,
        bundle_mode: bool,
        start_actors: bool,
        node_count: usize,
    ) -> Result<Self, String> {
        if !(2..=3).contains(&node_count) {
            return Err(format!("S3 sweep fleet size {node_count} is outside 2..=3"));
        }
        let store = Arc::new(SimStore::new(3));
        let network = Arc::new(SimLogNetwork::default());
        let mut nodes = Vec::new();
        for ordinal in 0..node_count as u64 {
            let name = format!("node-{}", (b'a' + ordinal as u8) as char);
            let domain = Domain::simulation(
                IncarnationId::new(&name, ordinal),
                seed ^ (ordinal.wrapping_mul(0x9e37_79b9)),
                WALL_START + ordinal as i64 * 7,
                MONO_START,
            );
            if sabotage.is_some_and(|(index, _)| index == ordinal as usize) {
                domain.arm_sabotage(sabotage.unwrap().1);
            }
            let directory = Arc::new(tempfile::tempdir().map_err(|error| error.to_string())?);
            let object_store: Arc<dyn object_store::ObjectStore> =
                Arc::new(store.automatic_node(&name, ordinal));
            let bucket = Bucket::with_stores(
                object_store.clone(),
                object_store.clone(),
                StorageBackend::S3,
                "world-s3".to_string(),
                String::new(),
            );
            let process_generation = format!("s3-key-{ordinal}");
            let ownership = Arc::new(
                BucketOwnership::new(
                    bucket.clone(),
                    bucket.clone(),
                    name.clone(),
                    process_generation.clone(),
                )
                .with_lease_ttl_ms(60_000),
            );
            let host =
                domain.enter(|| SimCellHost::new(directory.path(), object_store, None, 2_000));
            let ltx = host.replication_for_world();
            let transport: Arc<dyn LogTransport> = Arc::new(SimLogTransport {
                origin: name.clone(),
                network: network.clone(),
            });
            let (actor_tx, actor_rx) = mpsc::unbounded_channel();
            let nudge_tx = actor_tx.clone();
            let own_log = Arc::new(OwnLog {
                ownership: ownership.clone(),
                nudge: Box::new(move || {
                    let _ = nudge_tx.send(Message::NudgeNodeLease);
                }),
                write_lock: tokio::sync::Mutex::new(()),
            });
            let manager = Arc::new(NodeLogManager::new_with_transport(
                &format!("{name}/{process_generation}"),
                Arc::new(bucket.clone()),
                own_log,
                ltx.clone(),
                transport,
                bundle_mode,
                celld_logic::log_evict::EvictionPolicy::default(),
            ));
            ltx.set_shipper(manager.clone());
            ltx.set_bundle_sink(manager.clone());
            let follower = Arc::new(FollowerStore::new(
                directory.path(),
                Some(Arc::new(bucket.clone())),
                &name,
            ));
            let (fence_tx, _fence_rx) = mpsc::unbounded_channel();
            let mut actor = domain
                .enter(|| {
                    Actor::from_environment_with_scripted_host(
                        AdmissionLimits {
                            resident: 16,
                            activations: 8,
                            evictions: 4,
                            releases: 8,
                        },
                        false,
                        fence_tx,
                        host.clone(),
                        Some(crate::actor::Ownership::Bucket(ownership.clone())),
                        ActorIdentity {
                            node: name.clone(),
                            advertise: format!("sim://{name}"),
                            region: "test".to_string(),
                        },
                        None,
                    )
                    .now_or_never()
                    .expect("the Actor constructor does not suspend")
                })
                .map_err(|error| format!("construct {name} Actor: {error:#}"))?;
            *actor.node_log.lock().unwrap() = Some(manager.clone());
            actor.lease_spec.ttl_ms = 60_000;
            let (websocket_tx, _websocket_rx) = mpsc::unbounded_channel::<WebSocketFuture>();
            let app = AppHandle {
                tx: actor_tx,
                runtime: None,
                assets: Arc::new(HashMap::new()),
                asset_script: None,
                peer_http: reqwest::Client::new(),
                peer_auth: Arc::new(
                    PeerAuth::new([ordinal as u8 + 1; 32], name.clone())
                        .map_err(|error| error.to_string())?,
                ),
                advertise: format!("sim://{name}"),
                websockets: websocket_tx,
                output_gate: true,
                max_outbound_websockets: DEFAULT_MAX_OUTBOUND_WEBSOCKETS,
                draining: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                fleet_ready: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                public_in_flight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                drain_pins: DrainPinRegistry::default(),
                follower: Some(follower.clone()),
                trust_forwarded_headers: false,
            };
            nodes.push(SimNode {
                name,
                incarnation: ordinal,
                alive: true,
                process_generation,
                _directory: directory,
                domain,
                bucket,
                ownership,
                host,
                ltx,
                manager,
                follower,
                actor,
                actor_out: StepOutput::default(),
                actor_rx,
                app,
                actor_timers: Vec::new(),
            });
        }
        let mut world = Self {
            seed,
            store,
            network,
            nodes,
            trace: Vec::new(),
        };
        if start_actors {
            world.start_actors()?;
        }
        Ok(world)
    }

    fn logical_crash(&mut self, index: usize) -> Result<(usize, usize), String> {
        if !self.nodes[index].alive {
            return Err(format!("{} is already crashed", self.nodes[index].name));
        }
        let name = self.nodes[index].name.clone();
        let incarnation = self.nodes[index].incarnation;
        self.store.quarantine_node(&name, incarnation);
        let quarantine = self.nodes[index].domain.quarantine();
        self.nodes[index].alive = false;
        let result = (quarantine.tasks.len(), quarantine.timers.len());
        self.trace.push(serde_json::json!({
            "event": "logical_crash",
            "node": name,
            "incarnation": incarnation,
            "tasks": result.0,
            "timers": result.1,
        }));
        Ok(result)
    }

    fn restart_node(&mut self, prior: usize, retain_disk: bool) -> Result<usize, String> {
        if self.nodes[prior].alive {
            return Err("restart requires a crashed predecessor".to_string());
        }
        let name = self.nodes[prior].name.clone();
        let incarnation = self.nodes[prior].incarnation.saturating_add(1);
        let resume_generation = self.nodes[prior].process_generation.clone();
        let actor_resume = retain_disk.then_some(resume_generation);
        let (prior_wall_ms, prior_mono_ms) = self.nodes[prior]
            .domain
            .enter(|| (asyncrt::wall_ms(), asyncrt::mono_ms()));
        let restart_delay_ms = if retain_disk { 1_u64 } else { 60_001 };
        let directory = Arc::new(tempfile::tempdir().map_err(|error| error.to_string())?);
        if retain_disk {
            copy_tree(self.nodes[prior]._directory.path(), directory.path())
                .map_err(|error| format!("copy retained disk: {error}"))?;
        }
        let domain = Domain::simulation(
            IncarnationId::new(&name, incarnation),
            self.seed ^ incarnation.wrapping_mul(0xd1b5_4a32),
            prior_wall_ms.saturating_add(restart_delay_ms as i64),
            prior_mono_ms.saturating_add(restart_delay_ms),
        );
        let object_store: Arc<dyn object_store::ObjectStore> =
            Arc::new(self.store.automatic_node(&name, incarnation));
        let bucket = Bucket::with_stores(
            object_store.clone(),
            object_store.clone(),
            StorageBackend::S3,
            "world-s3".to_string(),
            String::new(),
        );
        let process_generation = format!("s3-key-{name}-i{incarnation}");
        let ownership = Arc::new(
            BucketOwnership::new(
                bucket.clone(),
                bucket.clone(),
                name.clone(),
                process_generation.clone(),
            )
            .with_lease_ttl_ms(60_000),
        );
        let host = domain.enter(|| SimCellHost::new(directory.path(), object_store, None, 2_000));
        let ltx = host.replication_for_world();
        let transport: Arc<dyn LogTransport> = Arc::new(SimLogTransport {
            origin: name.clone(),
            network: self.network.clone(),
        });
        let (actor_tx, actor_rx) = mpsc::unbounded_channel();
        let nudge_tx = actor_tx.clone();
        let own_log = Arc::new(OwnLog {
            ownership: ownership.clone(),
            nudge: Box::new(move || {
                let _ = nudge_tx.send(Message::NudgeNodeLease);
            }),
            write_lock: tokio::sync::Mutex::new(()),
        });
        let manager = Arc::new(NodeLogManager::new_with_transport(
            &format!("{name}/{process_generation}"),
            Arc::new(bucket.clone()),
            own_log,
            ltx.clone(),
            transport,
            false,
            celld_logic::log_evict::EvictionPolicy::default(),
        ));
        ltx.set_shipper(manager.clone());
        ltx.set_bundle_sink(manager.clone());
        let follower = Arc::new(FollowerStore::new(
            directory.path(),
            Some(Arc::new(bucket.clone())),
            &name,
        ));
        let (fence_tx, _fence_rx) = mpsc::unbounded_channel();
        let mut actor = domain
            .enter(|| {
                Actor::from_environment_with_scripted_host(
                    AdmissionLimits {
                        resident: 16,
                        activations: 8,
                        evictions: 4,
                        releases: 8,
                    },
                    false,
                    fence_tx,
                    host.clone(),
                    Some(crate::actor::Ownership::Bucket(ownership.clone())),
                    ActorIdentity {
                        node: name.clone(),
                        advertise: format!("sim://{name}"),
                        region: "test".to_string(),
                    },
                    actor_resume,
                )
                .now_or_never()
                .expect("the Actor constructor does not suspend")
            })
            .map_err(|error| format!("construct restarted {name} Actor: {error:#}"))?;
        *actor.node_log.lock().unwrap() = Some(manager.clone());
        actor.lease_spec.ttl_ms = 60_000;
        let (websocket_tx, _websocket_rx) = mpsc::unbounded_channel::<WebSocketFuture>();
        let app = AppHandle {
            tx: actor_tx,
            runtime: None,
            assets: Arc::new(HashMap::new()),
            asset_script: None,
            peer_http: reqwest::Client::new(),
            peer_auth: Arc::new(
                PeerAuth::new([incarnation as u8 + 1; 32], name.clone())
                    .map_err(|error| error.to_string())?,
            ),
            advertise: format!("sim://{name}"),
            websockets: websocket_tx,
            output_gate: true,
            max_outbound_websockets: DEFAULT_MAX_OUTBOUND_WEBSOCKETS,
            draining: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            fleet_ready: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            public_in_flight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            drain_pins: DrainPinRegistry::default(),
            follower: Some(follower.clone()),
            trust_forwarded_headers: false,
        };
        let index = self.nodes.len();
        self.nodes.push(SimNode {
            name: name.clone(),
            incarnation,
            alive: true,
            process_generation,
            _directory: directory,
            domain,
            bucket,
            ownership,
            host,
            ltx,
            manager,
            follower,
            actor,
            actor_out: StepOutput::default(),
            actor_rx,
            app,
            actor_timers: Vec::new(),
        });
        let recovering = self.nodes[index].manager.clone();
        self.run_on(index, "predecessor-recovery", async move {
            recovering.recover_self().await
        })?
        .map_err(|error| format!("recover predecessor before restart: {error:#}"))?;
        self.start_actor(index)?;
        self.trace.push(serde_json::json!({
            "event": "logical_restart",
            "node": name,
            "incarnation": incarnation,
            "disk": if retain_disk { "retained" } else { "lost" },
            "restart_kind": if retain_disk {
                "simulated_clean_reload"
            } else {
                "lost_disk_successor"
            },
        }));
        Ok(index)
    }

    fn start_actors(&mut self) -> Result<(), String> {
        for index in 0..self.nodes.len() {
            self.start_actor(index)?;
        }
        Ok(())
    }

    fn start_actor(&mut self, index: usize) -> Result<(), String> {
        let domain = self.nodes[index].domain.clone();
        domain.enter(|| {
            let node = &mut self.nodes[index];
            node.actor.start(&mut node.actor_out);
        });
        self.run_actor_effects(index)?;
        self.trace.push(serde_json::json!({
            "event": "actor_started",
            "node": self.nodes[index].name,
            "incarnation": self.nodes[index].incarnation,
        }));
        Ok(())
    }

    fn run_actor_effects(&mut self, index: usize) -> Result<(), String> {
        loop {
            let timers = std::mem::take(&mut self.nodes[index].actor_out.timers);
            self.nodes[index].actor_timers.extend(timers);
            let Some(effect) = self.nodes[index].actor_out.effects.pop() else {
                return Ok(());
            };
            let domain = self.nodes[index].domain.clone();
            let mut handle = domain.enter(|| {
                domain.spawn_root(
                    format!("s3/{}/actor-effect", self.nodes[index].name),
                    effect,
                )
            });
            let completed = self.drive_handle(index, &mut handle)?;
            domain.enter(|| {
                let node = &mut self.nodes[index];
                node.actor
                    .step(ActorInput::Completed(completed), &mut node.actor_out);
            });
        }
    }

    fn run_one_actor_effect(&mut self, index: usize) -> Result<bool, String> {
        let timers = std::mem::take(&mut self.nodes[index].actor_out.timers);
        self.nodes[index].actor_timers.extend(timers);
        let Some(effect) = self.nodes[index].actor_out.effects.pop() else {
            return Ok(false);
        };
        let domain = self.nodes[index].domain.clone();
        let mut handle = domain.enter(|| {
            domain.spawn_root(
                format!("s3/{}/actor-effect-one", self.nodes[index].name),
                effect,
            )
        });
        let completed = self.drive_handle(index, &mut handle)?;
        domain.enter(|| {
            let node = &mut self.nodes[index];
            node.actor
                .step(ActorInput::Completed(completed), &mut node.actor_out);
        });
        Ok(true)
    }

    fn spawn_one_actor_effect(
        &mut self,
        index: usize,
        label: &str,
    ) -> Result<TaskHandle<CompletedEffect>, String> {
        let timers = std::mem::take(&mut self.nodes[index].actor_out.timers);
        self.nodes[index].actor_timers.extend(timers);
        let effect = self.nodes[index]
            .actor_out
            .effects
            .pop()
            .ok_or_else(|| format!("{} emitted no Actor effect", self.nodes[index].name))?;
        let domain = self.nodes[index].domain.clone();
        Ok(domain.enter(|| {
            domain.spawn_root(
                format!("s3/{}/actor-effect-{label}", self.nodes[index].name),
                effect,
            )
        }))
    }

    fn finish_actor_effect(
        &mut self,
        index: usize,
        handle: &mut TaskHandle<CompletedEffect>,
    ) -> Result<(), String> {
        let completed = self.drive_handle(index, handle)?;
        let domain = self.nodes[index].domain.clone();
        domain.enter(|| {
            let node = &mut self.nodes[index];
            node.actor
                .step(ActorInput::Completed(completed), &mut node.actor_out);
        });
        Ok(())
    }

    fn collect_actor_timers(&mut self, index: usize) {
        let timers = std::mem::take(&mut self.nodes[index].actor_out.timers);
        self.nodes[index].actor_timers.extend(timers);
    }

    fn drain_actor_mailbox(&mut self, index: usize) -> Result<bool, String> {
        let mut progressed = false;
        while let Ok(message) = self.nodes[index].actor_rx.try_recv() {
            progressed = true;
            let domain = self.nodes[index].domain.clone();
            domain.enter(|| {
                let node = &mut self.nodes[index];
                node.actor
                    .step(ActorInput::Message(message), &mut node.actor_out);
            });
            self.run_actor_effects(index)?;
        }
        Ok(progressed)
    }

    fn step_one_actor_mailbox_without_effects(&mut self, index: usize) -> Result<(), String> {
        let message = self.nodes[index]
            .actor_rx
            .try_recv()
            .map_err(|error| format!("actor mailbox was empty: {error}"))?;
        let domain = self.nodes[index].domain.clone();
        domain.enter(|| {
            let node = &mut self.nodes[index];
            node.actor
                .step(ActorInput::Message(message), &mut node.actor_out);
        });
        Ok(())
    }

    fn drive_actor_call<T: Send + 'static>(
        &mut self,
        index: usize,
        mut handle: TaskHandle<T>,
    ) -> Result<T, String> {
        let mut idle_advances = 0_u8;
        for _ in 0..MAX_POLLS {
            let domain = self.nodes[index].domain.clone();
            if let Some(result) = domain.enter(|| (&mut handle).now_or_never()) {
                return result.map_err(|panic| panic.to_string());
            }
            let mut progressed = self.drain_actor_mailbox(index)?;
            if self.deliver_one()? {
                progressed = true;
            }
            let ready = domain.tasks().ready();
            for task in ready {
                domain.poll_task(&task).map_err(|error| error.to_string())?;
                progressed = true;
            }
            if !progressed {
                if idle_advances < 4 {
                    idle_advances += 1;
                    let name = self.nodes[index].name.clone();
                    self.advance_node_by_name(&name, 2_500)?;
                    continue;
                }
                return Err(format!(
                    "actor call on {} stalled; timers={:?}, pending_posts={}",
                    self.nodes[index].name,
                    domain.due_timers(),
                    self.network.state.lock().unwrap().pending.len(),
                ));
            }
            idle_advances = 0;
        }
        Err(format!(
            "actor call on node {index} exceeded {MAX_POLLS} polls"
        ))
    }

    fn route(&mut self, index: usize, cell: &str) -> Result<crate::actor::Routed, String> {
        let app = self.nodes[index].app.clone();
        let cell = cell.to_string();
        let domain = self.nodes[index].domain.clone();
        let handle = domain.enter(|| {
            domain.spawn_root(format!("s3/{}/route", self.nodes[index].name), async move {
                app.request(cell).await
            })
        });
        self.drive_actor_call(index, handle)?
            .map_err(|error| format!("route failed: {error:?}"))
    }

    fn invalidate_remote(
        &mut self,
        index: usize,
        cell: &str,
        node: &str,
        epoch: u64,
    ) -> Result<(), String> {
        let app = self.nodes[index].app.clone();
        let cell = cell.to_string();
        let node = node.to_string();
        let domain = self.nodes[index].domain.clone();
        let handle = domain.enter(|| {
            domain.spawn_root(
                format!("s3/{}/invalidate-remote", self.nodes[index].name),
                async move { app.invalidate_remote(cell, node, epoch).await },
            )
        });
        self.drive_actor_call(index, handle)
    }

    fn actor_healthy(&mut self, index: usize) -> Result<bool, String> {
        let app = self.nodes[index].app.clone();
        let domain = self.nodes[index].domain.clone();
        let handle = domain.enter(|| {
            domain.spawn_root(
                format!("s3/{}/health", self.nodes[index].name),
                async move { app.healthy().await },
            )
        });
        self.drive_actor_call(index, handle)
    }

    fn drive_handle<T: Send + 'static>(
        &mut self,
        index: usize,
        handle: &mut TaskHandle<T>,
    ) -> Result<T, String> {
        let mut idle_advances = 0_u8;
        for _ in 0..MAX_POLLS {
            let domain = self.nodes[index].domain.clone();
            if let Some(result) = domain.enter(|| (&mut *handle).now_or_never()) {
                return result.map_err(|panic| panic.to_string());
            }
            // A node-log write nudges the Actor and waits for the resulting
            // lease CAS. Drive that mailbox while the log task is pending,
            // exactly as the production executor does concurrently.
            let mut progressed = self.drain_actor_mailbox(index)?;
            if self.deliver_one()? {
                progressed = true;
            }
            let ready = domain.tasks().ready();
            for task in ready {
                domain.poll_task(&task).map_err(|error| error.to_string())?;
                progressed = true;
            }
            if !progressed {
                if idle_advances < 4 {
                    idle_advances += 1;
                    let name = self.nodes[index].name.clone();
                    self.advance_node_by_name(&name, 2_500)?;
                    continue;
                }
                return Err(format!(
                    "task {} on {} stalled; timers={:?}, store={:?}",
                    handle.id(),
                    self.nodes[index].name,
                    domain.due_timers(),
                    self.store.pending(),
                ));
            }
            idle_advances = 0;
        }
        Err(format!("task on node {index} exceeded {MAX_POLLS} polls"))
    }

    /// Open an activity guard on a node, inside that node's domain.
    ///
    /// The guard registers a drain pin, and the pin's age is measured from the
    /// domain clock, so opening one from outside the domain has no clock to
    /// read. Every caller goes through here rather than reaching for
    /// `nodes[index].app` directly.
    fn activity(&self, index: usize, request: u64, cell: String) -> ActivityGuard {
        let domain = self.nodes[index].domain.clone();
        domain.enter(|| self.nodes[index].app.activity(request, cell))
    }

    fn run_on<T, F>(&mut self, index: usize, label: &str, future: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let domain = self.nodes[index].domain.clone();
        let mut handle = domain
            .enter(|| domain.spawn_root(format!("s3/{}/{label}", self.nodes[index].name), future));
        self.drive_handle(index, &mut handle)
    }

    fn deliver_one(&mut self) -> Result<bool, String> {
        let Some((post, action)) = self.network.take_pending() else {
            return Ok(false);
        };
        let event = serde_json::json!({
            "event": "log_transport",
            "id": post.id,
            "origin": post.origin,
            "target": post.target,
            "addr": post.addr,
            "path": post.path,
            "bytes": post.body.len(),
            "deadline_ms": post.deadline.map(|value| value.as_millis() as u64),
            "action": action,
        });
        self.network.record(event.clone());
        self.trace.push(event);
        let result = match action {
            Delivery::Deliver => self.dispatch_post(&post)?,
            Delivery::Duplicate => {
                let first = self.dispatch_post(&post)?;
                let _duplicate = self.dispatch_post(&post)?;
                first
            }
            Delivery::Refuse if post.path == "/__log/append" => Ok(bytes::Bytes::from(
                serde_json::to_vec(&AppendResp { ok: false, end: 0 }).unwrap(),
            )),
            Delivery::Refuse => Err(anyhow::anyhow!("simulated peer refusal")),
            Delivery::RateLimited => Err(anyhow::anyhow!("simulated peer answered 429")),
            Delivery::Loss => Err(anyhow::anyhow!("simulated peer request lost")),
            Delivery::Timeout => {
                let wait = post.deadline.unwrap_or(Duration::from_secs(10));
                self.advance_node_by_name(&post.origin, wait.as_millis() as u64 + 1)?;
                Err(anyhow::anyhow!("simulated peer request timed out"))
            }
            Delivery::Delay { ms } => {
                self.advance_node_by_name(&post.target, ms)?;
                self.dispatch_post(&post)?
            }
        };
        let _ = post.reply.send(result);
        Ok(true)
    }

    fn dispatch_post(
        &mut self,
        post: &PendingPost,
    ) -> Result<anyhow::Result<bytes::Bytes>, String> {
        let index = self
            .nodes
            .iter()
            .rposition(|node| node.alive && node.name == post.target)
            .ok_or_else(|| format!("unknown simulated log target {}", post.target))?;
        let follower = self.nodes[index].follower.clone();
        let path = post.path.clone();
        let body = post.body.clone();
        let future = async move {
            match path.as_str() {
                "/__log/append" => {
                    let request = decode_append(&body)?;
                    Ok(bytes::Bytes::from(serde_json::to_vec(
                        &follower.append(request).await,
                    )?))
                }
                "/__log/seal" => {
                    let request: SealReq = serde_json::from_slice(&body)?;
                    Ok(bytes::Bytes::from(serde_json::to_vec(
                        &follower.seal(&request).await?,
                    )?))
                }
                "/__log/tail" => {
                    let request: TailReq = serde_json::from_slice(&body)?;
                    Ok(bytes::Bytes::from(encode_tail_resp(
                        &follower.tail(&request),
                    )))
                }
                other => Err(anyhow::anyhow!("unknown simulated log path {other}")),
            }
        };
        let result = self.run_on(index, "follower-handler", future)?;
        if post.path == "/__log/append" {
            let request = decode_append(&post.body).map_err(|error| error.to_string())?;
            let persisted = self.nodes[index]
                ._directory
                .path()
                .join("peerlog")
                .join(&request.leader)
                .join("state.json")
                .is_file();
            self.trace.push(serde_json::json!({
                "event": "follower_before_reply",
                "target": post.target,
                "leader": request.leader,
                "epoch": request.epoch,
                "truncate_to": request.truncate_to,
                "sequences": request.entries.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
                "state_persisted": persisted,
            }));
        }
        Ok(result)
    }

    fn advance_node_by_name(&mut self, node: &str, ms: u64) -> Result<(), String> {
        let target = self
            .nodes
            .iter()
            .rev()
            .find(|candidate| candidate.alive && candidate.name == node)
            .ok_or_else(|| format!("unknown node {node}"))?;
        let (wall_ms, mono_ms) = target
            .domain
            .enter(|| (asyncrt::wall_ms(), asyncrt::mono_ms()));
        target.domain.set_clock(
            wall_ms.saturating_add(ms as i64),
            mono_ms.saturating_add(ms),
        );
        for timer in target.domain.due_timers() {
            target
                .domain
                .fire_timer(&timer)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn maintain(&mut self, index: usize) -> Result<(), String> {
        let manager = self.nodes[index].manager.clone();
        self.run_on(index, "maintain", async move { manager.maintain().await })?
            .map_err(|error| format!("maintain: {error:#}"))
    }

    fn put_node_lease(&mut self, index: usize) -> Result<(), String> {
        let ownership = self.nodes[index].ownership.clone();
        let name = self.nodes[index].name.clone();
        let generation = self.nodes[index].process_generation.clone();
        let now = self.nodes[index].domain.enter(asyncrt::wall_ms) as u64;
        self.run_on(index, "seed-node-lease", async move {
            let mut stamped = None;
            ownership
                .cas_node_lease(
                    CasGuard::Absent,
                    &NodeLeaseRecord {
                        node: name.clone(),
                        addr: format!("sim://{name}"),
                        expires_ms: now + 60_000,
                        peer_protocol: crate::peer_auth::PROTOCOL_VERSION,
                        generation,
                        log_state: None,
                        etag: String::new(),
                    },
                    &mut stamped,
                )
                .await
        })?
        .map(|_| ())
        .map_err(|error| error.to_string())
    }

    fn ensure_leases(&mut self) -> Result<(), String> {
        for index in 0..self.nodes.len() {
            let ownership = self.nodes[index].ownership.clone();
            let name = self.nodes[index].name.clone();
            let existing = self
                .run_on(index, "read-node-lease", async move {
                    ownership.read_node_lease(&name).await
                })?
                .map_err(|error| error.to_string())?;
            if existing.is_none() {
                self.put_node_lease(index)?;
            }
        }
        Ok(())
    }

    fn set_owner(&mut self, index: usize, cell: &str, epoch: u64) -> Result<(), String> {
        let ownership = self.nodes[index].ownership.clone();
        let cell = cell.to_string();
        let guard = {
            let reader = self.nodes[0].ownership.clone();
            let read_cell = cell.clone();
            match self
                .run_on(0, "read-owner", async move {
                    reader.read_owner(&read_cell).await
                })?
                .map_err(|error| error.to_string())?
            {
                Some(record) => CasGuard::Match(record.etag),
                None => CasGuard::Absent,
            }
        };
        let outcome = self
            .run_on(index, "set-owner", async move {
                ownership.cas_owner(&cell, guard, epoch).await
            })?
            .map_err(|error| error.to_string())?;
        if outcome != celld_logic::CasOutcome::Applied {
            return Err("owner CAS was rejected".to_string());
        }
        Ok(())
    }

    fn activate_direct(&mut self, index: usize, cell: &str, epoch: u64) -> Result<(), String> {
        let host = self.nodes[index].host.clone();
        let cell_owned = cell.to_string();
        self.run_on(index, "activate-direct", async move {
            host.restore_cell(
                &cell_owned,
                &RestoreSpec {
                    epoch,
                    fresh: true,
                    took_over: false,
                    resume_local: false,
                    prior: None,
                },
            )
            .await?;
            host.start_cell(cell_owned.clone(), epoch, true).await?;
            host.publish_cell(&cell_owned, epoch)?;
            anyhow::Ok(())
        })?
        .map_err(|error| error.to_string())
    }

    fn write_direct(&mut self, index: usize, cell: &str, epoch: u64) -> Result<u64, String> {
        let host = self.nodes[index].host.clone();
        let cell = cell.to_string();
        match self
            .run_on(index, "write-direct", async move {
                host.execute_op(&cell, epoch, CellOp::Write { rows: 1 })
                    .await
            })?
            .map_err(|error| error.to_string())?
        {
            ScriptEffect::Mutation { position, .. } => Ok(position),
            effect => Err(format!("write returned {effect:?}")),
        }
    }

    fn read_direct(&mut self, index: usize, cell: &str, epoch: u64) -> Result<Vec<String>, String> {
        let host = self.nodes[index].host.clone();
        let cell = cell.to_string();
        match self
            .run_on(index, "read-direct", async move {
                host.execute_op(&cell, epoch, CellOp::Read).await
            })?
            .map_err(|error| error.to_string())?
        {
            ScriptEffect::Read { tags, .. } => Ok(tags),
            effect => Err(format!("read returned {effect:?}")),
        }
    }

    fn await_durable(
        &mut self,
        index: usize,
        cell: &str,
        epoch: u64,
        position: u64,
    ) -> Result<(u64, ProofSource), String> {
        let host = self.nodes[index].host.clone();
        let cell = cell.to_string();
        self.run_on(index, "await-durable", async move {
            host.await_durable(&cell, epoch, position).await
        })?
        .map_err(|error| error.to_string())
    }

    fn complete_held_prefix(&mut self, prefix: &str) -> Result<(), String> {
        let pending: Vec<_> = self
            .store
            .pending()
            .into_iter()
            .filter(|operation| {
                operation
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with(prefix))
            })
            .collect();
        for operation in pending {
            match operation.class {
                OperationClass::Put
                | OperationClass::Delete
                | OperationClass::Copy
                | OperationClass::MultipartInit
                | OperationClass::MultipartPart
                | OperationClass::MultipartComplete
                | OperationClass::MultipartAbort => {
                    for stage in [
                        StoreStage::BodyAccepted,
                        StoreStage::Committed,
                        StoreStage::ResponseDelivered,
                    ] {
                        if self.store.apply(&operation.id, stage.clone()).is_err() {
                            continue;
                        }
                    }
                }
                OperationClass::Get => {
                    self.store.apply(&operation.id, StoreStage::HeadDelivered)?;
                    self.store.apply(&operation.id, StoreStage::BodyDelivered)?;
                }
                OperationClass::ListPage => {
                    self.store
                        .apply(&operation.id, StoreStage::ListPageDelivered)?;
                }
                OperationClass::ListDelimiter => {
                    self.store.apply(&operation.id, StoreStage::HeadDelivered)?;
                }
            }
        }
        Ok(())
    }

    fn record_json(&mut self, index: usize, session: &str) -> Result<serde_json::Value, String> {
        let bucket = self.nodes[index].bucket.clone();
        let (node, generation) = session.split_once('/').unwrap_or((session, ""));
        let key = format!("nodes/{node}.json");
        let generation = generation.to_string();
        let value = self
            .run_on(index, "read-record-json", async move {
                let (bytes, _) = bucket
                    .get(&key)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("missing {key}"))?;
                let wire: serde_json::Value = serde_json::from_slice(&bytes)?;
                anyhow::ensure!(
                    generation.is_empty()
                        || wire["ownership_index_generation"] == generation.as_str(),
                    "{key} carries a different generation"
                );
                wire.get("log")
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("{key} has no folded log"))
            })?
            .map_err(|error| error.to_string())?;
        Ok(value)
    }

    fn put_record_json(
        &mut self,
        index: usize,
        session: &str,
        value: serde_json::Value,
    ) -> Result<(), String> {
        let bucket = self.nodes[index].bucket.clone();
        let (node, generation) = session.split_once('/').unwrap_or((session, ""));
        let key = format!("nodes/{node}.json");
        let node = node.to_string();
        let generation = generation.to_string();
        self.run_on(index, "put-record-json", async move {
            let mut wire = match bucket.get(&key).await? {
                Some((bytes, _)) => serde_json::from_slice::<serde_json::Value>(&bytes)?,
                None => serde_json::json!({
                    "node": node,
                    "expires_ms": 0,
                    "addr": "",
                    "probe_public_key": "simulated-dead-node",
                    "peer_protocol": crate::peer_auth::PROTOCOL_VERSION,
                    "ownership_index_generation": generation,
                }),
            };
            if !generation.is_empty() {
                wire["ownership_index_generation"] = generation.into();
            }
            wire["log"] = value;
            bucket.put(&key, serde_json::to_vec(&wire)?).await
        })?
        .map_err(|error| error.to_string())
    }

    fn rewrite_record_state(
        &mut self,
        index: usize,
        session: &str,
        state: &str,
    ) -> Result<(), String> {
        let bucket = self.nodes[index].bucket.clone();
        let (node, generation) = session.split_once('/').unwrap_or((session, ""));
        let key = format!("nodes/{node}.json");
        let generation = generation.to_string();
        let state = state.to_ascii_lowercase();
        self.run_on(index, "rewrite-record-state", async move {
            let (bytes, token) = bucket
                .get(&key)
                .await?
                .ok_or_else(|| anyhow::anyhow!("missing {key}"))?;
            let mut record: serde_json::Value = serde_json::from_slice(&bytes)?;
            anyhow::ensure!(
                generation.is_empty()
                    || record["ownership_index_generation"] == generation.as_str(),
                "{key} carries a different generation"
            );
            record["log"]["state"] = serde_json::Value::String(state);
            anyhow::ensure!(
                bucket
                    .put_cas(&key, serde_json::to_vec(&record)?, Some(&token))
                    .await?
                    .is_some(),
                "record state CAS lost"
            );
            anyhow::Ok(())
        })?
        .map_err(|error| error.to_string())
    }

    fn put_object(
        &mut self,
        index: usize,
        key: impl Into<String>,
        body: Vec<u8>,
    ) -> Result<(), String> {
        let bucket = self.nodes[index].bucket.clone();
        let key = key.into();
        self.run_on(
            index,
            "put-object",
            async move { bucket.put(&key, body).await },
        )?
        .map_err(|error| error.to_string())
    }

    fn object_exists(&mut self, index: usize, key: impl Into<String>) -> Result<bool, String> {
        let bucket = self.nodes[index].bucket.clone();
        let key = key.into();
        self.run_on(index, "object-exists", async move {
            bucket.get(&key).await.map(|object| object.is_some())
        })?
        .map_err(|error| error.to_string())
    }

    fn covered_txid(&mut self, index: usize, cell: &str, epoch: u64) -> Result<u64, String> {
        let ltx = self.nodes[index].ltx.clone();
        let cell = cell.to_string();
        self.run_on(index, "covered-txid", async move {
            ltx.covered_txid(&cell, epoch).await
        })
    }

    fn follower_tail(&mut self, index: usize, leader: &str) -> Result<Vec<Entry>, String> {
        let follower = self.nodes[index].follower.clone();
        let leader = leader.to_string();
        self.run_on(index, "follower-tail", async move {
            follower.tail(&TailReq { leader }).entries
        })
    }

    fn drive_background_until(
        &mut self,
        index: usize,
        condition: impl Fn(&Self) -> bool,
    ) -> Result<(), String> {
        let mut idle = 0_u8;
        for _ in 0..MAX_POLLS {
            if condition(self) {
                return Ok(());
            }
            let domain = self.nodes[index].domain.clone();
            let mut progressed = self.deliver_one()?;
            for task in domain.tasks().ready() {
                domain.poll_task(&task).map_err(|error| error.to_string())?;
                progressed = true;
            }
            if progressed {
                idle = 0;
            } else if idle < 8 {
                idle += 1;
                let name = self.nodes[index].name.clone();
                self.advance_node_by_name(&name, 2_500)?;
            } else {
                return Err(format!(
                    "background condition stalled on {} with {:?}",
                    self.nodes[index].name,
                    self.store.pending()
                ));
            }
        }
        Err(format!(
            "background condition exceeded poll limit on {}; healthy={}; pending={:?}; keys={:?}",
            self.nodes[index].name,
            self.nodes[index].manager.healthy(),
            self.store.pending(),
            self.store
                .snapshot()
                .objects()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        ))
    }

    fn trace_hash(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(DESIGN_SHA.as_bytes());
        hasher.update(self.seed.to_le_bytes());
        for event in self.trace.iter().chain(self.network.trace().iter()) {
            hasher.update(serde_json::to_vec(event).unwrap());
            hasher.update(*b"\n");
        }
        format!("{:x}", hasher.finalize())
    }
}

fn fleet_proof_scenario(
    seed: u64,
    sabotage: Option<EngineSabotage>,
) -> Result<(String, serde_json::Value), String> {
    let mut world = FleetWorld::new_with_sabotage(seed, sabotage.map(|fault| (0, fault)))?;
    world.ensure_leases()?;
    world.maintain(0)?;
    if !world.nodes[0].manager.healthy() {
        return Err("ensemble did not recruit".to_string());
    }
    world.set_owner(0, CELL_LOCAL, 1)?;
    world.activate_direct(0, CELL_LOCAL, 1)?;
    world
        .store
        .hold_prefix("node-a", 0, format!("cells/{CELL_LOCAL}/"));
    let position = world.write_direct(0, CELL_LOCAL, 1)?;
    let (_, source) = world.await_durable(0, CELL_LOCAL, 1, position)?;
    if source != ProofSource::Fleet {
        return Err(format!("proof source was {source:?}"));
    }
    let session = world.session(0);
    let record = world.record_json(0, &session)?;
    let persisted = [1_usize, 2].into_iter().all(|index| {
        world.nodes[index]
            ._directory
            .path()
            .join(format!("peerlog/{session}/state.json"))
            .is_file()
    });
    if !persisted {
        return Err("fleet proof preceded follower persistence".to_string());
    }
    world.trace.push(serde_json::json!({
        "event": "proof_released",
        "cell": CELL_LOCAL,
        "position": position,
        "source": "fleet",
        "record_active": record["active"],
    }));
    Ok((world.trace_hash(), record))
}

fn record_value(epoch: u64, ensemble: &[&str], state: &str, active: bool) -> serde_json::Value {
    let state = state.to_ascii_lowercase();
    serde_json::json!({
        "epoch": epoch,
        "ensemble": ensemble,
        "tiered": 0,
        "state": state,
        "active": active,
    })
}

fn bundle_bytes(cell: &str, epoch: u64, txid: u64, marker: u8) -> Vec<u8> {
    celld_ltx::bundle::encode(&[celld_ltx::bundle::BundleEntry {
        cell: cell.to_string(),
        cell_epoch: epoch,
        txid,
        bytes: valid_ltx(txid, marker),
    }])
    .unwrap()
}

fn valid_ltx(txid: u64, marker: u8) -> Vec<u8> {
    use celld_ltx::ltx::{Header, HEADER_FLAG_NO_CHECKSUM, VERSION};
    celld_ltx::ltx::encode_file(
        &Header {
            version: VERSION,
            flags: HEADER_FLAG_NO_CHECKSUM,
            page_size: 512,
            commit: 1,
            min_txid: celld_ltx::TXID(txid),
            max_txid: celld_ltx::TXID(txid),
            timestamp: 0,
            pre_apply_checksum: 0,
            wal_offset: 0,
            wal_size: 0,
            wal_salt1: 0,
            wal_salt2: 0,
            node_id: 0,
        },
        &[(1, vec![marker; 512])],
        0,
    )
    .unwrap()
}

fn capture_credit_flag_scenario(
    seed: u64,
    sabotage: Option<EngineSabotage>,
) -> Result<(bool, String), String> {
    let mut world = FleetWorld::new_with_sabotage(seed, sabotage.map(|fault| (0, fault)))?;
    world.ensure_leases()?;
    world.maintain(0)?;
    let manager = world.nodes[0].manager.clone();
    let entries = vec![ShipEntry {
        cell: "Counter:capture".to_string(),
        epoch: 1,
        txid: 1,
        bytes: vec![0x53; 64],
    }];
    let shipped = world.run_on(
        0,
        "direct-ship",
        async move { manager.ship(&entries, 0).await },
    )?;
    if shipped != Some(1) {
        return Err(format!("direct fleet batch returned {shipped:?}"));
    }
    let in_flight = world.nodes[0].manager.batch_in_flight_for_world();
    crate::ltx_repl::Shipper::batch_credited(world.nodes[0].manager.as_ref());
    if world.nodes[0].manager.batch_in_flight_for_world() {
        return Err("credit did not clear the in-flight flag".to_string());
    }
    Ok((in_flight, world.trace_hash()))
}

fn follower_seal_scenario(seed: u64, sabotage: bool) -> Result<(bool, String), String> {
    let fault = sabotage.then_some((1, EngineSabotage::AcceptAppendPastSeal));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    world.put_record_json(0, DEAD_SESSION, record_value(4, &["node-b"], "Open", true))?;
    let follower = world.nodes[1].follower.clone();
    let first = world.run_on(1, "append-before-seal", async move {
        follower
            .append(AppendReq {
                leader: DEAD_SESSION.to_string(),
                epoch: 4,
                truncate_to: 0,
                entries: vec![Entry {
                    seq: 1,
                    cell: "Counter:sealed".to_string(),
                    cell_epoch: 1,
                    txid: 1,
                    bytes: vec![1],
                }],
            })
            .await
    })?;
    if !first.ok {
        return Err("initial follower append was refused".to_string());
    }
    let follower = world.nodes[1].follower.clone();
    world
        .run_on(1, "seal-follower", async move {
            follower
                .seal(&SealReq {
                    leader: DEAD_SESSION.to_string(),
                    epoch: 4,
                })
                .await
        })?
        .map_err(|error| error.to_string())?;
    let follower = world.nodes[1].follower.clone();
    let second = world.run_on(1, "append-after-seal", async move {
        follower
            .append(AppendReq {
                leader: DEAD_SESSION.to_string(),
                epoch: 4,
                truncate_to: 0,
                entries: vec![Entry {
                    seq: 2,
                    cell: "Counter:sealed".to_string(),
                    cell_epoch: 1,
                    txid: 2,
                    bytes: vec![2],
                }],
            })
            .await
    })?;
    world.trace.push(serde_json::json!({
        "event": "append_after_seal",
        "accepted": second.ok,
    }));
    Ok((second.ok, world.trace_hash()))
}

fn fragment_gc_scenario(seed: u64, sabotage: bool) -> Result<(bool, String), String> {
    let fault = sabotage.then_some((1, EngineSabotage::CollectOpenFragment));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    world.put_record_json(0, DEAD_SESSION, record_value(8, &["node-b"], "Open", true))?;
    let follower = world.nodes[1].follower.clone();
    let appended = world.run_on(1, "append-open-fragment", async move {
        follower
            .append(AppendReq {
                leader: DEAD_SESSION.to_string(),
                epoch: 8,
                truncate_to: 0,
                entries: vec![Entry {
                    seq: 1,
                    cell: "Counter:fragment".to_string(),
                    cell_epoch: 1,
                    txid: 1,
                    bytes: vec![8],
                }],
            })
            .await
    })?;
    if !appended.ok {
        return Err("open fragment append was refused".to_string());
    }
    let entry = world.nodes[1]
        ._directory
        .path()
        .join(format!("peerlog/{DEAD_SESSION}/1.entry"));
    let follower = world.nodes[1].follower.clone();
    world.run_on(
        1,
        "fragment-gc",
        async move { follower.gc_fragments().await },
    )?;
    let retained = entry.is_file();
    world.trace.push(serde_json::json!({
        "event": "open_fragment_after_gc",
        "retained": retained,
    }));
    Ok((retained, world.trace_hash()))
}

fn bundle_credit_scenario(seed: u64, sabotage: bool) -> Result<(bool, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::SkipBundleCreditRecordRead));
    let mut world = FleetWorld::new_bundle(seed, fault)?;
    world.ensure_leases()?;
    world.maintain(0)?;
    let session = world.session(0);
    world.rewrite_record_state(0, &session, "Sealed")?;
    let manager = world.nodes[0].manager.clone();
    let credited = world.run_on(0, "bundle-credit", async move {
        manager
            .put_bundle(vec![celld_ltx::bundle::BundleEntry {
                cell: "Counter:bundle-credit".to_string(),
                cell_epoch: 1,
                txid: 1,
                bytes: vec![1; 32],
            }])
            .await
    })?;
    world.trace.push(serde_json::json!({
        "event": "bundle_credit_after_seal",
        "credited": credited,
    }));
    Ok((credited, world.trace_hash()))
}

fn bundle_gc_scenario(seed: u64, sabotage: bool) -> Result<(bool, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::DeleteUncoveredBundle));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    let key = format!("log/{}/bundle/e1-00000000.ltxb", world.session(0));
    world.put_object(
        0,
        key.clone(),
        bundle_bytes("Counter:uncovered", 1, 1, 0x71),
    )?;
    let manager = world.nodes[0].manager.clone();
    world
        .run_on(0, "bundle-gc", async move { manager.gc_bundles().await })?
        .map_err(|error| error.to_string())?;
    let retained = world.object_exists(0, key)?;
    world.trace.push(serde_json::json!({
        "event": "uncovered_bundle_after_gc",
        "retained": retained,
    }));
    Ok((retained, world.trace_hash()))
}

fn graceful_seal_scenario(seed: u64, sabotage: bool) -> Result<(String, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::GracefulSealUsesCreditedCoverage));
    let mut world = FleetWorld::new_bundle(seed, fault)?;
    world.ensure_leases()?;
    world.maintain(0)?;
    let manager = world.nodes[0].manager.clone();
    let credited = world.run_on(0, "bundle-before-close", async move {
        manager
            .put_bundle(vec![celld_ltx::bundle::BundleEntry {
                cell: "Counter:close".to_string(),
                cell_epoch: 1,
                txid: 1,
                bytes: vec![0x43; 32],
            }])
            .await
    })?;
    if !credited {
        return Err("open-record bundle did not credit".to_string());
    }
    let manager = world.nodes[0].manager.clone();
    world.run_on(0, "graceful-close", async move {
        manager.close_gracefully().await
    })?;
    let session = world.session(0);
    let state = world.record_json(0, &session)?["state"]
        .as_str()
        .unwrap()
        .to_string();
    world.trace.push(serde_json::json!({
        "event": "graceful_close_record",
        "state": state,
    }));
    Ok((state, world.trace_hash()))
}

fn recovery_bundle_scenario(seed: u64, sabotage: bool) -> Result<(u64, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::FilterRecoveryBundlesByRecordEpoch));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    world.put_record_json(0, DEAD_SESSION, record_value(2, &[], "Open", false))?;
    world.put_object(
        0,
        format!("log/{DEAD_SESSION}/bundle/e1-00000000.ltxb"),
        bundle_bytes("Counter:old-bundle", 1, 1, 0x11),
    )?;
    world.put_object(
        0,
        format!("log/{DEAD_SESSION}/bundle/e2-00000001.ltxb"),
        bundle_bytes("Counter:new-bundle", 1, 1, 0x22),
    )?;
    let manager = world.nodes[0].manager.clone();
    world
        .run_on(0, "recover-all-bundles", async move {
            manager.recover(DEAD_SESSION).await
        })?
        .map_err(|error| error.to_string())?;
    let covered = world.covered_txid(0, "Counter:old-bundle", 1)?;
    world.trace.push(serde_json::json!({
        "event": "old_epoch_bundle_recovered",
        "covered": covered,
    }));
    Ok((covered, world.trace_hash()))
}

fn current_session_reopen_scenario(seed: u64) -> Result<(serde_json::Value, String), String> {
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    // Seed the live session through its in-process folded slot. A direct
    // bucket mutation would violate the lease's single-writer contract and
    // deliberately invalidate the Actor's CAS guard.
    let prior = celld_logic::log_tier::LogRecord {
        state: celld_logic::log_tier::LogState::Open,
        epoch: 5,
        ensemble: BTreeSet::new(),
        tiered: 0,
    };
    world.nodes[0]
        .ownership
        .set_own_log(Some(crate::node_log::log_to_wire(&prior, false)));
    world.maintain(0)?;
    let session = world.session(0);
    let record = world.record_json(0, &session)?;
    world.trace.push(serde_json::json!({
        "event": "current_session_reopen",
        "epoch": record["epoch"],
        "state": record["state"],
    }));
    Ok((record, world.trace_hash()))
}

fn amnesiac_loss_scenario(seed: u64, sabotage: bool) -> Result<(bool, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::SealAmnesiacWithoutLossRecord));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    world.ensure_leases()?;
    world.put_record_json(
        0,
        DEAD_SESSION,
        record_value(3, &["node-b", "node-c"], "Open", true),
    )?;
    let manager = world.nodes[0].manager.clone();
    world
        .run_on(0, "recover-amnesiac", async move {
            manager.recover(DEAD_SESSION).await
        })?
        .map_err(|error| error.to_string())?;
    let loss = world.object_exists(0, format!("log/{DEAD_SESSION}.e3.loss.json"))?;
    let record = world.record_json(0, DEAD_SESSION)?;
    if record["state"] != "sealed" {
        return Err(format!("amnesiac recovery left record {record}"));
    }
    world.trace.push(serde_json::json!({
        "event": "amnesiac_recovery",
        "loss_record": loss,
    }));
    Ok((loss, world.trace_hash()))
}

/// Repeat the S3 fragment-retention and amnesia-policy scenarios. These
/// scenarios run in separate policy Worlds, so they do not claim to share the
/// physical crash image exercised by S5b.
pub(crate) fn s5b_policy_scenarios_repeat_exactly() -> Result<String, String> {
    let scenarios = [
        (
            "fragment-retained",
            true,
            fragment_gc_scenario(0x5b_5101, false)?,
            fragment_gc_scenario(0x5b_5101, false)?,
        ),
        (
            "fragment-collected-tooth",
            false,
            fragment_gc_scenario(0x5b_5102, true)?,
            fragment_gc_scenario(0x5b_5102, true)?,
        ),
        (
            "amnesia-loss-recorded",
            true,
            amnesiac_loss_scenario(0x5b_5103, false)?,
            amnesiac_loss_scenario(0x5b_5103, false)?,
        ),
        (
            "amnesia-loss-record-tooth",
            false,
            amnesiac_loss_scenario(0x5b_5104, true)?,
            amnesiac_loss_scenario(0x5b_5104, true)?,
        ),
    ];
    let mut hasher = Sha256::new();
    for (label, expected, first, second) in scenarios {
        if first != second {
            return Err(format!(
                "S5b {label} policy trace did not repeat exactly: {first:?} != {second:?}"
            ));
        }
        if first.0 != expected {
            return Err(format!(
                "S5b {label} policy returned {}, expected {expected}",
                first.0
            ));
        }
        hasher.update(label.as_bytes());
        hasher.update([u8::from(first.0)]);
        hasher.update(first.1.as_bytes());
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn takeover_interlock_scenario(seed: u64, sabotage: bool) -> Result<(u64, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::SkipTakeoverInterlock));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    world.put_record_json(0, DEAD_SESSION, record_value(7, &[], "Open", false))?;
    world.put_object(
        0,
        format!("log/{DEAD_SESSION}/bundle/e7-00000000.ltxb"),
        bundle_bytes("Counter:interlock-marker", 1, 1, 0x77),
    )?;
    world.put_object(
        0,
        "cells/Counter:takeover/own.json",
        serde_json::to_vec(&serde_json::json!({
            "node": "dead",
            "epoch": 1,
        }))
        .map_err(|error| error.to_string())?,
    )?;
    let routed = world.route(0, "Counter:takeover")?;
    if routed.route != Route::Local {
        return Err(format!("takeover routed as {:?}", routed.route));
    }
    let covered = world.covered_txid(0, "Counter:interlock-marker", 1)?;
    world.trace.push(serde_json::json!({
        "event": "takeover_interlock_marker",
        "covered": covered,
    }));
    Ok((covered, world.trace_hash()))
}

fn bucket_c1_scenario(seed: u64, sabotage: bool) -> Result<(bool, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::SkipBucketProofOwnershipRead));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    world.ensure_leases()?;
    world.maintain(0)?;
    let routed = world.route(0, CELL_LOCAL)?;
    if routed.route != Route::Local {
        return Err(format!("local gate setup routed as {:?}", routed.route));
    }
    let activity = world.activity(0, routed.request, CELL_LOCAL.to_string());
    let position = world.write_direct(0, CELL_LOCAL, 1)?;
    world.network.script([Delivery::Loss, Delivery::Loss]);

    let app = world.nodes[0].app.clone();
    let request = routed.request;
    let domain = world.nodes[0].domain.clone();
    let gate = domain.enter(|| {
        domain.spawn_root("s3/node-a/bucket-c1-gate", async move {
            app.gate_write(request, position).await
        })
    });
    domain
        .poll_task(gate.id())
        .map_err(|error| error.to_string())?;
    world.step_one_actor_mailbox_without_effects(0)?;
    if !world.run_one_actor_effect(0)? {
        return Err("gate did not emit AwaitDurable".to_string());
    }
    let bucket_proof = world.nodes[0]
        .host
        .take_observations()
        .into_iter()
        .any(|observation| {
            matches!(
                observation,
                crate::conformance_sim_cell_host::HostObservation::DurabilityProof {
                    source: Some(ref source),
                    ..
                } if source == "Bucket"
            )
        });
    if !bucket_proof {
        return Err("gate did not select the bucket proof lane".to_string());
    }
    if world.nodes[0].actor_out.effects.is_empty() {
        return Err("bucket proof did not emit the C1 ownership read".to_string());
    }
    world.set_owner(1, CELL_LOCAL, 2)?;
    world.run_actor_effects(0)?;
    let result = world.drive_actor_call(0, gate)?;
    let released = result.is_ok();
    world.trace.push(serde_json::json!({
        "event": "bucket_c1_after_takeover",
        "released": released,
        "position": position,
    }));
    drop(activity);
    let _ = world.drain_actor_mailbox(0)?;
    Ok((released, world.trace_hash()))
}

fn releasing_accounting_scenario(seed: u64, sabotage: bool) -> Result<(usize, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::SuppressReleasingDecrement));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    world.ensure_leases()?;
    let routed = world.route(0, "Counter:drain")?;
    let activity = world.activity(0, routed.request, "Counter:drain".to_string());
    drop(activity);
    world.drain_actor_mailbox(0)?;
    world.nodes[0]
        .app
        .tx
        .send(Message::ReleaseAll)
        .map_err(|_| "actor stopped before ReleaseAll".to_string())?;
    world.drain_actor_mailbox(0)?;
    let app = world.nodes[0].app.clone();
    let domain = world.nodes[0].domain.clone();
    let handle = domain.enter(|| {
        domain.spawn_root(
            "s3/node-a/drain-status",
            async move { app.drain_status().await },
        )
    });
    let status = world.drive_actor_call(0, handle)?;
    world.trace.push(serde_json::json!({
        "event": "drain_status",
        "occupied": status.occupied,
        "releasing": status.releasing,
    }));
    Ok((status.releasing, world.trace_hash()))
}

fn observe_epoch_scenario(seed: u64, sabotage: bool) -> Result<(bool, String), String> {
    let fault = sabotage.then_some((0, EngineSabotage::SkipObserveLogEpoch));
    let mut world = FleetWorld::new_with_sabotage(seed, fault)?;
    world.ensure_leases()?;
    world.maintain(0)?;
    world.set_owner(0, CELL_LOCAL, 1)?;
    world.activate_direct(0, CELL_LOCAL, 1)?;

    let first = world.write_direct(0, CELL_LOCAL, 1)?;
    let (_, source) = world
        .await_durable(0, CELL_LOCAL, 1, first)
        .map_err(|error| format!("first proof: {error}"))?;
    if source != ProofSource::Fleet {
        return Err(format!("first proof was {source:?}"));
    }
    world
        .drive_background_until(0, |world| world.nodes[0].ltx.all_shipped_tiered())
        .map_err(|error| format!("first tiering: {error}"))?;

    // A failed batch advances the old ledger's covered sequence and degrades
    // the ensemble. The per-cell bucket path covers that write before the
    // manager is allowed to reopen at the next log epoch.
    let prefix = format!("cells/{CELL_LOCAL}/");
    world.store.hold_prefix("node-a", 0, &prefix);
    world.network.script([Delivery::Loss, Delivery::Loss]);
    let second = world.write_direct(0, CELL_LOCAL, 1)?;
    let host = world.nodes[0].host.clone();
    let domain = world.nodes[0].domain.clone();
    let mut bucket_wait = domain.enter(|| {
        domain.spawn_root("s3/node-a/degrade-bucket-wait", async move {
            host.await_durable(CELL_LOCAL, 1, second).await
        })
    });
    world
        .drive_background_until(0, |world| {
            !world.nodes[0].manager.healthy()
                && world.store.pending().iter().any(|operation| {
                    operation
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with(&prefix))
                })
        })
        .map_err(|error| format!("degrade window: {error}"))?;
    world.store.release_prefix("node-a", 0, &prefix);
    world.complete_held_prefix(&prefix)?;
    let (_, source) = world
        .drive_handle(0, &mut bucket_wait)?
        .map_err(|error| error.to_string())?;
    if source != ProofSource::Bucket || world.nodes[0].manager.healthy() {
        return Err(format!(
            "degrade setup produced source={source:?}, healthy={}",
            world.nodes[0].manager.healthy()
        ));
    }
    world
        .drive_background_until(0, |world| world.nodes[0].ltx.all_shipped_tiered())
        .map_err(|error| format!("second tiering: {error}"))?;
    world.maintain(0)?;
    let session = world.session(0);
    let record = world.record_json(0, &session)?;
    if record["epoch"] != 2 || record["state"] != "open" {
        return Err(format!("reconfiguration did not open epoch two: {record}"));
    }

    // Use a fresh cell so the new epoch's batch has one frame. The log ledger
    // is node-wide: a stale covered_seq from the prior epoch would truncate
    // this sole frame even though it belongs to a different cell.
    world.set_owner(0, CELL_NEW_EPOCH, 1)?;
    world.activate_direct(0, CELL_NEW_EPOCH, 1)?;
    let new_prefix = format!("cells/{CELL_NEW_EPOCH}/");
    world.store.hold_prefix("node-a", 0, &new_prefix);
    let third = world.write_direct(0, CELL_NEW_EPOCH, 1)?;
    let (_, source) = world
        .await_durable(0, CELL_NEW_EPOCH, 1, third)
        .map_err(|error| {
            format!(
                "third proof: {error}; trace={}",
                serde_json::to_string(&world.trace).unwrap()
            )
        })?;
    if source != ProofSource::Fleet {
        return Err(format!("post-reconfigure proof was {source:?}"));
    }
    let retained = world
        .follower_tail(1, &session)?
        .into_iter()
        .chain(world.follower_tail(2, &session)?)
        .any(|entry| entry.cell == CELL_NEW_EPOCH);
    world.trace.push(serde_json::json!({
        "event": "new_epoch_follower_tail",
        "record_epoch": record["epoch"],
        "txid": third,
        "retained": retained,
    }));
    world.store.release_prefix("node-a", 0, &new_prefix);
    world.complete_held_prefix(&new_prefix)?;
    Ok((retained, world.trace_hash()))
}

fn r2_crash_before_seal_scenario(seed: u64) -> Result<(Vec<String>, String), String> {
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    let routed = world.route(0, "Counter:r2")?;
    if routed.route != Route::Local {
        return Err("R2 origin did not route locally".to_string());
    }
    let activity = world.activity(0, routed.request, "Counter:r2".to_string());
    let position = world.write_direct(0, "Counter:r2", 1)?;
    let expected = world.read_direct(0, "Counter:r2", 1)?;
    let prefix = "cells/Counter:r2/";
    world.store.hold_prefix("node-a", 0, prefix);

    let app = world.nodes[0].app.clone();
    let request = routed.request;
    let domain = world.nodes[0].domain.clone();
    let mut gate = domain.enter(|| {
        domain.spawn_root("s3/r2/gate", async move {
            app.gate_write(request, position).await
        })
    });
    domain
        .poll_task(gate.id())
        .map_err(|error| error.to_string())?;
    world.step_one_actor_mailbox_without_effects(0)?;
    if !world.run_one_actor_effect(0)? {
        return Err("R2 gate did not start a durability effect".to_string());
    }
    let late = world
        .store
        .pending()
        .into_iter()
        .find(|operation| {
            operation
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with(prefix) && key.ends_with(".ltx"))
        })
        .ok_or_else(|| "R2 did not retain the late LTX operation".to_string())?;
    world
        .store
        .apply(&late.id, StoreStage::BodyAccepted)
        .map_err(|error| format!("R2 accept late LTX: {error}"))?;
    drop(activity);
    world.logical_crash(0)?;
    world
        .store
        .apply(&late.id, StoreStage::Committed)
        .map_err(|error| format!("R2 commit late LTX: {error}"))?;
    world
        .store
        .apply(&late.id, StoreStage::ResponseLost)
        .map_err(|error| format!("R2 lose late response: {error}"))?;
    let _ = world.nodes[0].domain.enter(|| (&mut gate).now_or_never());

    world.nodes[1]
        .domain
        .set_clock(WALL_START + 60_001, MONO_START + 1);
    if world.route(1, "Counter:r2")?.route != Route::Local {
        return Err("R2 successor did not take over".to_string());
    }
    let epoch = world.nodes[1]
        .host
        .published_epoch_for_test("Counter:r2")
        .map_err(|error| error.to_string())?;
    let restored = world.read_direct(1, "Counter:r2", epoch)?;
    if restored != expected {
        return Err(format!(
            "R2 successor restored {restored:?}, expected {expected:?}"
        ));
    }
    world.trace.push(serde_json::json!({
        "event": "r2_crash_before_seal",
        "late_operation": late.id,
        "restored": restored,
    }));
    Ok((restored, world.trace_hash()))
}

fn r3_full_prefix_restore_scenario(seed: u64) -> Result<(bool, String), String> {
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    if world.route(0, "Counter:r3")?.route != Route::Local {
        return Err("R3 origin did not route locally".to_string());
    }
    let first = world.write_direct(0, "Counter:r3", 1)?;
    world.await_durable(0, "Counter:r3", 1, first)?;
    let second = world.write_direct(0, "Counter:r3", 1)?;
    world.await_durable(0, "Counter:r3", 1, second)?;
    let served = world.read_direct(0, "Counter:r3", 1)?;

    world.nodes[1]
        .domain
        .set_clock(WALL_START + 60_001, MONO_START + 1);
    if world.route(1, "Counter:r3")?.route != Route::Local {
        return Err("R3 first restorer did not take over".to_string());
    }
    let node_b_epoch = world.nodes[1]
        .host
        .published_epoch_for_test("Counter:r3")
        .map_err(|error| error.to_string())?;
    if world.read_direct(1, "Counter:r3", node_b_epoch)? != served {
        return Err("R3 first restorer did not serve the listed cut".to_string());
    }
    let seal_key = "cells/Counter:r3/ltx/e1.seal.json";
    if world.object_exists(1, seal_key)? {
        return Err("R3 restore recreated the retired epoch seal".to_string());
    }

    // A stale old owner can still upload after the first restore. The row was
    // never acknowledged by the new owner, so its later visibility is an
    // allowed indeterminate outcome. The next restore must read the full
    // contiguous prefix because a recovered ACKed tail has the same shape.
    let stale = world.write_direct(0, "Counter:r3", 1)?;
    world.await_durable(0, "Counter:r3", 1, stale)?;
    let stale_rows = world.read_direct(0, "Counter:r3", 1)?;
    if stale_rows.len() <= served.len() {
        return Err("R3 stale upload did not add a test row".to_string());
    }
    if world.object_exists(0, seal_key)? {
        return Err("R3 stale upload recreated the retired epoch seal".to_string());
    }

    world.nodes[2]
        .domain
        .set_clock(WALL_START + 120_010, MONO_START + 2);
    if world.route(2, "Counter:r3")?.route != Route::Local {
        return Err("R3 second restorer did not take over".to_string());
    }
    let node_c_epoch = world.nodes[2]
        .host
        .published_epoch_for_test("Counter:r3")
        .map_err(|error| error.to_string())?;
    let final_rows = world.read_direct(2, "Counter:r3", node_c_epoch)?;
    let full_prefix = final_rows == stale_rows && final_rows != served;
    let epoch_seal_absent = !world.object_exists(2, seal_key)?;
    world.trace.push(serde_json::json!({
        "event": "r3_full_prefix_restore",
        "served": served,
        "stale": stale_rows,
        "final": final_rows,
        "epoch_seal_absent": epoch_seal_absent,
    }));
    Ok((full_prefix, world.trace_hash()))
}

fn r4_takeover_rejects_ack_without_epoch_seal_scenario(
    seed: u64,
) -> Result<(bool, String), String> {
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    let routed = world.route(0, "Counter:r4")?;
    let activity = world.activity(0, routed.request, "Counter:r4".to_string());
    let position = world.write_direct(0, "Counter:r4", 1)?;
    let expected = world.read_direct(0, "Counter:r4", 1)?;
    let app = world.nodes[0].app.clone();
    let request = routed.request;
    let domain = world.nodes[0].domain.clone();
    let gate = domain.enter(|| {
        domain.spawn_root("s3/r4/gate", async move {
            app.gate_write(request, position).await
        })
    });
    domain
        .poll_task(gate.id())
        .map_err(|error| error.to_string())?;
    world.step_one_actor_mailbox_without_effects(0)?;
    world.run_one_actor_effect(0)?;
    world.set_owner(1, "Counter:r4", 2)?;
    let seal_key = "cells/Counter:r4/ltx/e1.seal.json";
    let reset_wrote_seal = world.object_exists(0, seal_key)?;
    world.run_actor_effects(0)?;
    let result = world.drive_actor_call(0, gate)?;
    if result.is_ok() {
        return Err("R4 orphaned write unexpectedly acknowledged".to_string());
    }
    drop(activity);
    world.drain_actor_mailbox(0)?;
    let reset_wrote_seal_after_reset = world.object_exists(0, seal_key)?;
    if world.route(1, "Counter:r4")?.route != Route::Local {
        return Err("R4 next restorer did not route locally".to_string());
    }
    let epoch = world.nodes[1]
        .host
        .published_epoch_for_test("Counter:r4")
        .map_err(|error| error.to_string())?;
    let restored = world.read_direct(1, "Counter:r4", epoch)?;
    let restorer_wrote_seal = world.object_exists(1, seal_key)?;
    let preserved = !reset_wrote_seal
        && !reset_wrote_seal_after_reset
        && !restorer_wrote_seal
        && restored == expected;
    world.trace.push(serde_json::json!({
        "event": "r4_takeover_without_epoch_seal",
        "reset_wrote_seal": reset_wrote_seal,
        "reset_wrote_seal_after_reset": reset_wrote_seal_after_reset,
        "restorer_wrote_seal": restorer_wrote_seal,
        "restored": restored,
    }));
    Ok((preserved, world.trace_hash()))
}

fn start_node_lease_to_pending_cas(
    world: &mut FleetWorld,
    index: usize,
) -> Result<(TaskHandle<CompletedEffect>, StoreOpId), String> {
    let domain = world.nodes[index].domain.clone();
    domain.enter(|| {
        let node = &mut world.nodes[index];
        node.actor.start(&mut node.actor_out);
    });

    let mut read = world.spawn_one_actor_effect(index, "lease-read")?;
    domain
        .poll_task(read.id())
        .map_err(|error| error.to_string())?;
    let lease_key = format!("nodes/{}.json", world.nodes[index].name);
    let read_op = world
        .store
        .pending()
        .into_iter()
        .find(|operation| {
            operation.class == OperationClass::Get
                && operation.key.as_deref() == Some(lease_key.as_str())
        })
        .ok_or_else(|| format!("initial lease read did not reach {lease_key}"))?;
    world
        .store
        .apply(&read_op.id, StoreStage::HeadDelivered)
        .map_err(|error| format!("complete initial lease read: {error}"))?;
    world.finish_actor_effect(index, &mut read)?;

    let cas = world.spawn_one_actor_effect(index, "lease-cas")?;
    domain
        .poll_task(cas.id())
        .map_err(|error| error.to_string())?;
    let cas_op = world
        .store
        .pending()
        .into_iter()
        .find(|operation| {
            operation.class == OperationClass::Put
                && operation.key.as_deref() == Some(lease_key.as_str())
        })
        .ok_or_else(|| format!("initial lease CAS did not reach {lease_key}"))?;
    Ok((cas, cas_op.id))
}

fn settle_store_mutation(store: &SimStore, operation: &StoreOpId) -> Result<(), String> {
    for stage in [
        StoreStage::BodyAccepted,
        StoreStage::Committed,
        StoreStage::ResponseDelivered,
    ] {
        store.apply(operation, stage)?;
    }
    Ok(())
}

fn bug_1_fence_anchor_scenario(seed: u64) -> Result<(u64, String), String> {
    let mut world = FleetWorld::new_unstarted(seed)?;
    let lease_key = "nodes/node-a.json";
    world.store.hold_prefix("node-a", 0, lease_key);
    let (mut cas, operation) = start_node_lease_to_pending_cas(&mut world, 0)?;

    // The sampled lease is 60 seconds, but the actual create returns after a
    // 40-second store round trip. The real Actor must retain the sampled
    // monotonic deadline instead of extending it from this completion.
    world.nodes[0]
        .domain
        .set_clock(WALL_START + 40_000, MONO_START + 40_000);
    settle_store_mutation(&world.store, &operation)?;
    world.finish_actor_effect(0, &mut cas)?;
    world.collect_actor_timers(0);
    let fence_at = world.nodes[0]
        .actor_timers
        .iter()
        .find(|arm| matches!(arm.slot, TimerSlot::NodeLeaseFence))
        .map(|arm| arm.at_mono_ms)
        .ok_or_else(|| "BUG-1 acquisition did not arm a fence".to_string())?;
    world.store.release_prefix("node-a", 0, lease_key);
    world.run_actor_effects(0)?;
    if !world.actor_healthy(0)? {
        return Err("BUG-1 valid delayed acquisition did not become authoritative".to_string());
    }
    world.trace.push(serde_json::json!({
        "event": "bug_1_fence_anchor",
        "cas_completion_mono_ms": MONO_START + 40_000,
        "fence_at_mono_ms": fence_at,
    }));
    Ok((fence_at, world.trace_hash()))
}

fn bug_2_late_renewal_scenario(seed: u64) -> Result<(bool, String), String> {
    let mut world = FleetWorld::new(seed)?;
    let renew = world.nodes[0]
        .actor_timers
        .iter()
        .find(|arm| matches!(arm.slot, TimerSlot::NodeLeaseRenew))
        .cloned()
        .ok_or_else(|| "BUG-2 setup has no renewal timer".to_string())?;
    let lease_key = "nodes/node-a.json";
    world.store.hold_prefix("node-a", 0, lease_key);
    let renew_elapsed = renew.at_mono_ms.saturating_sub(MONO_START);
    world.nodes[0]
        .domain
        .set_clock(WALL_START + renew_elapsed as i64, renew.at_mono_ms);
    let domain = world.nodes[0].domain.clone();
    domain.enter(|| {
        let node = &mut world.nodes[0];
        node.actor
            .step(ActorInput::TimerFired(renew.timer), &mut node.actor_out);
    });
    let mut effect = world.spawn_one_actor_effect(0, "late-renewal")?;
    domain
        .poll_task(effect.id())
        .map_err(|error| error.to_string())?;
    let operation = world
        .store
        .pending()
        .into_iter()
        .find(|operation| {
            operation.class == OperationClass::Put && operation.key.as_deref() == Some(lease_key)
        })
        .ok_or_else(|| "BUG-2 renewal did not submit its lease CAS".to_string())?;

    // Commit the renewal after the prior authority expired. The store can
    // contain the newer record, but the shipping Actor must fence instead of
    // resurrecting its local authority behind a peer takeover.
    world.nodes[0]
        .domain
        .set_clock(WALL_START + 60_005, MONO_START + 60_005);
    settle_store_mutation(&world.store, &operation.id)?;
    world.store.release_prefix("node-a", 0, lease_key);
    world.finish_actor_effect(0, &mut effect)?;
    world.run_actor_effects(0)?;
    let fenced = !world.actor_healthy(0)?;
    let record: serde_json::Value = serde_json::from_slice(
        &world
            .store
            .snapshot()
            .object(lease_key)
            .ok_or_else(|| "BUG-2 committed lease record disappeared".to_string())?,
    )
    .map_err(|error| error.to_string())?;
    world.trace.push(serde_json::json!({
        "event": "bug_2_late_renewal",
        "record_expires_ms": record["expires_ms"],
        "actor_fenced": fenced,
    }));
    Ok((fenced, world.trace_hash()))
}

fn bug_3_expired_initial_acquisition_scenario(seed: u64) -> Result<(bool, String), String> {
    let mut world = FleetWorld::new_unstarted(seed)?;
    let lease_key = "nodes/node-a.json";
    world.store.hold_prefix("node-a", 0, lease_key);
    let (mut cas, operation) = start_node_lease_to_pending_cas(&mut world, 0)?;
    world.nodes[0]
        .domain
        .set_clock(WALL_START + 60_005, MONO_START + 60_005);
    settle_store_mutation(&world.store, &operation)?;
    world.finish_actor_effect(0, &mut cas)?;
    world.collect_actor_timers(0);
    let has_retry = world.nodes[0]
        .actor_timers
        .iter()
        .any(|arm| matches!(arm.slot, TimerSlot::NodeLeaseRenew));
    let has_fence = world.nodes[0]
        .actor_timers
        .iter()
        .any(|arm| matches!(arm.slot, TimerSlot::NodeLeaseFence));
    world.store.release_prefix("node-a", 0, lease_key);
    let authoritative = world.actor_healthy(0)?;
    world.trace.push(serde_json::json!({
        "event": "bug_3_expired_initial_acquisition",
        "authoritative": authoritative,
        "retry_armed": has_retry,
        "fence_armed": has_fence,
    }));
    Ok((
        !authoritative && has_retry && !has_fence,
        world.trace_hash(),
    ))
}

fn bug_4_failed_initial_acquisition_scenario(seed: u64) -> Result<(bool, String), String> {
    let mut world = FleetWorld::new_unstarted(seed)?;
    let lease_key = "nodes/node-a.json";
    world.store.hold_prefix("node-a", 0, lease_key);
    let (mut cas, operation) = start_node_lease_to_pending_cas(&mut world, 0)?;
    world.store.apply(&operation, StoreStage::RejectedEarly)?;
    world
        .store
        .apply(&operation, StoreStage::ResponseDelivered)?;
    world.finish_actor_effect(0, &mut cas)?;
    // Bucket maps a transport rejection to an ambiguous conditional write, so
    // the shipping adapter first performs its exact-generation read-back.
    // That read proves the create absent and only then arms BUG-4's retry.
    world.store.release_prefix("node-a", 0, lease_key);
    world.run_actor_effects(0)?;
    world.collect_actor_timers(0);
    if world.actor_healthy(0)? {
        return Err("BUG-4 failed acquisition unexpectedly installed authority".to_string());
    }
    let retry = world.nodes[0]
        .actor_timers
        .iter()
        .rev()
        .find(|arm| matches!(arm.slot, TimerSlot::NodeLeaseRenew))
        .cloned()
        .ok_or_else(|| "BUG-4 failed acquisition did not arm a retry".to_string())?;
    world.nodes[0].domain.set_clock(
        WALL_START + retry.at_mono_ms.saturating_sub(MONO_START) as i64,
        retry.at_mono_ms,
    );
    let domain = world.nodes[0].domain.clone();
    domain.enter(|| {
        let node = &mut world.nodes[0];
        node.actor
            .step(ActorInput::TimerFired(retry.timer), &mut node.actor_out);
    });
    world.run_actor_effects(0)?;
    let recovered = world.actor_healthy(0)?;
    world.trace.push(serde_json::json!({
        "event": "bug_4_initial_retry",
        "retry_at_mono_ms": retry.at_mono_ms,
        "recovered": recovered,
    }));
    Ok((recovered, world.trace_hash()))
}

fn split_brain_c1_scenario(seed: u64) -> Result<(bool, String), String> {
    const CELL: &str = "Counter:celld-persistence-split-brain";
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    world.maintain(0)?;
    let routed = world.route(0, CELL)?;
    if routed.route != Route::Local {
        return Err("split-brain origin did not route locally".to_string());
    }
    let activity = world.activity(0, routed.request, CELL.to_string());
    let position = world.write_direct(0, CELL, 1)?;
    let expected = world.read_direct(0, CELL, 1)?;
    world.network.script([Delivery::Loss, Delivery::Loss]);
    let app = world.nodes[0].app.clone();
    let request = routed.request;
    let domain = world.nodes[0].domain.clone();
    let gate = domain.enter(|| {
        domain.spawn_root("s3/split-brain/gate", async move {
            app.gate_write(request, position).await
        })
    });
    domain
        .poll_task(gate.id())
        .map_err(|error| error.to_string())?;
    world.step_one_actor_mailbox_without_effects(0)?;
    if !world.run_one_actor_effect(0)? || world.nodes[0].actor_out.effects.is_empty() {
        return Err("split-brain bucket proof did not stop at C1".to_string());
    }

    // Reproduce the CelldPersistence overlap: the old Actor still has a warm
    // local route while a peer has won the ownership record. The pending C1
    // read is the acknowledgement fence between those two real executors.
    world.set_owner(1, CELL, 2)?;
    let new_route = world.route(1, CELL)?;
    let stale_route = world.route(0, CELL)?;
    let overlapped = new_route.route == Route::Local && stale_route.route == Route::Local;
    let stale_activity = world.activity(0, stale_route.request, CELL.to_string());
    let new_activity = world.activity(1, new_route.request, CELL.to_string());

    world.run_actor_effects(0)?;
    let old_released = world.drive_actor_call(0, gate)?.is_ok();
    let epoch = world.nodes[1]
        .host
        .published_epoch_for_test(CELL)
        .map_err(|error| error.to_string())?;
    let restored = world.read_direct(1, CELL, epoch)?;
    drop((activity, stale_activity, new_activity));
    world.drain_actor_mailbox(0)?;
    world.drain_actor_mailbox(1)?;
    world.trace.push(serde_json::json!({
        "event": "celld_persistence_split_brain",
        "actors_overlapped": overlapped,
        "old_bucket_proof_released": old_released,
        "restored": restored,
    }));
    Ok((
        overlapped && !old_released && restored == expected,
        world.trace_hash(),
    ))
}

fn cross_node_cancellation_scenario(seed: u64) -> Result<(bool, String), String> {
    const CELL: &str = "Counter:cross-node-cancel";
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    world.set_owner(1, CELL, 1)?;
    let owner_key = format!("cells/{CELL}/own.json");
    world.store.hold_prefix("node-a", 0, owner_key.clone());

    let app = world.nodes[0].app.clone();
    let domain = world.nodes[0].domain.clone();
    let route = domain.enter(|| {
        domain.spawn_root("s3/cross-node-cancel/route", async move {
            app.request(CELL.to_string()).await
        })
    });
    domain
        .poll_task(route.id())
        .map_err(|error| error.to_string())?;
    world.step_one_actor_mailbox_without_effects(0)?;
    let mut lookup = world.spawn_one_actor_effect(0, "cancelled-owner-read")?;
    domain
        .poll_task(lookup.id())
        .map_err(|error| error.to_string())?;
    if !world.store.pending().iter().any(|operation| {
        operation.class == OperationClass::Get
            && operation.key.as_deref() == Some(owner_key.as_str())
    }) {
        return Err("cross-node route did not reach the held owner read".to_string());
    }
    if !domain.tasks().cancel(route.id()) {
        return Err("cross-node caller could not be cancelled".to_string());
    }
    drop(route);
    let cancellation = world.nodes[0]
        .actor_rx
        .try_recv()
        .map_err(|error| format!("RouteCancelGuard emitted no message: {error}"))?;
    let cancelled_request = match cancellation {
        Message::CancelRoute { request } => request,
        _ => return Err("RouteCancelGuard emitted a non-cancellation message".to_string()),
    };
    domain.enter(|| {
        let node = &mut world.nodes[0];
        node.actor
            .step(ActorInput::Message(cancellation), &mut node.actor_out);
    });
    world.complete_held_prefix(&owner_key)?;
    world.finish_actor_effect(0, &mut lookup)?;
    world.store.release_prefix("node-a", 0, &owner_key);
    world.run_actor_effects(0)?;

    let target = world.route(1, CELL)?;
    let target_local = target.route == Route::Local;
    let activity = world.activity(1, target.request, CELL.to_string());
    drop(activity);
    world.drain_actor_mailbox(1)?;
    world.trace.push(serde_json::json!({
        "event": "cross_node_route_cancelled",
        "request": cancelled_request,
        "target_still_routable": target_local,
    }));
    Ok((target_local, world.trace_hash()))
}

fn drain_takeover_scenario(seed: u64) -> Result<(bool, String), String> {
    const CELL: &str = "Counter:drain-takeover";
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    let routed = world.route(0, CELL)?;
    let activity = world.activity(0, routed.request, CELL.to_string());
    let position = world.write_direct(0, CELL, 1)?;
    world.await_durable(0, CELL, 1, position)?;
    let expected = world.read_direct(0, CELL, 1)?;
    drop(activity);
    world.drain_actor_mailbox(0)?;
    world.nodes[0]
        .app
        .tx
        .send(Message::ReleaseAll)
        .map_err(|_| "draining Actor stopped".to_string())?;
    world.drain_actor_mailbox(0)?;
    let app = world.nodes[0].app.clone();
    let domain = world.nodes[0].domain.clone();
    let handle = domain
        .enter(|| domain.spawn_root("s3/drain-status", async move { app.drain_status().await }));
    let status = world.drive_actor_call(0, handle)?;
    let drained = status.occupied == 0
        && status.activating == 0
        && status.evicting == 0
        && status.releasing == 0;
    let successor = world.route(1, CELL)?;
    let epoch = world.nodes[1]
        .host
        .published_epoch_for_test(CELL)
        .map_err(|error| error.to_string())?;
    let restored = world.read_direct(1, CELL, epoch)?;
    world.trace.push(serde_json::json!({
        "event": "release_all_takeover",
        "drained": drained,
        "successor_route": format!("{:?}", successor.route),
        "restored": restored,
    }));
    Ok((
        drained && successor.route == Route::Local && restored == expected,
        world.trace_hash(),
    ))
}

fn wake_orphan_scenario(seed: u64) -> Result<(bool, String), String> {
    const CELL: &str = "Counter:wake-orphan";
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    let routed = world.route(0, CELL)?;
    let activity = world.activity(0, routed.request, CELL.to_string());
    let position = world.write_direct(0, CELL, 1)?;
    world.await_durable(0, CELL, 1, position)?;
    let expected = world.read_direct(0, CELL, 1)?;
    drop(activity);
    world.drain_actor_mailbox(0)?;
    let due_ms = WALL_START - 1;
    let wake_key = celld_logic::wake::entry_key(due_ms, CELL);
    world.put_object(0, wake_key.clone(), b"armed".to_vec())?;
    world.logical_crash(0)?;
    world.nodes[1]
        .domain
        .set_clock(WALL_START + 60_005, MONO_START + 5);
    let bucket = world.nodes[1].bucket.clone();
    let due = world.run_on(1, "wake-orphan-scan", async move {
        due_scan(&bucket, WALL_START + 60_005).await
    })?;
    if !due.iter().any(|(cell, _)| cell == CELL) {
        return Err("dead owner's wake entry was not discovered".to_string());
    }
    world.nodes[1]
        .app
        .tx
        .send(Message::WakeHint {
            cell: CELL.to_string(),
        })
        .map_err(|_| "wake successor Actor stopped".to_string())?;
    world.drain_actor_mailbox(1)?;
    let routed = world.route(1, CELL)?;
    let epoch = world.nodes[1]
        .host
        .published_epoch_for_test(CELL)
        .map_err(|error| error.to_string())?;
    let restored = world.read_direct(1, CELL, epoch)?;

    let flusher = Arc::new(WakeFlusher::new());
    flusher.adopt(CELL, due_ms);
    let bucket = world.nodes[1].bucket.clone();
    let reconcile = flusher.clone();
    world.run_on(1, "wake-orphan-consume", async move {
        reconcile.reconcile(&bucket, CELL, -1, true).await;
    })?;
    let entry_removed = !world.object_exists(1, wake_key)?;
    world.trace.push(serde_json::json!({
        "event": "wake_orphan_recovered",
        "route": format!("{:?}", routed.route),
        "restored": restored,
        "entry_removed": entry_removed,
    }));
    Ok((
        routed.route == Route::Local && restored == expected && entry_removed,
        world.trace_hash(),
    ))
}

fn dead_node_reconciliation_scenario(seed: u64) -> Result<(bool, String), String> {
    let mut world = FleetWorld::new(seed)?;
    world.ensure_leases()?;
    let record: serde_json::Value = serde_json::from_slice(
        &world
            .store
            .snapshot()
            .object("nodes/node-a.json")
            .ok_or_else(|| "node-a lease record missing".to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let generation = record["ownership_index_generation"]
        .as_str()
        .ok_or_else(|| "node-a lease has no ownership index generation".to_string())?;
    let marker = format!("node-cells/node-a/{generation}/Counter:dead-marker");
    world.put_object(0, marker.clone(), b"legacy-index".to_vec())?;
    world.logical_crash(0)?;
    world.nodes[1]
        .domain
        .set_clock(WALL_START + 60_005, MONO_START + 5);
    let bucket = world.nodes[1].bucket.clone();
    world.run_on(1, "dead-node-reconciliation", async move {
        let mut gc = DeadNodeGc::default();
        gc.run_elected_pass(&bucket, "node-b", 100).await;
    })?;
    let marker_removed = !world.object_exists(1, marker)?;
    let lease_removed = !world.object_exists(1, "nodes/node-a.json")?;
    world.trace.push(serde_json::json!({
        "event": "dead_node_reconciled",
        "marker_removed": marker_removed,
        "lease_removed": lease_removed,
    }));
    Ok((marker_removed && lease_removed, world.trace_hash()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FleetSweepCover {
    two_nodes: bool,
    three_nodes: bool,
    fleet_proof: bool,
    bucket_proof: bool,
    member_partition: bool,
    store_partition: bool,
    retained_restart: bool,
    disk_loss_restart: bool,
}

impl FleetSweepCover {
    fn merge(&mut self, other: Self) {
        self.two_nodes |= other.two_nodes;
        self.three_nodes |= other.three_nodes;
        self.fleet_proof |= other.fleet_proof;
        self.bucket_proof |= other.bucket_proof;
        self.member_partition |= other.member_partition;
        self.store_partition |= other.store_partition;
        self.retained_restart |= other.retained_restart;
        self.disk_loss_restart |= other.disk_loss_restart;
    }

    fn complete(self) -> bool {
        self.two_nodes
            && self.three_nodes
            && self.fleet_proof
            && self.bucket_proof
            && self.member_partition
            && self.store_partition
            && self.retained_restart
            && self.disk_loss_restart
    }
}

fn fleet_seed_scenario(seed: u64) -> Result<(FleetSweepCover, String), String> {
    let node_count = 2 + (seed as usize % 2);
    let mut world = FleetWorld::new_sweep(seed, node_count)?;

    // Ensure that every member has a real lease before recruitment.
    for index in 0..node_count {
        let cell = format!("Counter:sweep-member-{seed}-{index}");
        let routed = world
            .route(index, &cell)
            .map_err(|error| format!("seed {seed}: member {index} route: {error}"))?;
        if routed.route != Route::Local {
            return Err(format!("seed {seed}: member {index} did not route locally"));
        }
        let activity = world.activity(index, routed.request, cell);
        drop(activity);
        world.drain_actor_mailbox(index)?;
    }
    world.maintain(0)?;

    let member_partition = node_count == 3 && seed.is_multiple_of(7);
    if member_partition {
        world.network.partition("node-a", "node-c");
    }
    let store_partition = seed.is_multiple_of(8);
    if store_partition {
        let index = node_count - 1;
        let name = world.nodes[index].name.clone();
        let incarnation = world.nodes[index].incarnation;
        let key = format!("sweep/partition/{seed}");
        world.store.partition_node(&name, incarnation);
        let bucket = world.nodes[index].bucket.clone();
        let domain = world.nodes[index].domain.clone();
        let put_key = key.clone();
        let mut put = domain.enter(|| {
            domain.spawn_root(format!("s3/sweep/{seed}/partition"), async move {
                bucket.put(&put_key, seed.to_le_bytes().to_vec()).await
            })
        });
        domain
            .poll_task(put.id())
            .map_err(|error| error.to_string())?;
        world.store.heal_node_partition(&name, incarnation);
        let pending = world
            .store
            .pending()
            .into_iter()
            .find(|operation| operation.key.as_deref() == Some(key.as_str()))
            .ok_or_else(|| format!("seed {seed}: store partition retained no operation"))?;
        settle_store_mutation(&world.store, &pending.id)?;
        world
            .drive_handle(index, &mut put)?
            .map_err(|error| error.to_string())?;
    }

    let cell = format!("Counter:sweep-{seed}");
    let routed = world
        .route(0, &cell)
        .map_err(|error| format!("seed {seed}: workload route: {error}"))?;
    let activity = world.activity(0, routed.request, cell.clone());
    let epoch = world.nodes[0]
        .host
        .published_epoch_for_test(&cell)
        .map_err(|error| error.to_string())?;
    let position = world.write_direct(0, &cell, epoch)?;
    let (_, source) = world.await_durable(0, &cell, epoch, position)?;
    let expected = world.read_direct(0, &cell, epoch)?;
    drop(activity);
    world.drain_actor_mailbox(0)?;
    if member_partition {
        world.network.heal("node-a", "node-c");
    }

    let restart = seed.is_multiple_of(5);
    let retain_disk = seed.is_multiple_of(10);
    if restart {
        if retain_disk {
            let manager = world.nodes[0].manager.clone();
            world.run_on(0, "clean-restart-seal", async move {
                manager.close_gracefully().await;
            })?;
        }
        world.logical_crash(0)?;
        let successor = world.restart_node(0, retain_disk)?;
        let routed = world
            .route(successor, &cell)
            .map_err(|error| format!("seed {seed}: successor route: {error}"))?;
        if routed.route != Route::Local {
            return Err(format!(
                "seed {seed}: restarted node did not resume locally"
            ));
        }
        let restored_epoch = world.nodes[successor]
            .host
            .published_epoch_for_test(&cell)
            .map_err(|error| error.to_string())?;
        if world.read_direct(successor, &cell, restored_epoch)? != expected {
            return Err(format!("seed {seed}: restart lost a proven row"));
        }
    }

    let cover = FleetSweepCover {
        two_nodes: node_count == 2,
        three_nodes: node_count == 3,
        fleet_proof: source == ProofSource::Fleet,
        bucket_proof: source == ProofSource::Bucket,
        member_partition,
        store_partition,
        retained_restart: restart && retain_disk,
        disk_loss_restart: restart && !retain_disk,
    };
    world.trace.push(serde_json::json!({
        "event": "fleet_seed",
        "seed": seed,
        "nodes": node_count,
        "proof": format!("{source:?}"),
        "member_partition": member_partition,
        "store_partition": store_partition,
        "restart": restart,
        "retain_disk": retain_disk,
    }));
    Ok((cover, world.trace_hash()))
}

#[test]
fn s3_three_node_world_recruits_and_releases_only_after_write_all_ack_all() {
    let first = fleet_proof_scenario(0x53_0001, None).unwrap();
    let second = fleet_proof_scenario(0x53_0001, None).unwrap();
    assert_eq!(first.0, second.0, "same tape must have the same trace hash");
    assert_eq!(first.1["active"], true);
}

#[test]
fn s3_log_transport_schedules_duplicate_refusal_429_loss_timeout_and_partitions() {
    let mut world = FleetWorld::new(0x53_0002).unwrap();
    world.ensure_leases().unwrap();
    world.maintain(0).unwrap();
    world.set_owner(0, CELL_LOCAL, 1).unwrap();
    world.activate_direct(0, CELL_LOCAL, 1).unwrap();

    world.network.script([
        Delivery::Duplicate,
        Delivery::Deliver,
        Delivery::Refuse,
        Delivery::RateLimited,
        Delivery::Loss,
        Delivery::Timeout,
        Delivery::Delay { ms: 17 },
    ]);
    world.network.partition("node-a", "node-c");
    let position = world.write_direct(0, CELL_LOCAL, 1).unwrap();
    let (_, source) = world.await_durable(0, CELL_LOCAL, 1, position).unwrap();
    assert_eq!(source, ProofSource::Bucket);
    world.network.heal("node-a", "node-c");
    assert!(world
        .trace
        .iter()
        .any(|event| event["action"] == "duplicate"));
    assert!(!world.nodes[0].manager.healthy());
}

#[test]
fn s3_harness_forwards_remote_routes_and_invalidates_failed_cache_entries() {
    let mut world = FleetWorld::new(0x53_0003).unwrap();
    world.ensure_leases().unwrap();
    world.set_owner(1, CELL_REMOTE, 1).unwrap();

    let first = world.route(0, CELL_REMOTE).unwrap();
    let (remote, epoch) = match first.route {
        Route::Remote { node, epoch, .. } => (node, epoch),
        Route::Local => panic!("node-a must route node-b's cell remotely"),
    };
    assert_eq!(remote, "node-b");
    world
        .invalidate_remote(0, CELL_REMOTE, &remote, epoch)
        .unwrap();
    let second = world.route(0, CELL_REMOTE).unwrap();
    assert!(matches!(second.route, Route::Remote { ref node, .. } if node == "node-b"));

    // Duplication is a harness decision: the target's shipping Actor handles
    // both injections. No request-forwarding wire fidelity is claimed.
    assert!(matches!(
        world.route(1, CELL_REMOTE).unwrap().route,
        Route::Local
    ));
    assert!(matches!(
        world.route(1, CELL_REMOTE).unwrap().route,
        Route::Local
    ));
}

#[test]
fn s3_activation_fence_cas_is_load_bearing() {
    let ordinary = fleet_proof_scenario(0x53_0101, None).unwrap();
    assert_eq!(ordinary.1["active"], true);
    let first =
        fleet_proof_scenario(0x53_0101, Some(EngineSabotage::SkipActivationFenceCas)).unwrap();
    let second =
        fleet_proof_scenario(0x53_0101, Some(EngineSabotage::SkipActivationFenceCas)).unwrap();
    assert_eq!(first.1["active"], false);
    assert_ne!(ordinary.0, first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_capture_to_credit_flag_is_load_bearing() {
    let ordinary = capture_credit_flag_scenario(0x53_0102, None).unwrap();
    assert!(
        ordinary.0,
        "a successful uncredited batch must remain in flight"
    );
    let first =
        capture_credit_flag_scenario(0x53_0102, Some(EngineSabotage::ClearShipInFlightEarly))
            .unwrap();
    let second =
        capture_credit_flag_scenario(0x53_0102, Some(EngineSabotage::ClearShipInFlightEarly))
            .unwrap();
    assert!(!first.0, "the sabotage must expose the capture-credit hole");
    assert_eq!(first, second);
}

#[test]
fn s3_follower_seal_rejection_is_load_bearing() {
    assert!(!follower_seal_scenario(0x53_0103, false).unwrap().0);
    let first = follower_seal_scenario(0x53_0103, true).unwrap();
    let second = follower_seal_scenario(0x53_0103, true).unwrap();
    assert!(first.0, "the sabotage accepted an append past the seal");
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_fragment_gc_never_collects_the_open_current_epoch() {
    assert!(fragment_gc_scenario(0x53_0104, false).unwrap().0);
    let first = fragment_gc_scenario(0x53_0104, true).unwrap();
    let second = fragment_gc_scenario(0x53_0104, true).unwrap();
    assert!(!first.0, "the sabotage collected an open fragment");
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_bundle_credit_reread_is_load_bearing() {
    assert!(!bundle_credit_scenario(0x53_0105, false).unwrap().0);
    let first = bundle_credit_scenario(0x53_0105, true).unwrap();
    let second = bundle_credit_scenario(0x53_0105, true).unwrap();
    assert!(
        first.0,
        "the sabotage credited a bundle past a sealed record"
    );
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_bundle_gc_keeps_every_uncovered_row() {
    assert!(bundle_gc_scenario(0x53_0106, false).unwrap().0);
    let first = bundle_gc_scenario(0x53_0106, true).unwrap();
    let second = bundle_gc_scenario(0x53_0106, true).unwrap();
    assert!(!first.0, "the sabotage deleted an uncovered bundle");
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_graceful_seal_requires_per_cell_coverage() {
    assert_eq!(graceful_seal_scenario(0x53_0107, false).unwrap().0, "open");
    let first = graceful_seal_scenario(0x53_0107, true).unwrap();
    let second = graceful_seal_scenario(0x53_0107, true).unwrap();
    assert_eq!(first.0, "sealed");
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_recovery_gathers_retained_bundles_across_record_epochs() {
    assert_eq!(recovery_bundle_scenario(0x53_0108, false).unwrap().0, 1);
    let first = recovery_bundle_scenario(0x53_0108, true).unwrap();
    let second = recovery_bundle_scenario(0x53_0108, true).unwrap();
    assert_eq!(first.0, 0, "the sabotage orphaned the old-epoch bundle");
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_maintenance_reopens_only_the_current_session_record() {
    let first = current_session_reopen_scenario(0x53_0109).unwrap();
    let second = current_session_reopen_scenario(0x53_0109).unwrap();
    assert_eq!(first.0["epoch"], 6);
    assert_eq!(first.0["state"], "open");
    assert_eq!(first, second);
}

#[test]
fn s3_amnesiac_active_ensemble_writes_a_loss_record_before_sealing() {
    assert!(amnesiac_loss_scenario(0x53_0110, false).unwrap().0);
    let first = amnesiac_loss_scenario(0x53_0110, true).unwrap();
    let second = amnesiac_loss_scenario(0x53_0110, true).unwrap();
    assert!(!first.0, "the sabotage sealed without a loss record");
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_takeover_interlock_recovers_the_prior_log_before_restore() {
    assert_eq!(takeover_interlock_scenario(0x53_0111, false).unwrap().0, 1);
    let first = takeover_interlock_scenario(0x53_0111, true).unwrap();
    let second = takeover_interlock_scenario(0x53_0111, true).unwrap();
    assert_eq!(
        first.0, 0,
        "the sabotage restored before prior-log recovery"
    );
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_bucket_proof_requires_c1_after_a_takeover() {
    assert!(!bucket_c1_scenario(0x53_0112, false).unwrap().0);
    let first = bucket_c1_scenario(0x53_0112, true).unwrap();
    let second = bucket_c1_scenario(0x53_0112, true).unwrap();
    assert!(first.0, "the sabotage released an orphaned bucket proof");
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_release_all_waits_for_releasing_accounting_to_reach_zero() {
    assert_eq!(
        releasing_accounting_scenario(0x53_0113, false).unwrap().0,
        0
    );
    let first = releasing_accounting_scenario(0x53_0113, true).unwrap();
    let second = releasing_accounting_scenario(0x53_0113, true).unwrap();
    assert_eq!(first.0, 1, "the sabotage wedged releasing accounting");
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_log_epoch_observation_resets_the_follower_truncation_ledger() {
    assert!(observe_epoch_scenario(0x53_0114, false).unwrap().0);
    let first = observe_epoch_scenario(0x53_0114, true).unwrap();
    let second = observe_epoch_scenario(0x53_0114, true).unwrap();
    assert!(
        !first.0,
        "the sabotage truncated the only fleet-proven row in the new epoch"
    );
    assert_eq!(first.1, second.1);
}

#[test]
fn s3_named_r2_crash_before_seal_replays_on_the_shipping_executor() {
    let first = r2_crash_before_seal_scenario(0x53_0201).unwrap();
    let second = r2_crash_before_seal_scenario(0x53_0201).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.0.len(), 1);
}

#[test]
fn s3_named_r3_next_restore_reads_the_full_late_prefix() {
    let first = r3_full_prefix_restore_scenario(0x53_0202).unwrap();
    let second = r3_full_prefix_restore_scenario(0x53_0202).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_named_r4_takeover_rejects_the_ack_without_an_epoch_seal() {
    let first = r4_takeover_rejects_ack_without_epoch_seal_scenario(0x53_0203).unwrap();
    let second = r4_takeover_rejects_ack_without_epoch_seal_scenario(0x53_0203).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_named_bug_1_anchors_the_real_actor_fence_to_the_lease_sample() {
    let first = bug_1_fence_anchor_scenario(0x53_0301).unwrap();
    let second = bug_1_fence_anchor_scenario(0x53_0301).unwrap();
    assert_eq!(first.0, MONO_START + 60_000);
    assert_eq!(first, second);
}

#[test]
fn s3_named_bug_2_fences_after_a_real_late_renewal_completion() {
    let first = bug_2_late_renewal_scenario(0x53_0302).unwrap();
    let second = bug_2_late_renewal_scenario(0x53_0302).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_named_bug_3_refuses_a_real_initial_lease_that_lands_expired() {
    let first = bug_3_expired_initial_acquisition_scenario(0x53_0303).unwrap();
    let second = bug_3_expired_initial_acquisition_scenario(0x53_0303).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_named_bug_4_retries_a_real_failed_initial_lease_acquisition() {
    let first = bug_4_failed_initial_acquisition_scenario(0x53_0304).unwrap();
    let second = bug_4_failed_initial_acquisition_scenario(0x53_0304).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_named_celld_persistence_split_brain_is_fenced_at_c1() {
    let first = split_brain_c1_scenario(0x53_0401).unwrap();
    let second = split_brain_c1_scenario(0x53_0401).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_cross_node_route_cancellation_releases_the_real_actor_request() {
    let first = cross_node_cancellation_scenario(0x53_0402).unwrap();
    let second = cross_node_cancellation_scenario(0x53_0402).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_release_all_drains_before_a_peer_takes_over() {
    let first = drain_takeover_scenario(0x53_0403).unwrap();
    let second = drain_takeover_scenario(0x53_0403).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_wake_orphan_recovery_takes_over_and_consumes_the_entry() {
    let first = wake_orphan_scenario(0x53_0404).unwrap();
    let second = wake_orphan_scenario(0x53_0404).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
fn s3_dead_node_reconciliation_retires_the_crashed_generation() {
    let first = dead_node_reconciliation_scenario(0x53_0405).unwrap();
    let second = dead_node_reconciliation_scenario(0x53_0405).unwrap();
    assert!(first.0);
    assert_eq!(first, second);
}

#[test]
#[ignore = "dedicated T0 lane; 128 Worlds can starve process tests in the parallel private suite"]
fn s3_t0_seed_sweep_double_runs_every_fleet_tape() {
    let seeds = std::env::var("CELLD_S3_SEEDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(64);
    assert!(
        seeds >= 30,
        "the sweep must cover the fixed S3 schedule horizon"
    );
    let mut cover = FleetSweepCover::default();
    for seed in 0..seeds {
        let first =
            fleet_seed_scenario(seed).unwrap_or_else(|error| panic!("fleet seed {seed}: {error}"));
        let second = fleet_seed_scenario(seed)
            .unwrap_or_else(|error| panic!("fleet seed {seed} replay: {error}"));
        assert_eq!(first, second, "fleet seed {seed} was not replay-stable");
        cover.merge(first.0);
    }
    assert!(
        cover.complete(),
        "incomplete fleet sweep coverage: {cover:?}"
    );
}

#[test]
fn s3_per_node_store_partition_holds_live_operations_without_crashing_the_node() {
    let mut world = FleetWorld::new(0x53_0004).unwrap();
    world.store.partition_node("node-a", 0);
    let bucket = world.nodes[0].bucket.clone();
    let domain = world.nodes[0].domain.clone();
    let mut handle = domain.enter(|| {
        domain.spawn_root("s3/node-a/partitioned-put", async move {
            bucket.put("partitioned/key", b"held".to_vec()).await
        })
    });
    assert!(domain.enter(|| (&mut handle).now_or_never()).is_none());
    for task in domain.tasks().ready() {
        domain.poll_task(&task).unwrap();
    }
    assert!(world.store.node_is_partitioned("node-a", 0));
    assert!(world
        .store
        .pending()
        .iter()
        .any(|operation| operation.key.as_deref() == Some("partitioned/key")));
    world.store.heal_node_partition("node-a", 0);
    world.complete_held_prefix("partitioned/").unwrap();
    world.drive_handle(0, &mut handle).unwrap().unwrap();
}

#[test]
fn s3_world_topology_owns_every_process_service_per_incarnation() {
    let world = FleetWorld::new(0x53_0005).unwrap();
    assert_eq!(world.nodes.len(), 3);
    let identities: BTreeSet<_> = world
        .nodes
        .iter()
        .map(|node| node.domain.incarnation().clone())
        .collect();
    assert_eq!(identities.len(), 3);
    assert!(world.nodes.iter().all(|node| node.actor_timers.len() >= 2));
    assert!(world
        .nodes
        .iter()
        .all(|node| Arc::strong_count(&node.ltx) > 1));
}

#[test]
fn s3_private_ambient_domain_tracks_the_tokio_runtime_lifetime() {
    for expected in [1_u64, 2] {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let observed =
            runtime.block_on(async move { asyncrt::spawn(async move { expected }).await.unwrap() });
        assert_eq!(observed, expected);
    }
}

#[test]
fn s3_world_routing_and_member_transport_claims_have_process_twins() {
    // These are source ratchets, not substitutes for their process tests. The
    // World owns scheduling and proof invariants; the linked process corpus
    // owns HTTP, PeerAuth, socket cancellation, and streamed-body fidelity.
    let main = include_str!("../../../celld/crates/celld/main.rs");
    let routing = include_str!("../../runtime/modes_routing.ts");
    let capacity = include_str!("../../runtime/modes_capacity.ts");
    let runtime = include_str!("../../runtime/celld.ts");
    for needle in [
        "app.peer_auth.verify(",
        "\"/__log/append\" => match celld::node_log::decode_append",
        "\"/__log/seal\" => match serde_json::from_slice::<celld::node_log::SealReq>",
        "celld::node_log::encode_tail_resp(&follower.tail(&req))",
        "app.invalidate_remote(scope.clone(), node, epoch).await",
        "struct AbortPeerFetchOnHangUp",
    ] {
        assert!(
            main.contains(needle),
            "production process twin lost {needle}"
        );
    }
    assert!(routing.contains("a routable peer must proxy to the live owner"));
    assert!(routing.contains("route read plus ack-time ownership confirmation"));
    assert!(capacity.contains("disconnects while the route is still resolving"));
    assert!(runtime.contains("celld streams a forwarded response instead of buffering it"));
}

#[test]
fn s3_logical_restart_supports_a_simulated_clean_reload_and_a_lost_disk_successor() {
    let mut world = FleetWorld::new(0x53_0006).unwrap();
    world.ensure_leases().unwrap();
    assert_eq!(
        world.route(0, "Counter:restart").unwrap().route,
        Route::Local
    );
    let position = world.write_direct(0, "Counter:restart", 1).unwrap();
    assert_eq!(
        world
            .await_durable(0, "Counter:restart", 1, position)
            .unwrap()
            .1,
        ProofSource::Bucket
    );
    let expected = world.read_direct(0, "Counter:restart", 1).unwrap();

    let manager = world.nodes[0].manager.clone();
    world
        .run_on(0, "simulated-clean-reload-seal", async move {
            manager.close_gracefully().await;
        })
        .unwrap();
    world.trace.push(serde_json::json!({
        "event": "simulated_clean_reload_prepared",
        "node": "node-a",
    }));
    let quarantined = world.logical_crash(0).unwrap();
    assert!(quarantined.0 > 0);
    let retained = world.restart_node(0, true).unwrap();
    assert_eq!(
        world.route(retained, "Counter:restart").unwrap().route,
        Route::Local
    );
    let retained_epoch = world.nodes[retained]
        .host
        .published_epoch_for_test("Counter:restart")
        .unwrap();
    assert_eq!(
        world
            .read_direct(retained, "Counter:restart", retained_epoch)
            .unwrap(),
        expected
    );

    world.logical_crash(retained).unwrap();
    let lost = world.restart_node(retained, false).unwrap();
    assert_eq!(
        world.route(lost, "Counter:restart").unwrap().route,
        Route::Local
    );
    let lost_epoch = world.nodes[lost]
        .host
        .published_epoch_for_test("Counter:restart")
        .unwrap();
    assert_eq!(
        world
            .read_direct(lost, "Counter:restart", lost_epoch)
            .unwrap(),
        expected
    );
    assert_ne!(
        world.nodes[retained]._directory.path(),
        world.nodes[lost]._directory.path()
    );
}

#[test]
fn s3_clock_skew_overlap_ends_at_the_owner_monotonic_fence() {
    let mut world = FleetWorld::new(0x53_0007).unwrap();
    world.ensure_leases().unwrap();
    assert_eq!(world.route(0, "Counter:skew").unwrap().route, Route::Local);

    // node-b's wall clock runs past node-a's published expiry while node-a's
    // monotonic clock has not reached its fence. Both real Actors can serve in
    // this bounded overlap, which is the clock-skew design's explicit case.
    world.nodes[1]
        .domain
        .set_clock(WALL_START + 60_005, MONO_START + 5);
    assert_eq!(world.route(1, "Counter:skew").unwrap().route, Route::Local);
    assert!(world.actor_healthy(0).unwrap());
    assert_eq!(world.route(0, "Counter:skew").unwrap().route, Route::Local);

    let fence = world.nodes[0]
        .actor_timers
        .iter()
        .find(|arm| matches!(arm.slot, TimerSlot::NodeLeaseFence))
        .cloned()
        .expect("node-a fence timer");
    world.nodes[0].domain.set_clock(
        WALL_START + (fence.at_mono_ms - MONO_START) as i64,
        fence.at_mono_ms,
    );
    let domain = world.nodes[0].domain.clone();
    domain.enter(|| {
        let node = &mut world.nodes[0];
        node.actor
            .step(ActorInput::TimerFired(fence.timer), &mut node.actor_out);
    });
    world.run_actor_effects(0).unwrap();
    assert!(!world.actor_healthy(0).unwrap());

    // A backward wall step and a monotonic suspend window remain scoped to one
    // node. They do not move another node's clocks.
    let before_a = world.nodes[0]
        .domain
        .enter(|| (asyncrt::wall_ms(), asyncrt::mono_ms()));
    world.nodes[2]
        .domain
        .set_clock(WALL_START - 1_000, MONO_START + 30_000);
    let after_a = world.nodes[0]
        .domain
        .enter(|| (asyncrt::wall_ms(), asyncrt::mono_ms()));
    assert_eq!(after_a, before_a);
    assert_eq!(
        world.nodes[2]
            .domain
            .enter(|| (asyncrt::wall_ms(), asyncrt::mono_ms())),
        (WALL_START - 1_000, MONO_START + 30_000)
    );
}
