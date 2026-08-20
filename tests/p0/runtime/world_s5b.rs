// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// S5b places the node's non-SQLite file operations behind one deterministic
// visible/durable model. The checker below folds only the persistence log.

use crate::asyncrt::{self, BlockingLaneWake, Domain, IncarnationId, TaskPoll};
use crate::fault::{PersistenceEvent, PersistenceScope};
use celld_ltx::{
    Db, DirectFileSystem, FileSystem, HostDirEntry, HostFile, HostFileIo, HostMetadata,
    HostTaskError, LtxHost,
};
use futures_util::FutureExt as _;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DESIGN_SHA: &str = "5fb495b07fcfb808ca865a6c0d08cc5f388e2a8b";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CrashKind {
    Kill,
    Power,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct CrashImage {
    files: BTreeMap<String, Vec<u8>>,
    directories: BTreeSet<String>,
}

impl CrashImage {
    fn without_shm(mut self) -> Self {
        self.files.retain(|path, _| !path.ends_with("-shm"));
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum FsOperation {
    Read {
        path: String,
    },
    ReadDir {
        path: String,
    },
    Metadata {
        path: String,
    },
    Create {
        path: String,
        handle: u64,
    },
    Open {
        path: String,
        handle: u64,
    },
    HandleWrite {
        path: String,
        handle: u64,
        offset: usize,
        bytes: Vec<u8>,
    },
    HandleRead {
        path: String,
        handle: u64,
        offset: u64,
        len: usize,
    },
    HandleSync {
        path: String,
        handle: u64,
    },
    Write {
        path: String,
        bytes: Vec<u8>,
    },
    SyncAll {
        path: String,
    },
    Rename {
        from: String,
        to: String,
    },
    RemoveFile {
        path: String,
    },
    RemoveDirAll {
        path: String,
    },
    CreateDirAll {
        path: String,
    },
}

impl FsOperation {
    fn class(&self) -> &'static str {
        match self {
            Self::Read { .. } => "read",
            Self::ReadDir { .. } => "read_dir",
            Self::Metadata { .. } => "metadata",
            Self::Create { .. } => "create",
            Self::Open { .. } => "open",
            Self::HandleWrite { .. } | Self::Write { .. } => "write",
            Self::HandleRead { .. } => "read_exact_at",
            Self::HandleSync { .. } | Self::SyncAll { .. } => "sync_all",
            Self::Rename { .. } => "rename",
            Self::RemoveFile { .. } => "remove_file",
            Self::RemoveDirAll { .. } => "remove_dir_all",
            Self::CreateDirAll { .. } => "create_dir_all",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
enum FsEvent {
    Begin {
        sequence: u64,
        operation: u64,
        lane: Option<String>,
        op: FsOperation,
    },
    Complete {
        sequence: u64,
        operation: u64,
        success: bool,
        error_kind: Option<String>,
    },
}

impl FsEvent {
    fn sequence(&self) -> u64 {
        match self {
            Self::Begin { sequence, .. } | Self::Complete { sequence, .. } => *sequence,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct ImageState {
    visible: CrashImage,
    durable: CrashImage,
    synced_files: BTreeMap<String, Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ModelSabotage {
    DropBegin(&'static str),
    FailNextReadDir,
    FailNextReadDirNotFound,
    FailEveryReadDir,
    FailNextMetadata,
    FailNextRemoveFilePermissionDenied,
    IgnoreFileSync,
    PersistSyncedDirectorySelf,
    RecordOnlyOneOutstanding,
}

struct ModelState {
    next_sequence: u64,
    next_operation: u64,
    next_handle: u64,
    events: Vec<FsEvent>,
    initial: CrashImage,
    images: ImageState,
    outstanding: BTreeMap<u64, FsOperation>,
    wakes: BTreeMap<u64, BlockingLaneWake>,
    released: BTreeSet<u64>,
    park_operations: bool,
    sabotages: BTreeSet<ModelSabotage>,
}

impl ModelState {
    fn new(initial: CrashImage) -> Self {
        Self {
            next_sequence: 0,
            next_operation: 0,
            next_handle: 0,
            events: Vec::new(),
            initial: initial.clone(),
            images: ImageState {
                visible: initial.clone(),
                durable: initial,
                synced_files: BTreeMap::new(),
            },
            outstanding: BTreeMap::new(),
            wakes: BTreeMap::new(),
            released: BTreeSet::new(),
            park_operations: false,
            sabotages: BTreeSet::new(),
        }
    }

    fn push(&mut self, event: FsEvent) {
        self.events.push(event);
        self.next_sequence = self.next_sequence.saturating_add(1);
    }
}

#[derive(Clone)]
struct FsModel {
    root: PathBuf,
    direct: Arc<DirectFileSystem>,
    state: Arc<Mutex<ModelState>>,
}

impl FsModel {
    fn new(root: &Path) -> io::Result<Self> {
        let root = std::fs::canonicalize(root)?;
        let initial = scan_image(&root)?;
        Ok(Self {
            root,
            direct: Arc::new(DirectFileSystem),
            state: Arc::new(Mutex::new(ModelState::new(initial))),
        })
    }

    fn key(&self, path: &Path) -> io::Result<String> {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let relative = absolute.strip_prefix(&self.root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("filesystem path escaped model root: {}", path.display()),
            )
        })?;
        let key = relative.to_string_lossy().replace('\\', "/");
        Ok(if key.is_empty() { ".".to_string() } else { key })
    }

    fn next_handle(&self) -> u64 {
        let mut state = self.state.lock().unwrap();
        let handle = state.next_handle;
        state.next_handle = state.next_handle.saturating_add(1);
        handle
    }

    fn begin(&self, op: FsOperation) -> u64 {
        let lane = asyncrt::current_task_id().map(|task| task.to_string());
        let wake = asyncrt::current_blocking_lane_wake();
        let (operation, park) = {
            let mut state = self.state.lock().unwrap();
            let operation = state.next_operation;
            state.next_operation = state.next_operation.saturating_add(1);
            if !state
                .sabotages
                .contains(&ModelSabotage::DropBegin(op.class()))
            {
                let sequence = state.next_sequence;
                state.push(FsEvent::Begin {
                    sequence,
                    operation,
                    lane,
                    op: op.clone(),
                });
            }
            let keep = !state
                .sabotages
                .contains(&ModelSabotage::RecordOnlyOneOutstanding)
                || state.outstanding.is_empty();
            if keep {
                state.outstanding.insert(operation, op);
            }
            if let Some(wake) = wake {
                state.wakes.insert(operation, wake);
            }
            (
                operation,
                state.park_operations && state.wakes.contains_key(&operation),
            )
        };
        if park {
            asyncrt::park_current_blocking_lane();
        }
        operation
    }

    fn finish_locked(state: &mut ModelState, operation: u64, result: &io::Result<()>) {
        state.outstanding.remove(&operation);
        state.wakes.remove(&operation);
        state.released.remove(&operation);
        let sequence = state.next_sequence;
        state.push(FsEvent::Complete {
            sequence,
            operation,
            success: result.is_ok(),
            error_kind: result
                .as_ref()
                .err()
                .map(|error| format!("{:?}", error.kind())),
        });
    }

    fn finish(&self, operation: u64, result: &io::Result<()>) {
        let mut state = self.state.lock().unwrap();
        Self::finish_locked(&mut state, operation, result);
    }

    fn complete_mutation(&self, operation: u64, op: &FsOperation, result: &io::Result<()>) {
        // The mutable image and the completion record share one critical
        // section. The checker folds mutations in completion order, so a
        // second released host call must not interleave between these writes.
        let mut state = self.state.lock().unwrap();
        if result.is_ok() {
            apply_model_operation(&mut state, op);
        }
        Self::finish_locked(&mut state, operation, result);
    }

    fn set_parking(&self, enabled: bool) {
        self.state.lock().unwrap().park_operations = enabled;
    }

    fn arm_sabotage(&self, sabotage: ModelSabotage) {
        self.state.lock().unwrap().sabotages.insert(sabotage);
    }

    fn release(&self, operation: u64) {
        let wake = {
            let mut state = self.state.lock().unwrap();
            assert!(state.released.insert(operation));
            state
                .wakes
                .get(&operation)
                .cloned()
                .expect("filesystem operation has no parked lane")
        };
        wake.wake();
    }

    fn outstanding(&self) -> Vec<(u64, FsOperation)> {
        self.state
            .lock()
            .unwrap()
            .outstanding
            .iter()
            .map(|(id, op)| (*id, op.clone()))
            .collect()
    }

    fn events(&self) -> Vec<FsEvent> {
        self.state.lock().unwrap().events.clone()
    }

    fn initial_image(&self) -> CrashImage {
        self.state.lock().unwrap().initial.clone()
    }

    fn crash_image(&self, kind: CrashKind) -> CrashImage {
        let state = self.state.lock().unwrap();
        match kind {
            CrashKind::Kill => state.images.visible.clone().without_shm(),
            CrashKind::Power => reachable_image(&state.images.durable).without_shm(),
        }
    }

    fn trace_hash(&self) -> String {
        let state = self.state.lock().unwrap();
        let mut hasher = Sha256::new();
        hasher.update(DESIGN_SHA.as_bytes());
        for event in &state.events {
            hasher.update(serde_json::to_vec(event).unwrap());
        }
        for (kind, image) in [
            (b"visible".as_slice(), &state.images.visible),
            (b"durable".as_slice(), &state.images.durable),
        ] {
            hasher.update(kind);
            hash_image(&mut hasher, image);
        }
        hex_digest(hasher.finalize().as_slice())
    }
}

struct ModelFile {
    model: FsModel,
    inner: HostFile,
    path: String,
    handle: u64,
    offset: usize,
}

impl HostFileIo for ModelFile {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let op = FsOperation::HandleWrite {
            path: self.path.clone(),
            handle: self.handle,
            offset: self.offset,
            bytes: bytes.to_vec(),
        };
        let operation = self.model.begin(op.clone());
        let result = self.inner.write_all(bytes);
        self.model.complete_mutation(operation, &op, &result);
        if result.is_ok() {
            self.offset = self.offset.saturating_add(bytes.len());
        }
        result
    }

    fn read_exact_at(&mut self, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let op = FsOperation::HandleRead {
            path: self.path.clone(),
            handle: self.handle,
            offset,
            len,
        };
        let operation = self.model.begin(op);
        let result = self.inner.read_exact_at(offset, len);
        let unit = result.as_ref().map(|_| ()).map_err(clone_io_error);
        self.model.finish(operation, &unit);
        result
    }

    fn sync_all(&mut self) -> io::Result<()> {
        let op = FsOperation::HandleSync {
            path: self.path.clone(),
            handle: self.handle,
        };
        let operation = self.model.begin(op.clone());
        let result = self.inner.sync_all();
        self.model.complete_mutation(operation, &op, &result);
        result
    }
}

impl FileSystem for FsModel {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let key = self.key(path)?;
        let operation = self.begin(FsOperation::Read { path: key });
        let result = self.direct.read(path);
        let unit = result.as_ref().map(|_| ()).map_err(clone_io_error);
        self.finish(operation, &unit);
        result
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<HostDirEntry>> {
        let key = self.key(path)?;
        let operation = self.begin(FsOperation::ReadDir { path: key });
        let failure_kind = {
            let mut state = self.state.lock().unwrap();
            if state
                .sabotages
                .remove(&ModelSabotage::FailNextReadDirNotFound)
            {
                Some(io::ErrorKind::NotFound)
            } else if state.sabotages.remove(&ModelSabotage::FailNextReadDir)
                || state
                    .sabotages
                    .contains(&ModelSabotage::FailEveryReadDir)
            {
                Some(io::ErrorKind::Other)
            } else {
                None
            }
        };
        let result = match failure_kind {
            Some(kind) => Err(io::Error::new(kind, "injected read_dir failure")),
            None => self.direct.read_dir(path),
        };
        let unit = result.as_ref().map(|_| ()).map_err(clone_io_error);
        self.finish(operation, &unit);
        result
    }

    fn metadata(&self, path: &Path) -> io::Result<HostMetadata> {
        let key = self.key(path)?;
        let operation = self.begin(FsOperation::Metadata { path: key });
        let fail = self
            .state
            .lock()
            .unwrap()
            .sabotages
            .remove(&ModelSabotage::FailNextMetadata);
        let result = if fail {
            Err(io::Error::other("injected metadata failure"))
        } else {
            self.direct.metadata(path).map(|mut metadata| {
                metadata.modified_unix_millis = 1_800_000_000_000;
                metadata
            })
        };
        let unit = result.as_ref().map(|_| ()).map_err(clone_io_error);
        self.finish(operation, &unit);
        result
    }

    fn create(&self, path: &Path) -> io::Result<HostFile> {
        let key = self.key(path)?;
        let handle = self.next_handle();
        let op = FsOperation::Create {
            path: key.clone(),
            handle,
        };
        let operation = self.begin(op.clone());
        let result = self.direct.create(path);
        let unit = result.as_ref().map(|_| ()).map_err(clone_io_error);
        self.complete_mutation(operation, &op, &unit);
        result.map(|inner| {
            HostFile::from_io(ModelFile {
                model: self.clone(),
                inner,
                path: key,
                handle,
                offset: 0,
            })
        })
    }

    fn open(&self, path: &Path) -> io::Result<HostFile> {
        let key = self.key(path)?;
        let handle = self.next_handle();
        let op = FsOperation::Open {
            path: key.clone(),
            handle,
        };
        let operation = self.begin(op);
        let result = self.direct.open(path);
        let unit = result.as_ref().map(|_| ()).map_err(clone_io_error);
        self.finish(operation, &unit);
        result.map(|inner| {
            HostFile::from_io(ModelFile {
                model: self.clone(),
                inner,
                path: key,
                handle,
                offset: 0,
            })
        })
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let op = FsOperation::Write {
            path: self.key(path)?,
            bytes: bytes.to_vec(),
        };
        let operation = self.begin(op.clone());
        let result = self.direct.write(path, bytes);
        self.complete_mutation(operation, &op, &result);
        result
    }

    fn sync_all(&self, path: &Path) -> io::Result<()> {
        let op = FsOperation::SyncAll {
            path: self.key(path)?,
        };
        let operation = self.begin(op.clone());
        let result = self.direct.sync_all(path);
        self.complete_mutation(operation, &op, &result);
        result
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let op = FsOperation::Rename {
            from: self.key(from)?,
            to: self.key(to)?,
        };
        let operation = self.begin(op.clone());
        let result = self.direct.rename(from, to);
        self.complete_mutation(operation, &op, &result);
        result
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let op = FsOperation::RemoveFile {
            path: self.key(path)?,
        };
        let operation = self.begin(op.clone());
        let fail = self.state.lock().unwrap().sabotages.remove(
            &ModelSabotage::FailNextRemoveFilePermissionDenied,
        );
        let result = if fail {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected remove_file failure",
            ))
        } else {
            self.direct.remove_file(path)
        };
        self.complete_mutation(operation, &op, &result);
        result
    }

    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        let op = FsOperation::RemoveDirAll {
            path: self.key(path)?,
        };
        let operation = self.begin(op.clone());
        let result = self.direct.remove_dir_all(path);
        self.complete_mutation(operation, &op, &result);
        result
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        let op = FsOperation::CreateDirAll {
            path: self.key(path)?,
        };
        let operation = self.begin(op.clone());
        let result = self.direct.create_dir_all(path);
        self.complete_mutation(operation, &op, &result);
        result
    }
}

fn clone_io_error(error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), error.to_string())
}

fn parent(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|parent| {
            let text = parent.to_string_lossy().replace('\\', "/");
            if text.is_empty() {
                ".".to_string()
            } else {
                text
            }
        })
        .unwrap_or_else(|| ".".to_string())
}

fn child_of(path: &str, directory: &str) -> bool {
    path != "." && parent(path) == directory
}

fn ensure_visible_directories(image: &mut CrashImage, path: &str) {
    let mut current = Path::new(path);
    loop {
        let text = current.to_string_lossy().replace('\\', "/");
        image.directories.insert(if text.is_empty() {
            ".".to_string()
        } else {
            text
        });
        let Some(next) = current.parent() else { break };
        if next == current {
            break;
        }
        current = next;
        if current.as_os_str().is_empty() {
            image.directories.insert(".".to_string());
            break;
        }
    }
}

fn apply_bytes(image: &mut BTreeMap<String, Vec<u8>>, path: &str, offset: usize, bytes: &[u8]) {
    let file = image.entry(path.to_string()).or_default();
    let end = offset.saturating_add(bytes.len());
    if file.len() < end {
        file.resize(end, 0);
    }
    file[offset..end].copy_from_slice(bytes);
}

fn move_path(image: &mut CrashImage, from: &str, to: &str) {
    if let Some(bytes) = image.files.remove(from) {
        image.files.insert(to.to_string(), bytes);
        return;
    }
    let prefix = format!("{from}/");
    let moved_files: Vec<_> = image
        .files
        .keys()
        .filter(|path| path.starts_with(&prefix))
        .cloned()
        .collect();
    for old in moved_files {
        let suffix = &old[from.len()..];
        let bytes = image.files.remove(&old).unwrap();
        image.files.insert(format!("{to}{suffix}"), bytes);
    }
    let moved_dirs: Vec<_> = image
        .directories
        .iter()
        .filter(|path| *path == from || path.starts_with(&prefix))
        .cloned()
        .collect();
    for old in moved_dirs {
        image.directories.remove(&old);
        let suffix = &old[from.len()..];
        image.directories.insert(format!("{to}{suffix}"));
    }
}

fn remove_tree(image: &mut CrashImage, path: &str) {
    let prefix = format!("{path}/");
    image
        .files
        .retain(|candidate, _| candidate != path && !candidate.starts_with(&prefix));
    image
        .directories
        .retain(|candidate| candidate != path && !candidate.starts_with(&prefix));
}

fn directory_is_reachable(image: &CrashImage, directory: &str) -> bool {
    let mut current = directory.to_string();
    loop {
        if !image.directories.contains(&current) {
            return false;
        }
        if current == "." {
            return true;
        }
        current = parent(&current);
    }
}

fn reachable_image(image: &CrashImage) -> CrashImage {
    CrashImage {
        directories: image
            .directories
            .iter()
            .filter(|path| directory_is_reachable(image, path))
            .cloned()
            .collect(),
        files: image
            .files
            .iter()
            .filter(|(path, _)| directory_is_reachable(image, &parent(path)))
            .map(|(path, bytes)| (path.clone(), bytes.clone()))
            .collect(),
    }
}

fn sync_directory(images: &mut ImageState, directory: &str) {
    let durable_files: Vec<_> = images
        .durable
        .files
        .keys()
        .filter(|path| child_of(path, directory))
        .cloned()
        .collect();
    for path in durable_files {
        if !images.visible.files.contains_key(&path) {
            images.durable.files.remove(&path);
        }
    }
    let durable_dirs: Vec<_> = images
        .durable
        .directories
        .iter()
        .filter(|path| child_of(path, directory))
        .cloned()
        .collect();
    for path in durable_dirs {
        if !images.visible.directories.contains(&path) {
            remove_tree(&mut images.durable, &path);
        }
    }
    for path in images
        .visible
        .directories
        .iter()
        .filter(|path| child_of(path, directory))
    {
        images.durable.directories.insert(path.clone());
    }
    for (path, visible) in images
        .visible
        .files
        .iter()
        .filter(|(path, _)| child_of(path, directory))
    {
        if let Some(synced) = images.synced_files.get(path) {
            images.durable.files.insert(path.clone(), synced.clone());
        } else if !images.durable.files.contains_key(path) {
            images.durable.files.insert(path.clone(), Vec::new());
        } else {
            let _ = visible;
        }
    }
}

fn apply_model_operation(state: &mut ModelState, op: &FsOperation) {
    match op {
        FsOperation::Create { path, .. } => {
            state.images.visible.files.insert(path.clone(), Vec::new());
            state.images.synced_files.remove(path);
        }
        FsOperation::HandleWrite {
            path,
            offset,
            bytes,
            ..
        } => {
            apply_bytes(&mut state.images.visible.files, path, *offset, bytes);
            state.images.synced_files.remove(path);
        }
        FsOperation::Write { path, bytes } => {
            state
                .images
                .visible
                .files
                .insert(path.clone(), bytes.clone());
            state.images.synced_files.remove(path);
        }
        FsOperation::HandleSync { path, .. } => {
            if state.sabotages.contains(&ModelSabotage::IgnoreFileSync) {
                return;
            }
            if let Some(bytes) = state.images.visible.files.get(path).cloned() {
                state
                    .images
                    .synced_files
                    .insert(path.clone(), bytes.clone());
                if state.images.durable.files.contains_key(path) {
                    state.images.durable.files.insert(path.clone(), bytes);
                }
            }
        }
        FsOperation::SyncAll { path } => {
            if state.images.visible.directories.contains(path) {
                sync_directory(&mut state.images, path);
                if state
                    .sabotages
                    .contains(&ModelSabotage::PersistSyncedDirectorySelf)
                {
                    state.images.durable.directories.insert(path.clone());
                }
            } else if !state.sabotages.contains(&ModelSabotage::IgnoreFileSync) {
                if let Some(bytes) = state.images.visible.files.get(path).cloned() {
                    state
                        .images
                        .synced_files
                        .insert(path.clone(), bytes.clone());
                    if state.images.durable.files.contains_key(path) {
                        state.images.durable.files.insert(path.clone(), bytes);
                    }
                }
            }
        }
        FsOperation::Rename { from, to } => {
            move_path(&mut state.images.visible, from, to);
            if let Some(bytes) = state.images.synced_files.remove(from) {
                state.images.synced_files.insert(to.clone(), bytes);
            }
        }
        FsOperation::RemoveFile { path } => {
            state.images.visible.files.remove(path);
            state.images.synced_files.remove(path);
        }
        FsOperation::RemoveDirAll { path } => {
            remove_tree(&mut state.images.visible, path);
            let prefix = format!("{path}/");
            state
                .images
                .synced_files
                .retain(|candidate, _| candidate != path && !candidate.starts_with(&prefix));
        }
        FsOperation::CreateDirAll { path } => {
            ensure_visible_directories(&mut state.images.visible, path);
        }
        FsOperation::Read { .. }
        | FsOperation::ReadDir { .. }
        | FsOperation::Metadata { .. }
        | FsOperation::Open { .. }
        | FsOperation::HandleRead { .. } => {}
    }
}

fn scan_image(root: &Path) -> io::Result<CrashImage> {
    fn visit(root: &Path, path: &Path, image: &mut CrashImage) -> io::Result<()> {
        let key = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        image
            .directories
            .insert(if key.is_empty() { ".".to_string() } else { key });
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            let child = entry.path();
            if entry.file_type()?.is_dir() {
                visit(root, &child, image)?;
            } else {
                let key = child
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                image.files.insert(key, std::fs::read(child)?);
            }
        }
        Ok(())
    }
    let mut image = CrashImage::default();
    visit(root, root, &mut image)?;
    Ok(image)
}

