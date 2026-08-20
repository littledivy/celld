// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// S1 runs the shipping single-node Actor, ownership adapter, LTX replicator,
// and SQLite lifecycle under the deterministic domain and staged SimStore.

use crate::actor::{
    Actor, ActorIdentity, ActorInput, AdmissionLimits, AppHandle, CompletedEffect,
    DrainPinRegistry, Message, StepOutput, TimerArm, TimerSlot, TimerSlots, WebSocketFuture,
};
use crate::asyncrt;
use crate::asyncrt::{Domain, IncarnationId, TaskHandle, TaskId, TaskPoll, TimerId};
use crate::bucket::{Bucket, StorageBackend};
use crate::conformance_o3_oracle::{apply_plan, plan_snapshot, read_world_rows, OraclePlan};
use crate::conformance_sim_cell_host::{
    boundary_contract_rows, CancellationContract, CellOp, EscapeChannel, EscapeIntent,
    HostObservation, ScriptEffect, SimCellHost, WorkloadMutation,
};
use crate::conformance_sim_store::{
    OperationClass, SimStore, StoreOpId, StoreSnapshot, StoreStage, StoreVersion,
};
use crate::host_services::EngineSabotage;
use crate::js::{ArmGate, WsOut};
use crate::ltx_repl::{CompactionConfig, LtxRepl};
use crate::machine::DEFAULT_MAX_OUTBOUND_WEBSOCKETS;
use crate::ownership_store::BucketOwnership;
use crate::peer_auth::PeerAuth;
use crate::replication::ActivationOptions;
use crate::wake::WakeFlusher;
use celld_logic::{RequestError, Route, Timer};
use futures_util::FutureExt as _;
use object_store::ObjectStore as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::process::Command;
use std::sync::Arc;
use tokio::sync::mpsc;

