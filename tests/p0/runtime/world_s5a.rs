// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// S5a extends the private named SQLite VFS with a deterministic persistence
// order. The independent checker in this file judges crash images; SQLite and
// celld-ltx remain subjects.

use crate::asyncrt::{self, Domain, IncarnationId, TaskPoll};
use crate::conformance_sim_cell_host::SimCellHost;
use crate::conformance_sim_store::SimStore;
use crate::fault::{PersistenceEvent, PersistenceFault, PersistenceScope};
use crate::replication::ActivationOptions;
use celld_ltx::{CheckpointMode, Db, HostTaskError, LtxHost};
use futures_util::FutureExt as _;
use object_store::ObjectStore;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

const DESIGN_SHA: &str = "5fb495b07fcfb808ca865a6c0d08cc5f388e2a8b";
const PERSISTENCE_SCHEMA: u32 = 1;
const TABLE: &str = "s5a_rows";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PersistenceTape {
    tape_version: u32,
    persistence_schema: u32,
    design_sha: String,
    seed: u64,
    steps: Vec<PersistenceStep>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PersistenceStep {
    OpenInventory,
    Insert { tag: String },
    Capture,
    Checkpoint { mode: String },
    Snapshot,
    ArmShortWalWrite { accepted: usize },
    ArmWriteIoErr,
    ArmSyncIoErr,
    PersistLastWalPrefix { bytes: usize },
    CrashImage,
    Recover,
    VerifyLtx,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaultSchedule {
    ShortWrite { accepted: usize },
    WriteIoErr,
    SyncIoErr,
    None,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FrozenRun {
    tape: PersistenceTape,
    events: Vec<PersistenceEvent>,
    durable: BTreeMap<String, Vec<u8>>,
    ltx_objects: BTreeMap<String, Vec<u8>>,
    failed_insert: bool,
    trace_hash: String,
}

#[derive(Clone)]
enum Mutation {
    Write { offset: usize, bytes: Vec<u8> },
    Truncate { size: usize },
}

#[derive(Default)]
struct CheckedFile {
    durable: Option<Vec<u8>>,
    pending: Vec<Mutation>,
}

/// This checker is corpus code. It folds only the VFS persistence log, and it
/// imports no SQLite recovery or celld-ltx verification helper.
struct LegalImageChecker {
    expected: BTreeMap<String, Vec<u8>>,
}

impl LegalImageChecker {
    fn from_log(events: &[PersistenceEvent]) -> Result<Self, String> {
        let mut files: BTreeMap<String, CheckedFile> = BTreeMap::new();
        let mut writes: BTreeMap<u64, (String, usize, Vec<u8>)> = BTreeMap::new();
        let mut previous = None;
        for event in events {
            let sequence = event.sequence();
            if let Some(previous) = previous {
                if sequence <= previous {
                    return Err(format!(
                        "persistence log sequence regressed: {previous} then {sequence}"
                    ));
                }
            }
            previous = Some(sequence);
            match event {
                PersistenceEvent::Initial { path, bytes, .. } => {
                    let old = files.insert(
                        path.clone(),
                        CheckedFile {
                            durable: Some(bytes.clone()),
                            pending: Vec::new(),
                        },
                    );
                    if old.is_some() {
                        return Err(format!("duplicate initial image for {path}"));
                    }
                }
                PersistenceEvent::Write {
                    sequence,
                    path,
                    offset,
                    accepted,
                    ..
                } if !accepted.is_empty() => {
                    let offset = usize::try_from(*offset)
                        .map_err(|_| format!("write offset does not fit usize: {offset}"))?;
                    let mutation = Mutation::Write {
                        offset,
                        bytes: accepted.clone(),
                    };
                    files
                        .get_mut(path)
                        .ok_or_else(|| format!("write before initial image for {path}"))?
                        .pending
                        .push(mutation);
                    writes.insert(*sequence, (path.clone(), offset, accepted.clone()));
                }
                PersistenceEvent::Write { .. } => {}
                PersistenceEvent::Truncate {
                    path, size, result, ..
                } if *result == rusqlite::ffi::SQLITE_OK => {
                    let size = usize::try_from(*size)
                        .map_err(|_| format!("truncate size does not fit usize: {size}"))?;
                    files
                        .get_mut(path)
                        .ok_or_else(|| format!("truncate before initial image for {path}"))?
                        .pending
                        .push(Mutation::Truncate { size });
                }
                PersistenceEvent::Truncate { .. } => {}
                PersistenceEvent::Persist {
                    path,
                    write_sequence,
                    start,
                    len,
                    ..
                } => {
                    let (write_path, offset, bytes) = writes
                        .get(write_sequence)
                        .ok_or_else(|| format!("persist names unknown write {write_sequence}"))?;
                    if write_path != path {
                        return Err(format!(
                            "persist path {path} disagrees with write path {write_path}"
                        ));
                    }
                    let end = start
                        .checked_add(*len)
                        .filter(|end| *end <= bytes.len())
                        .ok_or_else(|| format!("persist range exceeds write {write_sequence}"))?;
                    apply_write(
                        &mut files.get_mut(path).unwrap().durable,
                        offset.saturating_add(*start),
                        &bytes[*start..end],
                    );
                }
                PersistenceEvent::Sync { path, result, .. }
                    if *result == rusqlite::ffi::SQLITE_OK =>
                {
                    let file = files
                        .get_mut(path)
                        .ok_or_else(|| format!("sync before initial image for {path}"))?;
                    for mutation in std::mem::take(&mut file.pending) {
                        match mutation {
                            Mutation::Write { offset, bytes } => {
                                apply_write(&mut file.durable, offset, &bytes);
                            }
                            Mutation::Truncate { size } => {
                                apply_truncate(&mut file.durable, size);
                            }
                        }
                    }
                }
                PersistenceEvent::Sync { .. } => {}
                PersistenceEvent::Delete { path, result, .. }
                    if *result == rusqlite::ffi::SQLITE_OK =>
                {
                    if let Some(file) = files.get_mut(path) {
                        file.durable = None;
                        file.pending.clear();
                    }
                }
                PersistenceEvent::Delete { .. }
                | PersistenceEvent::Open { .. }
                | PersistenceEvent::Callback { .. } => {}
            }
        }
        let expected = files
            .into_iter()
            .filter(|(path, _)| !path.ends_with("-shm"))
            .filter_map(|(path, file)| file.durable.map(|bytes| (path, bytes)))
            .collect();
        Ok(Self { expected })
    }

    fn check(&self, candidate: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
        let candidate = crash_files(candidate);
        if candidate == self.expected {
            Ok(())
        } else {
            let expected = image_manifest(&self.expected);
            let actual = image_manifest(&candidate);
            Err(format!(
                "illegal SQLite crash image: expected {expected:?}, got {actual:?}"
            ))
        }
    }
}

fn apply_write(image: &mut Option<Vec<u8>>, offset: usize, bytes: &[u8]) {
    let image = image.get_or_insert_with(Vec::new);
    let end = offset.saturating_add(bytes.len());
    if image.len() < end {
        image.resize(end, 0);
    }
    image[offset..end].copy_from_slice(bytes);
}

fn apply_truncate(image: &mut Option<Vec<u8>>, size: usize) {
    image.get_or_insert_with(Vec::new).resize(size, 0);
}

fn crash_files(images: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, Vec<u8>> {
    images
        .iter()
        .filter(|(path, _)| !path.ends_with("-shm"))
        .map(|(path, bytes)| (path.clone(), bytes.clone()))
        .collect()
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn image_manifest(images: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, (usize, String)> {
    images
        .iter()
        .map(|(path, bytes)| (path.clone(), (bytes.len(), digest(bytes))))
        .collect()
}

fn deterministic_host() -> LtxHost {
    LtxHost::new(
        || 1_800_000_000_000,
        |_| Ok(Duration::ZERO),
        |path| async move { std::fs::read(path) },
        |job| async move {
            job();
            Ok::<(), HostTaskError>(())
        },
    )
}

fn collect_files(root: &Path) -> std::io::Result<BTreeMap<String, Vec<u8>>> {
    fn visit(
        root: &Path,
        directory: &Path,
        out: &mut BTreeMap<String, Vec<u8>>,
    ) -> std::io::Result<()> {
        if !directory.exists() {
            return Ok(());
        }
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                visit(root, &path, out)?;
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(relative, std::fs::read(path)?);
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out)?;
    Ok(out)
}

fn event_hash(hasher: &mut Sha256, event: &PersistenceEvent) {
    hasher.update(event.sequence().to_le_bytes());
    match event {
        PersistenceEvent::Initial { path, bytes, .. } => {
            hasher.update(b"initial");
            hasher.update(path.as_bytes());
            hasher.update(bytes);
        }
        PersistenceEvent::Open {
            path, role, flags, ..
        } => {
            hasher.update(b"open");
            hasher.update(path.as_bytes());
            hasher.update(role.as_bytes());
            hasher.update(flags.to_le_bytes());
        }
        PersistenceEvent::Write {
            path,
            offset,
            requested,
            accepted,
            result,
            ..
        } => {
            hasher.update(b"write");
            hasher.update(path.as_bytes());
            hasher.update(offset.to_le_bytes());
            hasher.update(requested);
            hasher.update(accepted);
            hasher.update(result.to_le_bytes());
        }
        PersistenceEvent::Truncate {
            path, size, result, ..
        } => {
            hasher.update(b"truncate");
            hasher.update(path.as_bytes());
            hasher.update(size.to_le_bytes());
            hasher.update(result.to_le_bytes());
        }
        PersistenceEvent::Sync {
            path,
            flags,
            result,
            ..
        } => {
            hasher.update(b"sync");
            hasher.update(path.as_bytes());
            hasher.update(flags.to_le_bytes());
            hasher.update(result.to_le_bytes());
        }
        PersistenceEvent::Persist {
            path,
            write_sequence,
            start,
            len,
            ..
        } => {
            hasher.update(b"persist");
            hasher.update(path.as_bytes());
            hasher.update(write_sequence.to_le_bytes());
            hasher.update(start.to_le_bytes());
            hasher.update(len.to_le_bytes());
        }
        PersistenceEvent::Delete {
            path,
            sync_dir,
            result,
            ..
        } => {
            hasher.update(b"delete");
            hasher.update(path.as_bytes());
            hasher.update([u8::from(*sync_dir)]);
            hasher.update(result.to_le_bytes());
        }
        PersistenceEvent::Callback {
            name,
            value,
            domain_owned,
            ..
        } => {
            hasher.update(b"callback");
            hasher.update(name.as_bytes());
            hasher.update(value);
            hasher.update([u8::from(*domain_owned)]);
        }
    }
}

fn trace_hash(
    tape: &PersistenceTape,
    events: &[PersistenceEvent],
    durable: &BTreeMap<String, Vec<u8>>,
    ltx_objects: &BTreeMap<String, Vec<u8>>,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(tape).unwrap());
    for event in events {
        event_hash(&mut hasher, event);
    }
    for (kind, objects) in [
        (b"sqlite".as_slice(), durable),
        (b"ltx".as_slice(), ltx_objects),
    ] {
        hasher.update(kind);
        for (path, bytes) in objects {
            hasher.update(path.as_bytes());
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn make_tape(seed: u64, fault: FaultSchedule) -> PersistenceTape {
    let mut steps = vec![
        PersistenceStep::OpenInventory,
        PersistenceStep::Insert {
            tag: "base-a".to_string(),
        },
        PersistenceStep::Insert {
            tag: "base-b".to_string(),
        },
        PersistenceStep::Capture,
        PersistenceStep::Checkpoint {
            mode: "passive".to_string(),
        },
        PersistenceStep::Snapshot,
    ];
    match fault {
        FaultSchedule::ShortWrite { accepted } => {
            steps.push(PersistenceStep::ArmShortWalWrite { accepted });
            if accepted > 0 {
                steps.push(PersistenceStep::PersistLastWalPrefix { bytes: accepted });
            }
        }
        FaultSchedule::WriteIoErr => steps.push(PersistenceStep::ArmWriteIoErr),
        FaultSchedule::SyncIoErr => steps.push(PersistenceStep::ArmSyncIoErr),
        FaultSchedule::None => {}
    }
    steps.extend([
        PersistenceStep::Insert {
            tag: "fault-target".to_string(),
        },
        PersistenceStep::CrashImage,
        PersistenceStep::Recover,
        PersistenceStep::VerifyLtx,
    ]);
    PersistenceTape {
        tape_version: 2,
        persistence_schema: PERSISTENCE_SCHEMA,
        design_sha: DESIGN_SHA.to_string(),
        seed,
        steps,
    }
}

#[derive(Clone, Debug)]
struct TapePlan {
    base_tags: Vec<String>,
    fault_tag: String,
    fault: Option<PersistenceFault>,
    persist_prefix: Option<usize>,
}

fn take_step<'a>(
    tape: &'a PersistenceTape,
    index: &mut usize,
    expected: &str,
) -> Result<&'a PersistenceStep, String> {
    let step = tape
        .steps
        .get(*index)
        .ok_or_else(|| format!("S5a tape ends before {expected}"))?;
    *index += 1;
    Ok(step)
}

fn validate_tape(tape: &PersistenceTape) -> Result<TapePlan, String> {
    if tape.tape_version != 2 {
        return Err(format!(
            "unsupported S5a tape version {}",
            tape.tape_version
        ));
    }
    if tape.persistence_schema != PERSISTENCE_SCHEMA {
        return Err(format!(
            "unsupported S5a persistence schema {}",
            tape.persistence_schema
        ));
    }
    if tape.design_sha != DESIGN_SHA {
        return Err(format!("unrecognized S5a design {}", tape.design_sha));
    }

    let mut index = 0;
    if !matches!(
        take_step(tape, &mut index, "open inventory")?,
        PersistenceStep::OpenInventory
    ) {
        return Err("S5a tape must open the connection inventory first".to_string());
    }

    let mut base_tags = Vec::new();
    let mut unique_tags = BTreeSet::new();
    while let Some(PersistenceStep::Insert { tag }) = tape.steps.get(index) {
        if !unique_tags.insert(tag.clone()) {
            return Err(format!("duplicate S5a insert tag {tag:?}"));
        }
        base_tags.push(tag.clone());
        index += 1;
    }
    if base_tags.is_empty() {
        return Err("S5a tape needs at least one baseline insert".to_string());
    }
    if !matches!(
        take_step(tape, &mut index, "capture")?,
        PersistenceStep::Capture
    ) {
        return Err("S5a tape must capture after the baseline inserts".to_string());
    }
    match take_step(tape, &mut index, "checkpoint")? {
        PersistenceStep::Checkpoint { mode } if mode == "passive" => {}
        PersistenceStep::Checkpoint { mode } => {
            return Err(format!("unsupported S5a checkpoint mode {mode}"));
        }
        _ => return Err("S5a tape must checkpoint after capture".to_string()),
    }
    if !matches!(
        take_step(tape, &mut index, "snapshot")?,
        PersistenceStep::Snapshot
    ) {
        return Err("S5a tape must snapshot after the checkpoint".to_string());
    }

    let fault = match tape.steps.get(index) {
        Some(PersistenceStep::ArmShortWalWrite { accepted }) => {
            index += 1;
            Some(PersistenceFault::ShortWrite {
                accepted: *accepted,
            })
        }
        Some(PersistenceStep::ArmWriteIoErr) => {
            index += 1;
            Some(PersistenceFault::WriteIoErr)
        }
        Some(PersistenceStep::ArmSyncIoErr) => {
            index += 1;
            Some(PersistenceFault::SyncIoErr)
        }
        _ => None,
    };
    let persist_prefix = match tape.steps.get(index) {
        Some(PersistenceStep::PersistLastWalPrefix { bytes }) => {
            index += 1;
            Some(*bytes)
        }
        _ => None,
    };
    if let Some(bytes) = persist_prefix {
        match fault {
            Some(PersistenceFault::ShortWrite { accepted }) if bytes <= accepted => {}
            Some(PersistenceFault::ShortWrite { accepted }) => {
                return Err(format!(
                    "S5a persist prefix {bytes} exceeds the accepted short write {accepted}"
                ));
            }
            _ => return Err("S5a persist prefix needs a short WAL write".to_string()),
        }
    }

    let fault_tag = match take_step(tape, &mut index, "post-snapshot insert")? {
        PersistenceStep::Insert { tag } => tag.clone(),
        _ => return Err("S5a tape must insert once after the snapshot".to_string()),
    };
    if !unique_tags.insert(fault_tag.clone()) {
        return Err(format!("duplicate S5a insert tag {fault_tag:?}"));
    }
    if !matches!(
        take_step(tape, &mut index, "crash image")?,
        PersistenceStep::CrashImage
    ) {
        return Err("S5a tape must cut the crash image after the final insert".to_string());
    }
    if !matches!(
        take_step(tape, &mut index, "stock recovery")?,
        PersistenceStep::Recover
    ) {
        return Err("S5a tape must run stock recovery after the crash cut".to_string());
    }
    if !matches!(
        take_step(tape, &mut index, "LTX verification")?,
        PersistenceStep::VerifyLtx
    ) {
        return Err("S5a tape must verify LTX after stock recovery".to_string());
    }
    if index != tape.steps.len() {
        return Err(format!(
            "S5a tape has {} trailing step(s)",
            tape.steps.len() - index
        ));
    }

    Ok(TapePlan {
        base_tags,
        fault_tag,
        fault,
        persist_prefix,
    })
}

fn run_tape_inner(tape: PersistenceTape) -> Result<FrozenRun, String> {
    let plan = validate_tape(&tape)?;
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let scope = PersistenceScope::new(directory.path()).map_err(|error| error.to_string())?;
    scope.seed_sqlite_prng(tape.seed);
    let domain = Domain::simulation(
        IncarnationId::new("s5a-node", 0),
        tape.seed,
        1_800_000_000_000,
        1_000,
    );
    let root = directory.path().to_path_buf();
    let scope_for_task = scope.clone();
    let plan_for_task = plan.clone();
    let task = domain.enter(|| {
        asyncrt::blocking(move || -> Result<_, String> {
            let path = root.join("db.sqlite");
            let vfs = crate::fault::host_vfs_name();
            let mut db = crate::fault::with_connection_role("celld_ltx_db", || {
                Db::open_with_host_and_vfs(&path, deterministic_host(), vfs)
            })
            .map_err(|error| format!("open celld-ltx Db: {error}"))?;
            let writer =
                crate::fault::open_host_database_as(&path.to_string_lossy(), "scripted_writer")
                    .map_err(|error| format!("open scripted writer: {error}"))?;
            writer
                .execute_batch(&format!(
                    "PRAGMA journal_mode=WAL;\
                     PRAGMA synchronous=FULL;\
                     PRAGMA wal_autocheckpoint=0;\
                     CREATE TABLE IF NOT EXISTS {TABLE} (tag TEXT PRIMARY KEY NOT NULL);"
                ))
                .map_err(|error| format!("initialize writer: {error}"))?;

            for tag in &plan_for_task.base_tags {
                writer
                    .execute(
                        &format!("INSERT INTO {TABLE}(tag) VALUES (?1)"),
                        params![tag],
                    )
                    .map_err(|error| format!("insert {tag}: {error}"))?;
            }
            db.sync()
                .map_err(|error| format!("capture baseline LTX: {error}"))?;
            db.checkpoint(CheckpointMode::Passive)
                .map_err(|error| format!("passive checkpoint: {error}"))?;
            let snapshot = root.join("snapshot").join("db.sqlite");
            std::fs::create_dir_all(snapshot.parent().unwrap())
                .map_err(|error| error.to_string())?;
            crate::replication::sqlite_snapshot_on_vfs_for_test(&path, &snapshot, vfs)
                .map_err(|error| format!("shipping SQLite snapshot: {error}"))?;

            if let Some(fault) = plan_for_task.fault.clone() {
                scope_for_task.arm_fault("db.sqlite-wal", fault);
            }
            let failed_insert = writer
                .execute(
                    &format!("INSERT INTO {TABLE}(tag) VALUES (?1)"),
                    params![&plan_for_task.fault_tag],
                )
                .is_err();
            match (plan_for_task.fault.is_some(), failed_insert) {
                (false, true) => return Err("an unfaulted S5a insert failed".to_string()),
                (true, false) => return Err("the faulted S5a insert succeeded".to_string()),
                _ => {}
            }
            if let Some(bytes) = plan_for_task.persist_prefix {
                scope_for_task
                    .persist_last_write_prefix("db.sqlite-wal", bytes)
                    .map_err(|error| format!("persist torn WAL prefix: {error}"))?;
            }
            if scope_for_task.pending_faults() != 0 {
                return Err("the scheduled VFS fault was not consumed".to_string());
            }

            // Freeze at the crash point before any SQLite destructor can clean
            // the WAL or release a lock. S5a excludes -shm from the image.
            let events = scope_for_task.events();
            let durable = crash_files(&scope_for_task.durable_images());
            let meta = Db::meta_path_for_path(&path);
            let ltx_objects = collect_files(&meta).map_err(|error| error.to_string())?;
            Ok((events, durable, ltx_objects, failed_insert))
        })
    });
    let id = task.id().clone();
    if domain.poll_task(&id).map_err(|error| error.to_string())? != TaskPoll::Complete {
        return Err("the S5a blocking lane parked unexpectedly".to_string());
    }
    let (events, durable, ltx_objects, failed_insert) = domain
        .enter(|| task.now_or_never())
        .ok_or_else(|| "the S5a task did not publish its result".to_string())?
        .map_err(|error| error.to_string())??;
    let checker = LegalImageChecker::from_log(&events)?;
    checker.check(&durable)?;
    let trace_hash = trace_hash(&tape, &events, &durable, &ltx_objects);
    let run = FrozenRun {
        tape,
        events,
        durable,
        ltx_objects,
        failed_insert,
        trace_hash,
    };
    let mut expected = plan.base_tags;
    if !run.failed_insert {
        expected.push(plan.fault_tag);
    }
    expected.sort();
    let recovered = stock_recovery(&run.durable)?;
    if recovered != expected {
        return Err(format!(
            "stock SQLite recovered {recovered:?}, expected {expected:?}"
        ));
    }
    let verified = ltx_subject_rows(&run)?;
    if verified != expected {
        return Err(format!(
            "celld-ltx recovered {verified:?}, expected {expected:?}"
        ));
    }
    Ok(run)
}

const S5A_CHILD_TEST: &str = "conformance_world_s5a_tests::s5a_isolated_replay_child";
const S5A_CHILD_REQUEST: &str = "CELLD_S5A_CHILD_REQUEST";
const S5A_CHILD_RESPONSE: &str = "CELLD_S5A_CHILD_RESPONSE";

fn run_tape(tape: PersistenceTape) -> Result<FrozenRun, String> {
    let exchange = tempfile::tempdir().map_err(|error| error.to_string())?;
    let request = exchange.path().join("request.json");
    let response = exchange.path().join("response.json");
    std::fs::write(
        &request,
        serde_json::to_vec(&tape).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let output = Command::new(std::env::current_exe().map_err(|error| error.to_string())?)
        .arg(S5A_CHILD_TEST)
        .arg("--exact")
        .arg("--ignored")
        .arg("--nocapture")
        .env(S5A_CHILD_REQUEST, &request)
        .env(S5A_CHILD_RESPONSE, &response)
        .output()
        .map_err(|error| format!("launch isolated S5a replay: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "isolated S5a replay failed with {}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let response =
        std::fs::read(response).map_err(|error| format!("read isolated S5a replay: {error}"))?;
    serde_json::from_slice(&response)
        .map_err(|error| format!("decode isolated S5a replay: {error}"))
}

#[test]
#[ignore = "this helper runs in a dedicated process through run_tape"]
fn s5a_isolated_replay_child() {
    let Some(request) = std::env::var_os(S5A_CHILD_REQUEST) else {
        return;
    };
    let response = std::env::var_os(S5A_CHILD_RESPONSE).expect("S5a child response path");
    let tape =
        serde_json::from_slice(&std::fs::read(request).expect("read the isolated S5a request"))
            .expect("decode the isolated S5a request");
    let run = run_tape_inner(tape).expect("run the isolated S5a replay");
    std::fs::write(
        response,
        serde_json::to_vec(&run).expect("encode the isolated S5a response"),
    )
    .expect("write the isolated S5a response");
}

fn materialize(images: &BTreeMap<String, Vec<u8>>) -> Result<tempfile::TempDir, String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    for (relative, bytes) in crash_files(images) {
        let path = directory.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, bytes).map_err(|error| error.to_string())?;
    }
    Ok(directory)
}

fn recovered_rows(path: &Path) -> Result<Vec<String>, String> {
    let connection =
        Connection::open(path).map_err(|error| format!("stock SQLite open: {error}"))?;
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|error| format!("stock SQLite integrity check: {error}"))?;
    if integrity != "ok" {
        return Err(format!("stock SQLite rejected crash image: {integrity}"));
    }
    let mut statement = connection
        .prepare(&format!("SELECT tag FROM {TABLE} ORDER BY tag"))
        .map_err(|error| format!("prepare recovered fold: {error}"))?;
    let rows = statement
        .query_map([], |row| row.get(0))
        .map_err(|error| error.to_string())?
        .collect::<rusqlite::Result<Vec<String>>>()
        .map_err(|error| error.to_string())?;
    Ok(rows)
}

fn stock_recovery(images: &BTreeMap<String, Vec<u8>>) -> Result<Vec<String>, String> {
    let directory = materialize(images)?;
    recovered_rows(&directory.path().join("db.sqlite"))
}

fn ltx_subject_rows(run: &FrozenRun) -> Result<Vec<String>, String> {
    let directory = materialize(&run.durable)?;
    let path = directory.path().join("db.sqlite");
    let meta = Db::meta_path_for_path(&path);
    for (relative, bytes) in &run.ltx_objects {
        let target = meta.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, bytes).map_err(|error| error.to_string())?;
    }
    let mut db = Db::open_with_host(path, deterministic_host())
        .map_err(|error| format!("celld-ltx open after crash: {error}"))?;
    db.sync()
        .map_err(|error| format!("celld-ltx verification after crash: {error}"))?;
    drop(db);
    recovered_rows(&directory.path().join("db.sqlite"))
}

fn main_open_roles(events: &[PersistenceEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            PersistenceEvent::Open { role, flags, .. }
                if flags & rusqlite::ffi::SQLITE_OPEN_MAIN_DB != 0 =>
            {
                Some(role.clone())
            }
            _ => None,
        })
        .collect()
}

fn assert_connection_inventory(events: &[PersistenceEvent]) {
    let mut roles = main_open_roles(events);
    roles.sort();
    assert_eq!(
        roles,
        [
            "celld_ltx_db",
            "celld_ltx_db",
            "scripted_writer",
            "sqlite_snapshot_destination",
            "sqlite_snapshot_source",
        ]
        .map(str::to_string),
        "the S5a scenario must use exactly the five named main connections"
    );
}

/// Break the shipping World's simulated task and timer cycles on every exit.
struct ShippingDomainTeardown<'a>(&'a Domain);

impl Drop for ShippingDomainTeardown<'_> {
    fn drop(&mut self) {
        self.0.quarantine();
        self.0.teardown_quarantined();
    }
}

fn shipping_connection_inventory() -> Result<Vec<PersistenceEvent>, String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let scope = PersistenceScope::new(directory.path()).map_err(|error| error.to_string())?;
    let domain = Domain::simulation(
        IncarnationId::new("s5a-shipping", 0),
        0x5a00_00f0,
        1_800_000_000_000,
        1_000,
    );
    let teardown = ShippingDomainTeardown(&domain);
    let store = Arc::new(SimStore::new(2));
    let backing: Arc<dyn ObjectStore> = Arc::new(store.automatic_node("s5a-shipping", 0));
    let host = domain.enter(|| SimCellHost::new(directory.path(), backing, None, 0));
    let replication = host.replication_for_world();
    let task = domain.enter(|| {
        domain.spawn_root("s5a/shipping-vfs-inventory", async move {
            replication
                .activate(ActivationOptions {
                    cell: "Counter:s5a",
                    epoch: 1,
                    fresh: true,
                    took_over: false,
                    resume_local: false,
                    prior: None,
                })
                .await?;
            host.start_cell("Counter:s5a".to_string(), 1, true).await?;
            anyhow::ensure!(
                replication.snapshot_active("Counter:s5a", 1)?.is_some(),
                "the shipping snapshot did not find the active database"
            );
            anyhow::Ok(())
        })
    });
    drive_domain(&domain, task)?
        .map_err(|error| format!("exercise the shipping VFS inventory: {error:#}"))?;
    // Freeze the inventory before SQLite destructors can add cleanup I/O.
    let events = scope.events();
    drop(teardown);
    let retained = scope.retained_owners();
    if retained != 0 {
        return Err(format!(
            "the shipping World retained {retained} persistence owner(s) after teardown"
        ));
    }
    Ok(events)
}

fn drive_domain<T>(domain: &Domain, task: asyncrt::TaskHandle<T>) -> Result<T, String>
where
    T: Send + 'static,
{
    let target = task.id().clone();
    let mut task = Some(task);
    for tick in 0..1_000_u64 {
        let ready = domain.tasks().ready();
        for id in ready {
            let _ = domain.poll_task(&id).map_err(|error| error.to_string())?;
        }
        if !domain.tasks().contains(&target) {
            return domain
                .enter(|| task.take().unwrap().now_or_never())
                .ok_or_else(|| "completed domain task did not publish a result".to_string())?
                .map_err(|error| error.to_string());
        }
        domain.set_clock(1_800_000_222_000 + tick as i64 + 1, 1_000 + tick + 1);
        for timer in domain.due_timers() {
            domain
                .fire_timer(&timer)
                .map_err(|error| error.to_string())?;
        }
    }
    Err("the bounded S5a domain scheduler did not quiesce".to_string())
}

fn replay_difference(first: &FrozenRun, second: &FrozenRun) -> String {
    let event = first
        .events
        .iter()
        .zip(&second.events)
        .enumerate()
        .find(|(_, (left, right))| left != right)
        .map(|(index, (left, right))| format!("event {index}: {left:?} != {right:?}"))
        .unwrap_or_else(|| {
            format!(
                "event lengths {} != {}",
                first.events.len(),
                second.events.len()
            )
        });
    format!(
        "{event}; durable {:?} != {:?}; ltx {:?} != {:?}",
        image_manifest(&first.durable),
        image_manifest(&second.durable),
        image_manifest(&first.ltx_objects),
        image_manifest(&second.ltx_objects)
    )
}

#[test]
fn s5a_clean_capture_snapshot_restore_is_byte_identical() {
    let tape = make_tape(0x5a00_0001, FaultSchedule::None);
    let first = run_tape(tape.clone()).unwrap();
    let second = run_tape(tape.clone()).unwrap();
    let replay = run_tape(first.tape.clone()).unwrap();
    assert_eq!(
        first.trace_hash,
        second.trace_hash,
        "{}",
        replay_difference(&first, &second)
    );
    assert_eq!(first.trace_hash, replay.trace_hash);
    assert_eq!(first.durable, second.durable);
    assert_eq!(first.ltx_objects, second.ltx_objects);
    assert_connection_inventory(&first.events);
    assert_connection_inventory(&shipping_connection_inventory().unwrap());
    assert_eq!(
        stock_recovery(&first.durable).unwrap(),
        vec!["base-a", "base-b", "fault-target"]
    );
    assert_eq!(
        ltx_subject_rows(&first).unwrap(),
        vec!["base-a", "base-b", "fault-target"]
    );
    assert!(!first.failed_insert);
    assert!(first.events.iter().any(|event| matches!(
        event,
        PersistenceEvent::Callback {
            domain_owned: true,
            ..
        }
    )));
}

#[test]
fn s5a_seeded_torn_wal_and_ioerr_corpus_is_replayable() {
    let schedules = [
        FaultSchedule::ShortWrite { accepted: 1 },
        FaultSchedule::ShortWrite { accepted: 8 },
        FaultSchedule::ShortWrite { accepted: 16 },
        FaultSchedule::ShortWrite { accepted: 24 },
        FaultSchedule::ShortWrite { accepted: 31 },
        FaultSchedule::WriteIoErr,
        FaultSchedule::SyncIoErr,
    ];
    for (index, schedule) in schedules.into_iter().enumerate() {
        let tape = make_tape(0x5a10_0000 + index as u64, schedule);
        let first = run_tape(tape.clone()).unwrap();
        let second = run_tape(tape).unwrap();
        assert_eq!(
            first.trace_hash,
            second.trace_hash,
            "schedule {schedule:?}: {}",
            replay_difference(&first, &second)
        );
        assert_eq!(first.durable, second.durable, "schedule {schedule:?}");
        assert!(first.failed_insert, "schedule {schedule:?}");
        let recovered = stock_recovery(&first.durable)
            .unwrap_or_else(|error| panic!("schedule {schedule:?}: {error}"));
        assert_eq!(recovered, vec!["base-a", "base-b"], "{schedule:?}");
        assert_eq!(
            ltx_subject_rows(&first)
                .unwrap_or_else(|error| panic!("schedule {schedule:?}: {error}")),
            vec!["base-a", "base-b"],
            "{schedule:?}"
        );
    }
}

#[test]
fn s5a_legal_image_checker_qualifies_small_histories_and_teeth() {
    let canonical_tape = make_tape(0x5a20_00f0, FaultSchedule::None);
    validate_tape(&canonical_tape).unwrap();
    let mut wrong_version = canonical_tape.clone();
    wrong_version.tape_version += 1;
    assert!(validate_tape(&wrong_version).is_err());
    let mut wrong_schema = canonical_tape.clone();
    wrong_schema.persistence_schema += 1;
    assert!(validate_tape(&wrong_schema).is_err());
    let mut wrong_design = canonical_tape.clone();
    wrong_design.design_sha.push_str("-unknown");
    assert!(validate_tape(&wrong_design).is_err());
    let mut reordered = canonical_tape.clone();
    reordered.steps.swap(3, 4);
    assert!(validate_tape(&reordered).is_err());
    let mut trailing = canonical_tape.clone();
    trailing.steps.push(PersistenceStep::CrashImage);
    assert!(validate_tape(&trailing).is_err());
    let mut duplicate_tag = canonical_tape.clone();
    duplicate_tag.steps[2] = PersistenceStep::Insert {
        tag: "base-a".to_string(),
    };
    assert!(validate_tape(&duplicate_tag).is_err());

    let events = vec![
        PersistenceEvent::Initial {
            sequence: 0,
            path: "tiny.db".to_string(),
            bytes: vec![0, 0, 0, 0],
        },
        PersistenceEvent::Write {
            sequence: 1,
            path: "tiny.db".to_string(),
            offset: 1,
            requested: vec![1, 2],
            accepted: vec![1, 2],
            result: rusqlite::ffi::SQLITE_OK,
        },
        PersistenceEvent::Persist {
            sequence: 2,
            path: "tiny.db".to_string(),
            write_sequence: 1,
            start: 0,
            len: 1,
        },
        PersistenceEvent::Write {
            sequence: 3,
            path: "tiny.db".to_string(),
            offset: 3,
            requested: vec![9],
            accepted: vec![9],
            result: rusqlite::ffi::SQLITE_OK,
        },
        PersistenceEvent::Sync {
            sequence: 4,
            path: "tiny.db".to_string(),
            flags: 0,
            result: rusqlite::ffi::SQLITE_OK,
        },
    ];
    let checker = LegalImageChecker::from_log(&events).unwrap();
    let legal = BTreeMap::from([("tiny.db".to_string(), vec![0, 1, 2, 9])]);
    checker.check(&legal).unwrap();

    // Each rejection names the rule it exercises. A bare `is_err()` accepts
    // any error, so a case that never reaches its own branch still passes:
    // that is how the duplicate-initial rule below stayed untested.
    fn rejects<T>(result: Result<T, String>, expected: &str) {
        let error = result
            .err()
            .unwrap_or_else(|| panic!("the checker accepted an input it must reject: {expected}"));
        assert!(
            error.contains(expected),
            "expected the rejection {expected:?}, got {error:?}"
        );
    }

    let omitted_persisted_range = BTreeMap::from([("tiny.db".to_string(), vec![0, 0, 2, 9])]);
    rejects(
        checker.check(&omitted_persisted_range),
        "illegal SQLite crash image",
    );
    let unchosen_extra_range = BTreeMap::from([("tiny.db".to_string(), vec![0, 1, 7, 9])]);
    rejects(
        checker.check(&unchosen_extra_range),
        "illegal SQLite crash image",
    );
    let regressed_sequence = vec![events[0].clone(), events[0].clone()];
    rejects(
        LegalImageChecker::from_log(&regressed_sequence),
        "persistence log sequence regressed",
    );
    // A second initial image must advance the sequence. Two clones of one
    // event answer the regression guard first and leave this rule unreached.
    let duplicate_initial = vec![
        events[0].clone(),
        PersistenceEvent::Initial {
            sequence: 1,
            path: "tiny.db".to_string(),
            bytes: vec![7, 7, 7, 7],
        },
    ];
    rejects(
        LegalImageChecker::from_log(&duplicate_initial),
        "duplicate initial image for tiny.db",
    );
    let unknown_write = vec![
        events[0].clone(),
        PersistenceEvent::Persist {
            sequence: 1,
            path: "tiny.db".to_string(),
            write_sequence: 99,
            start: 0,
            len: 1,
        },
    ];
    rejects(
        LegalImageChecker::from_log(&unknown_write),
        "persist names unknown write 99",
    );
    let wrong_path = vec![
        events[0].clone(),
        events[1].clone(),
        PersistenceEvent::Persist {
            sequence: 2,
            path: "other.db".to_string(),
            write_sequence: 1,
            start: 0,
            len: 1,
        },
    ];
    rejects(
        LegalImageChecker::from_log(&wrong_path),
        "persist path other.db disagrees with write path tiny.db",
    );
    let invalid_range = vec![
        events[0].clone(),
        events[1].clone(),
        PersistenceEvent::Persist {
            sequence: 2,
            path: "tiny.db".to_string(),
            write_sequence: 1,
            start: 2,
            len: 1,
        },
    ];
    rejects(
        LegalImageChecker::from_log(&invalid_range),
        "persist range exceeds write 1",
    );

    for size in 1..=16_usize {
        let baseline = vec![0; size];
        let payload = (0..size).map(|index| index as u8).collect::<Vec<_>>();
        let generated = vec![
            PersistenceEvent::Initial {
                sequence: 0,
                path: "generated.db".to_string(),
                bytes: baseline,
            },
            PersistenceEvent::Write {
                sequence: 1,
                path: "generated.db".to_string(),
                offset: 0,
                requested: payload.clone(),
                accepted: payload.clone(),
                result: rusqlite::ffi::SQLITE_OK,
            },
            PersistenceEvent::Sync {
                sequence: 2,
                path: "generated.db".to_string(),
                flags: 0,
                result: rusqlite::ffi::SQLITE_OK,
            },
        ];
        let checker = LegalImageChecker::from_log(&generated).unwrap();
        checker
            .check(&BTreeMap::from([(
                "generated.db".to_string(),
                payload.clone(),
            )]))
            .unwrap();
        let mut illegal = payload;
        illegal[size - 1] ^= 0xff;
        assert!(checker
            .check(&BTreeMap::from([("generated.db".to_string(), illegal)]))
            .is_err());
    }
}

#[test]
fn s5a_checker_rejects_vfs_and_common_mode_bypasses() {
    let run = run_tape(make_tape(
        0x5a20_0001,
        FaultSchedule::ShortWrite { accepted: 8 },
    ))
    .unwrap();
    let checker = LegalImageChecker::from_log(&run.events).unwrap();
    let unchosen = run_tape(make_tape(0x5a20_0001, FaultSchedule::None))
        .unwrap()
        .durable;
    assert!(checker.check(&unchosen).is_err());

    // The visible image is a valid SQLite image after SQLite finishes its own
    // rollback. A common-mode oracle that asks SQLite what is legal accepts it,
    // but the independent persistence log correctly rejects the unchosen bytes.
    assert!(stock_recovery(&unchosen).is_ok());

    let directory = tempfile::tempdir().unwrap();
    let scope = PersistenceScope::new(directory.path()).unwrap();
    let bypass = directory.path().join("bypass.sqlite");
    let connection = Connection::open(&bypass).unwrap();
    connection.execute("CREATE TABLE t(x)", []).unwrap();
    drop(connection);
    assert!(main_open_roles(&scope.events()).is_empty());
}

#[test]
fn s5a_callback_ownership_tooth_detects_ambient_entropy() {
    fn callback_records(seed: u64, sabotage: bool) -> Vec<PersistenceEvent> {
        let directory = tempfile::tempdir().unwrap();
        let scope = PersistenceScope::new(directory.path()).unwrap();
        scope.set_ambient_callback_sabotage(sabotage);
        let domain = Domain::simulation(
            IncarnationId::new("s5a-callback", 0),
            seed,
            1_800_000_111_000,
            10,
        );
        let path = directory.path().join("callback.sqlite");
        let task = domain.enter(|| {
            asyncrt::blocking(move || {
                let connection =
                    crate::fault::open_host_database_as(&path.to_string_lossy(), "callback_probe")
                        .unwrap();
                let name = std::ffi::CString::new(crate::fault::host_vfs_name()).unwrap();
                let mut entropy = [0_u8; 16];
                let mut now = 0_i64;
                unsafe {
                    let vfs = rusqlite::ffi::sqlite3_vfs_find(name.as_ptr());
                    ((*vfs).xRandomness.unwrap())(
                        vfs,
                        entropy.len() as std::ffi::c_int,
                        entropy.as_mut_ptr().cast(),
                    );
                    ((*vfs).xCurrentTimeInt64.unwrap())(vfs, &mut now);
                }
                connection.query_row("SELECT 1", [], |_| Ok(())).unwrap();
            })
        });
        assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Complete);
        domain.enter(|| task.now_or_never()).unwrap().unwrap();
        scope
            .events()
            .into_iter()
            .filter(|event| matches!(event, PersistenceEvent::Callback { .. }))
            .collect()
    }

    let first = callback_records(0x5a30_0001, false);
    let second = callback_records(0x5a30_0001, false);
    assert_eq!(first, second);
    assert!(!first.is_empty());
    assert!(first.iter().all(|event| matches!(
        event,
        PersistenceEvent::Callback {
            domain_owned: true,
            ..
        }
    )));
    let sabotaged = callback_records(0x5a30_0001, true);
    assert!(sabotaged.iter().any(|event| matches!(
        event,
        PersistenceEvent::Callback {
            domain_owned: false,
            ..
        }
    )));
}