fn hash_image(hasher: &mut Sha256, image: &CrashImage) {
    for directory in &image.directories {
        hasher.update(b"dir");
        hasher.update(directory.as_bytes());
    }
    for (path, bytes) in &image.files {
        hasher.update(b"file");
        hasher.update(path.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
}

fn hex_digest(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheckerSabotage {
    TreatRenameAsDurable,
    IgnoreDirectoryBarrier,
    SerializeOutstandingById,
}

#[derive(Clone)]
struct OracleState {
    images: ImageState,
    outstanding: BTreeMap<u64, FsOperation>,
    handles: BTreeMap<u64, String>,
}

/// The harness supplies the initial and candidate images. The checker derives
/// every later image, open handle, and outstanding operation only from the
/// append-only operation log.
struct LegalImageChecker {
    initial: CrashImage,
    events: Vec<FsEvent>,
    sabotage: Option<CheckerSabotage>,
}

impl LegalImageChecker {
    fn new(initial: CrashImage, events: Vec<FsEvent>) -> Self {
        Self {
            initial,
            events,
            sabotage: None,
        }
    }

    fn with_sabotage(mut self, sabotage: CheckerSabotage) -> Self {
        self.sabotage = Some(sabotage);
        self
    }

    fn fold(&self) -> Result<OracleState, String> {
        let mut state = OracleState {
            images: ImageState {
                visible: self.initial.clone(),
                durable: self.initial.clone(),
                synced_files: BTreeMap::new(),
            },
            outstanding: BTreeMap::new(),
            handles: BTreeMap::new(),
        };
        let mut claimed_handles = BTreeSet::new();
        let mut previous = None;
        for event in &self.events {
            if let Some(previous) = previous {
                if event.sequence() <= previous {
                    return Err(format!(
                        "filesystem sequence regressed: {previous} then {}",
                        event.sequence()
                    ));
                }
            }
            previous = Some(event.sequence());
            match event {
                FsEvent::Begin { operation, op, .. } => {
                    match op {
                        FsOperation::Create { handle, .. } | FsOperation::Open { handle, .. } => {
                            if !claimed_handles.insert(*handle) {
                                return Err(format!("duplicate filesystem handle {handle}"));
                            }
                        }
                        FsOperation::HandleWrite { path, handle, .. }
                        | FsOperation::HandleRead { path, handle, .. }
                        | FsOperation::HandleSync { path, handle } => {
                            let opened = state.handles.get(handle).ok_or_else(|| {
                                format!("filesystem operation names unknown handle {handle}")
                            })?;
                            if opened != path {
                                return Err(format!(
                                    "filesystem handle {handle} path mismatch: opened {opened}, used {path}"
                                ));
                            }
                        }
                        _ => {}
                    }
                    if state.outstanding.insert(*operation, op.clone()).is_some() {
                        return Err(format!("duplicate filesystem operation {operation}"));
                    }
                }
                FsEvent::Complete {
                    operation,
                    success,
                    error_kind,
                    ..
                } => {
                    match (*success, error_kind) {
                        (true, None) | (false, Some(_)) => {}
                        (true, Some(error)) => {
                            return Err(format!(
                                "successful filesystem operation {operation} recorded error {error}"
                            ));
                        }
                        (false, None) => {
                            return Err(format!(
                                "failed filesystem operation {operation} has no error kind"
                            ));
                        }
                    }
                    let op = state
                        .outstanding
                        .remove(operation)
                        .ok_or_else(|| format!("completion without begin for {operation}"))?;
                    if *success {
                        if let FsOperation::Create { path, handle }
                        | FsOperation::Open { path, handle } = &op
                        {
                            state.handles.insert(*handle, path.clone());
                        }
                        oracle_apply_completed(&mut state.images, &op, self.sabotage);
                    }
                }
            }
        }
        Ok(state)
    }

    fn check(&self, kind: CrashKind, candidate: &CrashImage) -> Result<(), String> {
        let candidate = candidate.clone().without_shm();
        let folded = self.fold()?;
        if folded.outstanding.len() > 8
            && folded.outstanding.values().all(|op| {
                matches!(
                    op,
                    FsOperation::Write { .. } | FsOperation::HandleWrite { .. }
                )
            })
        {
            if kind == CrashKind::Power && folded.images.visible != folded.images.durable {
                return Err(
                    "the large-lane power shortcut requires synchronized visible and durable baselines"
                        .to_string(),
                );
            }
            return check_independent_outstanding_writes(kind, &folded, &candidate);
        }
        let legal = oracle_legal_images(kind, folded, self.sabotage);
        if legal.contains(&candidate) {
            Ok(())
        } else {
            Err(format!(
                "illegal {kind:?} image: candidate={:?}, legal={:?}",
                manifest(&candidate),
                legal.iter().map(manifest).collect::<Vec<_>>()
            ))
        }
    }
}

fn oracle_apply_completed(
    images: &mut ImageState,
    op: &FsOperation,
    sabotage: Option<CheckerSabotage>,
) {
    match op {
        FsOperation::Create { path, .. } => {
            images.visible.files.insert(path.clone(), Vec::new());
            images.synced_files.remove(path);
        }
        FsOperation::HandleWrite {
            path,
            offset,
            bytes,
            ..
        } => {
            oracle_apply_bytes(&mut images.visible.files, path, *offset, bytes);
            images.synced_files.remove(path);
        }
        FsOperation::Write { path, bytes } => {
            images.visible.files.insert(path.clone(), bytes.clone());
            images.synced_files.remove(path);
        }
        FsOperation::HandleSync { path, .. } => oracle_sync_file(images, path),
        FsOperation::SyncAll { path } => {
            if images.visible.directories.contains(path) {
                if sabotage != Some(CheckerSabotage::IgnoreDirectoryBarrier) {
                    oracle_sync_directory(images, path);
                }
            } else {
                oracle_sync_file(images, path);
            }
        }
        FsOperation::Rename { from, to } => {
            oracle_move_path(&mut images.visible, from, to);
            if let Some(bytes) = images.synced_files.remove(from) {
                images.synced_files.insert(to.clone(), bytes);
            }
            if sabotage == Some(CheckerSabotage::TreatRenameAsDurable) {
                oracle_move_path(&mut images.durable, from, to);
                if !images.durable.files.contains_key(to) {
                    if let Some(bytes) = images.visible.files.get(to) {
                        images.durable.files.insert(to.clone(), bytes.clone());
                    }
                }
            }
        }
        FsOperation::RemoveFile { path } => {
            images.visible.files.remove(path);
            images.synced_files.remove(path);
        }
        FsOperation::RemoveDirAll { path } => {
            oracle_remove_tree(&mut images.visible, path);
            let prefix = format!("{path}/");
            images
                .synced_files
                .retain(|candidate, _| candidate != path && !candidate.starts_with(&prefix));
        }
        FsOperation::CreateDirAll { path } => oracle_ensure_directories(&mut images.visible, path),
        FsOperation::Read { .. }
        | FsOperation::ReadDir { .. }
        | FsOperation::Metadata { .. }
        | FsOperation::Open { .. }
        | FsOperation::HandleRead { .. } => {}
    }
}

fn oracle_apply_bytes(
    files: &mut BTreeMap<String, Vec<u8>>,
    path: &str,
    offset: usize,
    bytes: &[u8],
) {
    let current = files.entry(path.to_string()).or_default();
    let end = offset.saturating_add(bytes.len());
    if current.len() < end {
        current.resize(end, 0);
    }
    current[offset..end].copy_from_slice(bytes);
}

fn oracle_ensure_directories(image: &mut CrashImage, path: &str) {
    let mut cursor = Some(Path::new(path));
    while let Some(current) = cursor {
        let text = current.to_string_lossy().replace('\\', "/");
        image.directories.insert(if text.is_empty() {
            ".".to_string()
        } else {
            text
        });
        if current.as_os_str().is_empty() {
            break;
        }
        cursor = current.parent();
    }
    image.directories.insert(".".to_string());
}

fn oracle_parent(path: &str) -> String {
    let text = Path::new(path)
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .to_string_lossy()
        .replace('\\', "/");
    if text.is_empty() {
        ".".to_string()
    } else {
        text
    }
}

fn oracle_direct_child(path: &str, directory: &str) -> bool {
    path != "." && oracle_parent(path) == directory
}

fn oracle_move_path(image: &mut CrashImage, from: &str, to: &str) {
    if let Some(bytes) = image.files.remove(from) {
        image.files.insert(to.to_string(), bytes);
        return;
    }
    let prefix = format!("{from}/");
    let files: Vec<_> = image
        .files
        .keys()
        .filter(|path| path.starts_with(&prefix))
        .cloned()
        .collect();
    for old in files {
        let bytes = image.files.remove(&old).unwrap();
        image
            .files
            .insert(format!("{to}{}", &old[from.len()..]), bytes);
    }
    let directories: Vec<_> = image
        .directories
        .iter()
        .filter(|path| *path == from || path.starts_with(&prefix))
        .cloned()
        .collect();
    for old in directories {
        image.directories.remove(&old);
        image
            .directories
            .insert(format!("{to}{}", &old[from.len()..]));
    }
}

fn oracle_remove_tree(image: &mut CrashImage, path: &str) {
    let prefix = format!("{path}/");
    image
        .files
        .retain(|candidate, _| candidate != path && !candidate.starts_with(&prefix));
    image
        .directories
        .retain(|candidate| candidate != path && !candidate.starts_with(&prefix));
}

fn oracle_sync_file(images: &mut ImageState, path: &str) {
    if let Some(bytes) = images.visible.files.get(path).cloned() {
        images.synced_files.insert(path.to_string(), bytes.clone());
        if images.durable.files.contains_key(path) {
            images.durable.files.insert(path.to_string(), bytes);
        }
    }
}

fn oracle_sync_directory(images: &mut ImageState, directory: &str) {
    let old_files: Vec<_> = images
        .durable
        .files
        .keys()
        .filter(|path| oracle_direct_child(path, directory))
        .cloned()
        .collect();
    for path in old_files {
        if !images.visible.files.contains_key(&path) {
            images.durable.files.remove(&path);
        }
    }
    let old_dirs: Vec<_> = images
        .durable
        .directories
        .iter()
        .filter(|path| oracle_direct_child(path, directory))
        .cloned()
        .collect();
    for path in old_dirs {
        if !images.visible.directories.contains(&path) {
            oracle_remove_tree(&mut images.durable, &path);
        }
    }
    for path in images
        .visible
        .directories
        .iter()
        .filter(|path| oracle_direct_child(path, directory))
    {
        images.durable.directories.insert(path.clone());
    }
    for path in images
        .visible
        .files
        .keys()
        .filter(|path| oracle_direct_child(path, directory))
    {
        if let Some(bytes) = images.synced_files.get(path) {
            images.durable.files.insert(path.clone(), bytes.clone());
        } else {
            images.durable.files.entry(path.clone()).or_default();
        }
    }
}

fn oracle_legal_images(
    kind: CrashKind,
    folded: OracleState,
    sabotage: Option<CheckerSabotage>,
) -> BTreeSet<CrashImage> {
    let states = if sabotage == Some(CheckerSabotage::SerializeOutstandingById) {
        oracle_serialized_outstanding_states(kind, folded.images, &folded.outstanding)
    } else {
        oracle_partial_order_states(kind, folded.images, &folded.outstanding)
    };
    let mut images = BTreeSet::new();
    for state in states {
        match kind {
            CrashKind::Kill => {
                images.insert(state.visible.without_shm());
            }
            CrashKind::Power => {
                images.insert(reachable_image(&state.durable).without_shm());
                for image in oracle_power_writeback_images(&state) {
                    images.insert(reachable_image(&image).without_shm());
                }
            }
        }
    }
    images
}

fn oracle_serialized_outstanding_states(
    kind: CrashKind,
    initial: ImageState,
    outstanding: &BTreeMap<u64, FsOperation>,
) -> BTreeSet<ImageState> {
    let mut states = BTreeSet::from([initial]);
    for op in outstanding.values() {
        let mut next = BTreeSet::new();
        for state in states {
            next.insert(state.clone());
            next.extend(oracle_outstanding_outcomes(kind, &state, op));
        }
        states = next;
    }
    states
}

fn oracle_partial_order_states(
    kind: CrashKind,
    initial: ImageState,
    outstanding: &BTreeMap<u64, FsOperation>,
) -> BTreeSet<ImageState> {
    fn visit(
        kind: CrashKind,
        state: ImageState,
        remaining: Vec<(u64, FsOperation)>,
        seen: &mut BTreeSet<(ImageState, Vec<u64>)>,
        images: &mut BTreeSet<ImageState>,
    ) {
        let identity = remaining.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        if !seen.insert((state.clone(), identity)) {
            return;
        }
        images.insert(state.clone());
        for index in 0..remaining.len() {
            let mut later = remaining.clone();
            let (_, op) = later.remove(index);
            for outcome in oracle_outstanding_outcomes(kind, &state, &op) {
                visit(kind, outcome, later.clone(), seen, images);
            }
        }
    }

    let mut images = BTreeSet::new();
    let mut seen = BTreeSet::new();
    visit(
        kind,
        initial,
        outstanding
            .iter()
            .map(|(id, op)| (*id, op.clone()))
            .collect(),
        &mut seen,
        &mut images,
    );
    images
}

fn oracle_outstanding_outcomes(
    kind: CrashKind,
    state: &ImageState,
    op: &FsOperation,
) -> Vec<ImageState> {
    let mut outcomes = Vec::new();
    let mut full = state.clone();
    match op {
        FsOperation::Create { path, .. } => {
            full.visible.files.insert(path.clone(), Vec::new());
            full.synced_files.remove(path);
            outcomes.push(full);
        }
        FsOperation::HandleWrite {
            path,
            offset,
            bytes,
            ..
        } => {
            for count in partial_counts(bytes.len()) {
                let mut partial = state.clone();
                oracle_apply_bytes(&mut partial.visible.files, path, *offset, &bytes[..count]);
                partial.synced_files.remove(path);
                outcomes.push(partial);
            }
        }
        FsOperation::Write { path, bytes } => {
            for count in partial_counts(bytes.len()) {
                let mut partial = state.clone();
                partial
                    .visible
                    .files
                    .insert(path.clone(), bytes[..count].to_vec());
                partial.synced_files.remove(path);
                outcomes.push(partial);
            }
        }
        FsOperation::HandleSync { path, .. } => {
            oracle_sync_file(&mut full, path);
            outcomes.push(full);
        }
        FsOperation::SyncAll { path } => {
            if full.visible.directories.contains(path) {
                oracle_sync_directory(&mut full, path);
            } else {
                oracle_sync_file(&mut full, path);
            }
            outcomes.push(full);
        }
        FsOperation::Rename { from, to } => {
            oracle_move_path(&mut full.visible, from, to);
            if let Some(bytes) = full.synced_files.remove(from) {
                full.synced_files.insert(to.clone(), bytes);
            }
            outcomes.push(full);
        }
        FsOperation::RemoveFile { path } => {
            full.visible.files.remove(path);
            full.synced_files.remove(path);
            outcomes.push(full);
        }
        FsOperation::RemoveDirAll { path } => {
            oracle_remove_tree(&mut full.visible, path);
            outcomes.push(full);
        }
        FsOperation::CreateDirAll { path } => {
            oracle_ensure_directories(&mut full.visible, path);
            outcomes.push(full);
        }
        FsOperation::Read { .. }
        | FsOperation::ReadDir { .. }
        | FsOperation::Metadata { .. }
        | FsOperation::Open { .. }
        | FsOperation::HandleRead { .. } => {}
    }
    if kind == CrashKind::Power {
        for outcome in &mut outcomes {
            // A mutation can become visible before power loss, but only an
            // independently completed barrier changes the durable namespace.
            // The writeback alternatives below account for torn file bytes.
            let _ = &outcome.durable;
        }
    }
    outcomes
}

fn oracle_power_writeback_images(state: &ImageState) -> Vec<CrashImage> {
    let mut images = BTreeSet::from([state.durable.clone()]);
    for (path, visible) in &state.visible.files {
        let Some(durable) = state.durable.files.get(path) else {
            continue;
        };
        if durable == visible {
            continue;
        }
        let mut next = images.clone();
        for image in &images {
            for count in partial_counts(visible.len()) {
                let mut candidate = image.clone();
                candidate
                    .files
                    .insert(path.clone(), visible[..count].to_vec());
                next.insert(candidate);
            }
        }
        images = next;
    }
    images.into_iter().collect()
}

fn partial_counts(len: usize) -> Vec<usize> {
    (0..=len).collect()
}

fn check_independent_outstanding_writes(
    kind: CrashKind,
    folded: &OracleState,
    candidate: &CrashImage,
) -> Result<(), String> {
    let baseline = match kind {
        CrashKind::Kill => &folded.images.visible,
        CrashKind::Power => &folded.images.durable,
    };
    if candidate.directories != baseline.directories {
        return Err("an independent write changed the directory set".to_string());
    }
    let mut affected = BTreeSet::new();
    for op in folded.outstanding.values() {
        let path = match op {
            FsOperation::Write { path, .. } | FsOperation::HandleWrite { path, .. } => path,
            _ => unreachable!(),
        };
        if !affected.insert(path.clone()) {
            return Err(format!("large outstanding write set overlaps at {path}"));
        }
    }
    if let Some(path) = candidate
        .files
        .keys()
        .find(|path| !baseline.files.contains_key(*path) && !affected.contains(*path))
    {
        return Err(format!(
            "independent write candidate contains unmodeled file {path}"
        ));
    }
    for (path, bytes) in &baseline.files {
        if !affected.contains(path) && candidate.files.get(path) != Some(bytes) {
            return Err(format!("unaffected file {path} changed"));
        }
    }
    for op in folded.outstanding.values() {
        let (path, allowed) = match op {
            FsOperation::Write { path, bytes } => {
                let mut allowed = BTreeSet::new();
                if let Some(old) = baseline.files.get(path) {
                    allowed.insert(old.clone());
                }
                if kind == CrashKind::Kill || baseline.files.contains_key(path) {
                    for count in partial_counts(bytes.len()) {
                        allowed.insert(bytes[..count].to_vec());
                    }
                }
                (path, allowed)
            }
            FsOperation::HandleWrite {
                path,
                offset,
                bytes,
                ..
            } => {
                let mut allowed = BTreeSet::new();
                let old = baseline.files.get(path).cloned().unwrap_or_default();
                allowed.insert(old.clone());
                if kind == CrashKind::Kill || baseline.files.contains_key(path) {
                    for count in partial_counts(bytes.len()) {
                        let mut map = BTreeMap::from([(path.clone(), old.clone())]);
                        oracle_apply_bytes(&mut map, path, *offset, &bytes[..count]);
                        allowed.insert(map.remove(path).unwrap());
                    }
                }
                (path, allowed)
            }
            _ => unreachable!(),
        };
        match candidate.files.get(path) {
            Some(bytes) if allowed.contains(bytes) => {}
            None if !baseline.files.contains_key(path) => {}
            actual => {
                return Err(format!(
                    "illegal partial outcome for {path}: {actual:?}, allowed={allowed:?}"
                ));
            }
        }
    }
    Ok(())
}

fn manifest(image: &CrashImage) -> BTreeMap<String, (usize, String)> {
    image
        .files
        .iter()
        .map(|(path, bytes)| {
            (
                path.clone(),
                (bytes.len(), hex_digest(Sha256::digest(bytes).as_slice())),
            )
        })
        .collect()
}

#[derive(Clone)]
enum SqlMutation {
    Write { offset: usize, bytes: Vec<u8> },
    Truncate { size: usize },
}

#[derive(Clone, Default)]
struct SqlFile {
    visible: Option<Vec<u8>>,
    durable: Option<Vec<u8>>,
    pending: Vec<SqlMutation>,
}

struct SqliteLogChecker {
    visible: BTreeMap<String, Vec<u8>>,
    durable: BTreeMap<String, Vec<u8>>,
    paths: BTreeSet<String>,
}

impl SqliteLogChecker {
    fn from_log(events: &[PersistenceEvent]) -> Result<Self, String> {
        let mut files: BTreeMap<String, SqlFile> = BTreeMap::new();
        let mut writes: BTreeMap<u64, (String, usize, Vec<u8>)> = BTreeMap::new();
        let mut paths = BTreeSet::new();
        let mut previous = None;
        for event in events {
            if let Some(previous) = previous {
                if event.sequence() <= previous {
                    return Err(format!(
                        "SQLite persistence sequence regressed: {previous} then {}",
                        event.sequence()
                    ));
                }
            }
            previous = Some(event.sequence());
            match event {
                PersistenceEvent::Initial { path, bytes, .. } => {
                    paths.insert(path.clone());
                    if files
                        .insert(
                            path.clone(),
                            SqlFile {
                                visible: Some(bytes.clone()),
                                durable: Some(bytes.clone()),
                                pending: Vec::new(),
                            },
                        )
                        .is_some()
                    {
                        return Err(format!("duplicate SQLite initial image for {path}"));
                    }
                }
                PersistenceEvent::Write {
                    sequence,
                    path,
                    offset,
                    accepted,
                    ..
                } => {
                    paths.insert(path.clone());
                    if accepted.is_empty() {
                        continue;
                    }
                    let offset = usize::try_from(*offset)
                        .map_err(|_| format!("SQLite offset does not fit usize: {offset}"))?;
                    let file = files
                        .get_mut(path)
                        .ok_or_else(|| format!("SQLite write before initial image for {path}"))?;
                    sql_apply_write(&mut file.visible, offset, accepted);
                    file.pending.push(SqlMutation::Write {
                        offset,
                        bytes: accepted.clone(),
                    });
                    writes.insert(*sequence, (path.clone(), offset, accepted.clone()));
                }
                PersistenceEvent::Truncate {
                    path, size, result, ..
                } if *result == rusqlite::ffi::SQLITE_OK => {
                    paths.insert(path.clone());
                    let size = usize::try_from(*size)
                        .map_err(|_| format!("SQLite size does not fit usize: {size}"))?;
                    let file = files.get_mut(path).ok_or_else(|| {
                        format!("SQLite truncate before initial image for {path}")
                    })?;
                    sql_apply_truncate(&mut file.visible, size);
                    file.pending.push(SqlMutation::Truncate { size });
                }
                PersistenceEvent::Truncate { path, .. } => {
                    paths.insert(path.clone());
                }
                PersistenceEvent::Sync { path, result, .. }
                    if *result == rusqlite::ffi::SQLITE_OK =>
                {
                    paths.insert(path.clone());
                    let file = files
                        .get_mut(path)
                        .ok_or_else(|| format!("SQLite sync before initial image for {path}"))?;
                    for mutation in std::mem::take(&mut file.pending) {
                        match mutation {
                            SqlMutation::Write { offset, bytes, .. } => {
                                sql_apply_write(&mut file.durable, offset, &bytes)
                            }
                            SqlMutation::Truncate { size } => {
                                sql_apply_truncate(&mut file.durable, size)
                            }
                        }
                    }
                }
                PersistenceEvent::Sync { path, .. } => {
                    paths.insert(path.clone());
                }
                PersistenceEvent::Persist {
                    path,
                    write_sequence,
                    start,
                    len,
                    ..
                } => {
                    paths.insert(path.clone());
                    let (write_path, offset, bytes) =
                        writes.get(write_sequence).ok_or_else(|| {
                            format!("SQLite persist names unknown write {write_sequence}")
                        })?;
                    if write_path != path {
                        return Err(format!("SQLite persist path mismatch for {write_sequence}"));
                    }
                    let end = start
                        .checked_add(*len)
                        .filter(|end| *end <= bytes.len())
                        .ok_or_else(|| format!("SQLite persist range exceeds {write_sequence}"))?;
                    sql_apply_write(
                        &mut files.get_mut(path).unwrap().durable,
                        offset.saturating_add(*start),
                        &bytes[*start..end],
                    );
                }
                PersistenceEvent::Delete { path, result, .. }
                    if *result == rusqlite::ffi::SQLITE_OK =>
                {
                    paths.insert(path.clone());
                    if let Some(file) = files.get_mut(path) {
                        file.visible = None;
                        file.durable = None;
                        file.pending.clear();
                    }
                }
                PersistenceEvent::Delete { path, .. } | PersistenceEvent::Open { path, .. } => {
                    paths.insert(path.clone());
                }
                PersistenceEvent::Callback { .. } => {}
            }
        }
        let visible = files
            .iter()
            .filter(|(path, _)| !path.ends_with("-shm"))
            .filter_map(|(path, file)| file.visible.clone().map(|bytes| (path.clone(), bytes)))
            .collect();
        let durable = files
            .into_iter()
            .filter(|(path, _)| !path.ends_with("-shm"))
            .filter_map(|(path, file)| file.durable.map(|bytes| (path, bytes)))
            .collect();
        Ok(Self {
            visible,
            durable,
            paths,
        })
    }

    fn expected(&self, kind: CrashKind) -> &BTreeMap<String, Vec<u8>> {
        match kind {
            CrashKind::Kill => &self.visible,
            CrashKind::Power => &self.durable,
        }
    }
}

fn sql_apply_write(image: &mut Option<Vec<u8>>, offset: usize, bytes: &[u8]) {
    let image = image.get_or_insert_with(Vec::new);
    let end = offset.saturating_add(bytes.len());
    if image.len() < end {
        image.resize(end, 0);
    }
    image[offset..end].copy_from_slice(bytes);
}

fn sql_apply_truncate(image: &mut Option<Vec<u8>>, size: usize) {
    image.get_or_insert_with(Vec::new).resize(size, 0);
}

struct CombinedChecker {
    filesystem: LegalImageChecker,
    sqlite: SqliteLogChecker,
}

impl CombinedChecker {
    fn new(
        initial: CrashImage,
        fs_events: Vec<FsEvent>,
        sqlite_events: &[PersistenceEvent],
    ) -> Result<Self, String> {
        Ok(Self {
            filesystem: LegalImageChecker::new(initial, fs_events),
            sqlite: SqliteLogChecker::from_log(sqlite_events)?,
        })
    }

    fn check(&self, kind: CrashKind, candidate: &CrashImage) -> Result<(), String> {
        let actual_sqlite: BTreeMap<_, _> = candidate
            .files
            .iter()
            .filter(|(path, _)| self.sqlite.paths.contains(*path) && !path.ends_with("-shm"))
            .map(|(path, bytes)| (path.clone(), bytes.clone()))
            .collect();
        if &actual_sqlite != self.sqlite.expected(kind) {
            return Err(format!(
                "illegal combined SQLite image: expected {:?}, got {:?}",
                image_file_manifest(self.sqlite.expected(kind)),
                image_file_manifest(&actual_sqlite)
            ));
        }
        let mut fs_candidate = candidate.clone();
        fs_candidate
            .files
            .retain(|path, _| !self.sqlite.paths.contains(path));
        self.filesystem.check(kind, &fs_candidate)
    }
}

fn image_file_manifest(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, (usize, String)> {
    files
        .iter()
        .map(|(path, bytes)| {
            (
                path.clone(),
                (bytes.len(), hex_digest(Sha256::digest(bytes).as_slice())),
            )
        })
        .collect()
}

fn combine_image(filesystem: CrashImage, sqlite: &BTreeMap<String, Vec<u8>>) -> CrashImage {
    let mut image = filesystem;
    for (path, bytes) in sqlite {
        image.files.insert(path.clone(), bytes.clone());
        oracle_ensure_directories(&mut image, &oracle_parent(path));
    }
    image.without_shm()
}

fn model_domain(seed: u64, name: &str, model: &FsModel) -> Domain {
    Domain::simulation_with_filesystem(
        IncarnationId::new(name, 0),
        seed,
        1_800_000_000_000,
        1_000,
        Arc::new(model.clone()),
    )
}

fn model_ltx_host(model: &FsModel) -> LtxHost {
    let read_model = model.clone();
    let age_model = model.clone();
    LtxHost::new(
        || 1_800_000_000_000,
        move |path| {
            let modified = age_model.metadata(path)?.modified_unix_millis;
            Ok(Duration::from_millis(
                1_800_000_000_000_i64.saturating_sub(modified).max(0) as u64,
            ))
        },
        move |path| {
            let model = read_model.clone();
            async move { model.read(&path) }
        },
        |job| async move {
            job();
            Ok::<(), HostTaskError>(())
        },
    )
    .with_filesystem(Arc::new(model.clone()))
}

fn finish_task<T>(domain: &Domain, task: asyncrt::TaskHandle<T>) -> T {
    assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Complete);
    task.now_or_never()
        .expect("completed World task has a result")
        .expect("World task did not panic")
}

fn materialize(image: &CrashImage) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let mut directories: Vec<_> = image.directories.iter().collect();
    directories.sort_by_key(|path| path.matches('/').count());
    for relative in directories {
        if relative == "." {
            continue;
        }
        std::fs::create_dir_all(directory.path().join(relative)).unwrap();
    }
    for (relative, bytes) in &image.files {
        let path = directory.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }
    directory
}

fn verify_stock_subjects(image: &CrashImage, expected_tags: &[&str]) {
    let directory = materialize(image);
    let db_path = directory.path().join("db.sqlite");
    let connection = Connection::open(&db_path).expect("stock SQLite opens the crash image");
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("stock SQLite checks the crash image");
    assert_eq!(integrity, "ok");
    let mut tags = connection
        .prepare("SELECT tag FROM s5b_rows ORDER BY tag")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    tags.sort();
    let mut expected: Vec<_> = expected_tags.iter().map(|tag| (*tag).to_string()).collect();
    expected.sort();
    assert_eq!(tags, expected);
    drop(connection);

    for (path, bytes) in &image.files {
        if path.ends_with(".ltx") {
            celld_ltx::ltx::decode_file(bytes)
                .unwrap_or_else(|error| panic!("celld-ltx rejected {path}: {error}"));
        }
    }
}

#[test]
fn s5b_file_surface_tracks_visible_and_durable_namespaces() {
    let directory = tempfile::tempdir().unwrap();
    let model = FsModel::new(directory.path()).unwrap();
    let initial = model.initial_image();
    let stage = directory.path().join("stage");
    model.create_dir_all(&stage).unwrap();
    model.sync_all(directory.path()).unwrap();
    let temporary = stage.join("object.tmp");
    let final_path = stage.join("object.ltx");
    let mut file = model.create(&temporary).unwrap();
    file.write_all(b"durable-ltx").unwrap();
    file.sync_all().unwrap();
    drop(file);

    assert!(model
        .crash_image(CrashKind::Kill)
        .files
        .contains_key("stage/object.tmp"));
    assert!(!model
        .crash_image(CrashKind::Power)
        .files
        .contains_key("stage/object.tmp"));

    model.rename(&temporary, &final_path).unwrap();
    assert!(model
        .crash_image(CrashKind::Kill)
        .files
        .contains_key("stage/object.ltx"));
    assert!(!model
        .crash_image(CrashKind::Power)
        .files
        .contains_key("stage/object.ltx"));

    model.sync_all(&stage).unwrap();
    assert_eq!(
        model
            .crash_image(CrashKind::Power)
            .files
            .get("stage/object.ltx")
            .unwrap(),
        b"durable-ltx"
    );
    assert_eq!(model.read(&final_path).unwrap(), b"durable-ltx");
    assert!(!model.metadata(&final_path).unwrap().is_dir);
    assert_eq!(model.read_dir(&stage).unwrap().len(), 1);
    let mut opened = model.open(&final_path).unwrap();
    assert_eq!(opened.read_exact_at(0, 7).unwrap(), b"durable");

    let scratch = stage.join("scratch");
    model.write(&scratch, b"volatile").unwrap();
    model.remove_file(&scratch).unwrap();
    model.remove_dir_all(&stage).unwrap();

    let checker = LegalImageChecker::new(initial, model.events());
    checker
        .check(CrashKind::Kill, &model.crash_image(CrashKind::Kill))
        .unwrap();
    checker
        .check(CrashKind::Power, &model.crash_image(CrashKind::Power))
        .unwrap();

    let classes: BTreeSet<_> = model
        .events()
        .iter()
        .filter_map(|event| match event {
            FsEvent::Begin { op, .. } => Some(op.class()),
            FsEvent::Complete { .. } => None,
        })
        .collect();
    for class in [
        "read",
        "read_dir",
        "metadata",
        "create",
        "open",
        "write",
        "read_exact_at",
        "sync_all",
        "rename",
        "remove_file",
        "remove_dir_all",
        "create_dir_all",
    ] {
        assert!(classes.contains(class), "operation class escaped: {class}");
    }
}

fn rejects<T>(result: Result<T, String>, expected: &str) {
    let error = result
        .err()
        .unwrap_or_else(|| panic!("the checker accepted an input it must reject: {expected}"));
    assert!(
        error.contains(expected),
        "expected the rejection {expected:?}, got {error:?}"
    );
}

#[test]
fn s5b_every_operation_class_is_required_by_the_persistence_log() {
    for class in [
        "read",
        "read_dir",
        "metadata",
        "create",
        "open",
        "write",
        "read_exact_at",
        "sync_all",
        "rename",
        "remove_file",
        "remove_dir_all",
        "create_dir_all",
    ] {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(directory.path().join("existing/nested")).unwrap();
        std::fs::write(directory.path().join("existing/file"), b"existing-bytes").unwrap();
        std::fs::write(directory.path().join("existing/nested/file"), b"nested").unwrap();
        let model = FsModel::new(directory.path()).unwrap();
        let initial = model.initial_image();

        if class == "read_exact_at" {
            let mut file = model.open(&directory.path().join("existing/file")).unwrap();
            model.arm_sabotage(ModelSabotage::DropBegin(class));
            file.read_exact_at(0, 4).unwrap();
        } else {
            model.arm_sabotage(ModelSabotage::DropBegin(class));
            match class {
                "read" => {
                    model.read(&directory.path().join("existing/file")).unwrap();
                }
                "read_dir" => {
                    model.read_dir(&directory.path().join("existing")).unwrap();
                }
                "metadata" => {
                    model
                        .metadata(&directory.path().join("existing/file"))
                        .unwrap();
                }
                "create" => {
                    drop(model.create(&directory.path().join("created")).unwrap());
                }
                "open" => {
                    drop(model.open(&directory.path().join("existing/file")).unwrap());
                }
                "write" => {
                    model
                        .write(&directory.path().join("written"), b"written-bytes")
                        .unwrap();
                }
                "sync_all" => {
                    model
                        .sync_all(&directory.path().join("existing/file"))
                        .unwrap();
                }
                "rename" => {
                    model
                        .rename(
                            &directory.path().join("existing/file"),
                            &directory.path().join("renamed"),
                        )
                        .unwrap();
                }
                "remove_file" => {
                    model
                        .remove_file(&directory.path().join("existing/file"))
                        .unwrap();
                }
                "remove_dir_all" => {
                    model
                        .remove_dir_all(&directory.path().join("existing/nested"))
                        .unwrap();
                }
                "create_dir_all" => {
                    model
                        .create_dir_all(&directory.path().join("new/nested"))
                        .unwrap();
                }
                _ => unreachable!(),
            }
        }

        let operation = if class == "read_exact_at" { 1 } else { 0 };
        rejects(
            LegalImageChecker::new(initial, model.events()).fold(),
            &format!("completion without begin for {operation}"),
        );
    }
}

#[test]
fn s5b_checker_quantifies_over_outstanding_lane_order() {
    let initial = CrashImage {
        directories: BTreeSet::from([".".to_string()]),
        files: BTreeMap::from([("race".to_string(), b"0000".to_vec())]),
    };
    let events = vec![
        FsEvent::Begin {
            sequence: 0,
            operation: 0,
            lane: Some("lane-a".to_string()),
            op: FsOperation::Open {
                path: "race".to_string(),
                handle: 0,
            },
        },
        FsEvent::Complete {
            sequence: 1,
            operation: 0,
            success: true,
            error_kind: None,
        },
        FsEvent::Begin {
            sequence: 2,
            operation: 1,
            lane: Some("lane-b".to_string()),
            op: FsOperation::Open {
                path: "race".to_string(),
                handle: 1,
            },
        },
        FsEvent::Complete {
            sequence: 3,
            operation: 1,
            success: true,
            error_kind: None,
        },
        FsEvent::Begin {
            sequence: 4,
            operation: 2,
            lane: Some("lane-a".to_string()),
            op: FsOperation::HandleWrite {
                path: "race".to_string(),
                handle: 0,
                offset: 0,
                bytes: b"AA".to_vec(),
            },
        },
        FsEvent::Begin {
            sequence: 5,
            operation: 3,
            lane: Some("lane-b".to_string()),
            op: FsOperation::HandleWrite {
                path: "race".to_string(),
                handle: 1,
                offset: 1,
                bytes: b"BB".to_vec(),
            },
        },
    ];
    let candidate = CrashImage {
        directories: initial.directories.clone(),
        // lane-b lands first and lane-a then overwrites its first byte.
        files: BTreeMap::from([("race".to_string(), b"AAB0".to_vec())]),
    };

    for kind in [CrashKind::Kill, CrashKind::Power] {
        LegalImageChecker::new(initial.clone(), events.clone())
            .check(kind, &candidate)
            .unwrap();
        rejects(
            LegalImageChecker::new(initial.clone(), events.clone())
                .with_sabotage(CheckerSabotage::SerializeOutstandingById)
                .check(kind, &candidate),
            &format!("illegal {kind:?} image"),
        );
    }
}

#[test]
fn s5b_handle_operations_require_a_matching_open_handle() {
    let initial = CrashImage {
        directories: BTreeSet::from([".".to_string()]),
        files: BTreeMap::from([("stable".to_string(), b"stable".to_vec())]),
    };
    let opened = vec![
        FsEvent::Begin {
            sequence: 0,
            operation: 0,
            lane: None,
            op: FsOperation::Open {
                path: "stable".to_string(),
                handle: 7,
            },
        },
        FsEvent::Complete {
            sequence: 1,
            operation: 0,
            success: true,
            error_kind: None,
        },
    ];

    let mut matching = opened.clone();
    matching.push(FsEvent::Begin {
        sequence: 2,
        operation: 1,
        lane: None,
        op: FsOperation::HandleRead {
            path: "stable".to_string(),
            handle: 7,
            offset: 0,
            len: 1,
        },
    });
    LegalImageChecker::new(initial.clone(), matching)
        .fold()
        .unwrap();

    for op in [
        FsOperation::HandleWrite {
            path: "stable".to_string(),
            handle: 99,
            offset: 0,
            bytes: b"x".to_vec(),
        },
        FsOperation::HandleRead {
            path: "stable".to_string(),
            handle: 99,
            offset: 0,
            len: 1,
        },
        FsOperation::HandleSync {
            path: "stable".to_string(),
            handle: 99,
        },
    ] {
        let events = vec![FsEvent::Begin {
            sequence: 0,
            operation: 0,
            lane: None,
            op,
        }];
        rejects(
            LegalImageChecker::new(initial.clone(), events).fold(),
            "filesystem operation names unknown handle 99",
        );
    }

    for op in [
        FsOperation::HandleWrite {
            path: "other".to_string(),
            handle: 7,
            offset: 0,
            bytes: b"x".to_vec(),
        },
        FsOperation::HandleRead {
            path: "other".to_string(),
            handle: 7,
            offset: 0,
            len: 1,
        },
        FsOperation::HandleSync {
            path: "other".to_string(),
            handle: 7,
        },
    ] {
        let mut events = opened.clone();
        events.push(FsEvent::Begin {
            sequence: 2,
            operation: 1,
            lane: None,
            op,
        });
        rejects(
            LegalImageChecker::new(initial.clone(), events).fold(),
            "filesystem handle 7 path mismatch: opened stable, used other",
        );
    }

    let mut duplicate = opened;
    duplicate.push(FsEvent::Begin {
        sequence: 2,
        operation: 1,
        lane: None,
        op: FsOperation::Open {
            path: "stable".to_string(),
            handle: 7,
        },
    });
    rejects(
        LegalImageChecker::new(initial, duplicate).fold(),
        "duplicate filesystem handle 7",
    );
}

#[test]
fn s5b_failed_call_noop_boundary_rejects_side_effects() {
    let initial = CrashImage {
        directories: BTreeSet::from([".".to_string()]),
        files: BTreeMap::from([("stable".to_string(), b"old".to_vec())]),
    };
    let failed = vec![
        FsEvent::Begin {
            sequence: 0,
            operation: 0,
            lane: None,
            op: FsOperation::Write {
                path: "failed".to_string(),
                bytes: b"payload".to_vec(),
            },
        },
        FsEvent::Complete {
            sequence: 1,
            operation: 0,
            success: false,
            error_kind: Some("Other".to_string()),
        },
    ];
    let checker = LegalImageChecker::new(initial.clone(), failed);
    for kind in [CrashKind::Kill, CrashKind::Power] {
        checker.check(kind, &initial).unwrap();
    }
    let mut side_effect = initial.clone();
    side_effect
        .files
        .insert("failed".to_string(), b"payload".to_vec());
    rejects(
        checker.check(CrashKind::Kill, &side_effect),
        "illegal Kill image",
    );

    for (success, error_kind) in [(true, Some("Other".to_string())), (false, None)] {
        let events = vec![
            FsEvent::Begin {
                sequence: 0,
                operation: 0,
                lane: None,
                op: FsOperation::Read {
                    path: "stable".to_string(),
                },
            },
            FsEvent::Complete {
                sequence: 1,
                operation: 0,
                success,
                error_kind,
            },
        ];
        let expected = if success {
            "successful filesystem operation 0 recorded error Other"
        } else {
            "failed filesystem operation 0 has no error kind"
        };
        rejects(
            LegalImageChecker::new(initial.clone(), events).fold(),
            expected,
        );
    }

    let cache_directory = tempfile::tempdir().unwrap();
    let snapshot = cache_directory
        .path()
        .join("cells/cache-cell/e1/db.evicted");
    std::fs::create_dir_all(snapshot.parent().unwrap()).unwrap();
    std::fs::write(&snapshot, b"indexed-snapshot").unwrap();
    let cache_model = FsModel::new(cache_directory.path()).unwrap();
    let mut cache = crate::replication::PreservedCache::new(Arc::new(cache_model.clone()));
    cache.insert(snapshot.clone()).unwrap();

    cache_model.arm_sabotage(ModelSabotage::FailNextReadDir);
    assert_eq!(
        cache
            .prune(cache_directory.path(), 0)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Other
    );
    assert!(
        !snapshot.exists(),
        "a failed first adoption stopped safe eviction from the known index"
    );
    std::fs::write(&snapshot, b"indexed-snapshot").unwrap();
    assert_eq!(
        cache.prune(cache_directory.path(), u64::MAX).unwrap(),
        (1, 0, b"indexed-snapshot".len() as u64),
        "a failed first adoption did not retry the complete index"
    );

    let not_found_directory = tempfile::tempdir().unwrap();
    let not_found_snapshot = not_found_directory.path().join("race.evicted");
    std::fs::write(&not_found_snapshot, b"read-dir-race").unwrap();
    let not_found_model = FsModel::new(not_found_directory.path()).unwrap();
    let mut not_found_cache =
        crate::replication::PreservedCache::new(Arc::new(not_found_model.clone()));
    not_found_cache.insert(not_found_snapshot).unwrap();
    not_found_model.arm_sabotage(ModelSabotage::FailNextReadDirNotFound);
    assert_eq!(
        not_found_cache
            .prune(not_found_directory.path(), u64::MAX)
            .unwrap(),
        (1, 0, b"read-dir-race".len() as u64),
        "an entry-level NotFound aggregation was not retried"
    );

    cache_model.arm_sabotage(ModelSabotage::FailNextRemoveFilePermissionDenied);
    assert_eq!(
        cache
            .prune(cache_directory.path(), 0)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(snapshot.exists(), "a failed eviction removed the snapshot");
    assert_eq!(
        cache.prune(cache_directory.path(), u64::MAX).unwrap(),
        (1, 0, b"indexed-snapshot".len() as u64),
        "a failed eviction discarded the indexed snapshot or its bytes"
    );

    let permanent_directory = tempfile::tempdir().unwrap();
    let permanent_snapshot = permanent_directory.path().join("db.evicted");
    std::fs::write(&permanent_snapshot, b"permanent-snapshot").unwrap();
    let permanent_model = FsModel::new(permanent_directory.path()).unwrap();
    let mut permanent_cache =
        crate::replication::PreservedCache::new(Arc::new(permanent_model.clone()));
    permanent_cache.insert(permanent_snapshot).unwrap();
    permanent_model.arm_sabotage(ModelSabotage::FailEveryReadDir);
    for _ in 0..2 {
        assert_eq!(
            permanent_cache
                .prune(permanent_directory.path(), u64::MAX)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Other
        );
    }

    let metadata_directory = tempfile::tempdir().unwrap();
    let metadata_snapshot = metadata_directory.path().join("db.evicted");
    std::fs::write(&metadata_snapshot, b"metadata-retry").unwrap();
    let metadata_model = FsModel::new(metadata_directory.path()).unwrap();
    let mut metadata_cache =
        crate::replication::PreservedCache::new(Arc::new(metadata_model.clone()));
    metadata_model.arm_sabotage(ModelSabotage::FailNextMetadata);
    assert_eq!(
        metadata_cache
            .insert(metadata_snapshot)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Other
    );
    assert_eq!(
        metadata_cache
            .prune(metadata_directory.path(), u64::MAX)
            .unwrap(),
        (1, 0, b"metadata-retry".len() as u64),
        "a failed insert did not force the next prune to adopt the snapshot"
    );

    let rescan_directory = tempfile::tempdir().unwrap();
    let rescan_snapshot = rescan_directory.path().join("known.evicted");
    std::fs::write(&rescan_snapshot, b"known-before-rescan").unwrap();
    let rescan_model = FsModel::new(rescan_directory.path()).unwrap();
    let mut rescan_cache =
        crate::replication::PreservedCache::new(Arc::new(rescan_model.clone()));
    rescan_cache.insert(rescan_snapshot.clone()).unwrap();
    assert_eq!(
        rescan_cache
            .prune(rescan_directory.path(), u64::MAX)
            .unwrap(),
        (1, 0, b"known-before-rescan".len() as u64)
    );
    let rescan_trigger = rescan_directory.path().join("trigger.evicted");
    std::fs::write(&rescan_trigger, b"trigger").unwrap();
    rescan_model.arm_sabotage(ModelSabotage::FailNextMetadata);
    assert_eq!(
        rescan_cache
            .insert(rescan_trigger.clone())
            .unwrap_err()
            .kind(),
        io::ErrorKind::Other
    );
    rescan_model.arm_sabotage(ModelSabotage::FailNextReadDir);
    assert_eq!(
        rescan_cache
            .prune(rescan_directory.path(), 0)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Other
    );
    assert!(
        !rescan_snapshot.exists(),
        "a failed rescan stopped eviction from the known index"
    );
    assert!(
        rescan_trigger.exists(),
        "the failed insert did not leave an on-disk snapshot to recover"
    );
    assert_eq!(
        rescan_cache
            .prune(rescan_directory.path(), u64::MAX)
            .unwrap(),
        (1, 0, b"trigger".len() as u64),
        "the successful retry did not recover an unaccounted snapshot"
    );

    let delete_directory = tempfile::tempdir().unwrap();
    let delete_paths = ["a.evicted", "b.evicted", "c.evicted"]
        .map(|name| delete_directory.path().join(name));
    for path in &delete_paths {
        std::fs::write(path, b"0123456789").unwrap();
    }
    let delete_model = FsModel::new(delete_directory.path()).unwrap();
    let mut delete_cache =
        crate::replication::PreservedCache::new(Arc::new(delete_model.clone()));
    for path in &delete_paths {
        delete_cache.insert(path.clone()).unwrap();
    }
    assert_eq!(
        delete_cache
            .prune(delete_directory.path(), u64::MAX)
            .unwrap(),
        (3, 0, 30)
    );
    delete_model.arm_sabotage(ModelSabotage::FailNextRemoveFilePermissionDenied);
    assert_eq!(
        delete_cache
            .prune(delete_directory.path(), 20)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(delete_paths[0].exists(), "the failed victim disappeared");
    assert!(
        !delete_paths[1].exists(),
        "the failed victim blocked the next LRU candidate"
    );
    assert!(delete_paths[2].exists(), "the newest snapshot was evicted");
    assert_eq!(
        delete_cache
            .prune(delete_directory.path(), u64::MAX)
            .unwrap(),
        (2, 0, 20),
        "a failed delete was dropped from the cache accounting"
    );
}

#[test]
fn s5b_large_lane_shortcut_rejects_extra_paths_and_unsafe_power_baselines() {
    let initial = CrashImage {
        directories: BTreeSet::from([".".to_string()]),
        files: BTreeMap::from([("stable".to_string(), b"stable".to_vec())]),
    };
    let outstanding = (0..9)
        .map(|operation| FsEvent::Begin {
            sequence: operation,
            operation,
            lane: Some(format!("lane-{operation}")),
            op: FsOperation::Write {
                path: format!("lane-{operation}"),
                bytes: vec![operation as u8; 4],
            },
        })
        .collect::<Vec<_>>();
    let checker = LegalImageChecker::new(initial.clone(), outstanding);
    checker.check(CrashKind::Kill, &initial).unwrap();
    let mut extra = initial.clone();
    extra.files.insert("alien".to_string(), b"alien".to_vec());
    rejects(
        checker.check(CrashKind::Kill, &extra),
        "independent write candidate contains unmodeled file alien",
    );

    let mut unsynchronized = vec![
        FsEvent::Begin {
            sequence: 0,
            operation: 0,
            lane: None,
            op: FsOperation::Write {
                path: "unsynced".to_string(),
                bytes: b"visible-only".to_vec(),
            },
        },
        FsEvent::Complete {
            sequence: 1,
            operation: 0,
            success: true,
            error_kind: None,
        },
    ];
    unsynchronized.extend((1..=9).map(|operation| FsEvent::Begin {
        sequence: operation + 1,
        operation,
        lane: Some(format!("lane-{operation}")),
        op: FsOperation::Write {
            path: format!("power-lane-{operation}"),
            bytes: vec![operation as u8; 4],
        },
    }));
    let error = LegalImageChecker::new(initial.clone(), unsynchronized)
        .check(CrashKind::Power, &initial)
        .unwrap_err();
    assert!(error.contains("synchronized visible and durable baselines"));
}

#[test]
fn s5b_clean_reload_marker_is_kill_visible_and_power_loss_legal() {
    fn run() -> (String, CrashImage, CrashImage, CrashImage, Vec<FsEvent>) {
        let directory = tempfile::tempdir().unwrap();
        let model = FsModel::new(directory.path()).unwrap();
        let initial = model.initial_image();
        let domain = model_domain(0x5b01, "marker-node", &model);
        domain.enter(|| {
            crate::runtime::write_clean_reload_marker(
                directory.path(),
                "marker-node",
                "generation-a",
            )
            .unwrap();
        });
        (
            model.trace_hash(),
            initial,
            model.crash_image(CrashKind::Kill),
            model.crash_image(CrashKind::Power),
            model.events(),
        )
    }

    let (first_hash, initial, kill, power, events) = run();
    let (second_hash, _, _, _, _) = run();
    assert_eq!(first_hash, second_hash, "filesystem replay drifted");
    assert!(kill.files.contains_key(".clean-reload.json"));
    assert!(!power.files.contains_key(".clean-reload.json"));
    assert_ne!(kill, power, "CrashKill and CrashPower collapsed");

    let checker = LegalImageChecker::new(initial.clone(), events.clone());
    checker.check(CrashKind::Kill, &kill).unwrap();
    checker.check(CrashKind::Power, &power).unwrap();
    rejects(
        checker.check(CrashKind::Power, &kill),
        "illegal Power image",
    );
    LegalImageChecker::new(initial, events)
        .with_sabotage(CheckerSabotage::TreatRenameAsDurable)
        .check(CrashKind::Power, &kill)
        .expect("the rename-barrier oracle tooth did not change the verdict");
}

#[test]
fn s5b_file_and_directory_barrier_teeth_redden() {
    let directory = tempfile::tempdir().unwrap();
    let model = FsModel::new(directory.path()).unwrap();
    let initial = model.initial_image();
    let parent = directory.path().join("barrier");
    model.create_dir_all(&parent).unwrap();
    model.sync_all(directory.path()).unwrap();
    let temporary = parent.join("value.tmp");
    let final_path = parent.join("value");
    let mut file = model.create(&temporary).unwrap();
    file.write_all(b"barrier-bytes").unwrap();
    file.sync_all().unwrap();
    drop(file);
    model.rename(&temporary, &final_path).unwrap();
    model.sync_all(&parent).unwrap();
    let power = model.crash_image(CrashKind::Power);
    LegalImageChecker::new(initial.clone(), model.events())
        .check(CrashKind::Power, &power)
        .unwrap();
    rejects(
        LegalImageChecker::new(initial, model.events())
            .with_sabotage(CheckerSabotage::IgnoreDirectoryBarrier)
            .check(CrashKind::Power, &power),
        "illegal Power image",
    );

    let broken_directory = tempfile::tempdir().unwrap();
    let broken = FsModel::new(broken_directory.path()).unwrap();
    broken.arm_sabotage(ModelSabotage::IgnoreFileSync);
    let broken_initial = broken.initial_image();
    let parent = broken_directory.path().join("barrier");
    broken.create_dir_all(&parent).unwrap();
    broken.sync_all(broken_directory.path()).unwrap();
    let temporary = parent.join("value.tmp");
    let final_path = parent.join("value");
    let mut file = broken.create(&temporary).unwrap();
    file.write_all(b"barrier-bytes").unwrap();
    file.sync_all().unwrap();
    drop(file);
    broken.rename(&temporary, &final_path).unwrap();
    broken.sync_all(&parent).unwrap();
    rejects(
        LegalImageChecker::new(broken_initial, broken.events())
            .check(CrashKind::Power, &broken.crash_image(CrashKind::Power)),
        "illegal Power image",
    );

    let nested_directory = tempfile::tempdir().unwrap();
    let nested = FsModel::new(nested_directory.path()).unwrap();
    let nested_initial = nested.initial_image();
    let parent = nested_directory.path().join("new-parent");
    let leaf = parent.join("new-leaf");
    let child = leaf.join("child");
    nested.create_dir_all(&leaf).unwrap();
    nested.write(&child, b"nested-child").unwrap();
    nested.sync_all(&child).unwrap();
    nested.sync_all(&leaf).unwrap();

    let after_leaf = nested.crash_image(CrashKind::Power);
    assert!(!after_leaf.directories.contains("new-parent"));
    assert!(!after_leaf.directories.contains("new-parent/new-leaf"));
    assert!(!after_leaf.files.contains_key("new-parent/new-leaf/child"));
    LegalImageChecker::new(nested_initial.clone(), nested.events())
        .check(CrashKind::Power, &after_leaf)
        .unwrap();

    nested.sync_all(&parent).unwrap();
    let after_parent = nested.crash_image(CrashKind::Power);
    assert!(!after_parent.directories.contains("new-parent"));
    assert!(!after_parent.directories.contains("new-parent/new-leaf"));
    assert!(!after_parent
        .files
        .contains_key("new-parent/new-leaf/child"));
    LegalImageChecker::new(nested_initial.clone(), nested.events())
        .check(CrashKind::Power, &after_parent)
        .unwrap();

    nested.sync_all(nested_directory.path()).unwrap();
    let after_root = nested.crash_image(CrashKind::Power);
    assert!(after_root.directories.contains("new-parent"));
    assert!(after_root.directories.contains("new-parent/new-leaf"));
    assert_eq!(
        after_root.files.get("new-parent/new-leaf/child").unwrap(),
        b"nested-child"
    );
    LegalImageChecker::new(nested_initial, nested.events())
        .check(CrashKind::Power, &after_root)
        .unwrap();

    let self_sync_directory = tempfile::tempdir().unwrap();
    let self_sync = FsModel::new(self_sync_directory.path()).unwrap();
    let self_sync_initial = self_sync.initial_image();
    let durable_parent = self_sync_directory.path().join("durable-parent");
    self_sync.create_dir_all(&durable_parent).unwrap();
    self_sync.sync_all(self_sync_directory.path()).unwrap();
    self_sync.arm_sabotage(ModelSabotage::PersistSyncedDirectorySelf);
    let new_leaf = durable_parent.join("new-leaf");
    self_sync.create_dir_all(&new_leaf).unwrap();
    self_sync.sync_all(&new_leaf).unwrap();
    let invalid_self_sync = self_sync.crash_image(CrashKind::Power);
    assert!(invalid_self_sync
        .directories
        .contains("durable-parent/new-leaf"));
    rejects(
        LegalImageChecker::new(self_sync_initial, self_sync.events())
            .check(CrashKind::Power, &invalid_self_sync),
        "illegal Power image",
    );
}

fn run_torn_atomic_write(seed: u64) -> String {
    let directory = tempfile::tempdir().unwrap();
    let model = FsModel::new(directory.path()).unwrap();
    let initial = model.initial_image();
    let temporary = directory.path().join("atomic.tmp");
    let final_path = directory.path().join("atomic.ltx");
    let mut file = model.create(&temporary).unwrap();
    model.set_parking(true);
    let domain = model_domain(seed, "atomic-write", &model);
    let task = domain.enter(|| {
        asyncrt::blocking(move || {
            let result = file.write_all(b"atomic-payload");
            (file, result)
        })
    });
    assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Pending);
    let outstanding = model.outstanding();
    assert_eq!(outstanding.len(), 1);
    assert!(matches!(outstanding[0].1, FsOperation::HandleWrite { .. }));

    let mut torn = model.crash_image(CrashKind::Kill);
    torn.files
        .insert("atomic.tmp".to_string(), b"atomic".to_vec());
    let checker = LegalImageChecker::new(initial.clone(), model.events());
    checker.check(CrashKind::Kill, &torn).unwrap();
    checker
        .check(CrashKind::Power, &model.crash_image(CrashKind::Power))
        .unwrap();
    rejects(
        checker.check(CrashKind::Power, &torn),
        "illegal Power image",
    );

    model.release(outstanding[0].0);
    assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Complete);
    let (mut file, write) = task
        .now_or_never()
        .expect("atomic-write lane completed")
        .expect("atomic-write lane did not panic");
    write.unwrap();
    model.set_parking(false);
    file.sync_all().unwrap();
    drop(file);
    model.rename(&temporary, &final_path).unwrap();

    let checker = LegalImageChecker::new(initial.clone(), model.events());
    let kill = model.crash_image(CrashKind::Kill);
    let power_before_directory = model.crash_image(CrashKind::Power);
    assert_eq!(kill.files.get("atomic.ltx").unwrap(), b"atomic-payload");
    assert!(!power_before_directory.files.contains_key("atomic.ltx"));
    checker.check(CrashKind::Kill, &kill).unwrap();
    checker
        .check(CrashKind::Power, &power_before_directory)
        .unwrap();

    model.sync_all(directory.path()).unwrap();
    let power_after_directory = model.crash_image(CrashKind::Power);
    assert_eq!(
        power_after_directory.files.get("atomic.ltx").unwrap(),
        b"atomic-payload"
    );
    LegalImageChecker::new(initial, model.events())
        .check(CrashKind::Power, &power_after_directory)
        .unwrap();
    model.trace_hash()
}

#[test]
fn s5b_torn_atomic_write_and_rename_loss_repeat_exactly() {
    let first = run_torn_atomic_write(0x5b02);
    let second = run_torn_atomic_write(0x5b02);
    assert_eq!(first, second, "atomic-write trace drifted");
}

fn run_multilane(seed: u64, lanes: usize) -> String {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(directory.path().join("lanes")).unwrap();
    let model = FsModel::new(directory.path()).unwrap();
    let initial = model.initial_image();
    let domain = model_domain(seed, "multilane-node", &model);
    model.set_parking(true);
    let mut tasks = Vec::new();
    let mut payloads = Vec::new();
    for lane in 0..lanes {
        let path = directory
            .path()
            .join("lanes")
            .join(format!("cell-{lane:02}.ltx"));
        let payload = format!("cell-{lane:02}-captured-frame").into_bytes();
        let payload_for_task = payload.clone();
        let filesystem = model.clone();
        let task =
            domain.enter(|| asyncrt::blocking(move || filesystem.write(&path, &payload_for_task)));
        tasks.push(task);
        payloads.push(payload);
    }
    for task in &tasks {
        assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Pending);
    }
    let outstanding = model.outstanding();
    assert_eq!(outstanding.len(), lanes);
    assert!(outstanding
        .iter()
        .all(|(_, op)| matches!(op, FsOperation::Write { .. })));

    let checker = LegalImageChecker::new(initial, model.events());
    let mut kill_candidate = model.crash_image(CrashKind::Kill);
    for (lane, payload) in payloads.iter().enumerate() {
        let path = format!("lanes/cell-{lane:02}.ltx");
        match lane % 3 {
            0 => {}
            1 => {
                let count = (payload.len() / 2).max(1);
                kill_candidate.files.insert(path, payload[..count].to_vec());
            }
            _ => {
                kill_candidate.files.insert(path, payload.clone());
            }
        }
    }
    checker.check(CrashKind::Kill, &kill_candidate).unwrap();
    let power = model.crash_image(CrashKind::Power);
    checker.check(CrashKind::Power, &power).unwrap();
    rejects(
        checker.check(CrashKind::Power, &kill_candidate),
        "illegal partial outcome for lanes/cell-01.ltx",
    );

    for ((operation, _), task) in outstanding.iter().zip(tasks.iter()) {
        model.release(*operation);
        assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Complete);
    }
    for task in tasks {
        task.now_or_never()
            .expect("released lane completed")
            .expect("released lane did not panic")
            .expect("filesystem write completed");
    }
    model.set_parking(false);
    model.trace_hash()
}

