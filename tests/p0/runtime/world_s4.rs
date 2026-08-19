// Copyright 2026 Deno Land Inc. Apache-2.0 license.

use super::*;
use std::path::{Path, PathBuf};

const ARTIFACT_SCHEMA_VERSION: u32 = 1;
const NAMED_TAPE_SCHEMA_VERSION: u32 = 1;
const PLANTED_LABEL: &str = "workload/s4-planted-target";
const PLANTED_PREDICATE: &str = "INV-S4-PLANTED-TARGET-COMPLETION";
const NAMED_REGRESSION: &str = "s4-planted-target-completion";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EditClass {
    FaultHealing,
    EarliestFailingPrefix,
    TimerDeletion,
    TimerReordering,
    WorkloadCausalCone,
}

const ALL_EDIT_CLASSES: [EditClass; 5] = [
    EditClass::FaultHealing,
    EditClass::EarliestFailingPrefix,
    EditClass::TimerDeletion,
    EditClass::TimerReordering,
    EditClass::WorkloadCausalCone,
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FailureWitness {
    predicate: String,
    terminal_observation: String,
    trace_prefix_len: usize,
    trace_prefix_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ShrinkStatistics {
    original_steps: usize,
    minimized_steps: usize,
    attempts: BTreeMap<EditClass, u64>,
    accepted: BTreeMap<EditClass, u64>,
    rejected_inapplicable: u64,
    rejected_not_failing: u64,
}

impl ShrinkStatistics {
    fn new(original_steps: usize) -> Self {
        Self {
            original_steps,
            minimized_steps: original_steps,
            attempts: BTreeMap::new(),
            accepted: BTreeMap::new(),
            rejected_inapplicable: 0,
            rejected_not_failing: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CandidateRejection {
    Inapplicable(String),
    NoMatchingFailure,
}

struct TapeShrinker {
    predicate: &'static str,
    statistics: ShrinkStatistics,
}

impl TapeShrinker {
    fn new(tape: &DecisionTape, predicate: &'static str) -> Self {
        Self {
            predicate,
            statistics: ShrinkStatistics::new(tape.steps.len()),
        }
    }

    fn shrink(
        mut self,
        original: &DecisionTape,
    ) -> Result<(DecisionTape, ShrinkStatistics), String> {
        validated_failure(original, self.predicate)
            .map_err(|error| format!("original tape does not preserve the failure: {error:?}"))?;
        let mut tape = original.clone();
        self.heal_faults(&mut tape);
        self.delete_timers(&mut tape);
        self.reorder_timers(&mut tape);
        self.delete_workloads(&mut tape);
        self.delete_timers(&mut tape);
        self.truncate_to_earliest_failure(&mut tape);
        validated_failure(&tape, self.predicate)
            .map_err(|error| format!("minimized tape does not preserve the failure: {error:?}"))?;
        self.statistics.minimized_steps = tape.steps.len();
        Ok((tape, self.statistics))
    }

    fn candidate_preserves_failure(&mut self, class: EditClass, candidate: &DecisionTape) -> bool {
        *self.statistics.attempts.entry(class).or_default() += 1;
        match validated_failure(candidate, self.predicate) {
            Ok(_) => {
                *self.statistics.accepted.entry(class).or_default() += 1;
                true
            }
            Err(CandidateRejection::Inapplicable(_)) => {
                self.statistics.rejected_inapplicable += 1;
                false
            }
            Err(CandidateRejection::NoMatchingFailure) => {
                self.statistics.rejected_not_failing += 1;
                false
            }
        }
    }

    fn heal_faults(&mut self, tape: &mut DecisionTape) {
        let mut index = 0;
        while index < tape.steps.len() {
            let Some(healing) = heal_step(&tape.steps[index]) else {
                index += 1;
                continue;
            };
            let mut candidate = tape.clone();
            match healing {
                Healing::Delete => {
                    candidate.steps.remove(index);
                }
                Healing::Replace(step) => candidate.steps[index] = step,
            }
            if self.candidate_preserves_failure(EditClass::FaultHealing, &candidate) {
                *tape = candidate;
            } else {
                index += 1;
            }
        }
    }

    fn truncate_to_earliest_failure(&mut self, tape: &mut DecisionTape) {
        if tape.steps.len() < 2 {
            return;
        }
        let base = tape.clone();
        let mut low = 1;
        let mut high = base.steps.len();
        let mut best = base.clone();
        while low < high {
            let middle = low + (high - low) / 2;
            let mut candidate = base.clone();
            candidate.steps.truncate(middle);
            if self.candidate_preserves_failure(EditClass::EarliestFailingPrefix, &candidate) {
                best = candidate;
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        if low < best.steps.len() {
            let mut candidate = base;
            candidate.steps.truncate(low);
            if self.candidate_preserves_failure(EditClass::EarliestFailingPrefix, &candidate) {
                best = candidate;
            }
        }
        *tape = best;
    }

    fn delete_timers(&mut self, tape: &mut DecisionTape) {
        let mut index = 0;
        let mut attempted = false;
        while index < tape.steps.len() {
            if !is_timer_step(&tape.steps[index]) {
                index += 1;
                continue;
            }
            attempted = true;
            let mut candidate = tape.clone();
            candidate.steps.remove(index);
            if self.candidate_preserves_failure(EditClass::TimerDeletion, &candidate) {
                *tape = candidate;
            } else {
                index += 1;
            }
        }
        if !attempted {
            // An absent timer is still an edit-class decision. The validator
            // sees the unchanged candidate, so this class cannot bypass it.
            let candidate = tape.clone();
            self.candidate_preserves_failure(EditClass::TimerDeletion, &candidate);
        }
    }

    fn reorder_timers(&mut self, tape: &mut DecisionTape) {
        let timer = tape.steps.iter().position(is_timer_step);
        let Some(index) = timer else {
            let candidate = tape.clone();
            self.candidate_preserves_failure(EditClass::TimerReordering, &candidate);
            return;
        };
        let swap_with = if index > 0 {
            index - 1
        } else if tape.steps.len() > 1 {
            1
        } else {
            self.candidate_preserves_failure(EditClass::TimerReordering, tape);
            return;
        };
        let mut candidate = tape.clone();
        candidate.steps.swap(index, swap_with);
        if self.candidate_preserves_failure(EditClass::TimerReordering, &candidate) {
            *tape = candidate;
        }
    }

    fn delete_workloads(&mut self, tape: &mut DecisionTape) {
        let roots = tape
            .steps
            .iter()
            .filter_map(injected_task)
            .cloned()
            .collect::<Vec<_>>();
        if roots.is_empty() {
            let candidate = tape.clone();
            self.candidate_preserves_failure(EditClass::WorkloadCausalCone, &candidate);
            return;
        }
        for root in roots {
            let candidate = without_causal_cone(tape, &root);
            if candidate.steps.len() == tape.steps.len() {
                continue;
            }
            if self.candidate_preserves_failure(EditClass::WorkloadCausalCone, &candidate) {
                *tape = candidate;
            }
        }
    }
}

enum Healing {
    Delete,
    Replace(Step),
}

fn heal_step(step: &Step) -> Option<Healing> {
    let Step::Store { operation, stage } = step else {
        return None;
    };
    let stage = match stage {
        StoreStage::Silence => return Some(Healing::Delete),
        StoreStage::RejectedEarly => StoreStage::BodyAccepted,
        StoreStage::RejectedAtCommit | StoreStage::Dropped => StoreStage::Committed,
        StoreStage::ResponseLost => StoreStage::ResponseDelivered,
        StoreStage::BodyError | StoreStage::BodyTruncated { .. } => StoreStage::BodyDelivered,
        StoreStage::ListError => StoreStage::ListPageDelivered,
        _ => return None,
    };
    Some(Healing::Replace(Step::Store {
        operation: operation.clone(),
        stage,
    }))
}

fn is_timer_step(step: &Step) -> bool {
    matches!(
        step,
        Step::FireDomainTimer { .. }
            | Step::Actor {
                ready: ActorReady::Timer { .. }
            }
    )
}

fn injected_task(step: &Step) -> Option<&TaskId> {
    match step {
        Step::Inject { task, .. }
        | Step::InjectPut { task, .. }
        | Step::InjectSampleLoad { task }
        | Step::InjectEvict { task, .. } => Some(task),
        _ => None,
    }
}

fn task_descends_from(task: &TaskId, root: &TaskId) -> bool {
    task.incarnation == root.incarnation
        && task.root == root.root
        && task.path.starts_with(&root.path)
}

fn step_references_causal_task(step: &Step, root: &TaskId) -> bool {
    match step {
        Step::Inject { task, .. }
        | Step::InjectPut { task, .. }
        | Step::InjectSampleLoad { task }
        | Step::InjectEvict { task, .. }
        | Step::Poll { task }
        | Step::CancelClient { task } => task_descends_from(task, root),
        Step::Actor {
            ready: ActorReady::Mailbox { sender, .. },
        } => task_descends_from(sender, root),
        Step::Actor {
            ready: ActorReady::Completed { task },
        } => task_descends_from(task, root),
        Step::Store { operation, .. } => task_descends_from(&operation.submitting_task, root),
        Step::FireDomainTimer { timer } => task_descends_from(&timer.task, root),
        _ => false,
    }
}

fn without_causal_cone(tape: &DecisionTape, root: &TaskId) -> DecisionTape {
    let Some(start) = tape
        .steps
        .iter()
        .position(|step| injected_task(step) == Some(root))
    else {
        return tape.clone();
    };

    // Recorded S4 workloads end at an explicit quiescence boundary. No other
    // workload can interleave inside this interval, so the interval is the
    // complete causal cone, including actor effects whose own task ancestry
    // starts at the Actor rather than at the client driver.
    if let Some(relative_end) = tape.steps[start..]
        .iter()
        .position(|step| matches!(step, Step::Quiesce))
    {
        let end = start + relative_end;
        let nested_injection = tape.steps[start + 1..=end]
            .iter()
            .any(|step| injected_task(step).is_some());
        if !nested_injection {
            let mut candidate = tape.clone();
            candidate.steps.drain(start..=end);
            return candidate;
        }
    }

    let mut candidate = tape.clone();
    candidate
        .steps
        .retain(|step| !step_references_causal_task(step, root));
    candidate
}

fn replay_stably(tape: &DecisionTape) -> Result<RunArtifact, String> {
    let first = replay(tape)?;
    let second = replay(tape)?;
    if first.trace_hash != second.trace_hash
        || first.trace != second.trace
        || first.outcomes != second.outcomes
    {
        return Err(format!(
            "infrastructure P0: identical tape produced trace hashes {} and {}",
            first.trace_hash, second.trace_hash
        ));
    }
    Ok(first)
}

fn planted_failure_from(tape: &DecisionTape, trace: &[String]) -> Option<FailureWitness> {
    let target = tape.steps.iter().find_map(|step| match step {
        Step::Inject { label, task, .. } if label == PLANTED_LABEL => Some(task),
        _ => None,
    })?;
    let target_value = serde_json::to_value(target).ok()?;
    let index = trace.iter().position(|record| {
        let Ok(record) = serde_json::from_str::<TraceRecord>(record) else {
            return false;
        };
        record.observation == "task_poll"
            && record.payload.get("task") == Some(&target_value)
            && record
                .payload
                .get("status")
                .and_then(serde_json::Value::as_str)
                == Some("complete")
    })?;
    let trace_prefix_len = index + 1;
    Some(FailureWitness {
        predicate: PLANTED_PREDICATE.to_string(),
        terminal_observation: trace[index].clone(),
        trace_prefix_len,
        trace_prefix_hash: trace_hash(&trace[..trace_prefix_len]),
    })
}

fn planted_failure(artifact: &RunArtifact) -> Option<FailureWitness> {
    planted_failure_from(&artifact.tape, &artifact.trace)
}

fn observed_failure(
    tape: &DecisionTape,
    trace: &[String],
    predicate: &str,
) -> Result<FailureWitness, String> {
    if predicate != PLANTED_PREDICATE {
        return Err(format!("unsupported failure predicate {predicate}"));
    }
    planted_failure_from(tape, trace)
        .ok_or_else(|| format!("failure predicate {predicate} is not present"))
}

fn validated_failure(
    tape: &DecisionTape,
    predicate: &str,
) -> Result<(RunArtifact, FailureWitness), CandidateRejection> {
    let first = replay(tape).map_err(CandidateRejection::Inapplicable)?;
    let second = replay(tape).map_err(CandidateRejection::Inapplicable)?;
    if first.trace_hash != second.trace_hash
        || first.trace != second.trace
        || first.outcomes != second.outcomes
    {
        return Err(CandidateRejection::Inapplicable(format!(
            "infrastructure P0: candidate replay changed trace hash {} -> {}",
            first.trace_hash, second.trace_hash
        )));
    }
    let Some(first_witness) = planted_failure(&first) else {
        return Err(CandidateRejection::NoMatchingFailure);
    };
    let Some(second_witness) = planted_failure(&second) else {
        return Err(CandidateRejection::NoMatchingFailure);
    };
    if first_witness != second_witness {
        return Err(CandidateRejection::Inapplicable(
            "infrastructure P0: the failing trace prefix changed on replay".to_string(),
        ));
    }
    if first_witness.predicate != predicate {
        return Err(CandidateRejection::NoMatchingFailure);
    }
    Ok((first, first_witness))
}

fn trace_hash(trace: &[String]) -> String {
    let mut bytes = Vec::new();
    for record in trace {
        bytes.extend_from_slice(record.as_bytes());
        bytes.push(b'\n');
    }
    digest_hex(&bytes)
}

fn digest_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn record_planted_case(seed: u64) -> Result<RunArtifact, String> {
    let mut world = World::new(seed)?;
    let mut tape = DecisionTape {
        header: tape_header(seed)?,
        steps: Vec::new(),
    };
    world.start(&mut tape)?;
    world.drive_idle(&mut tape)?;
    world.record_step(&mut tape, Step::Quiesce)?;

    record_serial_admin_put(&mut world, &mut tape)?;
    record_serial_workload(&mut world, &mut tape, PLANTED_LABEL, false)?;
    world.advance(&mut tape, 30_000)?;
    world.drive_idle(&mut tape)?;
    world.record_step(&mut tape, Step::Quiesce)?;

    Ok(RunArtifact {
        tape,
        trace_hash: world.oracle.hash(),
        trace: world.oracle.records,
        outcomes: world.outcomes,
    })
}

fn record_serial_admin_put(world: &mut World, tape: &mut DecisionTape) -> Result<(), String> {
    let key = "s4/noise.bin";
    let task = world.inject_put(
        "workload/s4-noise-admin",
        key,
        b"irrelevant-to-the-planted-finding".to_vec(),
        tape,
    )?;
    world.record_step(tape, Step::Poll { task: task.clone() })?;
    let operation = world
        .store
        .pending()
        .into_iter()
        .find(|operation| {
            operation.id.submitting_task == task && operation.key.as_deref() == Some(key)
        })
        .ok_or_else(|| "S4 noise PUT did not register a store operation".to_string())?
        .id;
    world.record_step(
        tape,
        Step::Store {
            operation: operation.clone(),
            stage: StoreStage::Silence,
        },
    )?;
    for stage in [
        StoreStage::BodyAccepted,
        StoreStage::Committed,
        StoreStage::ResponseDelivered,
    ] {
        world.record_step(
            tape,
            Step::Store {
                operation: operation.clone(),
                stage,
            },
        )?;
    }
    world.record_step(tape, Step::Poll { task })?;
    world.drive_idle(tape)?;
    world.record_step(tape, Step::Quiesce)
}

fn record_serial_workload(
    world: &mut World,
    tape: &mut DecisionTape,
    label: &str,
    inject_store_silence: bool,
) -> Result<(), String> {
    let expected_outcomes = world.outcomes.len() + 1;
    world.inject(
        label,
        CELL,
        vec![CellOp::Write { rows: 1 }, CellOp::Read],
        tape,
    )?;
    if inject_store_silence {
        let mut injected = false;
        for _ in 0..MAX_STEPS {
            if let Some(operation) = world.store.pending().first().map(|entry| entry.id.clone()) {
                world.record_step(
                    tape,
                    Step::Store {
                        operation,
                        stage: StoreStage::Silence,
                    },
                )?;
                injected = true;
                break;
            }
            let step = world.next_step().ok_or_else(|| {
                "S4 planted workload stalled before a store operation registered".to_string()
            })?;
            world.record_step(tape, step)?;
        }
        if !injected {
            return Err("S4 planted workload never exposed a store operation".to_string());
        }
    }
    world.drive_until(tape, |world| world.outcomes.len() >= expected_outcomes)?;
    world.drive_idle(tape)?;
    world.record_step(tape, Step::Quiesce)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PayloadHash {
    step: usize,
    label: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct RegenerationKey {
    engine_sha: String,
    seed: u64,
    config: TapeConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FailureArtifact {
    schema_version: u32,
    original_header: TapeHeader,
    regeneration_key: RegenerationKey,
    failure: FailureWitness,
    original_trace_hash: String,
    original_trace: Vec<String>,
    minimized_trace_hash: String,
    minimized_trace: Vec<String>,
    shrunk_tape: DecisionTape,
    payload_hashes: Vec<PayloadHash>,
    shrink: ShrinkStatistics,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct OfflineIssuePayload {
    title: String,
    body: String,
    labels: Vec<String>,
}

fn build_failure_artifact(
    original: &RunArtifact,
    minimized: &DecisionTape,
    statistics: ShrinkStatistics,
) -> Result<FailureArtifact, String> {
    let (replayed, failure) = validated_failure(minimized, PLANTED_PREDICATE)
        .map_err(|error| format!("validate minimized tape: {error:?}"))?;
    Ok(FailureArtifact {
        schema_version: ARTIFACT_SCHEMA_VERSION,
        original_header: original.tape.header.clone(),
        regeneration_key: RegenerationKey {
            engine_sha: original.tape.header.engine_sha.clone(),
            seed: original.tape.header.seed,
            config: original.tape.header.config.clone(),
        },
        failure,
        original_trace_hash: original.trace_hash.clone(),
        original_trace: original.trace.clone(),
        minimized_trace_hash: replayed.trace_hash,
        minimized_trace: replayed.trace,
        shrunk_tape: minimized.clone(),
        payload_hashes: payload_hashes(&original.tape),
        shrink: statistics,
    })
}

fn payload_hashes(tape: &DecisionTape) -> Vec<PayloadHash> {
    tape.steps
        .iter()
        .enumerate()
        .filter_map(|(step, entry)| match entry {
            Step::Inject { label, script, .. } => Some(PayloadHash {
                step,
                label: label.clone(),
                sha256: digest_hex(&serde_json::to_vec(script).expect("serialize script")),
            }),
            Step::InjectPut { label, body, .. } => Some(PayloadHash {
                step,
                label: label.clone(),
                sha256: digest_hex(body),
            }),
            _ => None,
        })
        .collect()
}

fn human_tape(tape: &DecisionTape) -> String {
    let mut output = format!(
        "tape v{} engine={} seed={} steps={}\n",
        tape.header.version,
        tape.header.engine_sha,
        tape.header.seed,
        tape.steps.len()
    );
    let mut internal = Vec::new();
    for (index, step) in tape.steps.iter().enumerate() {
        if human_visible(step) {
            flush_internal_span(&mut output, &mut internal);
            output.push_str(&format!("{index:04} {}\n", human_step(step)));
        } else {
            internal.push((index, step));
        }
    }
    flush_internal_span(&mut output, &mut internal);
    output
}

fn human_visible(step: &Step) -> bool {
    match step {
        Step::ActorStart { .. }
        | Step::Inject { .. }
        | Step::InjectPut { .. }
        | Step::InjectSampleLoad { .. }
        | Step::InjectEvict { .. }
        | Step::CancelClient { .. }
        | Step::AdvanceTime { .. }
        | Step::FireDomainTimer { .. }
        | Step::Actor {
            ready: ActorReady::Timer { .. },
        }
        | Step::OracleCheck { .. }
        | Step::Quiesce => true,
        Step::Poll { task } => task.root.starts_with("workload/"),
        Step::Actor {
            ready: ActorReady::Mailbox { sender, .. },
        } => sender.root.starts_with("workload/"),
        Step::Actor {
            ready: ActorReady::Completed { .. },
        }
        | Step::Store { .. } => false,
    }
}

fn flush_internal_span(output: &mut String, internal: &mut Vec<(usize, &Step)>) {
    if internal.is_empty() {
        return;
    }
    let first = internal.first().unwrap().0;
    let last = internal.last().unwrap().0;
    let polls = internal
        .iter()
        .filter(|(_, step)| matches!(step, Step::Poll { .. }))
        .count();
    let stores = internal
        .iter()
        .filter(|(_, step)| matches!(step, Step::Store { .. }))
        .count();
    let actors = internal
        .iter()
        .filter(|(_, step)| matches!(step, Step::Actor { .. }))
        .count();
    let bytes = serde_json::to_vec(&internal.iter().map(|(_, step)| *step).collect::<Vec<_>>())
        .expect("serialize the internal tape span");
    output.push_str(&format!(
        "{first:04}-{last:04} engine-span steps={} polls={polls} stores={stores} actor={actors} sha256={}\n",
        internal.len(),
        digest_hex(&bytes)
    ));
    internal.clear();
}

fn human_step(step: &Step) -> String {
    match step {
        Step::ActorStart { incarnation } => {
            format!("actor-start {}/i{}", incarnation.node, incarnation.ordinal)
        }
        Step::Inject {
            label, cell, task, ..
        } => format!("inject {label} cell={cell} task={task}"),
        Step::InjectPut {
            label,
            key,
            body,
            task,
        } => format!(
            "inject-put {label} key={key} bytes={} task={task}",
            body.len()
        ),
        Step::InjectSampleLoad { task } => format!("inject-sample-load task={task}"),
        Step::InjectEvict { cell, task } => format!("inject-evict cell={cell} task={task}"),
        Step::Poll { task } => format!("poll {task}"),
        Step::CancelClient { task } => format!("cancel-client {task}"),
        Step::Actor { ready } => format!("actor-ready {ready:?}"),
        Step::Store { operation, stage } => format!(
            "store {:?} task={} op={} stage={stage:?}",
            operation.site, operation.submitting_task, operation.ordinal
        ),
        Step::FireDomainTimer { timer } => format!(
            "domain-timer task={} site={:?} arm={}",
            timer.task, timer.site, timer.ordinal
        ),
        Step::AdvanceTime { wall_ms, mono_ms } => {
            format!("advance-time wall={wall_ms} mono={mono_ms}")
        }
        Step::OracleCheck { version, .. } => format!("oracle-check version={version:?}"),
        Step::Quiesce => "quiesce".to_string(),
    }
}

fn offline_issue_payload(artifact: &FailureArtifact, replay_file: &Path) -> OfflineIssuePayload {
    let replay_path = issue_replay_path(replay_file);
    let replay = format!(
        "CELLD_DST_TAPE={replay_path} deno run -A tests/run.ts rust-filter \\\nconformance_world_s1_tests::s4::replay_named_or_failure_tape --exact --nocapture"
    );
    OfflineIssuePayload {
        title: format!("DST finding: {}", artifact.failure.predicate),
        body: format!(
            "The deterministic World found `{}` at engine `{}`.\n\n\
             The original tape had {} steps. The minimized tape has {} steps.\n\n\
             Original trace: `{}`\n\
             Minimized trace: `{}`\n\n\
             Replay without the schedule RNG:\n\n```sh\n{replay}\n```\n",
            artifact.failure.predicate,
            artifact.original_header.engine_sha,
            artifact.shrink.original_steps,
            artifact.shrink.minimized_steps,
            artifact.original_trace_hash,
            artifact.minimized_trace_hash,
        ),
        labels: vec!["dst-finding".to_string(), "needs-triage".to_string()],
    }
}

fn write_artifact_bundle(directory: &Path, artifact: &FailureArtifact) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let portable = portable_failure_artifact(artifact)?;
    let replay = serde_json::to_vec_pretty(&portable.shrunk_tape)
        .map_err(|error| format!("serialize replay tape: {error}"))?;
    std::fs::write(directory.join("replay.json"), replay).map_err(|error| error.to_string())?;
    std::fs::write(
        directory.join("trace.jsonl"),
        portable.original_trace.join("\n") + "\n",
    )
    .map_err(|error| error.to_string())?;
    let failure_file = directory.join("failure.json");
    std::fs::write(
        &failure_file,
        serde_json::to_vec_pretty(&portable).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        directory.join("tape.txt"),
        human_tape(&portable.shrunk_tape),
    )
    .map_err(|error| error.to_string())?;
    let issue = offline_issue_payload(&portable, &failure_file);
    std::fs::write(
        directory.join("issue.json"),
        serde_json::to_vec_pretty(&issue).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn portable_failure_artifact(artifact: &FailureArtifact) -> Result<FailureArtifact, String> {
    let mut portable = artifact.clone();
    rewrite_step_paths(&mut portable.shrunk_tape.steps, PathDirection::Portable);
    portable.original_trace = portable_trace(&portable.original_trace);
    portable.original_trace_hash = trace_hash(&portable.original_trace);
    portable.minimized_trace = portable_trace(&portable.minimized_trace);
    portable.minimized_trace_hash = trace_hash(&portable.minimized_trace);
    let prefix_len = portable.failure.trace_prefix_len;
    if prefix_len == 0 || prefix_len > portable.minimized_trace.len() {
        return Err(format!(
            "failure trace prefix {prefix_len} is outside {} observations",
            portable.minimized_trace.len()
        ));
    }
    portable.failure.terminal_observation = portable.minimized_trace[prefix_len - 1].clone();
    portable.failure.trace_prefix_hash = trace_hash(&portable.minimized_trace[..prefix_len]);
    Ok(portable)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct NamedRegressionTape {
    schema_version: u32,
    name: String,
    design_sha: String,
    config: TapeConfig,
    seed: u64,
    expected_predicate: String,
    expected_trace_hash: String,
    steps: Vec<Step>,
}

impl NamedRegressionTape {
    fn from_artifact(artifact: &FailureArtifact) -> Self {
        let mut steps = artifact.shrunk_tape.steps.clone();
        rewrite_step_paths(&mut steps, PathDirection::Portable);
        Self {
            schema_version: NAMED_TAPE_SCHEMA_VERSION,
            name: NAMED_REGRESSION.to_string(),
            design_sha: DESIGN_SHA.to_string(),
            config: artifact.shrunk_tape.header.config.clone(),
            seed: artifact.shrunk_tape.header.seed,
            expected_predicate: artifact.failure.predicate.clone(),
            expected_trace_hash: portable_trace_hash(&artifact.minimized_trace),
            steps,
        }
    }

    fn into_current_tape(mut self) -> Result<DecisionTape, String> {
        if self.schema_version != NAMED_TAPE_SCHEMA_VERSION {
            return Err(format!(
                "unsupported named tape schema {}",
                self.schema_version
            ));
        }
        if self.design_sha != DESIGN_SHA {
            return Err(format!(
                "named tape design SHA {} does not match {DESIGN_SHA}",
                self.design_sha
            ));
        }
        if self.config != TapeConfig::s1() {
            return Err(format!(
                "named tape config {:?} is unsupported",
                self.config
            ));
        }
        rewrite_step_paths(&mut self.steps, PathDirection::Checkout);
        Ok(DecisionTape {
            header: tape_header(self.seed)?,
            steps: self.steps,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ReplayExpectation {
    Named(NamedRegressionTape),
    Failure {
        failure: FailureWitness,
        expected_trace_hash: String,
    },
}

#[derive(Clone, Copy)]
enum PathDirection {
    Portable,
    Checkout,
}

fn private_tests_root() -> PathBuf {
    Path::new(env!("CELLD_CONFORMANCE_WORLD_S4_TESTS"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("S4 source is under tests/p0/runtime")
        .to_path_buf()
}

fn repository_root() -> PathBuf {
    private_tests_root()
        .parent()
        .expect("the private tests directory is under the repository root")
        .to_path_buf()
}

fn resolve_repository_path(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        repository_root().join(path)
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn issue_replay_path(path: &Path) -> String {
    let root = repository_root();
    let displayed = path.strip_prefix(&root).unwrap_or(path).to_string_lossy();
    shell_quote(&displayed)
}

fn rewrite_file(file: &mut String, direction: PathDirection) {
    const PLACEHOLDER: &str = "$CELLD_PRIVATE_TESTS";
    let root = private_tests_root().to_string_lossy().into_owned();
    match direction {
        PathDirection::Portable => {
            if let Some(suffix) = file.strip_prefix(&root) {
                *file = format!("{PLACEHOLDER}{suffix}");
            }
        }
        PathDirection::Checkout => {
            if let Some(suffix) = file.strip_prefix(PLACEHOLDER) {
                *file = format!("{root}{suffix}");
            }
        }
    }
}

fn rewrite_task(task: &mut TaskId, direction: PathDirection) {
    for coordinate in &mut task.path {
        rewrite_file(&mut coordinate.site.file, direction);
    }
}

fn rewrite_step_paths(steps: &mut [Step], direction: PathDirection) {
    for step in steps {
        match step {
            Step::Inject { task, .. }
            | Step::InjectPut { task, .. }
            | Step::InjectSampleLoad { task }
            | Step::InjectEvict { task, .. }
            | Step::Poll { task }
            | Step::CancelClient { task } => rewrite_task(task, direction),
            Step::Actor {
                ready: ActorReady::Mailbox { sender, .. },
            } => rewrite_task(sender, direction),
            Step::Actor {
                ready: ActorReady::Completed { task },
            } => rewrite_task(task, direction),
            Step::Store { operation, .. } => {
                rewrite_task(&mut operation.submitting_task, direction);
                rewrite_file(&mut operation.site.file, direction);
            }
            Step::FireDomainTimer { timer } => {
                rewrite_task(&mut timer.task, direction);
                rewrite_file(&mut timer.site.file, direction);
            }
            Step::ActorStart { .. }
            | Step::Actor {
                ready: ActorReady::Timer { .. },
            }
            | Step::AdvanceTime { .. }
            | Step::OracleCheck { .. }
            | Step::Quiesce => {}
        }
    }
}

fn portable_trace(trace: &[String]) -> Vec<String> {
    let root = private_tests_root().to_string_lossy().into_owned();
    trace
        .iter()
        .map(|record| record.replace(&root, "$CELLD_PRIVATE_TESTS"))
        .collect()
}

fn portable_trace_hash(trace: &[String]) -> String {
    trace_hash(&portable_trace(trace))
}

fn regression_path() -> PathBuf {
    Path::new(env!("CELLD_CONFORMANCE_WORLD_S4_TESTS"))
        .parent()
        .expect("S4 source has a parent")
        .join("regressions")
        .join(format!("{NAMED_REGRESSION}.json"))
}

fn validate_failure_trace(trace: &[String], failure: &FailureWitness) -> Result<(), String> {
    let prefix_len = failure.trace_prefix_len;
    if prefix_len == 0 || prefix_len > trace.len() {
        return Err(format!(
            "failure trace prefix {prefix_len} is outside {} observations",
            trace.len()
        ));
    }
    if trace[prefix_len - 1] != failure.terminal_observation {
        return Err("failure terminal observation changed".to_string());
    }
    if trace_hash(&trace[..prefix_len]) != failure.trace_prefix_hash {
        return Err("failure trace prefix hash changed".to_string());
    }
    Ok(())
}

fn validate_failure_artifact(artifact: &FailureArtifact) -> Result<(), String> {
    if artifact.schema_version != ARTIFACT_SCHEMA_VERSION {
        return Err(format!(
            "unsupported failure artifact schema {}",
            artifact.schema_version
        ));
    }
    if artifact.original_header.engine_sha != artifact.regeneration_key.engine_sha
        || artifact.shrunk_tape.header.engine_sha != artifact.regeneration_key.engine_sha
        || artifact.shrunk_tape.header.seed != artifact.regeneration_key.seed
        || artifact.shrunk_tape.header.config != artifact.regeneration_key.config
    {
        return Err("failure artifact regeneration key does not match its tape".to_string());
    }
    if artifact.shrink.minimized_steps != artifact.shrunk_tape.steps.len() {
        return Err("failure artifact shrink count does not match its tape".to_string());
    }
    if trace_hash(&artifact.original_trace) != artifact.original_trace_hash
        || trace_hash(&artifact.minimized_trace) != artifact.minimized_trace_hash
    {
        return Err("failure artifact trace hash does not match its trace".to_string());
    }
    validate_failure_trace(&artifact.minimized_trace, &artifact.failure)?;
    let observed = observed_failure(
        &artifact.shrunk_tape,
        &artifact.minimized_trace,
        &artifact.failure.predicate,
    )?;
    if observed != artifact.failure {
        return Err("failure artifact witness does not match its predicate".to_string());
    }
    Ok(())
}

fn verify_replay_expectation(
    replayed: &RunArtifact,
    expectation: &ReplayExpectation,
) -> Result<(), String> {
    match expectation {
        ReplayExpectation::Named(named) => {
            if named.name != NAMED_REGRESSION || named.expected_predicate != PLANTED_PREDICATE {
                return Err("named regression identity changed".to_string());
            }
            if portable_trace_hash(&replayed.trace) != named.expected_trace_hash {
                return Err("named regression trace hash changed".to_string());
            }
            let witness = planted_failure(replayed)
                .ok_or_else(|| "the named failure is no longer present".to_string())?;
            if witness.predicate != named.expected_predicate {
                return Err("named regression failure predicate changed".to_string());
            }
            Ok(())
        }
        ReplayExpectation::Failure {
            failure,
            expected_trace_hash,
        } => {
            let trace = portable_trace(&replayed.trace);
            if trace_hash(&trace) != *expected_trace_hash {
                return Err("failure artifact trace hash changed".to_string());
            }
            validate_failure_trace(&trace, failure)?;
            let mut tape = replayed.tape.clone();
            rewrite_step_paths(&mut tape.steps, PathDirection::Portable);
            let observed = observed_failure(&tape, &trace, &failure.predicate)?;
            if observed != *failure {
                return Err("replayed failure witness changed".to_string());
            }
            Ok(())
        }
    }
}

fn read_tape_input(path: &Path) -> Result<(DecisionTape, ReplayExpectation), String> {
    let bytes = std::fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let named_error = match serde_json::from_slice::<NamedRegressionTape>(&bytes) {
        Ok(named) => {
            let tape = named.clone().into_current_tape()?;
            return Ok((tape, ReplayExpectation::Named(named)));
        }
        Err(error) => error,
    };
    let artifact_error = match serde_json::from_slice::<FailureArtifact>(&bytes) {
        Ok(mut artifact) => {
            validate_failure_artifact(&artifact)?;
            rewrite_step_paths(&mut artifact.shrunk_tape.steps, PathDirection::Checkout);
            return Ok((
                artifact.shrunk_tape,
                ReplayExpectation::Failure {
                    failure: artifact.failure,
                    expected_trace_hash: artifact.minimized_trace_hash,
                },
            ));
        }
        Err(error) => error,
    };
    if serde_json::from_slice::<DecisionTape>(&bytes).is_ok() {
        return Err(format!(
            "{} is a raw decision tape without a failure witness; replay failure.json instead",
            path.display()
        ));
    }
    Err(format!(
        "decode {} as a named tape ({named_error}) or failure artifact ({artifact_error})",
        path.display()
    ))
}

fn changed_task(task: &TaskId, suffix: &str) -> TaskId {
    let mut changed = task.clone();
    changed.root.push_str(suffix);
    changed
}

#[test]
fn applicability_validator_rejects_every_durable_identity_and_causal_gap() {
    let artifact = record_planted_case(0x54_0001).expect("record the validator tape");
    replay_stably(&artifact.tape).expect("the unedited tape is applicable and deterministic");

    let mut incarnation = artifact.tape.clone();
    let Step::ActorStart { incarnation: id } = &mut incarnation.steps[0] else {
        panic!("the tape starts the Actor")
    };
    id.ordinal += 1;
    let error = replay(&incarnation).expect_err("a foreign incarnation must diverge");
    assert!(error.contains("incarnation diverged"), "{error}");

    let mut missing_task = artifact.tape.clone();
    let task = missing_task
        .steps
        .iter_mut()
        .find_map(|step| match step {
            Step::Poll { task } => Some(task),
            _ => None,
        })
        .expect("the tape polls a task");
    *task = changed_task(task, "/missing");
    let error = replay(&missing_task).expect_err("a missing task must diverge");
    assert!(error.contains("inapplicable S1 tape entry"), "{error}");

    let mut not_ready = artifact.tape.clone();
    let poll = not_ready
        .steps
        .iter()
        .position(|step| matches!(step, Step::Poll { .. }))
        .expect("the tape polls a task");
    not_ready
        .steps
        .insert(poll + 1, not_ready.steps[poll].clone());
    let error = replay(&not_ready).expect_err("a second immediate poll must not be ready");
    assert!(error.contains("inapplicable S1 tape entry"), "{error}");

    let mut ready_item = artifact.tape.clone();
    let ordinal = ready_item
        .steps
        .iter_mut()
        .find_map(|step| match step {
            Step::Actor {
                ready: ActorReady::Mailbox { ordinal, .. },
            } => Some(ordinal),
            _ => None,
        })
        .expect("the tape delivers a mailbox item");
    *ordinal += 10_000;
    let error = replay(&ready_item).expect_err("a missing ready item must diverge");
    assert!(error.contains("mailbox item"), "{error}");

    let mut store = artifact.tape.clone();
    let operation = store
        .steps
        .iter_mut()
        .find_map(|step| match step {
            Step::Store { operation, .. } => Some(operation),
            _ => None,
        })
        .expect("the tape advances a store operation");
    operation.ordinal += 10_000;
    let error = replay(&store).expect_err("a missing store operation must diverge");
    assert!(error.contains("legal stages"), "{error}");

    let mut timer = artifact.tape.clone();
    let timer_identity = timer.steps.iter_mut().find_map(|step| match step {
        Step::FireDomainTimer { timer } => Some(&mut timer.ordinal),
        Step::Actor {
            ready: ActorReady::Timer { ordinal, .. },
        } => Some(ordinal),
        _ => None,
    });
    let timer_identity = timer_identity.expect("the tape fires a timer arm");
    *timer_identity += 10_000;
    let error = replay(&timer).expect_err("a missing timer arm must diverge");
    assert!(
        error.contains("timer") || error.contains("Timer"),
        "{error}"
    );

    let mut dependency = artifact.tape.clone();
    let target = dependency
        .steps
        .iter()
        .position(|step| matches!(step, Step::Inject { label, .. } if label == PLANTED_LABEL))
        .expect("the tape injects the planted workload");
    dependency.steps.remove(target);
    let error = replay(&dependency).expect_err("an orphaned causal cone must diverge");
    assert!(error.contains("inapplicable S1 tape entry"), "{error}");
}

#[test]
fn planted_bug_shrinks_renders_offline_issue_and_becomes_a_named_tape() {
    let original = record_planted_case(0x54_0002).expect("record the planted S4 finding");
    let (minimized, statistics) = TapeShrinker::new(&original.tape, PLANTED_PREDICATE)
        .shrink(&original.tape)
        .expect("shrink the planted S4 finding");
    assert!(
        minimized.steps.len() < original.tape.steps.len(),
        "the planted finding did not shrink"
    );
    for class in ALL_EDIT_CLASSES {
        assert!(
            statistics.attempts.get(&class).copied().unwrap_or(0) > 0,
            "{class:?} bypassed the applicability validator"
        );
    }

    let artifact = build_failure_artifact(&original, &minimized, statistics.clone())
        .expect("build the failure artifact");
    assert_eq!(artifact.schema_version, ARTIFACT_SCHEMA_VERSION);
    assert_eq!(artifact.failure.predicate, PLANTED_PREDICATE);
    assert!(!artifact.original_trace.is_empty());
    assert!(!artifact.minimized_trace.is_empty());
    assert!(!artifact.payload_hashes.is_empty());
    assert_eq!(artifact.regeneration_key.seed, original.tape.header.seed);
    assert!(
        human_tape(&artifact.shrunk_tape).lines().count() <= 20,
        "the review tape is not concise"
    );

    let temporary_directory;
    let artifact_directory = if let Some(path) = std::env::var_os("CELLD_DST_ARTIFACT_DIR") {
        resolve_repository_path(PathBuf::from(path))
    } else {
        temporary_directory = tempfile::tempdir().expect("create the artifact directory");
        temporary_directory.path().to_path_buf()
    };
    write_artifact_bundle(&artifact_directory, &artifact).expect("write the failure artifacts");
    let checkout_root = private_tests_root().to_string_lossy().into_owned();
    for name in [
        "replay.json",
        "trace.jsonl",
        "failure.json",
        "tape.txt",
        "issue.json",
    ] {
        assert!(artifact_directory.join(name).is_file(), "missing {name}");
        let bytes = std::fs::read(artifact_directory.join(name)).expect("read artifact file");
        assert!(
            !String::from_utf8_lossy(&bytes).contains(checkout_root.as_str()),
            "{name} retained the generating checkout path"
        );
    }
    let error = read_tape_input(&artifact_directory.join("replay.json"))
        .expect_err("a raw tape must not pass without its failure witness");
    assert!(error.contains("without a failure witness"), "{error}");
    let mut replay_tape: DecisionTape = serde_json::from_slice(
        &std::fs::read(artifact_directory.join("replay.json")).expect("read machine tape"),
    )
    .expect("decode machine tape");
    rewrite_step_paths(&mut replay_tape.steps, PathDirection::Checkout);
    let replayed = replay_stably(&replay_tape).expect("replay the emitted machine tape");
    assert_eq!(
        portable_trace_hash(&replayed.trace),
        portable_trace_hash(&artifact.minimized_trace)
    );
    let (failure_tape, expectation) = read_tape_input(&artifact_directory.join("failure.json"))
        .expect("read witnessed failure input");
    assert!(matches!(&expectation, ReplayExpectation::Failure { .. }));
    let replayed = replay_stably(&failure_tape).expect("replay the witnessed failure twice");
    verify_replay_expectation(&replayed, &expectation)
        .expect("the emitted failure witness must remain present");
    let mut tampered = portable_failure_artifact(&artifact).expect("make a portable artifact");
    tampered.failure.terminal_observation.push_str("/missing");
    assert!(validate_failure_artifact(&tampered).is_err());
    let mut tampered = portable_failure_artifact(&artifact).expect("make a portable artifact");
    tampered.failure.predicate.push_str("/missing");
    assert!(validate_failure_artifact(&tampered).is_err());
    let mut tampered = portable_failure_artifact(&artifact).expect("make a portable artifact");
    assert!(tampered.failure.trace_prefix_len > 1);
    tampered.failure.trace_prefix_len -= 1;
    tampered.failure.terminal_observation =
        tampered.minimized_trace[tampered.failure.trace_prefix_len - 1].clone();
    tampered.failure.trace_prefix_hash =
        trace_hash(&tampered.minimized_trace[..tampered.failure.trace_prefix_len]);
    assert!(validate_failure_artifact(&tampered).is_err());

    let issue: OfflineIssuePayload = serde_json::from_slice(
        &std::fs::read(artifact_directory.join("issue.json")).expect("read issue payload"),
    )
    .expect("decode issue payload");
    let replay_path = issue_replay_path(&artifact_directory.join("failure.json"));
    assert!(issue
        .body
        .contains(&format!("CELLD_DST_TAPE={replay_path}")));
    assert!(issue.body.contains(
        "\\\nconformance_world_s1_tests::s4::replay_named_or_failure_tape --exact --nocapture"
    ));
    assert!(issue.body.contains(PLANTED_PREDICATE));

    let named = NamedRegressionTape::from_artifact(&artifact);
    if let Ok(destination) = std::env::var("CELLD_DST_DUMP_NAMED_TAPE") {
        let encoded = serde_json::to_vec_pretty(&named).expect("serialize named regression");
        if destination == "-" {
            println!("{}", String::from_utf8(encoded).unwrap());
        } else {
            std::fs::write(&destination, encoded).expect("write named regression dump");
        }
    }
    let expectation = ReplayExpectation::Named(named.clone());
    let named_tape = named
        .into_current_tape()
        .expect("load the named regression");
    let named_replay = replay_stably(&named_tape).expect("replay the named regression");
    verify_replay_expectation(&named_replay, &expectation)
        .expect("the named failure must remain present");
    eprintln!(
        "S4 planted shrink: {} -> {} steps ({:.1}% removed)",
        statistics.original_steps,
        statistics.minimized_steps,
        100.0 * (statistics.original_steps - statistics.minimized_steps) as f64
            / statistics.original_steps as f64
    );
}

#[test]
fn replay_named_or_failure_tape() {
    let path = std::env::var_os("CELLD_DST_TAPE")
        .map(|path| resolve_repository_path(PathBuf::from(path)))
        .unwrap_or_else(regression_path);
    let (tape, expectation) = read_tape_input(&path).expect("load the requested S4 tape");
    let replayed = replay_stably(&tape).expect("replay the requested S4 tape twice");
    verify_replay_expectation(&replayed, &expectation)
        .expect("the replayed failure must remain present");
    eprintln!(
        "replayed {} steps from {} with trace {}",
        tape.steps.len(),
        path.display(),
        replayed.trace_hash
    );
}

#[test]
fn artifact_paths_are_rooted_and_rendered_for_repository_replay() {
    let artifact_directory = repository_root().join("artifacts/dst");
    assert_eq!(resolve_repository_path("artifacts/dst"), artifact_directory);
    assert_eq!(
        issue_replay_path(&artifact_directory.join("failure.json")),
        "'artifacts/dst/failure.json'"
    );
}