#[test]
fn s5a_busy_timeout_sleep_and_truncate_ioerr_are_scheduled() {
    fn busy_trace(seed: u64) -> Vec<PersistenceEvent> {
        let directory = tempfile::tempdir().unwrap();
        let scope = PersistenceScope::new(directory.path()).unwrap();
        let domain = Domain::simulation(
            IncarnationId::new("s5a-busy", 0),
            seed,
            1_800_000_222_000,
            1_000,
        );
        let path = directory.path().join("busy.sqlite");
        let task = domain.enter(|| {
            asyncrt::blocking(move || {
                let first =
                    crate::fault::open_host_database_as(&path.to_string_lossy(), "busy_holder")
                        .unwrap();
                let second =
                    crate::fault::open_host_database_as(&path.to_string_lossy(), "busy_waiter")
                        .unwrap();
                first.execute("CREATE TABLE t(x)", []).unwrap();
                first
                    .execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (1);")
                    .unwrap();
                second.busy_timeout(Duration::from_millis(4)).unwrap();
                let result = second.execute("INSERT INTO t VALUES (2)", []);
                assert!(result.is_err());
                first.execute_batch("ROLLBACK").unwrap();
            })
        });
        drive_domain(&domain, task).unwrap();
        scope.events()
    }

    let first = busy_trace(0x5a40_0001);
    let second = busy_trace(0x5a40_0001);
    let callbacks = |events: &[PersistenceEvent]| {
        events
            .iter()
            .filter(|event| matches!(event, PersistenceEvent::Callback { .. }))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(callbacks(&first), callbacks(&second));
    assert!(first.iter().any(|event| matches!(
        event,
        PersistenceEvent::Callback {
            name,
            domain_owned: true,
            ..
        } if name == "sleep"
    )));

    let directory = tempfile::tempdir().unwrap();
    let scope = PersistenceScope::new(directory.path()).unwrap();
    let domain = Domain::simulation(
        IncarnationId::new("s5a-truncate", 0),
        0x5a40_0002,
        1_800_000_222_000,
        1_000,
    );
    let path = directory.path().join("truncate.sqlite");
    let scope_for_task = scope.clone();
    let task = domain.enter(|| {
        asyncrt::blocking(move || {
            let connection =
                crate::fault::open_host_database_as(&path.to_string_lossy(), "truncate_probe")
                    .unwrap();
            connection
                .execute_batch(
                    "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;\
                     CREATE TABLE t(x); INSERT INTO t VALUES (1);",
                )
                .unwrap();
            scope_for_task.arm_fault("truncate.sqlite-wal", PersistenceFault::TruncateIoErr);
            let result: rusqlite::Result<(i64, i64, i64)> =
                connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                });
            assert!(result.is_err());
        })
    });
    drive_domain(&domain, task).unwrap();
    assert_eq!(scope.pending_faults(), 0);
    assert!(scope.events().iter().any(|event| matches!(
        event,
        PersistenceEvent::Truncate {
            result: rusqlite::ffi::SQLITE_IOERR_TRUNCATE,
            ..
        }
    )));
}