#[test]
fn s5b_kill_quantifies_over_sixty_four_outstanding_lanes() {
    let first = run_multilane(0x5b64, 64);
    let second = run_multilane(0x5b64, 64);
    assert_eq!(first, second, "multi-lane filesystem trace drifted");
}

#[test]
fn s5b_single_outstanding_assumption_tooth_is_detected_by_the_log() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(directory.path().join("lanes")).unwrap();
    let model = FsModel::new(directory.path()).unwrap();
    model.arm_sabotage(ModelSabotage::RecordOnlyOneOutstanding);
    model.set_parking(true);
    let domain = model_domain(0x5b65, "multilane-tooth", &model);
    let mut tasks = Vec::new();
    for lane in 0..3 {
        let path = directory.path().join("lanes").join(format!("{lane}.ltx"));
        let filesystem = model.clone();
        tasks.push(domain.enter(|| asyncrt::blocking(move || filesystem.write(&path, b"frame"))));
    }
    for task in &tasks {
        assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Pending);
    }
    assert_eq!(
        model.outstanding().len(),
        1,
        "the planted model tooth did not arm"
    );
    let checker = LegalImageChecker::new(model.initial_image(), model.events());
    let folded = checker.fold().unwrap();
    assert_eq!(
        folded.outstanding.len(),
        3,
        "the independent log inherited the one-operation assumption"
    );
    let operations: Vec<_> = folded.outstanding.keys().copied().collect();
    for (operation, task) in operations.into_iter().zip(tasks.iter()) {
        model.release(operation);
        assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Complete);
    }
}