const NODE: &str = "node-a";
const CELL: &str = "Counter:alpha";
const WALL_START: i64 = 1_800_000_000_000;
const MONO_START: u64 = 1_000;
const MAX_STEPS: usize = 20_000;
const TAPE_VERSION: u32 = 2;
const DESIGN_SHA: &str = "5fb495b07fcfb808ca865a6c0d08cc5f388e2a8b";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TapeHeader {
    version: u32,
    engine_sha: String,
    design_sha: String,
    config: TapeConfig,
    seed: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TapeConfig {
    node: String,
    wall_start_ms: i64,
    mono_start_ms: u64,
    store_page_size: usize,
}

impl TapeConfig {
    fn s1() -> Self {
        Self {
            node: NODE.to_string(),
            wall_start_ms: WALL_START,
            mono_start_ms: MONO_START,
            store_page_size: 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct DecisionTape {
    header: TapeHeader,
    steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Step {
    ActorStart {
        incarnation: IncarnationId,
    },
    Inject {
        label: String,
        cell: String,
        script: Vec<CellOp>,
        task: TaskId,
    },
    InjectPut {
        label: String,
        key: String,
        body: Vec<u8>,
        task: TaskId,
    },
    InjectSampleLoad {
        task: TaskId,
    },
    InjectEvict {
        cell: String,
        task: TaskId,
    },
    Poll {
        task: TaskId,
    },
    CancelClient {
        task: TaskId,
    },
    Actor {
        ready: ActorReady,
    },
    Store {
        operation: StoreOpId,
        stage: StoreStage,
    },
    FireDomainTimer {
        timer: TimerId,
    },
    AdvanceTime {
        wall_ms: i64,
        mono_ms: u64,
    },
    OracleCheck {
        version: StoreVersion,
        observed_rows: Vec<String>,
    },
    Quiesce,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ActorReady {
    Mailbox {
        sender: TaskId,
        ordinal: u64,
    },
    Completed {
        task: TaskId,
    },
    Timer {
        slot: TapeTimerSlot,
        ordinal: u64,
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
enum DriverObservation {
    HandedOff {
        request: u64,
        epoch: u64,
    },
    LocalCommitted {
        request: u64,
        position: u64,
        transformation: WorkloadMutation,
    },
    Read {
        request: u64,
        tags: Vec<String>,
    },
    GateSubmitted {
        request: u64,
        position: u64,
    },
    GateReturned {
        request: u64,
        position: u64,
        ok: bool,
    },
    /// The read side of the same gate: a request that wrote nothing asks the
    /// core whether the cell has an unproven write it can reveal.
    ReadGateSubmitted {
        request: u64,
    },
    ReadGateReturned {
        request: u64,
        ok: bool,
    },
    Escape {
        request: u64,
        channel: EscapeChannel,
        write_set: BTreeSet<String>,
        position: u64,
        cancellation: CancellationContract,
    },
    AlarmObserved {
        request: u64,
        at_ms: Option<i64>,
    },
    WsQueued {
        request: u64,
        socket: u64,
        intent: EscapeIntent,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DriverOutcome {
    Success {
        request: u64,
        reads: Vec<Vec<String>>,
    },
    Error {
        request: Option<u64>,
        error: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ModelSabotage {
    AcknowledgeWithoutPosition,
    EscapeBeforeGate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum HarnessSabotage {
    CommonModeO3Expectation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TraceRecord {
    sequence: u64,
    observation: String,
    payload: serde_json::Value,
}

#[derive(Default)]
struct Oracle {
    records: Vec<String>,
    o1_submitted: BTreeSet<TaskId>,
    o1_handed_off: BTreeSet<u64>,
    o1_local_commits: Vec<(u64, u64, WorkloadMutation)>,
    o1_released: Vec<u64>,
    o1_client_observed: Vec<DriverOutcome>,
    o2_escapes: Vec<(EscapeChannel, BTreeSet<String>, CancellationContract)>,
    successful_gates: BTreeSet<(u64, u64)>,
    committed_unproven: BTreeSet<u64>,
    pre_gate_escapes: Vec<(u64, EscapeChannel, u64)>,
    o4_steps: u64,
}

impl Oracle {
    /// Record a local commit as unproven. This is the CELL's state, not any
    /// one request's.
    ///
    /// The escape guard below used to ask whether the ESCAPING request had
    /// written -- exactly the event-delta question the runtime got wrong in
    /// #138 and #145. A handler that only reads has an empty write set, so
    /// "escaped implies durable" held vacuously and a read-only escape
    /// revealing another channel's pending write was invisible to this
    /// harness. It is the reason the World did not catch #145.
    ///
    /// Every commit recorded here comes from a routed request's script, and
    /// every such request takes a gate, so the set drains. An alarm handler's
    /// write would not, because it proves durability inline and takes no gate
    /// (#159) -- but the World models an alarm as an arm, `ScriptEffect::Alarm`,
    /// never as a handler that commits, so no such entry can be created. If
    /// that ever changes, exclude it here rather than letting it stick.
    fn commit_unproven(&mut self, position: u64) {
        self.committed_unproven.insert(position);
    }

    /// A proof covers every position at or below the one it proved, which is
    /// the same rule `durable_reached` applies to a gated write. Fed from the
    /// store's own proof observation, so the oracle does not depend on when the
    /// driver notices.
    fn proven_through(&mut self, position: u64) {
        self.committed_unproven.retain(|pending| *pending > position);
    }

    /// A failed proof resets the cell and discards what it could not prove, so
    /// nothing that survives can reveal those writes.
    fn discard_unproven(&mut self) {
        self.committed_unproven.clear();
    }

    fn holds_unproven_commit(&self) -> bool {
        !self.committed_unproven.is_empty()
    }

    fn append(&mut self, observation: &str, payload: impl Serialize) {
        let record = TraceRecord {
            sequence: self.records.len() as u64,
            observation: observation.to_string(),
            payload: serde_json::to_value(payload).expect("serialize S1 trace"),
        };
        self.records
            .push(serde_json::to_string(&record).expect("encode S1 trace"));
    }

    fn hash(&self) -> String {
        let mut bytes = Vec::new();
        for record in &self.records {
            bytes.extend_from_slice(record.as_bytes());
            bytes.push(b'\n');
        }
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

struct S2Scheduler {
    state: u64,
    choices: Vec<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct S2ScheduleReport {
    pub branching: usize,
    pub non_first: usize,
    pub fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct S2ScheduledRun {
    pub trace_hash: String,
    pub schedule: S2ScheduleReport,
}

impl S2Scheduler {
    fn new(seed: u64) -> Self {
        Self {
            state: seed,
            choices: Vec::new(),
        }
    }

    fn choose(&mut self, width: usize) -> usize {
        debug_assert!(width > 0);
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
        let selected = (mixed % width as u64) as usize;
        self.choices.push((width, selected));
        selected
    }

    fn finish(self, trace_hash: String) -> S2ScheduledRun {
        let branching = self
            .choices
            .iter()
            .filter(|(width, _)| *width > 1)
            .count();
        let non_first = self
            .choices
            .iter()
            .filter(|(width, selected)| *width > 1 && *selected > 0)
            .count();
        let mut hash = Sha256::new();
        for (width, selected) in &self.choices {
            hash.update((*width as u64).to_le_bytes());
            hash.update((*selected as u64).to_le_bytes());
        }
        let fingerprint = hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        S2ScheduledRun {
            trace_hash,
            schedule: S2ScheduleReport {
                branching,
                non_first,
                fingerprint,
            },
        }
    }
}

struct MailboxReady {
    identity: ActorReady,
    message: Message,
}

struct World {
    _directory: tempfile::TempDir,
    domain: Domain,
    store: Arc<SimStore>,
    host: SimCellHost,
    actor: Actor,
    actor_out: StepOutput,
    actor_rx: mpsc::UnboundedReceiver<Message>,
    fence_rx: mpsc::UnboundedReceiver<i32>,
    app: AppHandle,
    effect_handles: BTreeMap<TaskId, TaskHandle<CompletedEffect>>,
    completed: BTreeMap<TaskId, CompletedEffect>,
    driver_handles: BTreeMap<TaskId, TaskHandle<DriverOutcome>>,
    admin_handles: BTreeMap<TaskId, TaskHandle<Result<(), String>>>,
    driver_rx: mpsc::UnboundedReceiver<DriverObservation>,
    driver_tx: mpsc::UnboundedSender<DriverObservation>,
    mailbox: VecDeque<MailboxReady>,
    send_ordinals: BTreeMap<TaskId, u64>,
    timer_slots: TimerSlots<TimerArm>,
    actor_timers: BTreeMap<(TapeTimerSlot, u64), TimerArm>,
    held_ltx: Option<StoreOpId>,
    hold_next_ltx: bool,
    gate_waiters: BTreeMap<u64, TaskId>,
    released_waiters: BTreeSet<u64>,
    outcomes: Vec<DriverOutcome>,
    host_events: Vec<HostObservation>,
    runtime_stops: usize,
    halt: Option<i32>,
    next_ws: u64,
    ws_receivers: BTreeMap<u64, mpsc::UnboundedReceiver<WsOut>>,
    ws_intents: BTreeMap<u64, (u64, EscapeIntent, u32)>,
    model_sabotages: BTreeSet<ModelSabotage>,
    harness_sabotages: BTreeSet<HarnessSabotage>,
    oracle: Oracle,
}

impl World {
    fn new(seed: u64) -> Result<Self, String> {
        Self::new_with_sabotages(seed, &[])
    }

    fn new_with_sabotages(seed: u64, sabotages: &[EngineSabotage]) -> Result<Self, String> {
        Self::new_with_faults(seed, sabotages, &[])
    }

    fn new_with_faults(
        seed: u64,
        sabotages: &[EngineSabotage],
        model_sabotages: &[ModelSabotage],
    ) -> Result<Self, String> {
        Self::new_with_all_faults(seed, sabotages, model_sabotages, &[])
    }

    fn new_with_all_faults(
        seed: u64,
        sabotages: &[EngineSabotage],
        model_sabotages: &[ModelSabotage],
        harness_sabotages: &[HarnessSabotage],
    ) -> Result<Self, String> {
        Self::new_with_storage(
            seed,
            sabotages,
            model_sabotages,
            harness_sabotages,
            None,
            None,
            256,
        )
    }

    fn new_with_storage(
        seed: u64,
        sabotages: &[EngineSabotage],
        model_sabotages: &[ModelSabotage],
        harness_sabotages: &[HarnessSabotage],
        directory: Option<tempfile::TempDir>,
        filesystem: Option<Arc<dyn celld_ltx::FileSystem>>,
        compaction_min_txids: u64,
    ) -> Result<Self, String> {
        let directory = match directory {
            Some(directory) => directory,
            None => tempfile::tempdir().map_err(|error| error.to_string())?,
        };
        let domain = match filesystem {
            Some(filesystem) => Domain::simulation_with_filesystem(
                IncarnationId::new(NODE, 0),
                seed,
                WALL_START,
                MONO_START,
                filesystem,
            ),
            None => Domain::simulation(IncarnationId::new(NODE, 0), seed, WALL_START, MONO_START),
        };
        for sabotage in sabotages {
            domain.arm_sabotage(*sabotage);
        }
        let store = Arc::new(SimStore::new(2));
        let store_for_replication: Arc<dyn object_store::ObjectStore> =
            Arc::new(store.node(NODE, 0));
        let host = domain.enter(|| {
            SimCellHost::new(
                directory.path(),
                store_for_replication,
                Some(CompactionConfig {
                    min_txids: compaction_min_txids,
                    concurrency: 2,
                }),
                2_000,
            )
        });

        let ordinary: Arc<dyn object_store::ObjectStore> = Arc::new(store.node(NODE, 0));
        let conditional: Arc<dyn object_store::ObjectStore> = Arc::new(store.node(NODE, 0));
        let bucket = Bucket::with_stores(
            ordinary,
            conditional,
            StorageBackend::S3,
            "world".to_string(),
            String::new(),
        );
        let wake_flusher = Arc::new(WakeFlusher::new());
        let wake_bucket = bucket.clone();
        domain.enter(|| {
            crate::js::set_arm_gate(ArmGate {
                bucket: wake_bucket,
                flusher: wake_flusher,
            });
        });
        let ownership = crate::actor::Ownership::Bucket(Arc::new(
            BucketOwnership::new(
                bucket.clone(),
                bucket,
                NODE.to_string(),
                "s1-generation".to_string(),
            )
            .with_lease_ttl_ms(60_000),
        ));
        let (actor_tx, actor_rx) = mpsc::unbounded_channel();
        let (fence_tx, fence_rx) = mpsc::unbounded_channel();
        let mut actor = domain
            .enter(|| {
                Actor::from_environment_with_scripted_host(
                    AdmissionLimits {
                        resident: 8,
                        activations: 4,
                        evictions: 2,
                        releases: 4,
                    },
                    false,
                    fence_tx,
                    host.clone(),
                    Some(ownership),
                    ActorIdentity {
                        node: NODE.to_string(),
                        advertise: "http://127.0.0.1:1".to_string(),
                        region: "test".to_string(),
                    },
                    None,
                )
                .now_or_never()
                .expect("the Actor constructor does not suspend")
            })
            .map_err(|error| format!("construct S1 Actor: {error:#}"))?;
        actor.lease_spec.ttl_ms = 60_000;
        let (websocket_tx, _websocket_rx) = mpsc::unbounded_channel::<WebSocketFuture>();
        let app = AppHandle {
            tx: actor_tx,
            runtime: None,
            assets: Arc::new(HashMap::new()),
            asset_script: None,
            peer_http: reqwest::Client::new(),
            peer_auth: Arc::new(
                PeerAuth::new([9; 32], NODE.to_string())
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
        let (driver_tx, driver_rx) = mpsc::unbounded_channel();
        Ok(Self {
            _directory: directory,
            domain,
            store,
            host,
            actor,
            actor_out: StepOutput::default(),
            actor_rx,
            fence_rx,
            app,
            effect_handles: BTreeMap::new(),
            completed: BTreeMap::new(),
            driver_handles: BTreeMap::new(),
            admin_handles: BTreeMap::new(),
            driver_rx,
            driver_tx,
            mailbox: VecDeque::new(),
            send_ordinals: BTreeMap::new(),
            timer_slots: TimerSlots::default(),
            actor_timers: BTreeMap::new(),
            held_ltx: None,
            hold_next_ltx: false,
            gate_waiters: BTreeMap::new(),
            released_waiters: BTreeSet::new(),
            outcomes: Vec::new(),
            host_events: Vec::new(),
            runtime_stops: 0,
            halt: None,
            next_ws: 1,
            ws_receivers: BTreeMap::new(),
            ws_intents: BTreeMap::new(),
            model_sabotages: model_sabotages.iter().copied().collect(),
            harness_sabotages: harness_sabotages.iter().copied().collect(),
            oracle: Oracle::default(),
        })
    }

    fn start(&mut self, tape: &mut DecisionTape) -> Result<(), String> {
        let incarnation = self.domain.incarnation().clone();
        let domain = self.domain.clone();
        domain.enter(|| self.actor.start(&mut self.actor_out));
        self.oracle.append("actor_start", self.domain.incarnation());
        self.record_o4();
        self.oracle.o4_steps += 1;
        self.drain_actor_output()?;
        self.capture_fence()?;
        tape.steps.push(Step::ActorStart { incarnation });
        Ok(())
    }

    fn inject(
        &mut self,
        label: impl Into<String>,
        cell: impl Into<String>,
        script: Vec<CellOp>,
        tape: &mut DecisionTape,
    ) -> Result<TaskId, String> {
        let label = label.into();
        let cell = cell.into();
        let app = self.app.clone();
        let host = self.host.clone();
        let observations = self.driver_tx.clone();
        let driver_cell = cell.clone();
        let driver_script = script.clone();
        let model_sabotages = self.model_sabotages.clone();
        let socket = self.next_ws;
        self.next_ws = self.next_ws.saturating_add(1);
        let (ws_tx, ws_rx) = mpsc::unbounded_channel();
        self.domain
            .enter(|| crate::js::ws_register_hibernatable_for_test(socket, &cell, ws_tx));
        self.ws_receivers.insert(socket, ws_rx);
        let domain = self.domain.clone();
        let handle = domain.enter(|| {
            domain.spawn_root(label.clone(), async move {
                run_driver(
                    app,
                    host,
                    observations,
                    driver_cell,
                    driver_script,
                    socket,
                    model_sabotages,
                )
                .await
            })
        });
        let task = handle.id().clone();
        self.driver_handles.insert(task.clone(), handle);
        self.oracle.o1_submitted.insert(task.clone());
        self.oracle.append(
            "o1_submitted",
            serde_json::json!({ "task": &task, "cell": &cell }),
        );
        tape.steps.push(Step::Inject {
            label,
            cell,
            script,
            task: task.clone(),
        });
        Ok(task)
    }

    fn inject_put(
        &mut self,
        label: impl Into<String>,
        key: impl Into<String>,
        body: Vec<u8>,
        tape: &mut DecisionTape,
    ) -> Result<TaskId, String> {
        let label = label.into();
        let key = key.into();
        let node = self.store.node(NODE, 0);
        let put_key = key.clone();
        let put_body = body.clone();
        let domain = self.domain.clone();
        let handle = domain.enter(|| {
            domain.spawn_root(label.clone(), async move {
                node.put(
                    &object_store::path::Path::from(put_key),
                    bytes::Bytes::from(put_body).into(),
                )
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
            })
        });
        let task = handle.id().clone();
        self.admin_handles.insert(task.clone(), handle);
        self.oracle.append(
            "admin_put_submitted",
            serde_json::json!({ "task": &task, "key": &key }),
        );
        tape.steps.push(Step::InjectPut {
            label,
            key,
            body,
            task: task.clone(),
        });
        Ok(task)
    }

    fn inject_sample_load(&mut self, tape: &mut DecisionTape) -> Result<TaskId, String> {
        let tx = self.app.tx.clone();
        let domain = self.domain.clone();
        let handle = domain.enter(|| {
            domain.spawn_root("s2/pressure/sample", async move {
                tx.send(Message::SampleLoad)
                    .map_err(|_| "Actor stopped before the load sample".to_string())
            })
        });
        let task = handle.id().clone();
        self.admin_handles.insert(task.clone(), handle);
        tape.steps.push(Step::InjectSampleLoad { task: task.clone() });
        Ok(task)
    }

    fn inject_evict(
        &mut self,
        cell: impl Into<String>,
        tape: &mut DecisionTape,
    ) -> Result<TaskId, String> {
        let cell = cell.into();
        let app = self.app.clone();
        let requested = cell.clone();
        let domain = self.domain.clone();
        let handle = domain.enter(|| {
            domain.spawn_root("s2/evict/request", async move {
                app.evict(requested).await;
                Ok(())
            })
        });
        let task = handle.id().clone();
        self.admin_handles.insert(task.clone(), handle);
        tape.steps.push(Step::InjectEvict {
            cell,
            task: task.clone(),
        });
        Ok(task)
    }

    fn apply(&mut self, step: &Step) -> Result<(), String> {
        match step {
            Step::ActorStart { incarnation } => {
                if self.domain.incarnation() != incarnation {
                    return Err(format!(
                        "Actor incarnation diverged: tape {incarnation:?}, actual {:?}",
                        self.domain.incarnation()
                    ));
                }
                let domain = self.domain.clone();
                domain.enter(|| self.actor.start(&mut self.actor_out));
                self.oracle.append("actor_start", self.domain.incarnation());
                self.record_o4();
                self.drain_actor_output()?;
                self.capture_fence()
            }
            Step::Inject {
                label,
                cell,
                script,
                task,
            } => {
                let mut scratch = DecisionTape {
                    header: tape_header(0)?,
                    steps: Vec::new(),
                };
                let actual =
                    self.inject(label.clone(), cell.clone(), script.clone(), &mut scratch)?;
                if &actual != task {
                    return Err(format!(
                        "driver task diverged: tape {task}, actual {actual}"
                    ));
                }
                Ok(())
            }
            Step::InjectPut {
                label,
                key,
                body,
                task,
            } => {
                let mut scratch = DecisionTape {
                    header: tape_header(0)?,
                    steps: Vec::new(),
                };
                let actual =
                    self.inject_put(label.clone(), key.clone(), body.clone(), &mut scratch)?;
                if &actual != task {
                    return Err(format!("admin task diverged: tape {task}, actual {actual}"));
                }
                Ok(())
            }
            Step::InjectSampleLoad { task } => {
                let mut scratch = DecisionTape {
                    header: tape_header(0)?,
                    steps: Vec::new(),
                };
                let actual = self.inject_sample_load(&mut scratch)?;
                if &actual != task {
                    return Err(format!("sample task diverged: tape {task}, actual {actual}"));
                }
                Ok(())
            }
            Step::InjectEvict { cell, task } => {
                let mut scratch = DecisionTape {
                    header: tape_header(0)?,
                    steps: Vec::new(),
                };
                let actual = self.inject_evict(cell.clone(), &mut scratch)?;
                if &actual != task {
                    return Err(format!("evict task diverged: tape {task}, actual {actual}"));
                }
                Ok(())
            }
            Step::Poll { task } => self.poll_task(task),
            Step::CancelClient { task } => {
                if !self.domain.tasks().cancel(task) {
                    return Err(format!("client task {task} cannot be cancelled"));
                }
                self.driver_handles
                    .remove(task)
                    .ok_or_else(|| format!("task {task} is not a client driver"))?;
                self.oracle.append("o1_client_cancelled", task);
                self.capture_mailbox(task)?;
                self.capture_driver(task);
                self.capture_host();
                self.capture_ws();
                Ok(())
            }
            Step::Actor { ready } => self.actor_step(ready),
            Step::Store { operation, stage } => {
                let c1_requests = if matches!(stage, StoreStage::BodyDelivered)
                    && self
                        .store
                        .pending()
                        .into_iter()
                        .find(|pending| &pending.id == operation)
                        .and_then(|pending| pending.key)
                        .is_some_and(|key| key.ends_with("/own.json"))
                {
                    self.gate_waiters.keys().copied().collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                self.store.apply(operation, stage.clone())?;
                self.oracle.append(
                    "store_stage",
                    serde_json::json!({ "operation": operation, "stage": stage }),
                );
                for request in c1_requests {
                    self.oracle.append(
                        "o1_c1_ownership_read",
                        serde_json::json!({ "request": request }),
                    );
                }
                Ok(())
            }
            Step::FireDomainTimer { timer } => {
                self.domain
                    .fire_timer(timer)
                    .map_err(|error| error.to_string())?;
                self.oracle.append("domain_timer", timer);
                Ok(())
            }
            Step::AdvanceTime { wall_ms, mono_ms } => {
                self.domain.set_clock(*wall_ms, *mono_ms);
                self.oracle.append(
                    "time_advanced",
                    serde_json::json!({ "wall_ms": wall_ms, "mono_ms": mono_ms }),
                );
                Ok(())
            }
            Step::OracleCheck {
                version,
                observed_rows,
            } => self.run_o3_check(*version, observed_rows),
            Step::Quiesce => {
                if let Some(ready) = self.next_step() {
                    return Err(format!(
                        "World is not quiescent; next ready step is {ready:?}"
                    ));
                }
                self.oracle.append("quiesce", ());
                Ok(())
            }
        }
    }

    fn check_o3(
        &mut self,
        tape: &mut DecisionTape,
        observed_rows: Vec<String>,
    ) -> Result<(), String> {
        let mut observed_rows = observed_rows;
        observed_rows.sort();
        self.record_step(
            tape,
            Step::OracleCheck {
                version: self.store.version(),
                observed_rows,
            },
        )
    }

    fn put_object(
        &mut self,
        label: impl Into<String>,
        key: impl Into<String>,
        body: Vec<u8>,
        tape: &mut DecisionTape,
    ) -> Result<(), String> {
        let key = key.into();
        let task = self.inject_put(label, key.clone(), body, tape)?;
        self.record_step(tape, Step::Poll { task: task.clone() })?;
        let operation = self
            .store
            .pending()
            .into_iter()
            .find(|operation| {
                operation.id.submitting_task == task && operation.key.as_deref() == Some(&key)
            })
            .ok_or_else(|| format!("admin PUT for {key} did not reach Submitted"))?
            .id;
        for stage in [
            StoreStage::BodyAccepted,
            StoreStage::Committed,
            StoreStage::ResponseDelivered,
        ] {
            self.record_step(
                tape,
                Step::Store {
                    operation: operation.clone(),
                    stage,
                },
            )?;
        }
        self.record_step(tape, Step::Poll { task })
    }

    fn run_o3_check(
        &mut self,
        version: StoreVersion,
        observed_rows: &[String],
    ) -> Result<(), String> {
        let snapshot = self
            .store
            .pin(version)
            .ok_or_else(|| format!("O3 store version {version:?} is not pinned"))?;
        self.oracle.append(
            "oracle_check_started",
            serde_json::json!({ "version": version }),
        );
        let plan = plan_snapshot(&snapshot, CELL, None)?;
        let independent = apply_plan(&plan)?;
        let independent_rows = read_world_rows(&independent.bytes)?;
        let common_mode = self
            .harness_sabotages
            .contains(&HarnessSabotage::CommonModeO3Expectation);
        let shipping = run_shipping_restore(&self.store, &snapshot, &plan)?;
        let (expected_observed_rows, expected_source) = if common_mode {
            self.oracle.append(
                "o3_common_mode_sabotage",
                serde_json::json!({
                    "version": version,
                    "shipping_rows": shipping.rows,
                    "ignored_observed_rows": observed_rows,
                }),
            );
            (shipping.rows.as_slice(), "shipping restore")
        } else {
            (observed_rows, "production read")
        };
        if independent_rows != expected_observed_rows {
            return Err(format!(
                "O3 independent image at {version:?} has {independent_rows:?}; the {expected_source} returned {expected_observed_rows:?}"
            ));
        }
        if shipping.rows != independent_rows {
            return Err(format!(
                "O3 shipping restore has {:?}; the independent image has {independent_rows:?}",
                shipping.rows
            ));
        }
        let expected_keys = plan
            .files
            .iter()
            .map(|file| file.key.clone())
            .collect::<Vec<_>>();
        if shipping.ltx_gets != expected_keys {
            return Err(format!(
                "O3 shipping restore fetched {:?}; the independent plan selected {expected_keys:?}",
                shipping.ltx_gets
            ));
        }
        self.oracle.append(
            "o3_restore_differential",
            serde_json::json!({
                "version": version,
                "epoch": plan.epoch,
                "cap": plan.cap,
                "objects": expected_keys,
                "rows": independent_rows,
                "shipping_epoch": shipping.source_epoch,
            }),
        );
        Ok(())
    }
}

impl World {
    fn poll_task(&mut self, task: &TaskId) -> Result<(), String> {
        let poll = self
            .domain
            .poll_task(task)
            .map_err(|error| error.to_string())?;
        self.oracle.append(
            "task_poll",
            serde_json::json!({
                "task": task,
                "status": match poll {
                    TaskPoll::Pending => "pending",
                    TaskPoll::Complete => "complete",
                },
            }),
        );
        if poll == TaskPoll::Complete {
            if let Some(handle) = self.effect_handles.remove(task) {
                let completed = self
                    .domain
                    .enter(|| handle.now_or_never())
                    .ok_or_else(|| format!("effect {task} was not ready"))?
                    .map_err(|panic| format!("effect {task} panicked: {panic}"))?;
                self.completed.insert(task.clone(), completed);
                self.oracle.append("actor_effect_completed", task);
            } else if let Some(handle) = self.driver_handles.remove(task) {
                let outcome = self
                    .domain
                    .enter(|| handle.now_or_never())
                    .ok_or_else(|| format!("driver {task} was not ready"))?
                    .map_err(|panic| format!("driver {task} panicked: {panic}"))?;
                self.oracle.o1_client_observed.push(outcome.clone());
                self.oracle.append("o1_client_observed", &outcome);
                self.outcomes.push(outcome);
            } else if let Some(handle) = self.admin_handles.remove(task) {
                let result = self
                    .domain
                    .enter(|| handle.now_or_never())
                    .ok_or_else(|| format!("admin task {task} was not ready"))?
                    .map_err(|panic| format!("admin task {task} panicked: {panic}"))?;
                result?;
                self.oracle.append("admin_put_completed", task);
            }
        }
        self.capture_mailbox(task)?;
        self.capture_driver(task);
        self.capture_host();
        self.capture_ws();
        Ok(())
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
                let completed = self
                    .completed
                    .remove(task)
                    .ok_or_else(|| format!("effect completion {task} is not ready"))?;
                ActorInput::Completed(completed)
            }
            ActorReady::Timer {
                slot,
                ordinal,
                payload,
            } => {
                let key = (slot.clone(), *ordinal);
                let arm = self
                    .actor_timers
                    .get(&key)
                    .cloned()
                    .ok_or_else(|| format!("Actor timer {ready:?} is not armed"))?;
                if TimerPayload::from(&arm.timer) != *payload {
                    return Err(format!("Actor timer {ready:?} names the wrong payload"));
                }
                if arm.at_mono_ms > self.mono_ms() {
                    return Err(format!("Actor timer {ready:?} is not due"));
                }
                let arm = self
                    .timer_slots
                    .fire(&arm.slot, *ordinal)
                    .ok_or_else(|| format!("Actor timer {ready:?} was displaced"))?;
                self.actor_timers.remove(&key);
                ActorInput::TimerFired(arm.timer)
            }
        };
        self.oracle.append("actor_step", ready);
        let domain = self.domain.clone();
        domain.enter(|| self.actor.step(input, &mut self.actor_out));
        self.oracle.o4_steps = self.oracle.o4_steps.saturating_add(1);
        self.record_o4();

        for (request, task) in &self.gate_waiters {
            if self.released_waiters.contains(request) {
                continue;
            }
            // The Actor no longer holds the response: this is the engine's own
            // answer and the only direct observation of a release.
            let unheld = !self.actor.response_held_for_test(*request);
            // The waiter became ready: this is a harness inference, not an
            // engine event. `response_held_for_test` covers the WebSocket
            // barrier as well as the response gate, so for a WebSocket-output
            // request the Actor-owned barrier can still be held here. Record
            // which of the two fired, so a schedule that leans on the inference
            // says so in its trace instead of weakening silently.
            let waiter_ready = self.domain.tasks().is_ready(task);
            if !unheld && !waiter_ready {
                continue;
            }
            self.released_waiters.insert(*request);
            self.oracle.o1_released.push(*request);
            self.oracle.append(
                "o1_response_released",
                serde_json::json!({
                    "request": request,
                    "source": if unheld { "actor" } else { "waiter_ready" },
                }),
            );
        }
        self.drain_actor_output()?;
        self.capture_fence()?;
        self.capture_host();
        self.capture_ws();
        Ok(())
    }

    fn capture_mailbox(&mut self, sender: &TaskId) -> Result<(), String> {
        loop {
            match self.actor_rx.try_recv() {
                Ok(message) => {
                    if let Message::ActivityFinished {
                        cell,
                        alarm_at_ms: Some(at_ms),
                        alarm_covered,
                        ..
                    } = &message
                    {
                        self.oracle.append(
                            "activity_alarm_coverage",
                            serde_json::json!({
                                "cell": cell,
                                "at_ms": at_ms,
                                "covered": alarm_covered,
                            }),
                        );
                    }
                    let ordinal = self.send_ordinals.entry(sender.clone()).or_default();
                    let identity = ActorReady::Mailbox {
                        sender: sender.clone(),
                        ordinal: *ordinal,
                    };
                    *ordinal = ordinal.saturating_add(1);
                    self.oracle.append(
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

    fn capture_driver(&mut self, sender: &TaskId) {
        while let Ok(observation) = self.driver_rx.try_recv() {
            match &observation {
                DriverObservation::HandedOff { request, .. } => {
                    self.oracle.o1_handed_off.insert(*request);
                }
                DriverObservation::LocalCommitted {
                    request,
                    position,
                    transformation,
                } => {
                    self.oracle.commit_unproven(*position);
                    self.oracle
                        .o1_local_commits
                        .push((*request, *position, transformation.clone()))
                }
                DriverObservation::Read { .. } => {}
                DriverObservation::GateSubmitted { request, .. } => {
                    self.gate_waiters.insert(*request, sender.clone());
                    self.released_waiters.remove(request);
                }
                DriverObservation::GateReturned {
                    request,
                    position,
                    ok,
                } => {
                    self.gate_waiters.remove(request);
                    self.released_waiters.remove(request);
                    if *ok {
                        self.oracle.successful_gates.insert((*request, *position));
                    } else {
                        self.oracle.discard_unproven();
                    }
                }
                // A read gate proves no position of its own, so it never
                // enters `successful_gates` — it only waits.
                DriverObservation::ReadGateSubmitted { request } => {
                    self.gate_waiters.insert(*request, sender.clone());
                    self.released_waiters.remove(request);
                }
                DriverObservation::ReadGateReturned { request, .. } => {
                    self.gate_waiters.remove(request);
                    self.released_waiters.remove(request);
                }
                DriverObservation::Escape {
                    request,
                    channel,
                    write_set,
                    position,
                    cancellation,
                } => {
                    if self.oracle.holds_unproven_commit() {
                        self.oracle
                            .pre_gate_escapes
                            .push((*request, channel.clone(), *position));
                    }
                    self.oracle.o2_escapes.push((
                        channel.clone(),
                        write_set.clone(),
                        cancellation.clone(),
                    ));
                }
                DriverObservation::AlarmObserved { .. } => {}
                DriverObservation::WsQueued {
                    request,
                    socket,
                    intent,
                } => {
                    self.gate_waiters.insert(*request, sender.clone());
                    self.released_waiters.remove(request);
                    self.ws_intents
                        .insert(*socket, (*request, intent.clone(), intent.frames));
                }
            }
            self.oracle.append(
                "driver_observation",
                serde_json::json!({ "sender": sender, "event": observation }),
            );
        }
    }

    fn capture_host(&mut self) {
        for observation in self.host.take_observations() {
            self.oracle.append("cell_host", &observation);
            // The store's own proof, not the driver's view of it. A gate return
            // reaches the driver only when its task is polled again, which is
            // after the Actor has already released and flushed everything the
            // proof covered -- including a WebSocket barrier, whose frames leave
            // inside that same step. Clearing on the driver's return would flag
            // those frames as escaping unproven when the proof that released
            // them had already landed.
            if let HostObservation::DurabilityProof {
                durable: Some(position),
                ..
            } = &observation
            {
                self.oracle.proven_through(*position);
            }
            if matches!(&observation, HostObservation::Stopped { .. }) {
                self.runtime_stops = self.runtime_stops.saturating_add(1);
                self.oracle.append("runtime_stopped", &observation);
            }
            self.host_events.push(observation);
        }
    }

    fn capture_fence(&mut self) -> Result<(), String> {
        while let Ok(code) = self.fence_rx.try_recv() {
            if self.halt.replace(code).is_some() {
                return Err("the Actor emitted more than one process halt".to_string());
            }
            self.oracle.append(
                "incarnation_halted",
                serde_json::json!({ "code": code, "cause": "node_lease_fence" }),
            );
        }
        Ok(())
    }

    fn record_o4(&mut self) {
        self.oracle.append(
            "o4_presence",
            format!("{:?}", self.actor.presence_snapshot_for_test()),
        );
    }

    fn capture_ws(&mut self) {
        for (socket, receiver) in &mut self.ws_receivers {
            while let Ok(frame) = receiver.try_recv() {
                match frame {
                    WsOut::Text(text) => {
                        self.oracle.append(
                            "ws_frame_delivered",
                            serde_json::json!({ "socket": socket, "kind": "text", "text": text }),
                        );
                        let escape = self.ws_intents.get_mut(socket).and_then(
                            |(request, intent, remaining)| {
                                *remaining = remaining.saturating_sub(1);
                                (*remaining == 0).then(|| (*request, intent.clone()))
                            },
                        );
                        if let Some((request, intent)) = escape {
                            {
                                // A delivered frame is an escape like any
                                // other. It reaches the outside world through
                                // the Actor's own queue rather than a driver
                                // gate, so it never passed the guard above.
                                if self.oracle.holds_unproven_commit() {
                                    self.oracle.pre_gate_escapes.push((
                                        request,
                                        intent.channel.clone(),
                                        intent.position,
                                    ));
                                }
                                self.oracle
                                    .o2_escapes
                                    .push((
                                        intent.channel.clone(),
                                        intent.write_set.clone(),
                                        intent.cancellation.clone(),
                                    ));
                                self.oracle.append("o2_escape", &intent);
                            }
                        }
                    }
                    WsOut::Binary(bytes) => self.oracle.append(
                        "ws_frame_delivered",
                        serde_json::json!({ "socket": socket, "kind": "binary", "bytes": bytes.len() }),
                    ),
                    WsOut::Close(code, reason) => self.oracle.append(
                        "ws_closed_unproven",
                        serde_json::json!({ "socket": socket, "code": code, "reason": reason }),
                    ),
                }
            }
        }
        self.ws_intents.retain(|_, (_, _, remaining)| *remaining > 0);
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
            self.oracle.append("actor_effect_spawned", &task);
        }
        for arm in self.actor_out.timers.drain(..) {
            if let Some(displaced) = self.timer_slots.install(&arm, arm.clone()) {
                self.actor_timers
                    .remove(&(TapeTimerSlot::from(&displaced.slot), displaced.ordinal));
            }
            let key = (TapeTimerSlot::from(&arm.slot), arm.ordinal);
            self.oracle.append(
                "actor_timer_armed",
                serde_json::json!({
                    "slot": &key.0,
                    "ordinal": key.1,
                    "payload": TimerPayload::from(&arm.timer),
                    "at_mono_ms": arm.at_mono_ms,
                }),
            );
            self.actor_timers.insert(key, arm);
        }
        Ok(())
    }

    fn mono_ms(&self) -> u64 {
        self.domain.enter(asyncrt::mono_ms)
    }

    fn next_step(&self) -> Option<Step> {
        if self.halt.is_some() {
            return None;
        }
        if let Some(mailbox) = self.mailbox.front() {
            return Some(Step::Actor {
                ready: mailbox.identity.clone(),
            });
        }
        if let Some(task) = self.completed.keys().next() {
            return Some(Step::Actor {
                ready: ActorReady::Completed { task: task.clone() },
            });
        }
        if let Some(task) = self.domain.tasks().ready().first() {
            return Some(Step::Poll { task: task.clone() });
        }
        if let Some(step) = self.next_store_step() {
            return Some(step);
        }
        if let Some(timer) = self.domain.due_timers().first() {
            return Some(Step::FireDomainTimer {
                timer: timer.clone(),
            });
        }
        self.actor_timers
            .values()
            .find(|arm| arm.at_mono_ms <= self.mono_ms())
            .map(|arm| Step::Actor {
                ready: ActorReady::Timer {
                    slot: TapeTimerSlot::from(&arm.slot),
                    ordinal: arm.ordinal,
                    payload: TimerPayload::from(&arm.timer),
                },
            })
    }

    fn s2_ready_steps(&self) -> Vec<Step> {
        if self.halt.is_some() {
            return Vec::new();
        }
        let mut steps = Vec::new();
        if let Some(mailbox) = self.mailbox.front() {
            steps.push(Step::Actor {
                ready: mailbox.identity.clone(),
            });
        }
        steps.extend(self.completed.keys().cloned().map(|task| Step::Actor {
            ready: ActorReady::Completed { task },
        }));
        steps.extend(
            self.domain
                .tasks()
                .ready()
                .into_iter()
                .map(|task| Step::Poll { task }),
        );
        for pending in self.store.pending() {
            if self.held_ltx.as_ref() == Some(&pending.id) {
                continue;
            }
            let legal = self.store.legal_stages(&pending.id);
            if legal.is_empty() {
                continue;
            }
            let ltx_put = pending.class == OperationClass::Put
                && pending
                    .key
                    .as_deref()
                    .is_some_and(|key| key.contains("/ltx/") && key.ends_with(".ltx"));
            let stage = if self.hold_next_ltx
                && ltx_put
                && legal.contains(&StoreStage::BodyAccepted)
            {
                Some(StoreStage::BodyAccepted)
            } else {
                [
                    StoreStage::BodyAccepted,
                    StoreStage::Committed,
                    StoreStage::RejectedAtCommit,
                    StoreStage::ResponseDelivered,
                    StoreStage::HeadDelivered,
                    StoreStage::BodyDelivered,
                    StoreStage::ListPageDelivered,
                ]
                .into_iter()
                .find(|stage| legal.contains(stage))
            };
            if let Some(stage) = stage {
                steps.push(Step::Store {
                    operation: pending.id,
                    stage,
                });
            }
        }
        steps.extend(
            self.domain
                .due_timers()
                .into_iter()
                .map(|timer| Step::FireDomainTimer { timer }),
        );
        let mono_ms = self.mono_ms();
        steps.extend(
            self.actor_timers
                .values()
                .filter(|arm| arm.at_mono_ms <= mono_ms)
                .map(|arm| Step::Actor {
                    ready: ActorReady::Timer {
                        slot: TapeTimerSlot::from(&arm.slot),
                        ordinal: arm.ordinal,
                        payload: TimerPayload::from(&arm.timer),
                    },
                }),
        );
        steps
    }

    fn s2_next_step(&self, scheduler: &mut S2Scheduler) -> Option<Step> {
        let steps = self.s2_ready_steps();
        if steps.is_empty() {
            return None;
        }
        let selected = scheduler.choose(steps.len());
        steps.into_iter().nth(selected)
    }

    fn next_step_avoiding(&self, avoided: &TaskId) -> Option<Step> {
        if let Some(mailbox) = self.mailbox.front() {
            return Some(Step::Actor {
                ready: mailbox.identity.clone(),
            });
        }
        if let Some(task) = self.completed.keys().next() {
            return Some(Step::Actor {
                ready: ActorReady::Completed { task: task.clone() },
            });
        }
        if let Some(task) = self
            .domain
            .tasks()
            .ready()
            .into_iter()
            .find(|task| task != avoided)
        {
            return Some(Step::Poll { task });
        }
        if let Some(step) = self.next_store_step() {
            return Some(step);
        }
        if let Some(timer) = self
            .domain
            .due_timers()
            .into_iter()
            .find(|timer| &timer.task != avoided)
        {
            return Some(Step::FireDomainTimer { timer });
        }
        self.actor_timers
            .values()
            .find(|arm| arm.at_mono_ms <= self.mono_ms())
            .map(|arm| Step::Actor {
                ready: ActorReady::Timer {
                    slot: TapeTimerSlot::from(&arm.slot),
                    ordinal: arm.ordinal,
                    payload: TimerPayload::from(&arm.timer),
                },
            })
    }

    fn next_store_step(&self) -> Option<Step> {
        for pending in self.store.pending() {
            if self.held_ltx.as_ref() == Some(&pending.id) {
                continue;
            }
            let legal = self.store.legal_stages(&pending.id);
            if legal.is_empty() {
                continue;
            }
            let ltx_put = pending.class == OperationClass::Put
                && pending
                    .key
                    .as_deref()
                    .is_some_and(|key| key.contains("/ltx/") && key.ends_with(".ltx"));
            let stage =
                if self.hold_next_ltx && ltx_put && legal.contains(&StoreStage::BodyAccepted) {
                    StoreStage::BodyAccepted
                } else {
                    [
                        StoreStage::BodyAccepted,
                        StoreStage::Committed,
                        StoreStage::RejectedAtCommit,
                        StoreStage::ResponseDelivered,
                        StoreStage::HeadDelivered,
                        StoreStage::BodyDelivered,
                        StoreStage::ListPageDelivered,
                    ]
                    .into_iter()
                    .find(|stage| legal.contains(stage))?
                };
            return Some(Step::Store {
                operation: pending.id,
                stage,
            });
        }
        None
    }

    fn record_step(&mut self, tape: &mut DecisionTape, step: Step) -> Result<(), String> {
        let held_candidate = match &step {
            Step::Store {
                operation,
                stage: StoreStage::BodyAccepted,
            } if self.hold_next_ltx => self
                .store
                .pending()
                .into_iter()
                .find(|pending| &pending.id == operation)
                .filter(|pending| {
                    pending.class == OperationClass::Put
                        && pending
                            .key
                            .as_deref()
                            .is_some_and(|key| key.contains("/ltx/") && key.ends_with(".ltx"))
                })
                .map(|pending| pending.id),
            _ => None,
        };
        self.apply(&step)?;
        if let Some(operation) = held_candidate {
            self.held_ltx = Some(operation);
            self.hold_next_ltx = false;
        }
        tape.steps.push(step);
        Ok(())
    }

    fn drive_until(
        &mut self,
        tape: &mut DecisionTape,
        mut done: impl FnMut(&Self) -> bool,
    ) -> Result<(), String> {
        for _ in 0..MAX_STEPS {
            if done(self) {
                return Ok(());
            }
            let step = self.next_step().ok_or_else(|| {
                format!(
                    "S1 World stalled (pending store={:?}, ready tasks={:?}, mailbox={}, \
                     completions={}, outcomes={:?}, last host={:?})",
                    self.store.pending(),
                    self.domain.tasks().ready().len(),
                    self.mailbox.len(),
                    self.completed.len(),
                    self.outcomes,
                    self.host_events.last()
                )
            })?;
            self.record_step(tape, step)?;
        }
        Err(format!("S1 World exceeded {MAX_STEPS} steps"))
    }

    fn drive_idle(&mut self, tape: &mut DecisionTape) -> Result<(), String> {
        for _ in 0..MAX_STEPS {
            let Some(step) = self.next_step() else {
                return Ok(());
            };
            self.record_step(tape, step)?;
        }
        Err(format!("S1 World did not quiesce in {MAX_STEPS} steps"))
    }

    fn s2_drive_until(
        &mut self,
        tape: &mut DecisionTape,
        scheduler: &mut S2Scheduler,
        mut done: impl FnMut(&Self) -> bool,
    ) -> Result<(), String> {
        for _ in 0..MAX_STEPS {
            if done(self) {
                return Ok(());
            }
            let step = self.s2_next_step(scheduler).ok_or_else(|| {
                format!(
                    "S2 World stalled (pending store={:?}, ready tasks={:?}, mailbox={}, \
                     completions={}, outcomes={:?}, last host={:?})",
                    self.store.pending(),
                    self.domain.tasks().ready().len(),
                    self.mailbox.len(),
                    self.completed.len(),
                    self.outcomes,
                    self.host_events.last()
                )
            })?;
            self.record_step(tape, step)?;
        }
        Err(format!("S2 World exceeded {MAX_STEPS} scheduled steps"))
    }

    fn s2_drive_idle(
        &mut self,
        tape: &mut DecisionTape,
        scheduler: &mut S2Scheduler,
    ) -> Result<(), String> {
        for _ in 0..MAX_STEPS {
            let steps = self.s2_ready_steps();
            if steps.is_empty() {
                return Ok(());
            }
            let selected = scheduler.choose(steps.len());
            self.record_step(tape, steps.into_iter().nth(selected).unwrap())?;
        }
        Err(format!(
            "S2 World did not quiesce in {MAX_STEPS} scheduled steps"
        ))
    }

    fn advance(&mut self, tape: &mut DecisionTape, millis: u64) -> Result<(), String> {
        let step = Step::AdvanceTime {
            wall_ms: self
                .domain
                .enter(asyncrt::wall_ms)
                .saturating_add(millis as i64),
            mono_ms: self.mono_ms().saturating_add(millis),
        };
        self.record_step(tape, step)
    }

    fn drive_until_avoiding(
        &mut self,
        tape: &mut DecisionTape,
        avoided: &TaskId,
        mut done: impl FnMut(&Self) -> bool,
    ) -> Result<(), String> {
        for _ in 0..MAX_STEPS {
            if done(self) {
                return Ok(());
            }
            let step = self
                .next_step_avoiding(avoided)
                .ok_or_else(|| format!("S1 World stalled while it avoided task {avoided}"))?;
            self.record_step(tape, step)?;
        }
        Err(format!(
            "S1 World exceeded {MAX_STEPS} steps while it avoided task {avoided}"
        ))
    }

    fn release_held_ltx(
        &mut self,
        tape: &mut DecisionTape,
        response_lost: bool,
    ) -> Result<(), String> {
        let operation = self
            .held_ltx
            .take()
            .ok_or_else(|| "no held LTX PUT".to_string())?;
        self.record_step(
            tape,
            Step::Store {
                operation: operation.clone(),
                stage: StoreStage::Committed,
            },
        )?;
        self.record_step(
            tape,
            Step::Store {
                operation,
                stage: if response_lost {
                    StoreStage::ResponseLost
                } else {
                    StoreStage::ResponseDelivered
                },
            },
        )
    }

    /// Drop the held LTX upload before it commits, then answer its caller. The
    /// bucket keeps nothing, so this is the half of the ambiguity that
    /// `release_held_ltx(_, true)` cannot reach: there, the write is durable
    /// and the caller cannot know it; here, the caller learns only that the
    /// upload failed and there is nothing to learn about.
    fn drop_held_ltx(&mut self, tape: &mut DecisionTape) -> Result<(), String> {
        let operation = self
            .held_ltx
            .take()
            .ok_or_else(|| "no held LTX PUT".to_string())?;
        self.record_step(
            tape,
            Step::Store {
                operation: operation.clone(),
                stage: StoreStage::Dropped,
            },
        )?;
        self.record_step(
            tape,
            Step::Store {
                operation,
                stage: StoreStage::ResponseDelivered,
            },
        )
    }
}

struct WorldActivityGuard {
    tx: mpsc::UnboundedSender<Message>,
    host: SimCellHost,
    request: u64,
    cell: String,
}

impl Drop for WorldActivityGuard {
    fn drop(&mut self) {
        let at_ms = self
            .host
            .alarm_for_test(&self.cell)
            .unwrap_or_else(|error| panic!("read activity alarm for {}: {error:#}", self.cell));
        let covered = at_ms.is_none()
            || at_ms.is_some_and(|due| crate::js::wake_covered_for_test(&self.cell, due));
        let _ = self.tx.send(Message::ActivityFinished {
            request: self.request,
            cell: self.cell.clone(),
            alarm_at_ms: at_ms,
            alarm_covered: covered,
        });
    }
}

async fn run_driver(
    app: AppHandle,
    host: SimCellHost,
    observations: mpsc::UnboundedSender<DriverObservation>,
    cell: String,
    script: Vec<CellOp>,
    ws_socket: u64,
    model_sabotages: BTreeSet<ModelSabotage>,
) -> DriverOutcome {
    let routed = match app.request(cell.clone()).await {
        Ok(routed) => routed,
        Err(error) => {
            return DriverOutcome::Error {
                request: None,
                error: format!("{error:?}"),
            };
        }
    };
    if routed.route != Route::Local {
        return DriverOutcome::Error {
            request: Some(routed.request),
            error: format!("unexpected route: {:?}", routed.route),
        };
    }
    let epoch = match host.published_epoch_for_test(&cell) {
        Ok(epoch) => epoch,
        Err(error) => {
            return DriverOutcome::Error {
                request: Some(routed.request),
                error: format!("published epoch: {error:#}"),
            };
        }
    };
    let _ = observations.send(DriverObservation::HandedOff {
        request: routed.request,
        epoch,
    });
    // The production ActivityGuard reads RuntimeManager's alarm registry.
    // This World uses the scripted CellHost, so mirror the same ordered
    // completion report from its real SQLite alarm row and WakeFlusher state.
    let _activity = WorldActivityGuard {
        tx: app.tx.clone(),
        host: host.clone(),
        request: routed.request,
        cell: cell.clone(),
    };
    let writes_before = match host.current_position(&cell, epoch).await {
        Ok(position) => position,
        Err(error) => {
            return DriverOutcome::Error {
                request: Some(routed.request),
                error: format!("sample initial write position: {error:#}"),
            };
        }
    };
    let mut reads = Vec::new();
    let mut request_write_set = BTreeSet::new();
    let mut handler_output_emitted = false;
    let mut settle_as_reader = false;
    let suppress_acknowledgement =
        model_sabotages.contains(&ModelSabotage::AcknowledgeWithoutPosition);

    for op in script {
        // A settle marker, consumed here rather than run against the cell.
        if matches!(op, CellOp::ReadGate) {
            settle_as_reader = true;
            continue;
        }
        let effect = match host.execute_op(&cell, epoch, op).await {
            Ok(effect) => effect,
            Err(error) => {
                return DriverOutcome::Error {
                    request: Some(routed.request),
                    error: format!("script: {error:#}"),
                };
            }
        };
        match effect {
            ScriptEffect::Mutation {
                position,
                transformation,
            } => {
                request_write_set.extend(transformation.affected_tags().iter().cloned());
                let _ = observations.send(DriverObservation::LocalCommitted {
                    request: routed.request,
                    position,
                    transformation,
                });
            }
            ScriptEffect::Read { tags, .. } => {
                reads.push(tags.clone());
                let _ = observations.send(DriverObservation::Read {
                    request: routed.request,
                    tags,
                });
            }
            ScriptEffect::Alarm {
                position: _,
                at_ms,
            } => {
                if let Some(at_ms) = at_ms {
                    crate::js::spawn_arm_gate_for_test(&cell, at_ms);
                }
                let _ = app.tx.send(Message::AlarmObserved {
                    cell: cell.clone(),
                    at_ms,
                    covered: false,
                });
                let _ = observations.send(DriverObservation::AlarmObserved {
                    request: routed.request,
                    at_ms,
                });
            }
            ScriptEffect::Escape(mut intent) => {
                intent.write_set.clone_from(&request_write_set);
                let pending_gate = (intent.position > writes_before).then_some(intent.position);
                if model_sabotages.contains(&ModelSabotage::EscapeBeforeGate)
                    && intent.channel != EscapeChannel::WsHibernatable
                {
                    host.record_escape(intent.clone());
                    let _ = observations.send(DriverObservation::Escape {
                        request: routed.request,
                        channel: intent.channel,
                        write_set: intent.write_set,
                        position: intent.position,
                        cancellation: intent.cancellation,
                    });
                    continue;
                }
                if intent.channel == EscapeChannel::WsHibernatable {
                    let frames = (0..intent.frames)
                        .map(|index| (ws_socket, WsOut::Text(format!("scripted-frame-{index}"))))
                        .collect();
                    let _ = observations.send(DriverObservation::WsQueued {
                        request: routed.request,
                        socket: ws_socket,
                        intent: intent.clone(),
                    });
                    let dispatch_gate = if suppress_acknowledgement {
                        None
                    } else {
                        pending_gate
                    };
                    app.ws_output(routed.request, cell.clone(), frames, dispatch_gate)
                        .await;
                    handler_output_emitted = true;
                    continue;
                }
                if let Some(position) = pending_gate {
                    if let Err(error) = gate(&app, &observations, routed.request, position).await {
                        return DriverOutcome::Error {
                            request: Some(routed.request),
                            error: format!("{error:?}"),
                        };
                    }
                }
                host.record_escape(intent.clone());
                let _ = observations.send(DriverObservation::Escape {
                    request: routed.request,
                    channel: intent.channel,
                    write_set: intent.write_set,
                    position: intent.position,
                    cancellation: intent.cancellation,
                });
            }
            ScriptEffect::Slept { .. } => {}
        }
    }

    if let Err(error) = crate::js::drain_arm_gates(&cell).await {
        return DriverOutcome::Error {
            request: Some(routed.request),
            error: format!("wake-entry gate: {error}"),
        };
    }

    let writes_after = match host.current_position(&cell, epoch).await {
        Ok(position) => position,
        Err(error) => {
            return DriverOutcome::Error {
                request: Some(routed.request),
                error: format!("sample final write position: {error:#}"),
            };
        }
    };
    let response_gate =
        (!handler_output_emitted && !suppress_acknowledgement && writes_after > writes_before)
            .then_some(writes_after);
    if settle_as_reader {
        if let Err(error) = read_gate(&app, &observations, routed.request).await {
            return DriverOutcome::Error {
                request: Some(routed.request),
                error: format!("{error:?}"),
            };
        }
    } else if let Some(position) = response_gate {
        if let Err(error) = gate(&app, &observations, routed.request, position).await {
            return DriverOutcome::Error {
                request: Some(routed.request),
                error: format!("{error:?}"),
            };
        }
    }
    DriverOutcome::Success {
        request: routed.request,
        reads,
    }
}

async fn gate(
    app: &AppHandle,
    observations: &mpsc::UnboundedSender<DriverObservation>,
    request: u64,
    position: u64,
) -> Result<(), RequestError> {
    let _ = observations.send(DriverObservation::GateSubmitted { request, position });
    let result = app.gate_write(request, position).await;
    let _ = observations.send(DriverObservation::GateReturned {
        request,
        position,
        ok: result.is_ok(),
    });
    result
}

/// Settle a response that wrote nothing. It reveals whatever the cell holds,
/// so it trails the newest write still proving durable there — whoever made
/// it, a request or an alarm.
async fn read_gate(
    app: &AppHandle,
    observations: &mpsc::UnboundedSender<DriverObservation>,
    request: u64,
) -> Result<(), RequestError> {
    let _ = observations.send(DriverObservation::ReadGateSubmitted { request });
    let result = app
        .gate_output(request, celld_logic::Channel::Response, None)
        .await;
    let _ = observations.send(DriverObservation::ReadGateReturned {
        request,
        ok: result.is_ok(),
    });
    result
}

struct ShippingRestore {
    source_epoch: u64,
    ltx_gets: Vec<String>,
    rows: Vec<String>,
}

fn run_shipping_restore(
    live_store: &Arc<SimStore>,
    snapshot: &StoreSnapshot,
    plan: &OraclePlan,
) -> Result<ShippingRestore, String> {
    let scratch = live_store.fork(snapshot);
    let domain = Domain::simulation(
        IncarnationId::new("o3-scratch", snapshot.version.0),
        0x0351_0000 ^ snapshot.version.0,
        WALL_START,
        MONO_START,
    );
    let directory = tempfile::Builder::new()
        .prefix("celld-o3-shipping-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    let store: Arc<dyn object_store::ObjectStore> =
        Arc::new(scratch.automatic_node("o3-scratch", snapshot.version.0));
    let repl =
        Arc::new(domain.enter(|| LtxRepl::start_with_store(directory.path(), store, None, 0)));
    let restore_epoch = plan
        .epoch
        .checked_add(1)
        .ok_or_else(|| "O3 cannot choose a scratch restore epoch".to_string())?;
    let repl_for_task = repl.clone();
    let handle = domain.enter(|| {
        domain.spawn_root("o3/shipping-restore", async move {
            repl_for_task
                .activate(ActivationOptions {
                    cell: CELL,
                    epoch: restore_epoch,
                    fresh: false,
                    took_over: true,
                    resume_local: false,
                    prior: None,
                })
                .await
                .map_err(|error| format!("shipping O3 activation: {error:#}"))
        })
    });
    let root = handle.id().clone();
    let mut root_complete = false;
    for _ in 0..MAX_STEPS {
        let ready = domain.tasks().ready();
        if ready.is_empty() {
            return Err(format!(
                "shipping O3 restore stalled (root present={})",
                domain.tasks().contains(&root)
            ));
        }
        for task in ready {
            let status = domain
                .poll_task(&task)
                .map_err(|error| format!("poll shipping O3 task {task}: {error}"))?;
            if task == root && status == TaskPoll::Complete {
                root_complete = true;
                break;
            }
        }
        if root_complete {
            break;
        }
    }
    if !root_complete {
        return Err(format!(
            "shipping O3 restore exceeded {MAX_STEPS} task polls"
        ));
    }
    let activated = domain
        .enter(|| handle.now_or_never())
        .ok_or_else(|| "shipping O3 activation handle was not ready".to_string())?
        .map_err(|panic| format!("shipping O3 activation panicked: {panic}"))??;
    if activated.restored != (plan.cap != 0) {
        return Err(format!(
            "shipping O3 activation restored={}, expected restored={} for cap {}",
            activated.restored,
            plan.cap != 0,
            plan.cap
        ));
    }
    let image = std::fs::read(&activated.path)
        .map_err(|error| format!("read shipping O3 image: {error}"))?;
    let rows = read_world_rows(&image)?;
    let ltx_gets = scratch
        .journal()
        .into_iter()
        .filter(|entry| entry.class == OperationClass::Get && entry.stage == StoreStage::Submitted)
        .filter_map(|entry| entry.key)
        .filter(|key| key.ends_with(".ltx"))
        .collect::<Vec<_>>();
    let source_epoch = ltx_gets
        .first()
        .and_then(|key| epoch_from_ltx_key(key))
        .ok_or_else(|| format!("shipping O3 restore observed no LTX source: {ltx_gets:?}"))?;
    Ok(ShippingRestore {
        source_epoch,
        ltx_gets,
        rows,
    })
}

fn epoch_from_ltx_key(key: &str) -> Option<u64> {
    key.split("/ltx/e")
        .nth(1)
        .and_then(|tail| tail.split('/').next())
        .and_then(|epoch| epoch.parse().ok())
}

#[derive(Debug)]
struct RunArtifact {
    tape: DecisionTape,
    trace_hash: String,
    trace: Vec<String>,
    outcomes: Vec<DriverOutcome>,
}

fn record_smoke(seed: u64) -> Result<RunArtifact, String> {
    record_smoke_with_sabotages(seed, &[])
}

fn record_smoke_with_sabotages(
    seed: u64,
    sabotages: &[EngineSabotage],
) -> Result<RunArtifact, String> {
    record_smoke_with_faults(seed, sabotages, &[])
}

fn record_smoke_with_faults(
    seed: u64,
    sabotages: &[EngineSabotage],
    model_sabotages: &[ModelSabotage],
) -> Result<RunArtifact, String> {
    let mut world = World::new_with_faults(seed, sabotages, model_sabotages)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/smoke",
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| !world.outcomes.is_empty())?;
    world.drive_idle(&mut tape)?;
    let rows = match &world.outcomes[0] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("S1 smoke request failed: {outcome:?}")),
    };
    world.check_o3(&mut tape, rows)?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_common_mode_probe(
    seed: u64,
    harness_sabotages: &[HarnessSabotage],
) -> Result<RunArtifact, String> {
    let mut world = World::new_with_all_faults(seed, &[], &[], harness_sabotages)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/o3-common-mode/baseline",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;

    // Hold the next upload after the real SQLite commit. The resident image
    // now has two rows while both restore implementations can see only the
    // valid one-row bucket prefix.
    world.hold_next_ltx = true;
    world.inject(
        "workload/o3-common-mode/pending",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.held_ltx.is_some() && !world.gate_waiters.is_empty()
    })?;
    let resident_rows = fold_workload(
        world
            .oracle
            .o1_local_commits
            .iter()
            .map(|(_, _, transformation)| transformation),
    );
    if resident_rows.len() != 2 {
        return Err(format!(
            "the O3 common-mode probe has {} resident rows instead of two",
            resident_rows.len()
        ));
    }
    world.check_o3(&mut tape, resident_rows)?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_six_channels(seed: u64) -> Result<RunArtifact, String> {
    record_six_channels_with_faults(seed, &[])
}

fn gate_return_count(world: &World) -> usize {
    world
        .oracle
        .records
        .iter()
        .filter(|record| record.contains("\"kind\":\"gate_returned\""))
        .count()
}

fn ws_frames_delivered(world: &World) -> usize {
    world
        .oracle
        .records
        .iter()
        .filter(|record| record.contains("ws_frame_delivered"))
        .count()
}

fn stage_overlapping_write(
    world: &mut World,
    tape: &mut DecisionTape,
    label: &str,
    waiting_tail: Vec<CellOp>,
) -> Result<(), String> {
    let mut waiting_script = vec![CellOp::Sleep { ms: 10 }];
    waiting_script.extend(waiting_tail);
    world.inject(
        format!("workload/write-set/{label}/waiting"),
        CELL,
        waiting_script,
        tape,
    )?;
    world.drive_idle(tape)?;
    if !world.gate_waiters.is_empty() {
        return Err(format!("{label} waiting request gated before the overlap"));
    }

    world.hold_next_ltx = true;
    world.inject(
        format!("workload/write-set/{label}/writer"),
        CELL,
        vec![CellOp::Write { rows: 1 }],
        tape,
    )?;
    world.drive_until(tape, |world| {
        world.held_ltx.is_some() && world.gate_waiters.len() == 1
    })?;
    world.advance(tape, 10)?;
    world.drive_until(tape, |world| {
        world.gate_waiters.len() == 2
            && world
                .gate_waiters
                .keys()
                .all(|request| world.actor.response_held_for_test(*request))
    })
}

fn record_request_write_set_isolation(seed: u64) -> Result<RunArtifact, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/write-set/write",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;
    let gates_after_write = world.oracle.successful_gates.len();
    if gates_after_write != 1 {
        return Err(format!(
            "the write request completed with {gates_after_write} successful gates"
        ));
    }
    world.inject(
        "workload/write-set/read-only-escape",
        CELL,
        vec![CellOp::OutboundFetch],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == 2 && world.oracle.o2_escapes.len() == 1
    })?;
    world.drive_idle(&mut tape)?;
    let (_, write_set, _) = &world.oracle.o2_escapes[0];
    if !write_set.is_empty() {
        return Err(format!(
            "a read-only request inherited an earlier request's writes: {write_set:?}"
        ));
    }
    if world.oracle.successful_gates.len() != gates_after_write {
        return Err("a read-only escape repeated an earlier request's gate".to_string());
    }
    // Arming only: this alarm never fires. The firing-side gate is
    // `record_alarm_write_gate` (issue #159).
    let returns_before_alarm = gate_return_count(&world);
    world.inject(
        "workload/write-set/alarm-escape",
        CELL,
        vec![CellOp::SetAlarm { in_ms: 60_000 }, CellOp::OutboundFetch],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == 3 && world.oracle.o2_escapes.len() == 2
    })?;
    world.drive_idle(&mut tape)?;
    if world.oracle.successful_gates.len() != gates_after_write + 1 {
        return Err(
            "an alarm-arming mutation escaped without its durability gate".to_string(),
        );
    }
    if !world.oracle.o2_escapes[1].1.is_empty() {
        return Err(format!(
            "an alarm-only request reported row writes: {:?}",
            world.oracle.o2_escapes[1].1
        ));
    }
    if gate_return_count(&world) != returns_before_alarm + 2 {
        return Err(
            "the alarm escape and its response did not revalidate the same position".to_string(),
        );
    }

    let outcomes_before = world.outcomes.len();
    let gates_before = world.oracle.successful_gates.len();
    let escapes_before = world.oracle.o2_escapes.len();
    let returns_before = gate_return_count(&world);
    stage_overlapping_write(
        &mut world,
        &mut tape,
        "overlap-escape",
        vec![CellOp::OutboundFetch],
    )?;
    if world.oracle.o2_escapes.len() != escapes_before {
        return Err("an overlapping escape crossed before the shared write gate".to_string());
    }
    world.release_held_ltx(&mut tape, false)?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == outcomes_before + 2
            && world.oracle.o2_escapes.len() == escapes_before + 1
    })?;
    world.drive_idle(&mut tape)?;
    if world.oracle.successful_gates.len() != gates_before + 2 {
        return Err("an overlapping escape did not gate the shared write position".to_string());
    }
    if !world.oracle.o2_escapes[escapes_before].1.is_empty() {
        return Err("an overlapping escape claimed another request's writes".to_string());
    }
    if gate_return_count(&world) != returns_before + 3 {
        return Err(
            "the overlapping writer, escape, and response did not each revalidate".to_string(),
        );
    }

    let outcomes_before = world.outcomes.len();
    let gates_before = world.oracle.successful_gates.len();
    let escapes_before = world.oracle.o2_escapes.len();
    let returns_before = gate_return_count(&world);
    stage_overlapping_write(&mut world, &mut tape, "overlap-response", Vec::new())?;
    world.release_held_ltx(&mut tape, false)?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == outcomes_before + 2
    })?;
    world.drive_idle(&mut tape)?;
    if world.oracle.successful_gates.len() != gates_before + 2 {
        return Err("an overlapping response did not gate the shared write position".to_string());
    }
    if world.oracle.o2_escapes.len() != escapes_before {
        return Err("a response-only overlap emitted an outbound escape".to_string());
    }
    if gate_return_count(&world) != returns_before + 2 {
        return Err("the overlapping writer and response did not each revalidate".to_string());
    }

    let outcomes_before = world.outcomes.len();
    let gates_before = world.oracle.successful_gates.len();
    let escapes_before = world.oracle.o2_escapes.len();
    let returns_before = gate_return_count(&world);
    let frames_before = ws_frames_delivered(&world);
    stage_overlapping_write(
        &mut world,
        &mut tape,
        "overlap-websocket",
        vec![CellOp::WsSend { frames: 1 }],
    )?;
    if ws_frames_delivered(&world) != frames_before {
        return Err("an overlapping WebSocket frame crossed before its gate".to_string());
    }
    world.release_held_ltx(&mut tape, false)?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == outcomes_before + 2
            && world.oracle.o2_escapes.len() == escapes_before + 1
    })?;
    world.drive_idle(&mut tape)?;
    // The Actor owns the WebSocket gate, so only the concurrent writer uses
    // the driver's successful-gate observation. The frame transition above
    // proves that the Actor-owned gate released after the held upload.
    if world.oracle.successful_gates.len() != gates_before + 1 {
        return Err("the overlapping WebSocket writer did not complete its gate".to_string());
    }
    if !world.oracle.o2_escapes[escapes_before].1.is_empty() {
        return Err("an overlapping WebSocket claimed another request's writes".to_string());
    }
    if gate_return_count(&world) != returns_before + 1 {
        return Err("the overlapping WebSocket writer did not revalidate".to_string());
    }

    // #145: a hibernatable frame from a request that starts AFTER the write
    // commits. Its own positional delta is empty, so only a gate that trails
    // the CELL's newest pending write can hold it.
    //
    // stage_overlapping_write cannot reach this shape. It injects the waiting
    // request FIRST, so the write lands inside that request's event and its
    // delta is non-zero -- the #138 shape, which the websocket-only queue
    // happened to hold correctly. The order of the two injections is the whole
    // difference between the bug the World caught and the one it did not.
    //
    // Every count here is relative. A hibernatable escape registers a gate
    // waiter and never emits GateReturned, so `gate_waiters` keeps entries from
    // earlier stages and an absolute count would compare against the wrong base.
    let outcomes_before = world.outcomes.len();
    let frames_before = ws_frames_delivered(&world);
    let waiters_before = world.gate_waiters.len();
    world.hold_next_ltx = true;
    world.inject(
        "workload/write-set/late-websocket/writer",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.held_ltx.is_some() && world.gate_waiters.len() == waiters_before + 1
    })?;
    world.inject(
        "workload/write-set/late-websocket/reader",
        CELL,
        vec![CellOp::WsSend { frames: 1 }],
        &mut tape,
    )?;
    // Driven to the reader's completion, not to idle: the writer's upload is
    // still parked, so the World does not quiesce with it outstanding.
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == outcomes_before + 1
    })?;
    if ws_frames_delivered(&world) != frames_before {
        return Err(
            "a hibernatable frame revealed a write another request had not proven".to_string(),
        );
    }
    world.release_held_ltx(&mut tape, false)?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == outcomes_before + 2
            && ws_frames_delivered(world) == frames_before + 1
    })?;
    world.drive_idle(&mut tape)?;
    if !world.oracle.pre_gate_escapes.is_empty() {
        return Err(format!(
            "an escape crossed before the write it reveals was proven: {:?}",
            world.oracle.pre_gate_escapes
        ));
    }

    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn read_gate_return_count(world: &World) -> usize {
    world
        .oracle
        .records
        .iter()
        .filter(|record| record.contains("\"kind\":\"read_gate_returned\""))
        .count()
}

/// Issue #159: an alarm whose handler calls nothing out still commits a write
/// — the settle path deletes the consumed row — and while that commit's LTX
/// frame is in flight, a read-only response that observed it must wait behind
/// the same gate a request's write would open. An alarm that also calls out
/// gets a gate from the egress path by accident, which is why the workload
/// here writes and nothing else.
/// Arm an alarm, park a read-only request across its firing, and trap the
/// consuming commit's frame in flight — leaving the reader held on the gate the
/// core opened for that commit. Both alarm-gate scenarios start here and differ
/// only in what becomes of the frame.
fn stage_alarm_write_gate(world: &mut World, tape: &mut DecisionTape) -> Result<(), String> {
    world.inject(
        "workload/alarm-gate/arm",
        CELL,
        vec![CellOp::SetAlarm { in_ms: 1_000 }],
        tape,
    )?;
    world.drive_until(tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(tape)?;

    // Park a reader inside the cell across the firing. It writes nothing, so
    // it settles through the read gate — the one channel that asks the core
    // what the cell still owes rather than proving a position of its own.
    world.inject(
        "workload/alarm-gate/reader",
        CELL,
        vec![CellOp::Sleep { ms: 5_000 }, CellOp::Read, CellOp::ReadGate],
        tape,
    )?;
    world.drive_idle(tape)?;
    if !world.gate_waiters.is_empty() {
        return Err("the reader reached its gate before the alarm fired".to_string());
    }

    // Trap the consuming commit in flight.
    world.hold_next_ltx = true;
    let arm = world
        .actor_timers
        .values()
        .find(|arm| matches!(&arm.slot, TimerSlot::CellAlarm(cell) if cell == CELL))
        .cloned()
        .ok_or_else(|| "the armed cell alarm has no actor timer".to_string())?;
    world.record_step(
        tape,
        Step::AdvanceTime {
            wall_ms: WALL_START.saturating_add((arm.at_mono_ms - MONO_START) as i64),
            mono_ms: arm.at_mono_ms,
        },
    )?;
    world.record_step(
        tape,
        Step::Actor {
            ready: ActorReady::Timer {
                slot: TapeTimerSlot::from(&arm.slot),
                ordinal: arm.ordinal,
                payload: TimerPayload::from(&arm.timer),
            },
        },
    )?;
    world.drive_until(tape, |world| world.held_ltx.is_some())?;

    // The window is genuinely open: the alarm consumed its row and reported a
    // position, and the reader has not settled yet.
    if !world.host_events.iter().any(|event| {
        matches!(
            event,
            HostObservation::AlarmFired {
                cell,
                position: Some(_),
                ..
            } if cell == CELL
        )
    }) {
        return Err("the due alarm consumed no row and reported no write".to_string());
    }
    if world.outcomes.len() != 1 {
        return Err("the reader settled before the alarm's write committed".to_string());
    }

    // Wake the reader. Its response reveals the alarm's write, so the core
    // must hold it behind the gate that write opened.
    world.advance(tape, 5_000)?;
    world.drive_until(tape, |world| {
        world.outcomes.len() > 1
            || world
                .gate_waiters
                .keys()
                .any(|request| world.actor.response_held_for_test(*request))
    })?;
    if world.outcomes.len() > 1 {
        return Err(
            "O2/#159: a read-only response revealed an alarm's write while that \
             write's frame was still in flight"
                .to_string(),
        );
    }
    Ok(())
}

/// Issue #159: an alarm whose handler calls nothing out still commits a write
/// — the settle path deletes the consumed row — and while that commit's LTX
/// frame is in flight, a read-only response that observed it must wait behind
/// the same gate a request's write would open. An alarm that also calls out
/// gets a gate from the egress path by accident, which is why the workload
/// here writes and nothing else.
fn record_alarm_write_gate(seed: u64) -> Result<RunArtifact, String> {
    record_alarm_write_gate_with_sabotages(seed, &[])
}

fn record_alarm_write_gate_with_sabotages(
    seed: u64,
    sabotages: &[EngineSabotage],
) -> Result<RunArtifact, String> {
    let mut world = World::new_with_sabotages(seed, sabotages)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    stage_alarm_write_gate(&mut world, &mut tape)?;

    world.release_held_ltx(&mut tape, false)?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 2)?;
    world.drive_idle(&mut tape)?;
    if !matches!(&world.outcomes[1], DriverOutcome::Success { .. }) {
        return Err(format!(
            "the held reader failed once its frame landed: {:?}",
            world.outcomes[1]
        ));
    }
    if read_gate_return_count(&world) != 1 {
        return Err("the reader did not settle through the read gate".to_string());
    }
    let remaining_alarm = world
        .host
        .alarm_for_test(CELL)
        .map_err(|error| format!("read the fired alarm row: {error:#}"))?;
    if remaining_alarm.is_some() {
        return Err(format!(
            "the gated alarm left its row behind: {remaining_alarm:?}"
        ));
    }
    if world
        .actor_timers
        .values()
        .any(|arm| matches!(&arm.slot, TimerSlot::CellAlarm(cell) if cell == CELL))
    {
        return Err("the alarm re-armed rather than settling behind its gate".to_string());
    }
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

/// The other half of the alarm gate: a consuming commit whose frame never
/// lands. The gate must refuse the reader it is holding rather than release it
/// against a write the bucket does not have, and reset the cell whose
/// unreplicated state is now in doubt.
fn record_alarm_write_gate_unproven(seed: u64) -> Result<RunArtifact, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    stage_alarm_write_gate(&mut world, &mut tape)?;

    let (reader, driver_task) = world
        .gate_waiters
        .iter()
        .next()
        .map(|(request, task)| (*request, task.clone()))
        .ok_or_else(|| "the held reader is not on a gate".to_string())?;
    world.drop_held_ltx(&mut tape)?;
    world.drive_idle(&mut tape)?;

    // Two deadlines cover this window — the firing alarm's and its gate's —
    // and either may expire first, so fire whichever the domain has due. The
    // reader is released by the gate's verdict in both orders.
    world.advance(&mut tape, 10_001)?;
    let due: Vec<_> = world
        .domain
        .due_timers()
        .into_iter()
        .filter(|timer| timer.task.root == "actor/effect")
        .collect();
    if due.is_empty() {
        return Err(format!(
            "no durability deadline is due; due timers: {:?}",
            world.domain.due_timers()
        ));
    }
    for timer in due {
        world.record_step(&mut tape, Step::FireDomainTimer { timer })?;
    }
    world
        .drive_until(&mut tape, |world| world.released_waiters.contains(&reader))
        .map_err(|error| format!("wait for the unproven gate to answer the reader: {error}"))?;
    let stopped_before = world.runtime_stops;
    world.record_step(
        &mut tape,
        Step::Poll {
            task: driver_task.clone(),
        },
    )?;
    world
        .drive_until_avoiding(&mut tape, &driver_task, |world| {
            world.runtime_stops > stopped_before
        })
        .map_err(|error| format!("wait for the unproven reset: {error}"))?;
    world.drive_idle(&mut tape)?;

    if !matches!(
        world.outcomes.get(1),
        Some(DriverOutcome::Error { request: Some(request), .. }) if *request == reader
    ) {
        return Err(format!(
            "a reader was acknowledged against an unproven alarm write: {:?}",
            world.outcomes.get(1)
        ));
    }
    // The re-arm `alarm_finished` performs on a failed proof does not survive
    // the reset that follows it: `StopCause::Reset` clears the cell's alarm
    // along with the rest of the state this node could not replicate. That is
    // the point — the local belief died with the writes it belonged to, and
    // the alarm survives in the bucket wake entry, which this branch never
    // deletes, plus the durable row a restore brings back. So what must hold
    // here is that the cell dropped its runtime and kept no local claim.
    if !matches!(
        world.actor.phase_for_test(CELL),
        Some(celld_logic::Phase::Inactive)
    ) {
        return Err(format!(
            "an unproven alarm write left the cell serving: {:?}",
            world.actor.phase_for_test(CELL)
        ));
    }
    if world
        .actor_timers
        .values()
        .any(|arm| matches!(&arm.slot, TimerSlot::CellAlarm(cell) if cell == CELL))
    {
        return Err(
            "a cell alarm timer outlived the reset that discarded its epoch".to_string(),
        );
    }
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}
fn record_six_channels_with_faults(
    seed: u64,
    model_sabotages: &[ModelSabotage],
) -> Result<RunArtifact, String> {
    let mut world = World::new_with_faults(seed, &[], model_sabotages)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/six-channels",
        CELL,
        vec![
            CellOp::Write { rows: 1 },
            CellOp::SetAlarm { in_ms: 1_000 },
            CellOp::OutboundFetch,
            CellOp::ServiceCall {
                kind: crate::conformance_sim_cell_host::ServiceKind::Rpc,
                cancellable: false,
            },
            CellOp::ServiceCall {
                kind: crate::conformance_sim_cell_host::ServiceKind::Fetch,
                cancellable: true,
            },
            CellOp::CellRpc {
                target: "Target:fetch".to_string(),
                kind: crate::conformance_sim_cell_host::CellRpcKind::Fetch,
                cancellable: true,
            },
            CellOp::CellRpc {
                target: "Target:rpc".to_string(),
                kind: crate::conformance_sim_cell_host::CellRpcKind::Rpc,
                cancellable: false,
            },
            CellOp::WsSend { frames: 2 },
            CellOp::WsSelfSend { frames: 2 },
            CellOp::Read,
        ],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == 1 && world.oracle.o2_escapes.len() == 7
    })?;
    if !world.oracle.pre_gate_escapes.is_empty() {
        return Err(format!(
            "outbound escapes crossed before their write gate: {:?}",
            world.oracle.pre_gate_escapes
        ));
    }
    let expected = [
        EscapeChannel::Fetch,
        EscapeChannel::ServiceRpc,
        EscapeChannel::ServiceFetch,
        EscapeChannel::CellFetch,
        EscapeChannel::CellRpc,
        EscapeChannel::WsHibernatable,
        EscapeChannel::WsSelf,
    ]
    .into_iter()
    .collect::<BTreeSet<_>>();
    let actual = world
        .oracle
        .o2_escapes
        .iter()
        .map(|(channel, _, _)| channel.clone())
        .collect::<BTreeSet<_>>();
    if actual != expected {
        return Err(format!(
            "six-channel escape set is {actual:?}, expected {expected:?}"
        ));
    }
    if world
        .oracle
        .o2_escapes
        .iter()
        .any(|(_, write_set, _)| write_set.len() != 1)
    {
        return Err(format!(
            "a six-channel escape lost its write set: {:?}",
            world.oracle.o2_escapes
        ));
    }
    let expected_cancellation = boundary_contract_rows()
        .into_iter()
        .filter_map(|row| {
            let channel = match row.channel {
                "response" => return None,
                "fetch" => EscapeChannel::Fetch,
                "service_rpc" => EscapeChannel::ServiceRpc,
                "service_fetch" => EscapeChannel::ServiceFetch,
                "cell_fetch" => EscapeChannel::CellFetch,
                "cell_rpc" => EscapeChannel::CellRpc,
                "ws_hibernatable" => EscapeChannel::WsHibernatable,
                "ws_self" => EscapeChannel::WsSelf,
                channel => panic!("unknown boundary channel {channel}"),
            };
            Some((channel, row.cancellation))
        })
        .collect::<BTreeMap<_, _>>();
    let actual_cancellation = world
        .oracle
        .o2_escapes
        .iter()
        .map(|(channel, _, cancellation)| (channel.clone(), cancellation.clone()))
        .collect::<BTreeMap<_, _>>();
    if actual_cancellation != expected_cancellation {
        return Err(format!(
            "six-channel cancellation contracts are {actual_cancellation:?}, expected {expected_cancellation:?}"
        ));
    }
    for actor_input in ["request", "gate_write", "ws_output"] {
        if !world.oracle.records.iter().any(|record| {
            record.contains("mailbox_ready")
                && record.contains(&format!("\"message\":\"{actor_input}\""))
        }) {
            return Err(format!(
                "the six-channel boundary did not deliver Actor input {actor_input}"
            ));
        }
    }
    if !world
        .oracle
        .records
        .iter()
        .any(|record| record.contains("alarm_observed"))
    {
        return Err("the six-channel boundary did not report an alarm observation".to_string());
    }
    world.drive_idle(&mut tape)?;
    let rows = match &world.outcomes[0] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("six-channel request failed: {outcome:?}")),
    };
    world.check_o3(&mut tape, rows)?;
    let first_escape = world
        .oracle
        .records
        .iter()
        .position(|record| record.contains("o2_escape"))
        .ok_or_else(|| "six-channel matrix recorded no O2 escape".to_string())?;
    let first_c1 = world
        .oracle
        .records
        .iter()
        .position(|record| record.contains("o1_c1_ownership_read"))
        .ok_or_else(|| "six-channel matrix recorded no C1 ownership read".to_string())?;
    if first_escape < first_c1 {
        return Err("an outbound escape preceded its C1 durability gate".to_string());
    }
    if gate_return_count(&world) != 6 {
        return Err(format!(
            "the six-channel matrix returned {} driver gates instead of six",
            gate_return_count(&world)
        ));
    }
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

pub(crate) fn s2_actor_timer_contract(
    seed: u64,
    sabotages: &[EngineSabotage],
) -> Result<S2ScheduledRun, String> {
    s2_actor_timer_contract_scheduled(seed, seed ^ 0xa2a2_a2a2_a2a2_a2a2, sabotages)
}

pub(crate) fn s2_actor_timer_contract_scheduled(
    seed: u64,
    schedule_seed: u64,
    sabotages: &[EngineSabotage],
) -> Result<S2ScheduledRun, String> {
    let mut world = World::new_with_sabotages(seed, sabotages)?;
    let mut scheduler = S2Scheduler::new(schedule_seed);
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    world.inject(
        "s2/timer/alarm",
        CELL,
        vec![CellOp::SetAlarm { in_ms: 1_000 }],
        &mut tape,
    )?;
    world.s2_drive_until(&mut tape, &mut scheduler, |world| {
        world.outcomes.len() == 1
    })?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    let armed = |slot: &str| {
        world.oracle.records.iter().any(|record| {
            record.contains("actor_timer_armed") && record.contains(&format!("\"{slot}\""))
        })
    };
    let missing = ["node_lease_fence", "cell_alarm"]
        .into_iter()
        .filter(|slot| !armed(slot))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(format!("liveness: timer arms are missing: {missing:?}"));
    }
    if !world.oracle.records.iter().any(|record| {
        record.contains("activity_alarm_coverage")
            && record.contains(&format!("\"cell\":\"{CELL}\""))
            && record.contains("\"covered\":true")
    }) {
        return Err("liveness: the acknowledged alarm has no covered wake entry".to_string());
    }
    Ok(scheduler.finish(world.oracle.hash()))
}

pub(crate) fn s2_alarm_fire(seed: u64) -> Result<String, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "s2/alarm/fire",
        CELL,
        vec![CellOp::SetAlarm { in_ms: 1_000 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;
    let arm = world
        .actor_timers
        .values()
        .find(|arm| matches!(&arm.slot, TimerSlot::CellAlarm(cell) if cell == CELL))
        .cloned()
        .ok_or_else(|| "the restored cell alarm was not armed".to_string())?;
    world.record_step(
        &mut tape,
        Step::AdvanceTime {
            wall_ms: WALL_START.saturating_add((arm.at_mono_ms - MONO_START) as i64),
            mono_ms: arm.at_mono_ms,
        },
    )?;
    world.record_step(
        &mut tape,
        Step::Actor {
            ready: ActorReady::Timer {
                slot: TapeTimerSlot::from(&arm.slot),
                ordinal: arm.ordinal,
                payload: TimerPayload::from(&arm.timer),
            },
        },
    )?;
    world
        .drive_until(&mut tape, |world| {
            world.host_events.iter().any(|event| {
                matches!(event, HostObservation::AlarmFired { position: Some(_), .. })
            })
        })
        .map_err(|error| {
            format!(
                "{error}; fired arm={arm:?}; phase={:?}; presence={:?}; alarm trace={:?}; trace tail={:?}",
                world.actor.phase_for_test(CELL),
                world.actor.presence_snapshot_for_test(),
                world
                    .oracle
                    .records
                    .iter()
                    .filter(|record| record.contains("alarm"))
                    .collect::<Vec<_>>(),
                world.oracle.records.iter().rev().take(12).collect::<Vec<_>>()
            )
        })?;
    world.drive_idle(&mut tape)?;
    let remaining_alarm = world
        .host
        .alarm_for_test(CELL)
        .map_err(|error| format!("read fired alarm row: {error:#}"))?;
    if remaining_alarm.is_some() {
        return Err(format!(
            "the due durable alarm left its SQLite row behind: {remaining_alarm:?}"
        ));
    }
    if !world.host_events.iter().any(|event| {
        matches!(
            event,
            HostObservation::AlarmFired {
                cell,
                scheduled_ms,
                position: Some(_),
            } if cell == CELL && *scheduled_ms == WALL_START + 1_000
        )
    }) {
        return Err("the due durable alarm did not fire and consume its row".to_string());
    }
    Ok(world.oracle.hash())
}

pub(crate) fn s2_pressure_eviction(seed: u64) -> Result<S2ScheduledRun, String> {
    s2_pressure_eviction_scheduled(seed, seed ^ 0xb3b3_b3b3_b3b3_b3b3)
}

pub(crate) fn s2_pressure_eviction_scheduled(
    seed: u64,
    schedule_seed: u64,
) -> Result<S2ScheduledRun, String> {
    let mut world = World::new(seed)?;
    let mut scheduler = S2Scheduler::new(schedule_seed);
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    world.inject(
        "s2/pressure/resident",
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::Read],
        &mut tape,
    )?;
    world.s2_drive_until(&mut tape, &mut scheduler, |world| {
        world.outcomes.len() == 1
    })?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    world
        .domain
        .services()
        .set_scripted_metrics(crate::host_services::HostMetricsSample {
            cpu_percent_x100: 10_000,
            rss_bytes: u64::MAX,
            in_use_bytes: u64::MAX,
        });
    world.inject_sample_load(&mut tape)?;
    world.s2_drive_until(&mut tape, &mut scheduler, |world| {
        world.runtime_stops == 1
    })?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    if !world.host_events.iter().any(|event| {
        matches!(
            event,
            HostObservation::EnsureDurable {
                cell,
                epoch: 1,
                epoch_replicated: true,
            } if cell == CELL
        )
    }) {
        return Err(
            "R6: pressure eviction did not pass EnsureDurable + epoch_replicated".to_string(),
        );
    }
    if !world
        .oracle
        .records
        .iter()
        .any(|record| record.contains("sample_load"))
    {
        return Err("pressure metrics did not enter the Actor mailbox".to_string());
    }
    if !matches!(world.outcomes.as_slice(), [DriverOutcome::Success { .. }]) {
        return Err(format!(
            "INV-ONCE/INV-PROGRESS: pressure request outcomes are {:?}",
            world.outcomes
        ));
    }
    Ok(scheduler.finish(world.oracle.hash()))
}

pub(crate) struct S5bShippingStorageEvidence {
    pub expected: Vec<String>,
    pub restored: Vec<String>,
    pub pruned: (usize, usize, u64),
    pub remote_reads: usize,
}

pub(crate) fn s5b_shipping_storage_exercise(
    directory: tempfile::TempDir,
    filesystem: Arc<dyn celld_ltx::FileSystem>,
) -> Result<S5bShippingStorageEvidence, String> {
    let mut world = World::new_with_storage(
        0x5b30,
        &[],
        &[],
        &[],
        Some(directory),
        Some(filesystem.clone()),
        3,
    )?;
    let mut tape = DecisionTape {
        header: tape_header(0x5b30)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    for index in 0..3 {
        world.inject(
            format!("s5b/storage/write-{index}"),
            CELL,
            vec![CellOp::Write { rows: 1 }],
            &mut tape,
        )?;
        world.drive_until(&mut tape, |world| world.outcomes.len() == index + 1)?;
        world.drive_idle(&mut tape)?;
    }
    world.drive_until(&mut tape, |world| {
        world
            .store
            .snapshot()
            .objects()
            .keys()
            .any(|key| key.contains("/ltx/e1/0001/") && key.ends_with(".ltx"))
    })?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "s5b/storage/read-before-eviction",
        CELL,
        vec![CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 4)?;
    world.drive_idle(&mut tape)?;
    let expected = match &world.outcomes[3] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("S5b pre-eviction read failed: {outcome:?}")),
    };
    let exact = (1..=3)
        .map(|tag| format!("{CELL}@e1#{tag}"))
        .collect::<Vec<_>>();
    if expected != exact {
        return Err(format!(
            "S5b pre-eviction image is {expected:?}; expected {exact:?}"
        ));
    }

    world.inject_evict(CELL, &mut tape)?;
    world.drive_until(&mut tape, |world| world.runtime_stops == 1)?;
    world.drive_idle(&mut tape)?;
    let snapshot = world.host.db_path(CELL, 1).with_extension("evicted");
    filesystem
        .metadata(&snapshot)
        .map_err(|error| format!("S5b eviction snapshot is absent: {error}"))?;
    let pruned = world
        .host
        .replication_for_world()
        .prune_local_cache(0)
        .map_err(|error| format!("S5b production cache inventory failed: {error}"))?;
    if pruned != (0, 1, 0) {
        return Err(format!(
            "S5b production cache prune returned {pruned:?}, expected (0, 1, 0)"
        ));
    }
    match filesystem.metadata(&snapshot) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "S5b cache-pruned snapshot returned an unexpected error: {error}"
            ));
        }
        Ok(_) => return Err("S5b production cache prune retained the snapshot".to_string()),
    }

    let journal_before = world.store.journal().len();
    world.inject(
        "s5b/storage/remote-restore",
        CELL,
        vec![CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 5)?;
    world.drive_idle(&mut tape)?;
    let restored = match &world.outcomes[4] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("S5b remote restore failed: {outcome:?}")),
    };
    if restored != expected {
        return Err(format!(
            "S5b remote restore returned {restored:?}; expected {expected:?}"
        ));
    }
    let remote_reads = world
        .store
        .journal()
        .into_iter()
        .skip(journal_before)
        .filter(|entry| {
            matches!(
                entry.class,
                OperationClass::Get | OperationClass::ListPage | OperationClass::ListDelimiter
            )
        })
        .count();
    if remote_reads == 0 {
        return Err("S5b restore did not read from the object store".to_string());
    }
    Ok(S5bShippingStorageEvidence {
        expected,
        restored,
        pruned,
        remote_reads,
    })
}

