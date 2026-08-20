// Copyright 2026 Deno Land Inc. Apache-2.0 license.

use crate::actor::{
    Actor, ActorIdentity, ActorInput, AdmissionLimits, AppHandle, CompletedEffect,
    DrainPinRegistry, Message, StepOutput, TimerArm, TimerSlot, TimerSlots, WebSocketFuture,
};
use crate::asyncrt::{
    Domain, IncarnationId, SpawnSite, TaskHandle, TaskId, TaskPoll, TimerId,
};
use crate::bucket::{Bucket, StorageBackend};
use crate::machine::DEFAULT_MAX_OUTBOUND_WEBSOCKETS;
use crate::peer_auth::PeerAuth;
use celld_logic::{RequestError, Route, Timer};
use futures_util::FutureExt as _;
use object_store::ObjectStore;
use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

const TAPE_VERSION: u32 = 1;
const NODE: &str = "node-a";
const CELL: &str = "smoke-cell";
const MAX_STEPS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TapeHeader {
    tape_version: u32,
    engine_sha: String,
    config: WorldConfig,
    seed: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct WorldConfig {
    node: String,
    wall_ms: i64,
    mono_ms: u64,
    max_resident: usize,
    max_activations: usize,
    max_evictions: usize,
    max_releases: usize,
}

impl WorldConfig {
    fn smoke() -> Self {
        Self {
            node: NODE.to_string(),
            wall_ms: 1_800_000_000_000,
            mono_ms: 1_000,
            max_resident: 8,
            max_activations: 4,
            max_evictions: 2,
            max_releases: 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct DecisionTape {
    header: TapeHeader,
    steps: Vec<Step>,
}

/// A future store transition uses the same edit-stable ancestry as a task.
/// S0 serializes the identity but does not provide a SimStore transition arm.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct StoreOpId {
    submitting_task: TaskId,
    site: SpawnSite,
    ordinal: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::enum_variant_names)] // Step::ActorStep is the tape v1 vocabulary.
enum Step {
    ActorStart {
        incarnation: IncarnationId,
    },
    InjectRequest {
        generation: u64,
        label: String,
        cell: String,
        task: TaskId,
    },
    Poll {
        task: TaskId,
    },
    ActorStep {
        ready: ActorReady,
    },
    FireDomainTimer {
        timer: TimerId,
    },
    AdvanceTime {
        wall_ms: i64,
        mono_ms: u64,
    },
    CancelClient {
        task: TaskId,
    },
    StoreStage {
        operation: StoreOpId,
        stage: String,
    },
    Quiesce,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ActorReady {
    Mailbox {
        sender: TaskId,
        send_ordinal: u64,
    },
    Completed {
        task: TaskId,
    },
    Timer {
        slot: TapeTimerSlot,
        arm_ordinal: u64,
        payload: TimerPayload,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum TapeTimerSlot {
    NodeLeaseRenew,
    NodeLeaseFence,
    CellAlarm { cell: String },
    OperationDeadline { op: u64 },
    QueuedActivation { cell: String, generation: u64 },
}

impl From<&TimerSlot> for TapeTimerSlot {
    fn from(slot: &TimerSlot) -> Self {
        match slot {
            TimerSlot::NodeLeaseRenew => Self::NodeLeaseRenew,
            TimerSlot::NodeLeaseFence => Self::NodeLeaseFence,
            TimerSlot::CellAlarm(cell) => Self::CellAlarm { cell: cell.clone() },
            TimerSlot::OperationDeadline(op) => Self::OperationDeadline { op: *op },
            TimerSlot::QueuedActivation(cell, generation) => Self::QueuedActivation {
                cell: cell.clone(),
                generation: *generation,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum TimerPayload {
    NodeLeaseRenew { generation: u64 },
    NodeLeaseFence { generation: u64 },
    CellAlarm { cell: String, generation: u64 },
    OperationDeadline { op: u64 },
    QueuedActivation { cell: String, generation: u64 },
}

impl From<&Timer> for TimerPayload {
    fn from(timer: &Timer) -> Self {
        match timer {
            Timer::NodeLeaseRenew { generation } => Self::NodeLeaseRenew {
                generation: *generation,
            },
            Timer::NodeLeaseFence { generation } => Self::NodeLeaseFence {
                generation: *generation,
            },
            Timer::CellAlarm { cell, generation } => Self::CellAlarm {
                cell: cell.clone(),
                generation: *generation,
            },
            Timer::OperationDeadline { op } => Self::OperationDeadline { op: *op },
            Timer::QueuedActivation { cell, generation } => Self::QueuedActivation {
                cell: cell.clone(),
                generation: *generation,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ClientOutcome {
    Local { request: u64 },
    Remote { request: u64, node: String, epoch: u64 },
    Error { error: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TraceRecord {
    sequence: u64,
    observation: String,
    payload_sha256: String,
    payload: serde_json::Value,
}

#[derive(Default)]
struct TraceJournal {
    records: Vec<String>,
}

impl TraceJournal {
    fn append(&mut self, observation: &str, payload: impl Serialize) {
        let payload = serde_json::to_value(payload).expect("serialize trace payload");
        let payload_bytes = serde_json::to_vec(&payload).expect("encode trace payload");
        let record = TraceRecord {
            sequence: self.records.len() as u64,
            observation: observation.to_string(),
            payload_sha256: digest_hex(&payload_bytes),
            payload,
        };
        self.records
            .push(serde_json::to_string(&record).expect("encode trace record"));
    }

    fn hash(&self) -> String {
        let mut journal = Vec::new();
        for record in &self.records {
            journal.extend_from_slice(record.as_bytes());
            journal.push(b'\n');
        }
        digest_hex(&journal)
    }
}

struct MailboxReady {
    identity: ActorReady,
    message: Message,
}

struct World {
    domain: Domain,
    seed: u64,
    actor: Actor,
    actor_out: StepOutput,
    actor_rx: mpsc::UnboundedReceiver<Message>,
    app: AppHandle,
    effect_handles: BTreeMap<TaskId, TaskHandle<CompletedEffect>>,
    completed: BTreeMap<TaskId, CompletedEffect>,
    client_handles: BTreeMap<TaskId, TaskHandle<Result<crate::actor::Routed, RequestError>>>,
    client_outcome: Option<ClientOutcome>,
    mailbox: VecDeque<MailboxReady>,
    send_ordinals: BTreeMap<TaskId, u64>,
    timer_slots: TimerSlots<TimerArm>,
    actor_timers: BTreeMap<(TapeTimerSlot, u64), TimerArm>,
    next_injection: u64,
    started: bool,
    trace: TraceJournal,
    _fence_rx: mpsc::UnboundedReceiver<i32>,
    _websocket_rx: mpsc::UnboundedReceiver<WebSocketFuture>,
}

impl World {
    fn new(config: &WorldConfig, seed: u64) -> Result<Self, String> {
        let incarnation = IncarnationId::new(config.node.clone(), 0);
        let domain = Domain::simulation(
            incarnation,
            seed,
            config.wall_ms,
            config.mono_ms,
        );
        let (actor_tx, actor_rx) = mpsc::unbounded_channel();
        let (fence_tx, fence_rx) = mpsc::unbounded_channel();
        let actor = domain.enter(|| {
            Actor::from_environment(
                AdmissionLimits {
                    resident: config.max_resident,
                    activations: config.max_activations,
                    evictions: config.max_evictions,
                    releases: config.max_releases,
                },
                false,
                fence_tx,
                None,
                None,
                ActorIdentity {
                    node: config.node.clone(),
                    advertise: "http://127.0.0.1:1".to_string(),
                    region: "test".to_string(),
                },
                None,
            )
            .now_or_never()
            .expect("the Actor constructor does not suspend")
        })
        .map_err(|error| format!("construct Actor: {error:#}"))?;
        let (websocket_tx, websocket_rx) = mpsc::unbounded_channel();
        let app = AppHandle {
            tx: actor_tx,
            runtime: None,
            assets: Arc::new(HashMap::new()),
            asset_script: None,
            peer_http: reqwest::Client::new(),
            peer_auth: Arc::new(
                PeerAuth::new([7; 32], config.node.clone())
                    .map_err(|error| format!("construct peer auth: {error:#}"))?,
            ),
            advertise: "http://127.0.0.1:1".to_string(),
            websockets: websocket_tx,
            output_gate: true,
            max_outbound_websockets: DEFAULT_MAX_OUTBOUND_WEBSOCKETS,
            draining: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            fleet_ready: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            public_in_flight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            drain_pins: DrainPinRegistry::default(),
            follower: None,
            trust_forwarded_headers: false,
        };
        Ok(Self {
            domain,
            seed,
            actor,
            actor_out: StepOutput::default(),
            actor_rx,
            app,
            effect_handles: BTreeMap::new(),
            completed: BTreeMap::new(),
            client_handles: BTreeMap::new(),
            client_outcome: None,
            mailbox: VecDeque::new(),
            send_ordinals: BTreeMap::new(),
            timer_slots: TimerSlots::default(),
            actor_timers: BTreeMap::new(),
            next_injection: 0,
            started: false,
            trace: TraceJournal::default(),
            _fence_rx: fence_rx,
            _websocket_rx: websocket_rx,
        })
    }

    fn apply(&mut self, step: &Step) -> Result<(), String> {
        match step {
            Step::ActorStart { incarnation } => {
                if self.started {
                    return Err("ActorStart was already applied".to_string());
                }
                if incarnation != self.domain.incarnation() {
                    return Err(format!(
                        "ActorStart names {incarnation:?}, but this World is {:?}",
                        self.domain.incarnation()
                    ));
                }
                let domain = self.domain.clone();
                domain.enter(|| self.actor.start(&mut self.actor_out));
                self.started = true;
                self.trace.append("actor_start", incarnation);
                self.drain_actor_output()?;
            }
            Step::InjectRequest {
                generation,
                label,
                cell,
                task,
            } => {
                self.inject_request(*generation, label, cell, Some(task))?;
            }
            Step::Poll { task } => self.poll_task(task)?,
            Step::ActorStep { ready } => self.actor_step(ready)?,
            Step::FireDomainTimer { timer } => {
                self.domain
                    .fire_timer(timer)
                    .map_err(|error| error.to_string())?;
                self.trace.append("domain_timer_fired", timer);
            }
            Step::AdvanceTime { wall_ms, mono_ms } => {
                self.domain.set_clock(*wall_ms, *mono_ms);
                self.trace.append(
                    "time_advanced",
                    serde_json::json!({ "wall_ms": wall_ms, "mono_ms": mono_ms }),
                );
            }
            Step::CancelClient { task } => {
                if !self.domain.tasks().cancel(task) {
                    return Err(format!("client task {task} does not exist"));
                }
                let Some(handle) = self.client_handles.remove(task) else {
                    return Err(format!("task {task} is not a client driver"));
                };
                drop(handle);
                self.capture_mailbox(task)?;
                self.trace.append("client_cancelled", task);
            }
            Step::StoreStage { operation, .. } => {
                return Err(format!(
                    "store operation {operation:?} was never submitted; S0 has no SimStore"
                ));
            }
            Step::Quiesce => {
                if self.has_immediate_work() {
                    return Err("World is not quiescent".to_string());
                }
                self.trace.append("quiesce", serde_json::json!({}));
            }
        }
        Ok(())
    }

    fn inject_request(
        &mut self,
        generation: u64,
        label: &str,
        cell: &str,
        expected_task: Option<&TaskId>,
    ) -> Result<TaskId, String> {
        if generation != self.next_injection {
            return Err(format!(
                "request generation {generation} is inapplicable; expected {}",
                self.next_injection
            ));
        }
        let expected_label = workload_label(self.seed, generation);
        if label != expected_label {
            return Err(format!(
                "request label {label:?} is inapplicable; expected {expected_label:?}"
            ));
        }
        let app = self.app.clone();
        let cell_for_driver = cell.to_string();
        let domain = self.domain.clone();
        let handle = domain.enter(|| {
            domain.spawn_root(label.to_string(), async move {
                app.request(cell_for_driver).await
            })
        });
        let task = handle.id().clone();
        if expected_task.is_some_and(|expected| expected != &task) {
            return Err(format!(
                "request task diverged: tape names {}, World spawned {task}",
                expected_task.unwrap()
            ));
        }
        if self.client_handles.insert(task.clone(), handle).is_some() {
            return Err(format!("request task {task} already exists"));
        }
        self.next_injection += 1;
        self.trace.append(
            "client_injected",
            serde_json::json!({ "task": &task, "cell": cell }),
        );
        Ok(task)
    }

    fn poll_task(&mut self, task: &TaskId) -> Result<(), String> {
        let status = self
            .domain
            .poll_task(task)
            .map_err(|error| error.to_string())?;
        self.trace.append(
            "task_poll",
            serde_json::json!({
                "task": task,
                "status": match status {
                    TaskPoll::Pending => "pending",
                    TaskPoll::Complete => "complete",
                },
            }),
        );
        if status == TaskPoll::Complete {
            if let Some(handle) = self.effect_handles.remove(task) {
                let completed = self
                    .domain
                    .enter(|| handle.now_or_never())
                    .ok_or_else(|| format!("effect handle {task} was not ready after completion"))?
                    .map_err(|panic| format!("effect task {task} panicked: {panic}"))?;
                self.completed.insert(task.clone(), completed);
                self.trace.append("effect_completed", task);
            } else if let Some(handle) = self.client_handles.remove(task) {
                let outcome = self
                    .domain
                    .enter(|| handle.now_or_never())
                    .ok_or_else(|| format!("client handle {task} was not ready after completion"))?
                    .map_err(|panic| format!("client task {task} panicked: {panic}"))?;
                let outcome = client_outcome(outcome);
                self.trace.append("client_observed", &outcome);
                self.client_outcome = Some(outcome);
            }
        }
        self.capture_mailbox(task)
    }

    fn actor_step(&mut self, ready: &ActorReady) -> Result<(), String> {
        let input = match ready {
            ActorReady::Mailbox { .. } => {
                let Some(front) = self.mailbox.front() else {
                    return Err(format!("mailbox item {ready:?} is not ready"));
                };
                if &front.identity != ready {
                    return Err(format!(
                        "mailbox item {ready:?} is inapplicable; FIFO head is {:?}",
                        front.identity
                    ));
                }
                ActorInput::Message(self.mailbox.pop_front().unwrap().message)
            }
            ActorReady::Completed { task } => {
                let Some(completed) = self.completed.remove(task) else {
                    return Err(format!("effect completion {task} is not ready"));
                };
                ActorInput::Completed(completed)
            }
            ActorReady::Timer {
                slot,
                arm_ordinal,
                payload,
            } => {
                let key = (slot.clone(), *arm_ordinal);
                let Some(arm) = self.actor_timers.get(&key).cloned() else {
                    return Err(format!("Actor timer {ready:?} is not the current arm"));
                };
                if TimerPayload::from(&arm.timer) != *payload {
                    return Err(format!("Actor timer {ready:?} names the wrong payload"));
                }
                if arm.at_mono_ms > self.domain_mono_ms() {
                    return Err(format!(
                        "Actor timer {ready:?} is due at {}, but time is {}",
                        arm.at_mono_ms,
                        self.domain_mono_ms()
                    ));
                }
                let arm = self
                    .timer_slots
                    .fire(&arm.slot, *arm_ordinal)
                    .ok_or_else(|| format!("Actor timer {ready:?} was displaced"))?;
                self.actor_timers.remove(&key);
                ActorInput::TimerFired(arm.timer)
            }
        };
        self.trace.append("actor_step", ready);
        let domain = self.domain.clone();
        domain.enter(|| self.actor.step(input, &mut self.actor_out));
        self.drain_actor_output()
    }

    fn capture_mailbox(&mut self, sender: &TaskId) -> Result<(), String> {
        loop {
            match self.actor_rx.try_recv() {
                Ok(message) => {
                    let ordinal = self.send_ordinals.entry(sender.clone()).or_default();
                    let identity = ActorReady::Mailbox {
                        sender: sender.clone(),
                        send_ordinal: *ordinal,
                    };
                    *ordinal = ordinal.saturating_add(1);
                    self.trace.append(
                        "mailbox_ready",
                        serde_json::json!({
                            "identity": &identity,
                            "message": message_kind(&message),
                        }),
                    );
                    self.mailbox.push_back(MailboxReady { identity, message });
                }
                Err(mpsc::error::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    return Err("Actor mailbox disconnected".to_string());
                }
            }
        }
    }

    fn drain_actor_output(&mut self) -> Result<(), String> {
        for effect in self.actor_out.effects.drain(..) {
            let handle = self
                .domain
                .enter(|| self.domain.spawn_root("actor/effect", effect));
            let task = handle.id().clone();
            if self.effect_handles.insert(task.clone(), handle).is_some() {
                return Err(format!("effect task {task} already exists"));
            }
            self.trace.append("effect_spawned", &task);
        }
        for arm in self.actor_out.timers.drain(..) {
            if let Some(displaced) = self.timer_slots.install(&arm, arm.clone()) {
                self.actor_timers.remove(&(
                    TapeTimerSlot::from(&displaced.slot),
                    displaced.ordinal,
                ));
            }
            let key = (TapeTimerSlot::from(&arm.slot), arm.ordinal);
            self.trace.append(
                "actor_timer_armed",
                serde_json::json!({
                    "slot": &key.0,
                    "arm_ordinal": key.1,
                    "payload": TimerPayload::from(&arm.timer),
                    "at_mono_ms": arm.at_mono_ms,
                }),
            );
            self.actor_timers.insert(key, arm);
        }
        Ok(())
    }

    fn domain_mono_ms(&self) -> u64 {
        self.domain.enter(crate::asyncrt::mono_ms)
    }

    fn has_immediate_work(&self) -> bool {
        !self.mailbox.is_empty()
            || !self.completed.is_empty()
            || !self.domain.tasks().ready().is_empty()
            || !self.domain.due_timers().is_empty()
            || self
                .actor_timers
                .values()
                .any(|arm| arm.at_mono_ms <= self.domain_mono_ms())
    }

    fn next_ready_step(&self) -> Option<Step> {
        if let Some(mailbox) = self.mailbox.front() {
            return Some(Step::ActorStep {
                ready: mailbox.identity.clone(),
            });
        }
        if let Some(task) = self.completed.keys().next() {
            return Some(Step::ActorStep {
                ready: ActorReady::Completed { task: task.clone() },
            });
        }
        if let Some(task) = self.domain.tasks().ready().first() {
            return Some(Step::Poll { task: task.clone() });
        }
        if let Some(timer) = self.domain.due_timers().first() {
            return Some(Step::FireDomainTimer {
                timer: timer.clone(),
            });
        }
        self.actor_timers
            .values()
            .find(|arm| arm.at_mono_ms <= self.domain_mono_ms())
            .map(|arm| Step::ActorStep {
                ready: ActorReady::Timer {
                    slot: TapeTimerSlot::from(&arm.slot),
                    arm_ordinal: arm.ordinal,
                    payload: TimerPayload::from(&arm.timer),
                },
            })
    }
}

#[derive(Debug)]
struct RunArtifact {
    tape: DecisionTape,
    trace_hash: String,
    trace: Vec<String>,
    outcome: ClientOutcome,
}

fn record_smoke(seed: u64) -> Result<RunArtifact, String> {
    let config = WorldConfig::smoke();
    let header = TapeHeader {
        tape_version: TAPE_VERSION,
        engine_sha: engine_sha()?,
        config: config.clone(),
        seed,
    };
    let mut world = World::new(&config, seed)?;
    let mut tape = DecisionTape {
        header,
        steps: Vec::new(),
    };
    let incarnation = world.domain.incarnation().clone();
    record_step(
        &mut world,
        &mut tape,
        Step::ActorStart { incarnation },
    )?;
    drive_until_idle(&mut world, &mut tape)?;

    let generation = 0;
    let label = workload_label(seed, generation);
    let task = world.inject_request(generation, &label, CELL, None)?;
    tape.steps.push(Step::InjectRequest {
        generation,
        label,
        cell: CELL.to_string(),
        task,
    });
    drive_until_outcome(&mut world, &mut tape)?;
    let outcome = world
        .client_outcome
        .clone()
        .ok_or_else(|| "smoke request produced no client outcome".to_string())?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.trace.hash(),
        trace: world.trace.records,
        outcome,
    })
}

fn replay(tape: &DecisionTape) -> Result<RunArtifact, String> {
    if tape.header.tape_version != TAPE_VERSION {
        return Err(format!(
            "unsupported tape version {}",
            tape.header.tape_version
        ));
    }
    let current_sha = engine_sha()?;
    if tape.header.engine_sha != current_sha {
        return Err(format!(
            "tape engine SHA {} does not match {current_sha}",
            tape.header.engine_sha
        ));
    }
    let mut world = World::new(&tape.header.config, tape.header.seed)?;
    for (index, step) in tape.steps.iter().enumerate() {
        world
            .apply(step)
            .map_err(|reason| format!("inapplicable tape entry {index}: {reason}"))?;
    }
    let outcome = world
        .client_outcome
        .clone()
        .ok_or_else(|| "replay ended without a client outcome".to_string())?;
    Ok(RunArtifact {
        tape: tape.clone(),
        trace_hash: world.trace.hash(),
        trace: world.trace.records,
        outcome,
    })
}

fn record_step(world: &mut World, tape: &mut DecisionTape, step: Step) -> Result<(), String> {
    world.apply(&step)?;
    tape.steps.push(step);
    Ok(())
}

fn drive_until_idle(world: &mut World, tape: &mut DecisionTape) -> Result<(), String> {
    for _ in 0..MAX_STEPS {
        let Some(step) = world.next_ready_step() else {
            return Ok(());
        };
        record_step(world, tape, step)?;
    }
    Err(format!("World did not become idle in {MAX_STEPS} steps"))
}

fn drive_until_outcome(world: &mut World, tape: &mut DecisionTape) -> Result<(), String> {
    for _ in 0..MAX_STEPS {
        if world.client_outcome.is_some() {
            return Ok(());
        }
        let step = world
            .next_ready_step()
            .ok_or_else(|| "World stalled before the request completed".to_string())?;
        record_step(world, tape, step)?;
    }
    Err(format!(
        "World request did not complete in {MAX_STEPS} steps"
    ))
}

fn workload_label(seed: u64, generation: u64) -> String {
    let label = format!("workload/request/{generation}");
    let token = crate::asyncrt::rng::Tree::new(seed)
        .derive(&label)
        .stream()
        .next_u64();
    format!("{label}/{token:016x}")
}

fn client_outcome(outcome: Result<crate::actor::Routed, RequestError>) -> ClientOutcome {
    match outcome {
        Ok(routed) => match routed.route {
            Route::Local => ClientOutcome::Local {
                request: routed.request,
            },
            Route::Remote { node, epoch, .. } => ClientOutcome::Remote {
                request: routed.request,
                node,
                epoch,
            },
        },
        Err(error) => ClientOutcome::Error {
            error: format!("{error:?}"),
        },
    }
}

fn message_kind(message: &Message) -> &'static str {
    match message {
        Message::SampleLoad => "sample_load",
        Message::NudgeNodeLease => "nudge_node_lease",
        Message::BeginPreserve => "begin_preserve",
        Message::ReleaseAll => "release_all",
        Message::Drained { .. } => "drained",
        Message::Request { .. } => "request",
        Message::CancelRoute { .. } => "cancel_route",
        Message::WorkerRequest { .. } => "worker_request",
        Message::ActivityFinished { .. } => "activity_finished",
        Message::Output { .. } => "gate_write",
        Message::WsOutput { .. } => "ws_output",
        Message::WebSocketOpened { .. } => "websocket_opened",
        Message::WebSocketClosed { .. } => "websocket_closed",
        Message::AlarmObserved { .. } => "alarm_observed",
        Message::WakeHint { .. } => "wake_hint",
        Message::Evict { .. } => "evict",
        Message::InvalidateRemote { .. } => "invalidate_remote",
        Message::Snapshot { .. } => "snapshot",
        Message::Health { .. } => "health",
        Message::Presence { .. } => "presence",
        Message::ResidentEpoch { .. } => "resident_epoch",
    }
}

fn engine_sha() -> Result<String, String> {
    let output = Command::new("git")
        .args(["-C", env!("CARGO_MANIFEST_DIR"), "rev-parse", "HEAD"])
        .output()
        .map_err(|error| format!("run git rev-parse: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git rev-parse failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(|error| format!("engine SHA is not UTF-8: {error}"))?
        .trim()
        .to_string())
}

fn digest_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn smoke_world_records_round_trips_replays_and_double_runs() {
    let first = record_smoke(0x5eed_f00d).expect("record first smoke World");
    assert!(matches!(first.tape.steps.first(), Some(Step::ActorStart { .. })));
    assert!(matches!(first.outcome, ClientOutcome::Local { .. }));
    assert!(!first.trace.is_empty());

    let encoded = serde_json::to_vec_pretty(&first.tape).expect("serialize tape v1");
    let decoded: DecisionTape = serde_json::from_slice(&encoded).expect("deserialize tape v1");
    assert_eq!(decoded, first.tape);

    let replayed = replay(&decoded).expect("replay recorded tape");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    assert_eq!(replayed.outcome, first.outcome);

    let second = record_smoke(0x5eed_f00d).expect("record second smoke World");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
    assert_eq!(second.trace, first.trace);
}

#[test]
fn replay_rejects_an_inapplicable_task_poll() {
    let mut artifact = record_smoke(0x5eed_f00d).expect("record smoke World");
    let task = artifact
        .tape
        .steps
        .iter_mut()
        .find_map(|step| match step {
            Step::Poll { task } => Some(task),
            _ => None,
        })
        .expect("smoke tape contains a task poll");
    task.root.push_str("/missing");
    let error = replay(&artifact.tape).expect_err("edited poll must diverge");
    assert!(error.contains("inapplicable tape entry"), "{error}");
    assert!(error.contains("does not exist"), "{error}");
}

#[test]
fn s0_bucket_constructor_accepts_injected_store_facades() {
    let store: Arc<dyn ObjectStore> = Arc::new(object_store::memory::InMemory::new());
    let bucket = Bucket::with_stores(
        store.clone(),
        store,
        StorageBackend::S3,
        "test".to_string(),
        "world/".to_string(),
    );
    assert_eq!(bucket.scheme(), "s3");
}

#[test]
fn simulation_domain_parks_multiple_blocking_lanes_and_drives_their_timers() {
    let domain = Domain::simulation(IncarnationId::new("lane-node", 0), 41, 10_000, 100);
    let first = domain.enter(|| {
        crate::asyncrt::blocking(|| {
            crate::asyncrt::block_on(async {
                crate::asyncrt::sleep(Duration::from_millis(5)).await;
                11_u64
            })
        })
    });
    let second = domain.enter(|| {
        crate::asyncrt::blocking(|| {
            crate::asyncrt::block_on(async {
                crate::asyncrt::sleep(Duration::from_millis(7)).await;
                22_u64
            })
        })
    });
    let first_id = first.id().clone();
    let second_id = second.id().clone();

    assert_eq!(domain.poll_task(&first_id).unwrap(), TaskPoll::Pending);
    assert_eq!(domain.poll_task(&second_id).unwrap(), TaskPoll::Pending);
    let children = domain.tasks().ready();
    assert_eq!(children.len(), 2);
    assert!(children.iter().any(|child| {
        child.path.starts_with(&first_id.path) && child.path.len() == first_id.path.len() + 1
    }));
    assert!(children.iter().any(|child| {
        child.path.starts_with(&second_id.path) && child.path.len() == second_id.path.len() + 1
    }));
    for child in &children {
        assert_eq!(domain.poll_task(child).unwrap(), TaskPoll::Pending);
    }

    domain.set_clock(10_007, 107);
    let timers = domain.due_timers();
    assert_eq!(timers.len(), 2);
    for timer in &timers {
        domain.fire_timer(timer).unwrap();
    }
    for child in &children {
        assert_eq!(domain.poll_task(child).unwrap(), TaskPoll::Complete);
    }
    assert_eq!(domain.poll_task(&first_id).unwrap(), TaskPoll::Complete);
    assert_eq!(domain.poll_task(&second_id).unwrap(), TaskPoll::Complete);
    assert_eq!(domain.enter(|| first.now_or_never()).unwrap().unwrap(), 11);
    assert_eq!(domain.enter(|| second.now_or_never()).unwrap().unwrap(), 22);
    assert!(domain.tasks().ready().is_empty());
}

#[test]
fn simulation_domains_isolate_labeled_rng_and_host_services() {
    let incarnation = IncarnationId::new("rng-node", 3);
    let first = Domain::simulation(incarnation.clone(), 99, 1_000, 10);
    let twin = Domain::simulation(incarnation, 99, 1_000, 10);
    let other = Domain::simulation(IncarnationId::new("rng-node", 4), 99, 1_000, 10);
    let first_value = first.enter(|| crate::asyncrt::rng("session").next_u64());
    let twin_value = twin.enter(|| crate::asyncrt::rng("session").next_u64());
    let other_value = other.enter(|| crate::asyncrt::rng("session").next_u64());
    assert_eq!(first_value, twin_value);
    assert_ne!(first_value, other_value);

    first
        .services()
        .set_scripted_metrics(crate::host_services::HostMetricsSample {
            cpu_percent_x100: 17,
            rss_bytes: 23,
            in_use_bytes: 19,
        });
    assert_eq!(first.services().sample_metrics().rss_bytes, 23);
    assert_eq!(twin.services().sample_metrics().rss_bytes, 0);
}

#[test]
fn a_timeout_keeps_a_result_that_lands_on_the_deadline() {
    // tokio::time::timeout polls the value before the deadline, so a result
    // that arrives on the deadline still wins. The node-lease renewal bound
    // maps a timeout to Ambiguous, so the opposite bias turns a proven CAS
    // into a step-down exactly when the node is starved. The injected
    // timeout must keep the bias it replaces. The inner sleep and the
    // deadline both expire at 10_005, so this is the boundary case.
    let domain = Domain::simulation(IncarnationId::new("timeout-node", 0), 13, 10_000, 100);
    let task = domain.enter(|| {
        crate::asyncrt::blocking(|| {
            crate::asyncrt::block_on(async {
                crate::asyncrt::timeout(
                    Duration::from_millis(5),
                    crate::asyncrt::sleep(Duration::from_millis(5)),
                )
                .await
                .is_ok()
            })
        })
    });
    let id = task.id().clone();
    assert_eq!(domain.poll_task(&id).unwrap(), TaskPoll::Pending);
    let children = domain.tasks().ready();
    assert_eq!(children.len(), 1);
    for child in &children {
        assert_eq!(domain.poll_task(child).unwrap(), TaskPoll::Pending);
    }

    domain.set_clock(10_005, 105);
    let timers = domain.due_timers();
    assert_eq!(timers.len(), 2);
    for timer in &timers {
        domain.fire_timer(timer).unwrap();
    }
    for child in &children {
        assert_eq!(domain.poll_task(child).unwrap(), TaskPoll::Complete);
    }
    assert_eq!(domain.poll_task(&id).unwrap(), TaskPoll::Complete);
    assert!(
        domain.enter(|| task.now_or_never()).unwrap().unwrap(),
        "a future that completes on the deadline must beat the timeout"
    );
}

#[test]
fn an_expired_timeout_does_not_depend_on_polling_its_timer() {
    // A production Tokio future can consume its whole cooperative budget
    // before the timeout polls its Sleep. The timeout must therefore test the
    // domain clock after it polls the value. This World test leaves the due
    // timer unfired and proves that an expired bound still completes.
    let domain = Domain::simulation(IncarnationId::new("timeout-node", 0), 13, 10_000, 100);
    let task = domain.enter(|| {
        crate::asyncrt::blocking(|| {
            crate::asyncrt::block_on(async {
                crate::asyncrt::timeout(
                    Duration::from_millis(5),
                    std::future::poll_fn(|context| {
                        context.waker().wake_by_ref();
                        std::task::Poll::<()>::Pending
                    }),
                )
                .await
                .is_err()
            })
        })
    });
    let id = task.id().clone();
    assert_eq!(domain.poll_task(&id).unwrap(), TaskPoll::Pending);
    let children = domain.tasks().ready();
    assert_eq!(children.len(), 1);
    for child in &children {
        assert_eq!(domain.poll_task(child).unwrap(), TaskPoll::Pending);
    }

    domain.set_clock(10_005, 105);
    assert_eq!(domain.due_timers().len(), 1);
    for child in &children {
        assert_eq!(domain.poll_task(child).unwrap(), TaskPoll::Complete);
    }
    assert_eq!(domain.poll_task(&id).unwrap(), TaskPoll::Complete);
    assert!(
        domain.enter(|| task.now_or_never()).unwrap().unwrap(),
        "an expired timeout must not wait for a cooperative timer poll"
    );
}

#[test]
fn timer_slots_assign_ordinals_and_displace_only_the_same_slot() {
    let mut slots = TimerSlots::default();
    let (first, displaced) = slots.arm(Timer::NodeLeaseRenew { generation: 3 }, 50, "first");
    assert_eq!(first.ordinal, 0);
    assert_eq!(displaced, None);
    let (second, displaced) =
        slots.arm(Timer::NodeLeaseRenew { generation: 4 }, 60, "second");
    assert_eq!(second.ordinal, 1);
    assert_eq!(displaced, Some("first"));
    assert_eq!(slots.fire(&first.slot, first.ordinal), None);
    assert_eq!(slots.fire(&second.slot, second.ordinal), Some("second"));

    let (deadline_a, displaced) =
        slots.arm(Timer::OperationDeadline { op: 8 }, 70, "deadline-a");
    assert_eq!(displaced, None);
    let (deadline_b, displaced) =
        slots.arm(Timer::OperationDeadline { op: 9 }, 70, "deadline-b");
    assert_eq!(displaced, None);
    assert_ne!(deadline_a.slot, deadline_b.slot);
}