fn run_synthetic_mixed_operation_overlap(seed: u64) -> String {
    let directory = tempfile::tempdir().unwrap();
    let model = FsModel::new(directory.path()).unwrap();
    let work = directory.path().join("synthetic");
    model.create_dir_all(&work).unwrap();
    let read_input = work.join("read-input");
    let rename_source = work.join("rename-source");
    let rename_target = work.join("rename-target");
    let barrier_a = work.join("barrier-a");
    let barrier_b = work.join("barrier-b");
    for (path, bytes) in [
        (&read_input, b"read-input".as_slice()),
        (&rename_source, b"rename-source".as_slice()),
        (&barrier_a, b"barrier-a".as_slice()),
        (&barrier_b, b"barrier-b".as_slice()),
    ] {
        model.write(path, bytes).unwrap();
        model.sync_all(path).unwrap();
    }
    model.sync_all(&work).unwrap();
    let initial = model.initial_image();

    model.set_parking(true);
    let domain = model_domain(seed, "synthetic-mixed-overlap", &model);
    let mut tasks = Vec::new();
    {
        let filesystem = model.clone();
        let path = read_input.clone();
        tasks.push(domain.enter(|| asyncrt::blocking(move || filesystem.read(&path).map(|_| ()))));
    }
    {
        let filesystem = model.clone();
        let from = rename_source.clone();
        let to = rename_target.clone();
        tasks.push(domain.enter(|| asyncrt::blocking(move || filesystem.rename(&from, &to))));
    }
    for path in [barrier_a, barrier_b] {
        let filesystem = model.clone();
        tasks.push(domain.enter(|| asyncrt::blocking(move || filesystem.sync_all(&path))));
    }
    for task in &tasks {
        assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Pending);
    }

    let outstanding = model.outstanding();
    assert_eq!(outstanding.len(), 4);
    assert!(outstanding.iter().any(|(_, op)| matches!(
        op,
        FsOperation::Read { path } if path.ends_with("read-input")
    )));
    assert!(outstanding.iter().any(|(_, op)| matches!(
        op,
        FsOperation::Rename { to, .. } if to.ends_with("rename-target")
    )));
    assert_eq!(
        outstanding
            .iter()
            .filter(
                |(_, op)| matches!(op, FsOperation::SyncAll { path } if path.contains("barrier-"))
            )
            .count(),
        2
    );

    let checker = LegalImageChecker::new(initial, model.events());
    checker
        .check(CrashKind::Kill, &model.crash_image(CrashKind::Kill))
        .unwrap();
    checker
        .check(CrashKind::Power, &model.crash_image(CrashKind::Power))
        .unwrap();

    for ((operation, _), task) in outstanding.iter().zip(tasks.iter()) {
        model.release(*operation);
        assert_eq!(domain.poll_task(task.id()).unwrap(), TaskPoll::Complete);
    }
    for task in tasks {
        task.now_or_never()
            .expect("released synthetic lane completed")
            .expect("released synthetic lane did not panic")
            .expect("synthetic filesystem operation completed");
    }
    model.set_parking(false);
    model.trace_hash()
}