pub(crate) fn s2_local_eviction_reuse(seed: u64) -> Result<S2ScheduledRun, String> {
    s2_local_eviction_reuse_scheduled(seed, seed ^ 0xc4c4_c4c4_c4c4_c4c4)
}

pub(crate) fn s2_local_eviction_reuse_scheduled(
    seed: u64,
    schedule_seed: u64,
) -> Result<S2ScheduledRun, String> {
    let mut world = World::new(seed)?;
    let mut scheduler = S2Scheduler::new(schedule_seed);
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    world.inject(
        "s2/reuse/write",
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::Read],
        &mut tape,
    )?;
    world.s2_drive_until(&mut tape, &mut scheduler, |world| {
        world.outcomes.len() == 1
    })?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    let expected = match &world.outcomes[0] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("R6 setup failed: {outcome:?}")),
    };
    world.inject_evict(CELL, &mut tape)?;
    world.s2_drive_until(&mut tape, &mut scheduler, |world| {
        world.runtime_stops == 1
    })?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    let snapshot = world.host.db_path(CELL, 1).with_extension("evicted");
    if !snapshot.is_file() {
        return Err("R6: local eviction did not retain a .evicted snapshot".to_string());
    }
    let restores_before = world
        .host_events
        .iter()
        .filter(|event| matches!(event, HostObservation::Restored { .. }))
        .count();
    let journal_before = world.store.journal().len();
    world.inject(
        "s2/reuse/read",
        CELL,
        vec![CellOp::Read],
        &mut tape,
    )?;
    world.s2_drive_until(&mut tape, &mut scheduler, |world| {
        world.outcomes.len() == 2
    })?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    let reused = world
        .host_events
        .iter()
        .skip(restores_before)
        .any(|event| matches!(event, HostObservation::Restored {
            epoch: 2,
            restored: true,
            ..
        }));
    if !reused {
        return Err("R6: reactivation did not reuse the local snapshot in epoch 2".to_string());
    }
    if snapshot.is_file() {
        return Err("R6: reactivation left the .evicted snapshot unconsumed".to_string());
    }
    let ltx_prefix = format!("cells/{CELL}/ltx");
    let replica_reads = world
        .store
        .journal()
        .into_iter()
        .skip(journal_before)
        .filter(|entry| {
            matches!(
                entry.class,
                OperationClass::Get | OperationClass::ListPage | OperationClass::ListDelimiter
            ) && entry
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with(&ltx_prefix))
        })
        .count();
    if replica_reads != 0 {
        return Err(format!(
            "R6: local snapshot reactivation issued {replica_reads} replica-store reads"
        ));
    }
    let owner_key = format!("cells/{CELL}/own.json");
    let owner_bytes = world
        .store
        .snapshot()
        .object(&owner_key)
        .ok_or_else(|| "R6: local snapshot reactivation lost ownership".to_string())?;
    let owner: serde_json::Value =
        serde_json::from_slice(&owner_bytes).map_err(|error| error.to_string())?;
    if owner.get("node").and_then(serde_json::Value::as_str) != Some(NODE)
        || owner.get("epoch").and_then(serde_json::Value::as_u64) != Some(2)
    {
        return Err(format!(
            "R6: local snapshot reactivation did not claim {NODE} epoch 2: {owner}"
        ));
    }
    if !matches!(
        &world.outcomes[1],
        DriverOutcome::Success { reads, .. } if reads.last() == Some(&expected)
    ) {
        return Err(format!(
            "R6: reused snapshot returned {:?}, expected {expected:?}",
            world.outcomes[1]
        ));
    }
    Ok(scheduler.finish(world.oracle.hash()))
}