#[test]
fn s5a_trace_hash_covers_every_sqlite_and_ltx_object() {
    let run = run_tape(make_tape(0x5a50_0001, FaultSchedule::None)).unwrap();
    assert!(!run.durable.is_empty());
    for (path, bytes) in &run.durable {
        assert!(!bytes.is_empty(), "empty SQLite object {path}");
        for index in BTreeSet::from([0, bytes.len() / 2, bytes.len() - 1]) {
            let mut sqlite = run.durable.clone();
            sqlite.get_mut(path).unwrap()[index] ^= 1;
            assert_ne!(
                run.trace_hash,
                trace_hash(&run.tape, &run.events, &sqlite, &run.ltx_objects),
                "SQLite object {path} byte {index}"
            );
        }
    }

    assert!(!run.ltx_objects.is_empty());
    for (path, bytes) in &run.ltx_objects {
        assert!(!bytes.is_empty(), "empty LTX object {path}");
        for index in BTreeSet::from([0, bytes.len() / 2, bytes.len() - 1]) {
            let mut ltx = run.ltx_objects.clone();
            ltx.get_mut(path).unwrap()[index] ^= 1;
            assert_ne!(
                run.trace_hash,
                trace_hash(&run.tape, &run.events, &run.durable, &ltx),
                "LTX object {path} byte {index}"
            );
        }
    }
}