#[test]
fn s5b_checker_quantifies_over_synthetic_mixed_operation_lanes() {
    let first = run_synthetic_mixed_operation_overlap(0x5b66);
    let second = run_synthetic_mixed_operation_overlap(0x5b66);
    assert_eq!(first, second, "synthetic mixed-operation trace drifted");
}

#[test]
fn s5b_ltx_capture_images_pass_sqlite_and_ltx_subjects() {
    let directory = tempfile::tempdir().unwrap();
    let scope = PersistenceScope::new(directory.path()).unwrap();
    scope.seed_sqlite_prng(0x5b10);
    let model = FsModel::new(directory.path()).unwrap();
    let initial = model.initial_image();
    let domain = model_domain(0x5b10, "capture-node", &model);
    let db_path = directory.path().join("db.sqlite");
    let vfs = crate::fault::host_vfs_name();
    domain.enter(|| {
        let mut db = crate::fault::with_connection_role("celld_ltx_db", || {
            Db::open_with_host_and_vfs(&db_path, model_ltx_host(&model), vfs)
        })
        .unwrap();
        let writer =
            crate::fault::open_host_database_as(&db_path.to_string_lossy(), "s5b_scripted_writer")
                .unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode=WAL;\
                 PRAGMA synchronous=FULL;\
                 PRAGMA wal_autocheckpoint=0;\
                 CREATE TABLE IF NOT EXISTS s5b_rows (tag TEXT PRIMARY KEY NOT NULL);",
            )
            .unwrap();
        for tag in ["base-a", "base-b"] {
            writer
                .execute("INSERT INTO s5b_rows(tag) VALUES (?1)", params![tag])
                .unwrap();
        }
        db.sync().unwrap();
        drop(writer);
        db.close().unwrap();
    });

    let sqlite_events = scope.events();
    let sqlite = SqliteLogChecker::from_log(&sqlite_events).unwrap();
    let checker = CombinedChecker::new(initial.clone(), model.events(), &sqlite_events).unwrap();
    let kill = combine_image(model.crash_image(CrashKind::Kill), &sqlite.visible);
    let power_without_directory_barrier =
        combine_image(model.crash_image(CrashKind::Power), &sqlite.durable);
    checker.check(CrashKind::Kill, &kill).unwrap();
    checker
        .check(CrashKind::Power, &power_without_directory_barrier)
        .unwrap();
    assert!(kill.files.keys().any(|path| path.ends_with(".ltx")));
    assert!(!power_without_directory_barrier
        .files
        .keys()
        .any(|path| path.ends_with(".ltx")));
    verify_stock_subjects(&kill, &["base-a", "base-b"]);
    verify_stock_subjects(&power_without_directory_barrier, &["base-a", "base-b"]);

    let ltx_path = kill
        .files
        .keys()
        .find(|path| path.ends_with(".ltx"))
        .cloned()
        .unwrap();
    let mut barrier = directory
        .path()
        .join(&ltx_path)
        .parent()
        .unwrap()
        .to_path_buf();
    loop {
        model.sync_all(&barrier).unwrap();
        if barrier == directory.path() {
            break;
        }
        barrier = barrier.parent().unwrap().to_path_buf();
    }
    let checker = CombinedChecker::new(initial, model.events(), &sqlite_events).unwrap();
    let power_with_ancestor_barriers =
        combine_image(model.crash_image(CrashKind::Power), &sqlite.durable);
    checker
        .check(CrashKind::Power, &power_with_ancestor_barriers)
        .unwrap();
    assert!(power_with_ancestor_barriers
        .files
        .keys()
        .any(|path| path.ends_with(".ltx")));
    verify_stock_subjects(&power_with_ancestor_barriers, &["base-a", "base-b"]);
}