pub(crate) fn s2_crash_during_evict(seed: u64) -> Result<String, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "s2/crash-evict/resident",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;

    let host = world.host.clone();
    let domain = world.domain.clone();
    let dirty = domain.enter(|| {
        domain.spawn_root("s2/crash-evict/dirty", async move {
            host.execute_op(CELL, 1, CellOp::WriteBlob { bytes: 32 * 1024 })
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    });
    let dirty_id = dirty.id().clone();
    world.admin_handles.insert(dirty_id.clone(), dirty);
    world.drive_until(&mut tape, |world| !world.admin_handles.contains_key(&dirty_id))?;
    world.hold_next_ltx = true;
    world.inject_evict(CELL, &mut tape)?;
    world.drive_until(&mut tape, |world| world.held_ltx.is_some())?;
    let late = world.held_ltx.clone().unwrap();
    world.store.quarantine_node(NODE, 0);
    let quarantine = world.domain.quarantine();
    world.oracle.append(
        "s2_crash_logical",
        serde_json::json!({
            "cause": "crash_during_evict",
            "tasks": quarantine.tasks.len(),
            "timers": quarantine.timers.len(),
            "accepted_store_op": &late,
        }),
    );
    if !world.store.legal_stages(&late).contains(&StoreStage::Committed) {
        return Err("R6: the accepted eviction upload died with its caller".to_string());
    }
    world.store.apply(&late, StoreStage::Committed)?;
    world
        .oracle
        .append("s2_late_store_commit", serde_json::json!({ "operation": late }));
    let mut grave = std::mem::ManuallyDrop::new(world);
    let hash = grave.oracle.hash();
    // SAFETY: the full Actor World is taken once, after the final trace hash.
    let world = unsafe { std::mem::ManuallyDrop::take(&mut grave) };
    world.domain.teardown_quarantined();
    drop(world);
    Ok(hash)
}

pub(crate) fn s2_failed_eviction_stays_resident(seed: u64) -> Result<String, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "s2/evict-fail/resident",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;
    let host = world.host.clone();
    let domain = world.domain.clone();
    let dirty = domain.enter(|| {
        domain.spawn_root("s2/evict-fail/dirty", async move {
            host.execute_op(CELL, 1, CellOp::WriteBlob { bytes: 16 * 1024 })
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    });
    let dirty_id = dirty.id().clone();
    world.admin_handles.insert(dirty_id.clone(), dirty);
    world.drive_until(&mut tape, |world| !world.admin_handles.contains_key(&dirty_id))?;
    world.hold_next_ltx = true;
    let evict = world.inject_evict(CELL, &mut tape)?;
    world.drive_until(&mut tape, |world| world.held_ltx.is_some())?;
    let operation = world.held_ltx.take().unwrap();
    world.record_step(
        &mut tape,
        Step::Store {
            operation: operation.clone(),
            stage: StoreStage::Dropped,
        },
    )?;
    world.record_step(
        &mut tape,
        Step::Store {
            operation,
            stage: StoreStage::ResponseDelivered,
        },
    )?;
    world.drive_until(&mut tape, |world| !world.admin_handles.contains_key(&evict))?;
    world.drive_idle(&mut tape)?;
    if world.runtime_stops != 0 {
        return Err("R6: a failed final durability pass still stopped the runtime".to_string());
    }
    if !matches!(
        world.actor.phase_for_test(CELL),
        Some(celld_logic::Phase::Resident { .. })
    ) {
        return Err(format!(
            "R6: failed eviction left the cell in {:?}",
            world.actor.phase_for_test(CELL)
        ));
    }
    Ok(world.oracle.hash())
}

pub(crate) fn s2_halt_terminates_incarnation(seed: u64) -> Result<String, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    let arm = world
        .actor_timers
        .values()
        .find(|arm| matches!(arm.slot, TimerSlot::NodeLeaseFence))
        .cloned()
        .ok_or_else(|| "the node lease fence timer was not armed".to_string())?;
    world.record_step(
        &mut tape,
        Step::AdvanceTime {
            wall_ms: WALL_START.saturating_add((arm.at_mono_ms - MONO_START) as i64),
            mono_ms: arm.at_mono_ms,
        },
    )?;
    world.record_step(
        &mut tape,
        Step::Actor {
            ready: ActorReady::Timer {
                slot: TapeTimerSlot::from(&arm.slot),
                ordinal: arm.ordinal,
                payload: TimerPayload::from(&arm.timer),
            },
        },
    )?;
    if world.halt != Some(3) {
        return Err(format!(
            "node lease fence did not emit exit code 3: {:?}",
            world.halt
        ));
    }
    if world.next_step().is_some() {
        return Err("the halted incarnation remained schedulable".to_string());
    }
    world.store.quarantine_node(NODE, 0);
    world.domain.quarantine();
    let mut grave = std::mem::ManuallyDrop::new(world);
    let hash = grave.oracle.hash();
    // SAFETY: the Actor halt has quarantined the World, and its trace hash is final.
    let world = unsafe { std::mem::ManuallyDrop::take(&mut grave) };
    world.domain.teardown_quarantined();
    drop(world);
    Ok(hash)
}

pub(crate) fn s2_executor_invariants(seed: u64) -> Result<S2ScheduledRun, String> {
    s2_executor_invariants_scheduled(seed, seed ^ 0xd5d5_d5d5_d5d5_d5d5)
}

pub(crate) fn s2_executor_invariants_scheduled(
    seed: u64,
    schedule_seed: u64,
) -> Result<S2ScheduledRun, String> {
    let mut world = World::new(seed)?;
    let mut scheduler = S2Scheduler::new(schedule_seed);
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    for index in 0..8 {
        world.inject(
            format!("s2/progress/{index}"),
            format!("Counter:progress-{index}"),
            vec![CellOp::Write { rows: 1 }, CellOp::Read],
            &mut tape,
        )?;
    }
    world.s2_drive_until(&mut tape, &mut scheduler, |world| {
        world.outcomes.len() == 8
    })?;
    world.s2_drive_idle(&mut tape, &mut scheduler)?;
    let requests = world
        .outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            DriverOutcome::Success { request, .. } => Some(*request),
            DriverOutcome::Error { .. } => None,
        })
        .collect::<BTreeSet<_>>();
    if requests.len() != 8 || world.outcomes.len() != 8 {
        return Err(format!(
            "INV-ONCE/INV-PROGRESS: eight submissions produced {:?}",
            world.outcomes
        ));
    }
    let publishes = world
        .host_events
        .iter()
        .filter(|event| matches!(event, HostObservation::Published { .. }))
        .count();
    if publishes != 8 {
        return Err(format!(
            "INV-PUBLISH: {publishes} cells published for eight local replies"
        ));
    }
    Ok(scheduler.finish(world.oracle.hash()))
}