#[test]
fn s5a_visible_bytes_wait_for_a_persistence_choice() {
    let directory = tempfile::tempdir().unwrap();
    let scope = PersistenceScope::new(directory.path()).unwrap();
    let domain = Domain::simulation(
        IncarnationId::new("s5a-visible", 0),
        0x5a60_0001,
        1_800_000_333_000,
        1_000,
    );
    let path = directory.path().join("visible.sqlite");
    let scope_for_task = scope.clone();
    let task = domain.enter(|| {
        asyncrt::blocking(move || {
            let connection =
                crate::fault::open_host_database_as(&path.to_string_lossy(), "visible_probe")
                    .unwrap();
            connection
                .execute_batch(
                    "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;\
                     PRAGMA wal_autocheckpoint=0; CREATE TABLE t(x);\
                     INSERT INTO t VALUES (1); PRAGMA synchronous=OFF;\
                     INSERT INTO t VALUES (2);",
                )
                .unwrap();
            (
                scope_for_task.events(),
                scope_for_task.visible_images(),
                crash_files(&scope_for_task.durable_images()),
            )
        })
    });
    let (events, visible, durable) = drive_domain(&domain, task).unwrap();
    assert_ne!(
        visible.get("visible.sqlite-wal"),
        durable.get("visible.sqlite-wal"),
        "the successful synchronous-OFF write stays visible but unpersisted"
    );
    let checker = LegalImageChecker::from_log(&events).unwrap();
    checker.check(&durable).unwrap();
    assert!(checker.check(&visible).is_err());
}