#[test]
fn s5b_shipping_world_exercises_staging_compaction_eviction_and_restore() {
    let directory = tempfile::tempdir().unwrap();
    let model = FsModel::new(directory.path()).unwrap();
    let initial = model.initial_image();
    let evidence = crate::conformance_world_s1_tests::s5b_shipping_storage_exercise(
        directory,
        Arc::new(model.clone()),
    )
    .unwrap();
    assert_eq!(evidence.restored, evidence.expected);
    assert_eq!(
        evidence.expected,
        vec![
            "Counter:alpha@e1#1".to_string(),
            "Counter:alpha@e1#2".to_string(),
            "Counter:alpha@e1#3".to_string(),
        ]
    );
    assert_eq!(evidence.pruned, (0, 1, 0));
    assert!(evidence.remote_reads > 0);

    let events = model.events();
    let paths: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            FsEvent::Begin { op, .. } => match op {
                FsOperation::Read { path }
                | FsOperation::Metadata { path }
                | FsOperation::Create { path, .. }
                | FsOperation::Open { path, .. }
                | FsOperation::Write { path, .. }
                | FsOperation::SyncAll { path }
                | FsOperation::RemoveFile { path }
                | FsOperation::RemoveDirAll { path }
                | FsOperation::CreateDirAll { path }
                | FsOperation::HandleWrite { path, .. }
                | FsOperation::HandleRead { path, .. }
                | FsOperation::HandleSync { path, .. } => Some(path.clone()),
                FsOperation::Rename { from, to } => Some(format!("{from}->{to}")),
                FsOperation::ReadDir { path } => Some(path.clone()),
            },
            FsEvent::Complete { .. } => None,
        })
        .collect();
    assert!(
        paths
            .iter()
            .any(|path| path.contains("/ltx/0/") && path.ends_with(".ltx")),
        "the upload staging path did not cross the filesystem model: {paths:#?}"
    );
    assert!(
        events
            .iter()
            .filter(|event| matches!(
                event,
                FsEvent::Begin {
                    op: FsOperation::Read { path },
                    ..
                } if path.contains("/ltx/0/") && path.ends_with(".ltx")
            ))
            .count()
            >= 6,
        "the upload and compaction reads did not both cross the model: {paths:#?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            FsEvent::Begin {
                op: FsOperation::Rename { to, .. },
                ..
            } if to.ends_with("db.evicted")
        )),
        "the eviction snapshot rename did not cross the filesystem model"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            FsEvent::Begin {
                op: FsOperation::RemoveFile { path },
                ..
            } if path.ends_with("db.evicted")
        )),
        "the forced remote-restore schedule did not remove the local snapshot"
    );
    LegalImageChecker::new(initial, events)
        .check(CrashKind::Kill, &model.crash_image(CrashKind::Kill))
        .unwrap();
}