fn replay(tape: &DecisionTape) -> Result<RunArtifact, String> {
    if tape.header.version != TAPE_VERSION {
        return Err(format!(
            "unsupported S1 tape version {}",
            tape.header.version
        ));
    }
    if tape.header.design_sha != DESIGN_SHA {
        return Err(format!(
            "tape design SHA {} does not match {DESIGN_SHA}",
            tape.header.design_sha
        ));
    }
    let config = TapeConfig::s1();
    if tape.header.config != config {
        return Err(format!(
            "tape config {:?} does not match {config:?}",
            tape.header.config
        ));
    }
    let engine_sha = engine_sha()?;
    if tape.header.engine_sha != engine_sha {
        return Err(format!(
            "tape engine SHA {} does not match {engine_sha}",
            tape.header.engine_sha
        ));
    }
    let mut world = World::new(tape.header.seed)?;
    for (index, step) in tape.steps.iter().enumerate() {
        world
            .apply(step)
            .map_err(|error| format!("inapplicable S1 tape entry {index}: {error}"))?;
    }
    Ok(RunArtifact {
        tape: tape.clone(),
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn tape_header(seed: u64) -> Result<TapeHeader, String> {
    Ok(TapeHeader {
        version: TAPE_VERSION,
        engine_sha: engine_sha()?,
        design_sha: DESIGN_SHA.to_string(),
        config: TapeConfig::s1(),
        seed,
    })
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

#[derive(Clone, Copy, Debug)]
enum R1ClientOrder {
    ClientFirst,
    RuntimeFirst,
}

#[derive(Clone, Copy, Debug)]
enum R1RestoreCut {
    BeforeLateCommit,
    AfterLateCommit,
}

fn record_r1(
    seed: u64,
    client_order: R1ClientOrder,
    restore_cut: R1RestoreCut,
) -> Result<RunArtifact, String> {
    record_r1_with_sabotages(seed, client_order, restore_cut, &[])
}

fn record_r1_with_sabotages(
    seed: u64,
    client_order: R1ClientOrder,
    restore_cut: R1RestoreCut,
    sabotages: &[EngineSabotage],
) -> Result<RunArtifact, String> {
    let mut world = World::new_with_sabotages(seed, sabotages)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;

    world.inject(
        "workload/r1/baseline",
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;
    let baseline_tags = match &world.outcomes[0] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("R1 baseline request failed: {outcome:?}")),
    };
    if baseline_tags.len() != 1 {
        return Err(format!(
            "R1 baseline produced {} rows instead of one",
            baseline_tags.len()
        ));
    }

    world.hold_next_ltx = true;
    world.inject(
        "workload/r1/late",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.held_ltx.is_some() && !world.gate_waiters.is_empty()
    })?;
    let (late_request, driver_task) = world
        .gate_waiters
        .iter()
        .next()
        .map(|(request, task)| (*request, task.clone()))
        .ok_or_else(|| "R1 has no gated late request".to_string())?;
    let late_tag = world
        .oracle
        .o1_local_commits
        .iter()
        .find(|(request, _, _)| *request == late_request)
        .and_then(|(_, _, transformation)| transformation.affected_tags().first())
        .cloned()
        .ok_or_else(|| "R1 late request has no committed write tag".to_string())?;

    world.advance(&mut tape, 10_001)?;
    let timeout = world
        .domain
        .due_timers()
        .into_iter()
        .find(|timer| timer.task.root == "actor/effect")
        .ok_or_else(|| {
            format!(
                "R1 durability timeout is not due; due timers: {:?}",
                world.domain.due_timers()
            )
        })?;
    world.record_step(&mut tape, Step::FireDomainTimer { timer: timeout })?;
    world
        .drive_until(&mut tape, |world| {
            world.released_waiters.contains(&late_request)
        })
        .map_err(|error| format!("R1 wait for Release: {error}"))?;

    let stopped_before = world.runtime_stops;
    match client_order {
        R1ClientOrder::ClientFirst => {
            world.record_step(
                &mut tape,
                Step::Poll {
                    task: driver_task.clone(),
                },
            )?;
            world
                .drive_until_avoiding(&mut tape, &driver_task, |world| {
                    world.runtime_stops > stopped_before
                })
                .map_err(|error| format!("R1 wait for RuntimeStopped: {error}"))?;
        }
        R1ClientOrder::RuntimeFirst => {
            world
                .drive_until_avoiding(&mut tape, &driver_task, |world| {
                    world.runtime_stops > stopped_before
                })
                .map_err(|error| format!("R1 wait for RuntimeStopped: {error}"))?;
            world.record_step(
                &mut tape,
                Step::Poll {
                    task: driver_task.clone(),
                },
            )?;
        }
    }
    world.drive_idle(&mut tape)?;
    if !matches!(
        world.outcomes.get(1),
        Some(DriverOutcome::Error {
            request: Some(request),
            ..
        }) if *request == late_request
    ) {
        return Err(format!(
            "R1 late request did not fail after the timeout: {:?}",
            world.outcomes.get(1)
        ));
    }

    let restore_count = world
        .host_events
        .iter()
        .filter(|event| matches!(event, HostObservation::Restored { .. }))
        .count();
    match restore_cut {
        R1RestoreCut::AfterLateCommit => {
            world.release_held_ltx(&mut tape, false)?;
            world.drive_idle(&mut tape)?;
            world.inject(
                "workload/r1/restore-after",
                CELL,
                vec![CellOp::Read],
                &mut tape,
            )?;
        }
        R1RestoreCut::BeforeLateCommit => {
            world.inject(
                "workload/r1/restore-before",
                CELL,
                vec![CellOp::Read],
                &mut tape,
            )?;
            world
                .drive_until(&mut tape, |world| {
                    world
                        .host_events
                        .iter()
                        .filter(|event| matches!(event, HostObservation::Restored { .. }))
                        .count()
                        > restore_count
                })
                .map_err(|error| format!("R1 wait for the pre-commit restore: {error}"))?;
            world.release_held_ltx(&mut tape, false)?;
        }
    }
    world
        .drive_until(&mut tape, |world| world.outcomes.len() == 3)
        .map_err(|error| format!("R1 wait for restored read: {error}"))?;

    let restored = match &world.outcomes[2] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("R1 restore request failed: {outcome:?}")),
    };
    let mut expected = baseline_tags;
    if matches!(restore_cut, R1RestoreCut::AfterLateCommit) {
        expected.push(late_tag.clone());
        expected.sort();
    }
    if restored != expected {
        return Err(format!(
            "R1 restored {restored:?}; expected {expected:?} for {restore_cut:?} (late tag {late_tag})"
        ));
    }
    world.drive_idle(&mut tape)?;
    // A restore that started before the late PUT keeps its original image,
    // but the next restore reads the newest full contiguous chain. The old
    // epoch seal made these views identical by permanently capping the
    // prefix, which could hide a later recovered ACKed tail.
    let mut current_restore = restored.clone();
    if matches!(restore_cut, R1RestoreCut::BeforeLateCommit) {
        current_restore.push(late_tag.clone());
        current_restore.sort();
    }
    world.check_o3(&mut tape, current_restore)?;

    let request_needle = format!("\"request\":{late_request}");
    let release_index = world
        .oracle
        .records
        .iter()
        .rposition(|record| {
            record.contains("o1_response_released") && record.contains(&request_needle)
        })
        .ok_or_else(|| "R1 did not record ResponseReleased".to_string())?;
    let client_index = world
        .oracle
        .records
        .iter()
        .rposition(|record| {
            record.contains("o1_client_observed") && record.contains(&request_needle)
        })
        .ok_or_else(|| "R1 did not record ClientObserved".to_string())?;
    let stop_index = world
        .oracle
        .records
        .iter()
        .rposition(|record| record.contains("runtime_stopped"))
        .ok_or_else(|| "R1 did not record RuntimeStopped".to_string())?;
    if release_index >= client_index {
        return Err("R1 observed the client before Release".to_string());
    }
    match client_order {
        R1ClientOrder::ClientFirst if client_index >= stop_index => {
            return Err("R1 client-first schedule did not precede RuntimeStopped".to_string());
        }
        R1ClientOrder::RuntimeFirst if stop_index >= client_index => {
            return Err("R1 runtime-first schedule did not precede ClientObserved".to_string());
        }
        _ => {}
    }

    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_r4(seed: u64) -> Result<RunArtifact, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/r4/baseline",
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;
    let baseline = match &world.outcomes[0] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("R4 baseline failed: {outcome:?}")),
    };

    world.inject(
        "workload/r4/ownership-loss",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.store.pending().into_iter().any(|operation| {
            operation.class == OperationClass::Get
                && operation
                    .key
                    .as_deref()
                    .is_some_and(|key| key.ends_with("/own.json"))
        })
    })?;
    let late_tag = world
        .oracle
        .o1_local_commits
        .last()
        .and_then(|(_, _, transformation)| transformation.affected_tags().first())
        .cloned()
        .ok_or_else(|| "R4 ownership-loss write has no tag".to_string())?;
    let owner_key = format!("cells/{CELL}/own.json");
    world.put_object(
        "control/r4/takeover",
        owner_key.clone(),
        serde_json::to_vec(&serde_json::json!({ "node": "node-b", "epoch": 2 }))
            .map_err(|error| error.to_string())?,
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == 2 && world.runtime_stops > 0
    })?;
    world.drive_idle(&mut tape)?;
    if !matches!(world.outcomes.get(1), Some(DriverOutcome::Error { .. })) {
        return Err(format!(
            "R4 moved ownership did not refuse the write: {:?}",
            world.outcomes.get(1)
        ));
    }
    world.put_object(
        "control/r4/release",
        owner_key,
        serde_json::to_vec(&serde_json::json!({ "node": "", "epoch": 2 }))
            .map_err(|error| error.to_string())?,
        &mut tape,
    )?;
    world.inject("workload/r4/restore", CELL, vec![CellOp::Read], &mut tape)?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 3)?;
    world.drive_idle(&mut tape)?;
    let restored = match &world.outcomes[2] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("R4 restore failed: {outcome:?}")),
    };
    let mut expected = baseline;
    expected.push(late_tag);
    expected.sort();
    if restored != expected {
        return Err(format!(
            "R4 deferred restore returned {restored:?}; expected {expected:?}"
        ));
    }
    world.check_o3(&mut tape, restored)?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