fn recovered_follower(
    image: &CrashImage,
    name: &str,
) -> (
    tempfile::TempDir,
    FsModel,
    Domain,
    Arc<crate::node_log::FollowerStore>,
) {
    let directory = materialize(image);
    let model = FsModel::new(directory.path()).unwrap();
    let domain = model_domain(0x5b20, name, &model);
    let store = domain.enter(|| {
        Arc::new(crate::node_log::FollowerStore::new(
            directory.path(),
            None,
            name,
        ))
    });
    (directory, model, domain, store)
}

#[test]
fn s5b_follower_append_seal_truncate_and_disk_amnesia() {
    const LEADER_SESSION: &str = "leader-a/generation-a";
    let directory = tempfile::tempdir().unwrap();
    let leader_dir = directory.path().join("peerlog").join(LEADER_SESSION);
    std::fs::create_dir_all(&leader_dir).unwrap();
    std::fs::write(
        leader_dir.join("state.json"),
        br#"{"fragment_epoch":1,"base":0,"end":0,"sealed_to":0}"#,
    )
    .unwrap();
    let model = FsModel::new(directory.path()).unwrap();
    let initial = model.initial_image();
    let domain = model_domain(0x5b20, "follower-a", &model);
    let store = domain.enter(|| {
        Arc::new(crate::node_log::FollowerStore::new(
            directory.path(),
            None,
            "follower-a",
        ))
    });

    let append_store = store.clone();
    let append = domain.spawn_root("follower-append", async move {
        append_store
            .append(crate::node_log::AppendReq {
                leader: LEADER_SESSION.to_string(),
                epoch: 1,
                truncate_to: 0,
                entries: vec![
                    crate::node_log::Entry {
                        seq: 1,
                        cell: "cell-a".to_string(),
                        cell_epoch: 4,
                        txid: 7,
                        bytes: b"ltx-one".to_vec(),
                    },
                    crate::node_log::Entry {
                        seq: 2,
                        cell: "cell-a".to_string(),
                        cell_epoch: 4,
                        txid: 8,
                        bytes: b"ltx-two".to_vec(),
                    },
                ],
            })
            .await
    });
    let response = finish_task(&domain, append);
    assert!(response.ok);
    assert_eq!(response.end, 2);

    let seal_store = store.clone();
    let seal = domain.spawn_root("follower-seal", async move {
        seal_store
            .seal(&crate::node_log::SealReq {
                leader: LEADER_SESSION.to_string(),
                epoch: 1,
            })
            .await
    });
    let seal = finish_task(&domain, seal).unwrap();
    assert_eq!(seal.fragment_epoch, 1);
    assert_eq!(seal.end, 2);

    // The response can disappear after the state and directory barriers. The
    // recovered disk still carries the acknowledged fragment and seal.
    let truncate_store = store.clone();
    let truncate = domain.spawn_root("follower-truncate", async move {
        truncate_store
            .append(crate::node_log::AppendReq {
                leader: LEADER_SESSION.to_string(),
                epoch: 1,
                truncate_to: 1,
                entries: Vec::new(),
            })
            .await
    });
    assert!(finish_task(&domain, truncate).ok);

    let events = model.events();
    let successful = events
        .iter()
        .filter_map(|event| match event {
            FsEvent::Complete {
                operation,
                success: true,
                ..
            } => Some(*operation),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let synced_directories = events
        .iter()
        .filter_map(|event| match event {
            FsEvent::Begin {
                operation,
                op: FsOperation::SyncAll { path },
                ..
            } if successful.contains(operation) => Some(path.as_str()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    for path in [
        "peerlog/leader-a/generation-a",
        "peerlog/leader-a",
        "peerlog",
        ".",
    ] {
        assert!(
            synced_directories.contains(path),
            "the successful follower barrier chain omitted {path}: {synced_directories:?}"
        );
    }

    let power = model.crash_image(CrashKind::Power);
    LegalImageChecker::new(initial, events)
        .check(CrashKind::Power, &power)
        .unwrap();
    assert!(!power
        .files
        .contains_key("peerlog/leader-a/generation-a/1.entry"));
    assert!(power
        .files
        .contains_key("peerlog/leader-a/generation-a/2.entry"));
    assert!(power
        .files
        .contains_key("peerlog/leader-a/generation-a/state.json"));
    for directory in [
        "peerlog",
        "peerlog/leader-a",
        "peerlog/leader-a/generation-a",
    ] {
        assert!(power.directories.contains(directory));
    }

    let (_recovered_dir, _recovered_model, recovered_domain, recovered) =
        recovered_follower(&power, "follower-recovered");
    let tail = recovered_domain.enter(|| {
        recovered.tail(&crate::node_log::TailReq {
            leader: LEADER_SESSION.to_string(),
        })
    });
    assert_eq!(tail.entries.len(), 1);
    assert_eq!(tail.entries[0].seq, 2);
    let recovered_for_seal = recovered.clone();
    let seal = recovered_domain.spawn_root("recovered-seal", async move {
        recovered_for_seal
            .seal(&crate::node_log::SealReq {
                leader: LEADER_SESSION.to_string(),
                epoch: 1,
            })
            .await
    });
    assert_eq!(
        finish_task(&recovered_domain, seal).unwrap().fragment_epoch,
        1
    );

    let empty = CrashImage {
        directories: BTreeSet::from([".".to_string()]),
        files: BTreeMap::new(),
    };
    let (_empty_dir, _empty_model, empty_domain, amnesiac) =
        recovered_follower(&empty, "follower-amnesiac");
    let amnesiac_for_seal = amnesiac.clone();
    let seal = empty_domain.spawn_root("amnesiac-seal", async move {
        amnesiac_for_seal
            .seal(&crate::node_log::SealReq {
                leader: LEADER_SESSION.to_string(),
                epoch: 1,
            })
            .await
    });
    let response = finish_task(&empty_domain, seal).unwrap();
    assert_eq!(response.fragment_epoch, 0);
    assert_eq!(response.end, 0);

    let policy_hash = crate::conformance_world_s3_tests::s5b_policy_scenarios_repeat_exactly()
        .expect("the separate follower-policy Worlds must repeat their expected outcomes");
    assert_eq!(policy_hash.len(), 64);
}