/// An LTX upload that commits in the bucket and then loses its response. The
/// write is durable and the caller cannot know it, which is what an S3 request
/// timeout gives. The gate must not accept the lost response as a proof, so the
/// request fails; the row is in the bucket, so the restore after the reset
/// returns it.
fn record_lost_ltx_response(seed: u64) -> Result<RunArtifact, String> {
    record_ambiguous_ltx_response(seed, true)
}

/// The other half of the same ambiguity: the accepted body is dropped before
/// any commit. The request fails identically, and the bucket holds nothing, so
/// the restore after the reset does not return the row. The pair is what makes
/// the schedule discriminating — an engine that read durability out of either
/// terminal would acknowledge a row that no restore can return.
fn record_dropped_ltx_upload(seed: u64) -> Result<RunArtifact, String> {
    record_ambiguous_ltx_response(seed, false)
}

fn record_ambiguous_ltx_response(seed: u64, commits: bool) -> Result<RunArtifact, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/ambiguous/baseline",
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;
    let baseline = match &world.outcomes[0] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("ambiguous baseline failed: {outcome:?}")),
    };

    world.hold_next_ltx = true;
    world.inject(
        "workload/ambiguous/held",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.held_ltx.is_some() && !world.gate_waiters.is_empty()
    })?;
    let (held_request, driver_task) = world
        .gate_waiters
        .iter()
        .next()
        .map(|(request, task)| (*request, task.clone()))
        .ok_or_else(|| "the held upload has no gated request".to_string())?;
    let late_tag = world
        .oracle
        .o1_local_commits
        .iter()
        .find(|(request, _, _)| *request == held_request)
        .and_then(|(_, _, transformation)| transformation.affected_tags().first())
        .cloned()
        .ok_or_else(|| "the held write has no tag".to_string())?;

    // One terminal keeps the object and loses the answer; the other keeps
    // nothing. The caller cannot tell them apart, which is the point.
    if commits {
        world.release_held_ltx(&mut tape, true)?;
    } else {
        world.drop_held_ltx(&mut tape)?;
    }
    world.drive_idle(&mut tape)?;

    // Neither terminal proves the write, so the gate runs to its deadline
    // exactly as an unanswered upload does.
    world.advance(&mut tape, 10_001)?;
    let timeout = world
        .domain
        .due_timers()
        .into_iter()
        .find(|timer| timer.task.root == "actor/effect")
        .ok_or_else(|| {
            format!(
                "the durability timeout is not due; due timers: {:?}",
                world.domain.due_timers()
            )
        })?;
    world.record_step(&mut tape, Step::FireDomainTimer { timer: timeout })?;
    world
        .drive_until(&mut tape, |world| {
            world.released_waiters.contains(&held_request)
        })
        .map_err(|error| format!("wait for the ambiguous release: {error}"))?;
    let stopped_before = world.runtime_stops;
    world.record_step(
        &mut tape,
        Step::Poll {
            task: driver_task.clone(),
        },
    )?;
    world
        .drive_until_avoiding(&mut tape, &driver_task, |world| {
            world.runtime_stops > stopped_before
        })
        .map_err(|error| format!("wait for the ambiguous reset: {error}"))?;
    world.drive_idle(&mut tape)?;
    if !matches!(
        world.outcomes.get(1),
        Some(DriverOutcome::Error { request: Some(request), .. }) if *request == held_request
    ) {
        return Err(format!(
            "an unproved upload was acknowledged: {:?}",
            world.outcomes.get(1)
        ));
    }

    world.inject(
        "workload/ambiguous/read",
        CELL,
        vec![CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 3)?;
    world.drive_idle(&mut tape)?;
    let observed = match &world.outcomes[2] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("ambiguous read failed: {outcome:?}")),
    };
    let mut expected = baseline;
    if commits {
        expected.push(late_tag);
    }
    expected.sort();
    if observed != expected {
        return Err(format!(
            "an ambiguous upload that {} left {observed:?}; expected {expected:?}",
            if commits { "committed" } else { "was dropped" }
        ));
    }
    world.check_o3(&mut tape, observed)?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_r5(seed: u64) -> Result<RunArtifact, String> {
    record_r5_with_sabotages(seed, &[])
}

fn record_r5_with_sabotages(
    seed: u64,
    sabotages: &[EngineSabotage],
) -> Result<RunArtifact, String> {
    let mut world = World::new_with_sabotages(seed, sabotages)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/r5/baseline",
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;
    let baseline = match &world.outcomes[0] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("R5 baseline failed: {outcome:?}")),
    };
    if baseline.len() != 1 {
        return Err(format!(
            "R5 baseline produced {} rows instead of one",
            baseline.len()
        ));
    }

    world.hold_next_ltx = true;
    world.inject(
        "workload/r5/unproven",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.held_ltx.is_some() && !world.gate_waiters.is_empty()
    })?;
    let (late_request, driver_task) = world
        .gate_waiters
        .iter()
        .next()
        .map(|(request, task)| (*request, task.clone()))
        .ok_or_else(|| "R5 has no gated unproven request".to_string())?;
    let late_tag = world
        .oracle
        .o1_local_commits
        .iter()
        .find(|(request, _, _)| *request == late_request)
        .and_then(|(_, _, transformation)| transformation.affected_tags().first())
        .cloned()
        .ok_or_else(|| "R5 unproven request has no committed write tag".to_string())?;

    world.advance(&mut tape, 10_001)?;
    let timeout = world
        .domain
        .due_timers()
        .into_iter()
        .find(|timer| timer.task.root == "actor/effect")
        .ok_or_else(|| {
            format!(
                "R5 durability timeout is not due; due timers: {:?}",
                world.domain.due_timers()
            )
        })?;
    world.record_step(&mut tape, Step::FireDomainTimer { timer: timeout })?;
    let stopped_before = world.runtime_stops;
    world
        .drive_until_avoiding(&mut tape, &driver_task, |world| {
            world.released_waiters.contains(&late_request) && world.runtime_stops > stopped_before
        })
        .map_err(|error| format!("R5 wait for release and Reset stop: {error}"))?;
    world.record_step(&mut tape, Step::Poll { task: driver_task })?;
    world.drive_idle(&mut tape)?;
    if !matches!(
        world.outcomes.get(1),
        Some(DriverOutcome::Error {
            request: Some(request),
            ..
        }) if *request == late_request
    ) {
        return Err(format!(
            "R5 unproven request did not fail after the timeout: {:?}",
            world.outcomes.get(1)
        ));
    }

    let seal_key = format!("cells/{CELL}/ltx/e1.seal.json");
    world.put_object(
        "control/r5/legacy-seal-empty",
        seal_key.clone(),
        serde_json::to_vec(&serde_json::json!({
            "max_txid": 0,
            "sealed_by_epoch": 2,
        }))
        .map_err(|error| error.to_string())?,
        &mut tape,
    )?;
    world.release_held_ltx(&mut tape, false)?;
    world.drive_idle(&mut tape)?;
    if world.store.snapshot().object(&seal_key).is_none() {
        return Err("R5 legacy seal disappeared before the restore".to_string());
    }

    world.inject("workload/r5/restore", CELL, vec![CellOp::Read], &mut tape)?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 3)?;
    world.drive_idle(&mut tape)?;
    let restored = match &world.outcomes[2] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("R5 restore failed: {outcome:?}")),
    };
    let mut expected = baseline;
    expected.push(late_tag);
    expected.sort();
    if restored != expected {
        return Err(format!(
            "R5 restored {restored:?}; the full prefix contains {expected:?} despite the legacy zero seal"
        ));
    }
    world.check_o3(&mut tape, restored)?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn fold_workload<'a>(
    transformations: impl IntoIterator<Item = &'a WorkloadMutation>,
) -> Vec<String> {
    let mut rows = BTreeSet::new();
    for transformation in transformations {
        transformation.apply_to(&mut rows);
    }
    rows.into_iter().collect()
}

fn record_destructive_restore(seed: u64) -> Result<RunArtifact, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/destructive/fold",
        CELL,
        vec![
            CellOp::Write { rows: 3 },
            CellOp::DeleteAll,
            CellOp::Write { rows: 1 },
            CellOp::Read,
        ],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;
    let served = match &world.outcomes[0] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("destructive workload failed: {outcome:?}")),
    };
    let folded = fold_workload(
        world
            .oracle
            .o1_local_commits
            .iter()
            .map(|(_, _, transformation)| transformation),
    );
    if served != folded || served.len() != 1 {
        return Err(format!(
            "destructive resident state {served:?} differs from its workload fold {folded:?}"
        ));
    }
    let deleted = world
        .oracle
        .o1_local_commits
        .iter()
        .find_map(|(_, _, transformation)| match transformation {
            WorkloadMutation::DeleteAll { deleted } => Some(deleted.clone()),
            WorkloadMutation::Insert { .. } => None,
        })
        .ok_or_else(|| "destructive workload did not record DeleteAll".to_string())?;
    if deleted.len() != 3 {
        return Err(format!(
            "destructive workload deleted {} tags instead of three",
            deleted.len()
        ));
    }

    world.inject(
        "workload/destructive/reset",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.store.pending().into_iter().any(|operation| {
            operation.class == OperationClass::Get
                && operation
                    .key
                    .as_deref()
                    .is_some_and(|key| key.ends_with("/own.json"))
        })
    })?;
    let owner_key = format!("cells/{CELL}/own.json");
    world.put_object(
        "control/destructive/takeover",
        owner_key.clone(),
        serde_json::to_vec(&serde_json::json!({ "node": "node-b", "epoch": 2 }))
            .map_err(|error| error.to_string())?,
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.outcomes.len() == 2 && world.runtime_stops > 0
    })?;
    world.drive_idle(&mut tape)?;
    world.put_object(
        "control/destructive/release",
        owner_key,
        serde_json::to_vec(&serde_json::json!({ "node": "", "epoch": 2 }))
            .map_err(|error| error.to_string())?,
        &mut tape,
    )?;
    world.inject(
        "workload/destructive/restore",
        CELL,
        vec![CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 3)?;
    world.drive_idle(&mut tape)?;
    let restored = match &world.outcomes[2] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("destructive restore failed: {outcome:?}")),
    };
    let durable_fold = fold_workload(
        world
            .oracle
            .o1_local_commits
            .iter()
            .map(|(_, _, transformation)| transformation),
    );
    if restored != durable_fold {
        return Err(format!(
            "destructive restore {restored:?} differs from its versioned workload fold {durable_fold:?}"
        ));
    }
    if deleted.iter().any(|tag| restored.contains(tag)) {
        return Err(format!(
            "destructive restore resurrected a deleted tag: deleted={deleted:?}, restored={restored:?}"
        ));
    }
    world.check_o3(&mut tape, restored)?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn force_ownership_loss(
    world: &mut World,
    tape: &mut DecisionTape,
    label: &str,
    takeover_epoch: u64,
) -> Result<(), String> {
    let outcomes_before = world.outcomes.len();
    let stops_before = world.runtime_stops;
    world.inject(
        format!("workload/{label}/ownership-loss"),
        CELL,
        vec![CellOp::Write { rows: 1 }],
        tape,
    )?;
    world.drive_until(tape, |world| {
        world.store.pending().into_iter().any(|operation| {
            operation.class == OperationClass::Get
                && operation
                    .key
                    .as_deref()
                    .is_some_and(|key| key.ends_with("/own.json"))
        })
    })?;
    world.put_object(
        format!("control/{label}/takeover"),
        format!("cells/{CELL}/own.json"),
        serde_json::to_vec(&serde_json::json!({
            "node": "node-b",
            "epoch": takeover_epoch,
        }))
        .map_err(|error| error.to_string())?,
        tape,
    )?;
    world.drive_until(tape, |world| {
        world.outcomes.len() > outcomes_before && world.runtime_stops > stops_before
    })?;
    world.drive_idle(tape)?;
    if !matches!(
        world.outcomes.get(outcomes_before),
        Some(DriverOutcome::Error { .. })
    ) {
        return Err(format!(
            "{label} ownership-loss request did not fail: {:?}",
            world.outcomes.get(outcomes_before)
        ));
    }
    world.put_object(
        format!("control/{label}/release"),
        format!("cells/{CELL}/own.json"),
        serde_json::to_vec(&serde_json::json!({
            "node": "",
            "epoch": takeover_epoch,
        }))
        .map_err(|error| error.to_string())?,
        tape,
    )
}

fn record_epoch_monotonicity(
    seed: u64,
    sabotages: &[EngineSabotage],
) -> Result<RunArtifact, String> {
    let mut world = World::new_with_sabotages(seed, sabotages)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/epoch/baseline",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)?;

    force_ownership_loss(&mut world, &mut tape, "epoch/first", 2)?;
    world.inject(
        "workload/epoch/restore-e3",
        CELL,
        vec![CellOp::Read, CellOp::Write { rows: 1 }, CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 3)?;
    world.drive_idle(&mut tape)?;
    let e3_rows = match &world.outcomes[2] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("epoch e3 workload failed: {outcome:?}")),
    };
    if e3_rows.len() != 3 {
        return Err(format!(
            "epoch e3 lineage has {} rows instead of three: {e3_rows:?}",
            e3_rows.len()
        ));
    }

    force_ownership_loss(&mut world, &mut tape, "epoch/second", 4)?;
    world.inject(
        "workload/epoch/restore-e5",
        CELL,
        vec![CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 5)?;
    world.drive_idle(&mut tape)?;
    let restored = match &world.outcomes[4] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("epoch e5 restore failed: {outcome:?}")),
    };
    let expected = fold_workload(
        world
            .oracle
            .o1_local_commits
            .iter()
            .map(|(_, _, transformation)| transformation),
    );
    if restored != expected {
        return Err(format!(
            "newest durable epoch restored {restored:?}; the workload fold is {expected:?}"
        ));
    }
    world.check_o3(&mut tape, restored)?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_compaction_equivalence(
    seed: u64,
    sabotages: &[EngineSabotage],
) -> Result<RunArtifact, String> {
    record_compaction_equivalence_with_harness(seed, sabotages, &[])
}

fn record_compaction_equivalence_with_harness(
    seed: u64,
    sabotages: &[EngineSabotage],
    harness_sabotages: &[HarnessSabotage],
) -> Result<RunArtifact, String> {
    let mut world = World::new_with_all_faults(seed, sabotages, &[], harness_sabotages)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    for index in 0..260 {
        world.inject(
            format!("workload/compaction/write-{index:03}"),
            CELL,
            vec![CellOp::WriteBlob { bytes: 16_384 }],
            &mut tape,
        )?;
        world.drive_until(&mut tape, |world| world.outcomes.len() == index + 1)?;
        world.drive_idle(&mut tape)?;
    }
    world.drive_until(&mut tape, |world| {
        world
            .store
            .snapshot()
            .objects()
            .keys()
            .any(|key| key.contains("/ltx/e1/0001/") && key.ends_with(".ltx"))
    })?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/compaction/read",
        CELL,
        vec![CellOp::Read],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| world.outcomes.len() == 261)?;
    world.drive_idle(&mut tape)?;
    let rows = match &world.outcomes[260] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => return Err(format!("compaction workload failed: {outcome:?}")),
    };
    if rows.len() != 260 {
        return Err(format!(
            "compaction workload returned {} rows instead of 260",
            rows.len()
        ));
    }
    let plan = plan_snapshot(&world.store.snapshot(), CELL, None)?;
    if !plan.files.iter().any(|file| file.level == 1) {
        return Err("production-default compaction did not enter the O3 plan".to_string());
    }
    world.check_o3(&mut tape, rows)?;
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_mid_route_cancellation(seed: u64) -> Result<RunArtifact, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    let task = world.inject(
        "workload/cancel/mid-route",
        CELL,
        vec![CellOp::Read],
        &mut tape,
    )?;
    world.record_step(&mut tape, Step::Poll { task: task.clone() })?;
    if !world
        .mailbox
        .iter()
        .any(|ready| matches!(&ready.message, Message::Request { .. }))
    {
        return Err("mid-route cancellation did not reach Request delivery".to_string());
    }
    world.record_step(&mut tape, Step::CancelClient { task })?;
    world.drive_idle(&mut tape)?;
    if !world
        .oracle
        .records
        .iter()
        .any(|record| record.contains("\"message\":\"cancel_route\""))
    {
        return Err("mid-route cancellation did not emit CancelRoute".to_string());
    }
    if !world.outcomes.is_empty() {
        return Err(format!(
            "a cancelled mid-route caller observed an outcome: {:?}",
            world.outcomes
        ));
    }
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_mid_gate_cancellation(seed: u64, websocket: bool) -> Result<RunArtifact, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.hold_next_ltx = true;
    let mut script = vec![CellOp::Write { rows: 1 }];
    if websocket {
        script.push(CellOp::WsSend { frames: 2 });
        script.push(CellOp::Sleep { ms: 60_000 });
    }
    let task = world.inject(
        if websocket {
            "workload/cancel/ws-barrier"
        } else {
            "workload/cancel/response-gate"
        },
        CELL,
        script,
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.held_ltx.is_some() && world.gate_waiters.values().any(|waiter| waiter == &task)
    })?;
    let cancel_routes_before = world
        .oracle
        .records
        .iter()
        .filter(|record| record.contains("\"message\":\"cancel_route\""))
        .count();
    world.record_step(&mut tape, Step::CancelClient { task })?;
    world.release_held_ltx(&mut tape, false)?;
    world.drive_until(&mut tape, |world| {
        if websocket {
            world
                .oracle
                .records
                .iter()
                .filter(|record| record.contains("ws_frame_delivered"))
                .count()
                == 2
        } else {
            !world.released_waiters.is_empty()
        }
    })?;
    world.drive_idle(&mut tape)?;
    let cancel_routes_after = world
        .oracle
        .records
        .iter()
        .filter(|record| record.contains("\"message\":\"cancel_route\""))
        .count();
    if cancel_routes_after != cancel_routes_before {
        return Err("a handed-off caller emitted a late CancelRoute".to_string());
    }
    if websocket
        && !world
            .oracle
            .o2_escapes
            .iter()
            .any(|(channel, _, _)| *channel == EscapeChannel::WsHibernatable)
    {
        return Err("the queued WebSocket barrier did not escape after cancellation".to_string());
    }
    if !world.outcomes.is_empty() {
        return Err(format!(
            "a cancelled mid-gate caller observed an outcome: {:?}",
            world.outcomes
        ));
    }
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_websocket_failure_closure(seed: u64) -> Result<RunArtifact, String> {
    let mut world = World::new_with_sabotages(seed, &[EngineSabotage::MisreportGatePosition])?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.inject(
        "workload/ws/failure-closure",
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::WsSend { frames: 2 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world
            .oracle
            .records
            .iter()
            .any(|record| record.contains("ws_closed_unproven"))
    })?;
    world.drive_idle(&mut tape)?;
    let close = world
        .oracle
        .records
        .iter()
        .find(|record| record.contains("ws_closed_unproven"))
        .ok_or_else(|| "the failed WebSocket barrier did not close".to_string())?;
    if !close.contains("\"code\":1011") || !close.contains("durability unproven") {
        return Err(format!("unexpected failed-barrier close: {close}"));
    }
    if world
        .oracle
        .records
        .iter()
        .any(|record| record.contains("ws_frame_delivered"))
    {
        return Err("the failed WebSocket barrier sent a frame before closing".to_string());
    }
    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

#[test]
fn s1_world_records_replays_and_double_runs_the_real_single_node_path() {
    let first = record_smoke(0x51_5eed).expect("record the first S1 World");
    assert!(matches!(
        first.tape.steps.first(),
        Some(Step::ActorStart { .. })
    ));
    assert!(matches!(
        first.outcomes.as_slice(),
        [DriverOutcome::Success { reads, .. }] if reads.iter().flatten().count() == 1
    ));
    assert!(!first.trace.is_empty());
    let proof = first
        .trace
        .iter()
        .position(|record| {
            record.contains("durability_proof") && record.contains("\"source\":\"Bucket\"")
        })
        .expect("the single-node fleet posture falls back to a bucket proof");
    let c1 = first
        .trace
        .iter()
        .position(|record| record.contains("o1_c1_ownership_read"))
        .expect("a bucket proof performs the C1 ownership read");
    let released = first
        .trace
        .iter()
        .position(|record| record.contains("o1_response_released"))
        .expect("the Actor releases the gated response");
    assert!(proof < c1 && c1 < released);
    assert!(first
        .trace
        .iter()
        .any(|record| record.contains("o4_presence")));

    let encoded = serde_json::to_vec_pretty(&first.tape).expect("serialize the S1 tape");
    let decoded: DecisionTape = serde_json::from_slice(&encoded).expect("deserialize the S1 tape");
    assert_eq!(decoded, first.tape);

    let replayed = replay(&decoded).expect("replay the S1 tape");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    assert_eq!(replayed.outcomes, first.outcomes);

    let second = record_smoke(0x51_5eed).expect("record the second S1 World");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
    assert_eq!(second.trace, first.trace);
    assert_eq!(second.outcomes, first.outcomes);
}

#[test]
fn six_channel_matrix_records_only_post_gate_escapes() {
    let first = record_six_channels(0x51_600d).expect("run the six-channel matrix");
    assert!(matches!(
        first.outcomes.as_slice(),
        [DriverOutcome::Success { .. }]
    ));
    let first_escape = first
        .trace
        .iter()
        .position(|record| record.contains("o2_escape"))
        .expect("the matrix emits an escape");
    let first_c1 = first
        .trace
        .iter()
        .position(|record| record.contains("o1_c1_ownership_read"))
        .expect("the matrix proves its write through C1");
    assert!(first_c1 < first_escape);
    assert!(first
        .trace
        .iter()
        .any(|record| record.contains("ws_frame_delivered")));

    let replayed = replay(&first.tape).expect("replay the six-channel matrix");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    let second = record_six_channels(0x51_600d).expect("repeat the six-channel matrix");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
}

#[test]
fn scripted_host_write_sets_are_request_local() {
    let first = record_request_write_set_isolation(0x51_600f)
        .expect("run the request-local write-set schedule");
    let replayed = replay(&first.tape).expect("replay the request-local write-set schedule");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    let second = record_request_write_set_isolation(0x51_600f)
        .expect("repeat the request-local write-set schedule");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
}

#[test]
fn an_alarm_only_write_holds_a_concurrent_reader_until_its_frame_lands() {
    let first = record_alarm_write_gate(0x51_a159).expect("run the alarm write-gate schedule");
    let replayed = replay(&first.tape).expect("replay the alarm write-gate schedule");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    let second = record_alarm_write_gate(0x51_a159).expect("repeat the alarm write-gate schedule");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
}

#[test]
fn skipped_alarm_write_gate_tooth_reddens_the_shipping_actor() {
    record_alarm_write_gate(0x51_a15a).expect("the clean alarm write-gate run is green");
    let first =
        record_alarm_write_gate_with_sabotages(0x51_a15a, &[EngineSabotage::SkipAlarmWriteGate])
            .expect_err("an ungated alarm write must redden the run");
    let second =
        record_alarm_write_gate_with_sabotages(0x51_a15a, &[EngineSabotage::SkipAlarmWriteGate])
            .expect_err("the tooth must fail the same way twice");
    assert_eq!(first, second);
    assert!(first.contains("#159"), "unexpected failure: {first}");
}

#[test]
fn an_unproven_alarm_write_refuses_its_reader_and_resets_the_cell() {
    let first = record_alarm_write_gate_unproven(0x51_a15b)
        .expect("run the unproven alarm write-gate schedule");
    let replayed = replay(&first.tape).expect("replay the unproven alarm write-gate schedule");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    let second = record_alarm_write_gate_unproven(0x51_a15b)
        .expect("repeat the unproven alarm write-gate schedule");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
}

#[test]
fn scripted_boundary_trace_matches_the_pinned_v8_contract_schema() {
    let rows = boundary_contract_rows();
    assert_eq!(rows.len(), 8);
    assert_eq!(
        rows.iter().map(|row| row.channel).collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "response",
            "fetch",
            "service_rpc",
            "service_fetch",
            "cell_fetch",
            "cell_rpc",
            "ws_hibernatable",
            "ws_self",
        ])
    );
    assert!(rows.iter().all(|row| {
        !row.actor_input.is_empty()
            && !row.gate_observation.is_empty()
            && row.alarm_observation == "message.alarm_observed"
            && !row.escape_observation.is_empty()
            && !row.v8_process_twin.is_empty()
    }));

    let artifact = record_six_channels(0x51_600e).expect("record the Scripted boundary corpus");
    for row in rows.iter().filter(|row| row.channel != "response") {
        let channel = match row.channel {
            "fetch" => EscapeChannel::Fetch,
            "service_rpc" => EscapeChannel::ServiceRpc,
            "service_fetch" => EscapeChannel::ServiceFetch,
            "cell_fetch" => EscapeChannel::CellFetch,
            "cell_rpc" => EscapeChannel::CellRpc,
            "ws_hibernatable" => EscapeChannel::WsHibernatable,
            "ws_self" => EscapeChannel::WsSelf,
            channel => panic!("unknown boundary channel {channel}"),
        };
        assert!(artifact.trace.iter().any(|record| {
            record.contains("driver_observation")
                && record.contains(&format!("\"channel\":\"{}\"", row.channel))
                || channel == EscapeChannel::WsHibernatable && record.contains("ws_frame_delivered")
        }));
    }
    let replayed = replay(&artifact.tape).expect("replay the Scripted boundary corpus");
    assert_eq!(replayed.trace_hash, artifact.trace_hash);
    assert_eq!(replayed.trace, artifact.trace);
}

#[test]
fn r1_timeout_reset_late_commit_and_restore_partial_order_runs_end_to_end() {
    for (index, client_order, restore_cut) in [
        (
            0,
            R1ClientOrder::ClientFirst,
            R1RestoreCut::BeforeLateCommit,
        ),
        (1, R1ClientOrder::ClientFirst, R1RestoreCut::AfterLateCommit),
        (
            2,
            R1ClientOrder::RuntimeFirst,
            R1RestoreCut::BeforeLateCommit,
        ),
        (
            3,
            R1ClientOrder::RuntimeFirst,
            R1RestoreCut::AfterLateCommit,
        ),
    ] {
        let artifact = record_r1(0x5100 + index, client_order, restore_cut)
            .unwrap_or_else(|error| panic!("R1 {client_order:?}/{restore_cut:?}: {error}"));
        let replayed = replay(&artifact.tape)
            .unwrap_or_else(|error| panic!("replay R1 {client_order:?}/{restore_cut:?}: {error}"));
        assert_eq!(replayed.trace_hash, artifact.trace_hash);
        assert_eq!(replayed.trace, artifact.trace);
        assert_eq!(replayed.outcomes, artifact.outcomes);
    }
}

#[test]
fn r4_ownership_loss_rejects_the_ack_and_keeps_an_indeterminate_write() {
    let artifact = record_r4(0x54_0001).expect("run R4 through the shipping Actor");
    let replayed = replay(&artifact.tape).expect("replay R4");
    assert_eq!(replayed.trace_hash, artifact.trace_hash);
    assert_eq!(replayed.trace, artifact.trace);
    assert_eq!(replayed.outcomes, artifact.outcomes);
}

#[test]
fn an_ambiguous_ltx_upload_never_acknowledges_a_row_a_restore_cannot_return() {
    let lost = record_lost_ltx_response(0x5A_0001)
        .expect("run a committed upload with a lost response through the shipping Actor");
    let replayed = replay(&lost.tape).expect("replay the lost response");
    assert_eq!(replayed.trace_hash, lost.trace_hash);
    assert_eq!(replayed.trace, lost.trace);
    assert_eq!(replayed.outcomes, lost.outcomes);

    let dropped = record_dropped_ltx_upload(0x5A_0002)
        .expect("run a dropped upload through the shipping Actor");
    let replayed = replay(&dropped.tape).expect("replay the dropped upload");
    assert_eq!(replayed.trace_hash, dropped.trace_hash);
    assert_eq!(replayed.trace, dropped.trace);
    assert_eq!(replayed.outcomes, dropped.outcomes);

    // The two terminals are indistinguishable to the caller and must not be
    // indistinguishable to the bucket, or the schedule proves nothing.
    for artifact in [&lost, &dropped] {
        assert!(
            artifact
                .trace
                .iter()
                .any(|record| record.contains("runtime_stopped")),
            "the ambiguous upload schedule never reset the runtime"
        );
    }
    let rows = |artifact: &RunArtifact| match &artifact.outcomes[2] {
        DriverOutcome::Success { reads, .. } => reads.last().cloned().unwrap_or_default(),
        outcome => panic!("the ambiguous restore read failed: {outcome:?}"),
    };
    assert_eq!(
        rows(&lost).len(),
        rows(&dropped).len() + 1,
        "a committed upload and a dropped one restored the same rows, so the \
         schedule cannot tell a durable write from a lost one"
    );
}

#[test]
fn r5_legacy_zero_seal_does_not_hide_a_late_upload() {
    let first = record_r5(0x55_0001).expect("run R5 through the shipping Actor");
    let replayed = replay(&first.tape).expect("replay R5");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    assert_eq!(replayed.outcomes, first.outcomes);

    let second = record_r5(0x55_0001).expect("repeat R5");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
    assert_eq!(second.trace, first.trace);
    assert_eq!(second.outcomes, first.outcomes);
}

#[test]
fn destructive_workload_fold_survives_a_real_remote_restore() {
    let first = record_destructive_restore(0x51_de1e7)
        .expect("run a destructive workload through a remote restore");
    let replayed = replay(&first.tape).expect("replay the destructive restore");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    assert_eq!(replayed.outcomes, first.outcomes);

    let second = record_destructive_restore(0x51_de1e7).expect("repeat the destructive restore");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
    assert_eq!(second.trace, first.trace);
    assert_eq!(second.outcomes, first.outcomes);
}

fn assert_repeatable_red(
    label: &str,
    first: Result<RunArtifact, String>,
    second: Result<RunArtifact, String>,
) {
    let first = match first {
        Err(error) => error,
        Ok(_) => panic!("{label} unexpectedly stayed green"),
    };
    let second = match second {
        Err(error) => error,
        Ok(_) => panic!("{label} unexpectedly stayed green on its repeat"),
    };
    assert_eq!(second, first, "{label} did not fail deterministically");
    assert!(!first.is_empty(), "{label} returned an empty failure");
}

fn run_bucket_probe(sabotages: &[EngineSabotage]) -> Result<(), String> {
    let domain = Domain::simulation(
        IncarnationId::new("cas-tooth", 0),
        0x51_ca5,
        WALL_START,
        MONO_START,
    );
    for sabotage in sabotages {
        domain.arm_sabotage(*sabotage);
    }
    let store = Arc::new(SimStore::new(2));
    let ordinary: Arc<dyn object_store::ObjectStore> =
        Arc::new(store.automatic_node("cas-tooth", 0));
    let conditional: Arc<dyn object_store::ObjectStore> =
        Arc::new(store.automatic_node("cas-tooth", 0));
    let bucket = Bucket::with_stores(
        ordinary,
        conditional,
        StorageBackend::S3,
        "cas-tooth".to_string(),
        String::new(),
    );
    let handle = domain.enter(|| {
        domain.spawn_root("tooth/cas-probe", async move {
            bucket.probe_cas().await.map_err(|error| error.to_string())
        })
    });
    let root = handle.id().clone();
    for _ in 0..MAX_STEPS {
        for task in domain.tasks().ready() {
            domain.poll_task(&task).map_err(|error| error.to_string())?;
        }
        if !domain.tasks().contains(&root) {
            return domain
                .enter(|| handle.now_or_never())
                .ok_or_else(|| "CAS probe handle was not ready".to_string())?
                .map_err(|panic| format!("CAS probe panicked: {panic}"))?;
        }
    }
    Err("CAS probe exceeded its step bound".to_string())
}

#[test]
fn engine_teeth_redden_the_single_node_world() {
    assert_repeatable_red(
        "early ticket coverage",
        record_smoke_with_sabotages(0x51_7001, &[EngineSabotage::CoverTicketEarly]),
        record_smoke_with_sabotages(0x51_7001, &[EngineSabotage::CoverTicketEarly]),
    );
    assert_repeatable_red(
        "short gate position",
        record_smoke_with_sabotages(0x51_7002, &[EngineSabotage::MisreportGatePosition]),
        record_smoke_with_sabotages(0x51_7002, &[EngineSabotage::MisreportGatePosition]),
    );
    assert_repeatable_red(
        "hidden dirty cell",
        record_smoke_with_sabotages(0x51_7003, &[EngineSabotage::HideDirtyCell]),
        record_smoke_with_sabotages(0x51_7003, &[EngineSabotage::HideDirtyCell]),
    );
    assert_repeatable_red(
        "suppressed Reset stop",
        record_r1_with_sabotages(
            0x51_7004,
            R1ClientOrder::RuntimeFirst,
            R1RestoreCut::AfterLateCommit,
            &[EngineSabotage::SuppressResetStop],
        ),
        record_r1_with_sabotages(
            0x51_7004,
            R1ClientOrder::RuntimeFirst,
            R1RestoreCut::AfterLateCommit,
            &[EngineSabotage::SuppressResetStop],
        ),
    );
}

#[test]
fn scripted_host_model_teeth_redden_position_and_escape_contracts() {
    assert_repeatable_red(
        "acknowledgement without a gate position",
        record_smoke_with_faults(0x51_7101, &[], &[ModelSabotage::AcknowledgeWithoutPosition]),
        record_smoke_with_faults(0x51_7101, &[], &[ModelSabotage::AcknowledgeWithoutPosition]),
    );
    assert_repeatable_red(
        "escape before the durability gate",
        record_six_channels_with_faults(0x51_7102, &[ModelSabotage::EscapeBeforeGate]),
        record_six_channels_with_faults(0x51_7102, &[ModelSabotage::EscapeBeforeGate]),
    );
}

#[test]
fn fresh_create_overwrite_engine_tooth_reddens_the_shipping_cas_probe() {
    run_bucket_probe(&[]).expect("the ordinary SimStore passes the shipping CAS probe");
    let first = run_bucket_probe(&[EngineSabotage::FreshCreateOverwrites]).unwrap_err();
    let second = run_bucket_probe(&[EngineSabotage::FreshCreateOverwrites]).unwrap_err();
    assert_eq!(second, first);
    assert!(first.contains("conditional"), "unexpected CAS red: {first}");
}

#[test]
fn newest_durable_epoch_is_monotone_and_the_superseded_epoch_tooth_reddens() {
    let first = record_epoch_monotonicity(0x51_e001, &[]).expect("restore the newest epoch");
    let replayed = replay(&first.tape).expect("replay the newest-epoch schedule");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    let second = record_epoch_monotonicity(0x51_e001, &[]).expect("repeat newest epoch");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);

    assert_repeatable_red(
        "superseded restore source",
        record_epoch_monotonicity(0x51_e002, &[EngineSabotage::RestoreSupersededEpoch]),
        record_epoch_monotonicity(0x51_e002, &[EngineSabotage::RestoreSupersededEpoch]),
    );
}

#[test]
fn production_default_compaction_is_equivalent_and_its_input_drop_tooth_reddens() {
    let first = record_compaction_equivalence(0x51_c001, &[])
        .expect("run production-default additive compaction");
    let replayed = replay(&first.tape).expect("replay production-default compaction");
    assert_eq!(replayed.trace_hash, first.trace_hash);
    assert_eq!(replayed.trace, first.trace);
    let second = record_compaction_equivalence(0x51_c001, &[])
        .expect("repeat production-default compaction");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);

    assert_repeatable_red(
        "dropped compaction input",
        record_compaction_equivalence(0x51_c002, &[EngineSabotage::DropCompactionInput]),
        record_compaction_equivalence(0x51_c002, &[EngineSabotage::DropCompactionInput]),
    );
}

#[test]
fn o3_common_mode_harness_tooth_is_detectable() {
    assert_repeatable_red(
        "independent O3 expectation",
        record_common_mode_probe(0x51_c003, &[]),
        record_common_mode_probe(0x51_c003, &[]),
    );
    let quiet = record_common_mode_probe(0x51_c003, &[HarnessSabotage::CommonModeO3Expectation])
        .expect("the deliberately common-mode O3 wiring makes the lineage tooth quiet");
    assert!(["o3_common_mode_sabotage", "o3_restore_differential"]
        .into_iter()
        .all(|event| quiet.trace.iter().any(|record| record.contains(event))));
}

fn convergence_contract(seed: u64, withhold_response: bool) -> Result<(), String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.hold_next_ltx = true;
    world.inject(
        "workload/convergence/held-response",
        CELL,
        vec![CellOp::Write { rows: 1 }],
        &mut tape,
    )?;
    world.drive_until(&mut tape, |world| {
        world.held_ltx.is_some() && !world.gate_waiters.is_empty()
    })?;
    if !withhold_response {
        world.release_held_ltx(&mut tape, false)?;
    }
    world.drive_until(&mut tape, |world| world.outcomes.len() == 1)?;
    world.drive_idle(&mut tape)
}

#[test]
fn harness_teeth_detect_tape_tampering_and_post_fault_nonconvergence() {
    let artifact = record_smoke(0x51_7201).expect("record a tape for tampering");
    let mut tampered = artifact.tape.clone();
    let poll = tampered
        .steps
        .iter_mut()
        .find_map(|step| match step {
            Step::Poll { task } => Some(task),
            _ => None,
        })
        .expect("the smoke tape polls a task");
    poll.root.push_str("/tampered");
    let divergence = replay(&tampered).unwrap_err();
    assert!(
        divergence.contains("inapplicable S1 tape entry"),
        "unexpected tape divergence: {divergence}"
    );

    convergence_contract(0x51_7202, false).expect("a delivered response converges");
    let first = convergence_contract(0x51_7203, true).unwrap_err();
    let second = convergence_contract(0x51_7203, true).unwrap_err();
    assert_eq!(second, first);
    assert!(
        first.contains("stalled"),
        "unexpected convergence red: {first}"
    );
}

#[test]
fn cancellation_boundaries_are_phase_specific_and_replayable() {
    let route = record_mid_route_cancellation(0x51_7301).expect("cancel during routing");
    let response =
        record_mid_gate_cancellation(0x51_7302, false).expect("cancel during a response gate");
    let websocket = record_mid_gate_cancellation(0x51_7303, true)
        .expect("cancel after a WebSocket barrier is queued");
    for (label, artifact) in [
        ("mid-route", &route),
        ("response gate", &response),
        ("WebSocket barrier", &websocket),
    ] {
        let replayed = replay(&artifact.tape)
            .unwrap_or_else(|error| panic!("replay {label} cancellation: {error}"));
        assert_eq!(replayed.trace_hash, artifact.trace_hash, "{label}");
        assert_eq!(replayed.trace, artifact.trace, "{label}");
        assert_eq!(replayed.outcomes, artifact.outcomes, "{label}");
    }

    let route_again = record_mid_route_cancellation(0x51_7301).expect("repeat mid-route cancel");
    let response_again =
        record_mid_gate_cancellation(0x51_7302, false).expect("repeat response-gate cancel");
    let websocket_again =
        record_mid_gate_cancellation(0x51_7303, true).expect("repeat WebSocket cancel");
    assert_eq!(route_again.tape, route.tape);
    assert_eq!(route_again.trace_hash, route.trace_hash);
    assert_eq!(response_again.tape, response.tape);
    assert_eq!(response_again.trace_hash, response.trace_hash);
    assert_eq!(websocket_again.tape, websocket.tape);
    assert_eq!(websocket_again.trace_hash, websocket.trace_hash);
}

#[test]
fn hibernatable_websocket_failure_closes_1011_in_the_real_actor() {
    let first = record_websocket_failure_closure(0x51_7304)
        .expect("run the Actor-owned WebSocket failure closure");
    let second = record_websocket_failure_closure(0x51_7304)
        .expect("repeat the Actor-owned WebSocket failure closure");
    assert_eq!(second.tape, first.tape);
    assert_eq!(second.trace_hash, first.trace_hash);
    assert_eq!(second.trace, first.trace);
}

#[test]
fn s1_shipping_policy_seed_sweep() {
    let Some(count) = std::env::var("CELLD_S1_SEEDS")
        .ok()
        .map(|value| value.parse::<u64>().expect("CELLD_S1_SEEDS is an integer"))
    else {
        eprintln!("SKIP S1 seed sweep: set CELLD_S1_SEEDS=1000");
        return;
    };
    if count < 1_000 && std::env::var("CELLD_S1_ALLOW_SHORT_SWEEP").as_deref() != Ok("1") {
        panic!("the accepted S1 sweep requires at least 1000 seeds, got {count}");
    }
    let workers = std::env::var("CELLD_S1_SWEEP_WORKERS")
        .ok()
        .map(|value| {
            value
                .parse::<usize>()
                .expect("CELLD_S1_SWEEP_WORKERS is an integer")
        })
        .unwrap_or(1);
    assert!((1..=16).contains(&workers));
    std::thread::scope(|scope| {
        for worker in 0..workers {
            scope.spawn(move || {
                for offset in (worker as u64..count).step_by(workers) {
                    run_s1_sweep_seed(offset);
                }
            });
        }
    });
    eprintln!("S1 shipping-policy sweep: R1={count}, R4={count}, R5={count}");
}

fn run_s1_sweep_seed(offset: u64) {
    let (client_order, restore_cut) = match offset % 4 {
        0 => (R1ClientOrder::ClientFirst, R1RestoreCut::BeforeLateCommit),
        1 => (R1ClientOrder::ClientFirst, R1RestoreCut::AfterLateCommit),
        2 => (R1ClientOrder::RuntimeFirst, R1RestoreCut::BeforeLateCommit),
        _ => (R1ClientOrder::RuntimeFirst, R1RestoreCut::AfterLateCommit),
    };
    let r1_seed = 0x51_1000_0000_u64.saturating_add(offset);
    let r4_seed = 0x54_1000_0000_u64.saturating_add(offset);
    let r5_seed = 0x55_1000_0000_u64.saturating_add(offset);
    let r1 = record_r1(r1_seed, client_order, restore_cut)
        .unwrap_or_else(|error| panic!("R1 seed {r1_seed:#x}: {error}"));
    let r1_repeat = record_r1(r1_seed, client_order, restore_cut)
        .unwrap_or_else(|error| panic!("repeat R1 seed {r1_seed:#x}: {error}"));
    assert_same_s1_sweep_run("R1", r1_seed, &r1, &r1_repeat);
    assert!(r1
        .trace
        .iter()
        .any(|record| record.contains("runtime_stopped")));
    let r4 = record_r4(r4_seed).unwrap_or_else(|error| panic!("R4 seed {r4_seed:#x}: {error}"));
    let r4_repeat =
        record_r4(r4_seed).unwrap_or_else(|error| panic!("repeat R4 seed {r4_seed:#x}: {error}"));
    assert_same_s1_sweep_run("R4", r4_seed, &r4, &r4_repeat);
    assert!(r4
        .trace
        .iter()
        .any(|record| record.contains("runtime_stopped")));
    let r5 = record_r5(r5_seed).unwrap_or_else(|error| panic!("R5 seed {r5_seed:#x}: {error}"));
    let r5_repeat =
        record_r5(r5_seed).unwrap_or_else(|error| panic!("repeat R5 seed {r5_seed:#x}: {error}"));
    assert_same_s1_sweep_run("R5", r5_seed, &r5, &r5_repeat);
    assert!(r5
        .trace
        .iter()
        .any(|record| record.contains("runtime_stopped")));
}

fn assert_same_s1_sweep_run(
    family: &str,
    seed: u64,
    first: &RunArtifact,
    second: &RunArtifact,
) {
    assert_eq!(second.tape, first.tape, "{family} seed {seed:#x} tape");
    assert_eq!(
        second.trace_hash, first.trace_hash,
        "{family} seed {seed:#x} trace hash"
    );
    assert_eq!(
        second.trace, first.trace,
        "{family} seed {seed:#x} trace"
    );
    assert_eq!(
        second.outcomes, first.outcomes,
        "{family} seed {seed:#x} outcomes"
    );
}

mod s4 {
    include!(env!("CELLD_CONFORMANCE_WORLD_S4_TESTS"));
}
