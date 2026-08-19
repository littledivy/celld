// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// The deterministic World's staged object store.
//
// This file stays in the private corpus. The engine includes it only under
// `celld_internal_tests`, so the public crate does not ship the model.

use crate::asyncrt::{self, SpawnSite, TaskId};
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::future::poll_fn;
use futures_util::stream::{self, BoxStream};
use futures_util::{FutureExt as _, Stream, StreamExt as _};
use object_store::path::Path;
use object_store::{
    Attributes, Error, GetOptions, GetRange, GetResult, GetResultPayload, ListResult,
    MultipartUpload, ObjectMeta, ObjectStore, PutMode, PutMultipartOpts, PutOptions, PutPayload,
    PutResult, Result as StoreResult, UploadPart,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, SystemTime};

const STORE_NAME: &str = "celld-sim-store";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StoreVersion(pub u64);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StoreOpId {
    pub submitting_task: TaskId,
    pub site: SpawnSite,
    pub ordinal: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoreStage {
    Submitted,
    BodyAccepted,
    Committed,
    RejectedEarly,
    RejectedAtCommit,
    Dropped,
    ResponseDelivered,
    ResponseLost,
    Silence,
    HeadDelivered,
    BodyDelivered,
    BodyError,
    BodyTruncated { length: usize },
    ListPageDelivered,
    ListError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationClass {
    Put,
    Delete,
    Copy,
    MultipartInit,
    MultipartPart,
    MultipartComplete,
    MultipartAbort,
    Get,
    ListPage,
    ListDelimiter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StoreSabotage {
    ApplyStaleCas,
    ReportCommittedAsCleanRejection,
    PublishMultipartPart,
    CommitDroppedBeforeBodyAccepted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingStoreOp {
    pub id: StoreOpId,
    pub class: OperationClass,
    pub key: Option<String>,
    pub phase: String,
    pub caller_alive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreJournalEntry {
    pub sequence: u64,
    pub operation: StoreOpId,
    pub class: OperationClass,
    pub stage: StoreStage,
    pub key: Option<String>,
    pub committed_version: Option<StoreVersion>,
    pub observation_version: Option<StoreVersion>,
    pub blob_sha256: Option<String>,
}

#[derive(Clone)]
struct StoredObject {
    body: Arc<[u8]>,
    attributes: Attributes,
    etag: String,
    version: String,
    modified_ms: u64,
}

/// The etag and version one commit minted for its own write. A successful
/// response must answer these, never whatever object lives at the key when the
/// response is delivered: commit and delivery are separate stages, so a later
/// same-key commit moves the key and a delete removes it. Real S3 derives the
/// PUT response ETag from the request body, and `object_store::InMemory`
/// returns the etag captured for the write it performed.
#[derive(Clone)]
struct CommittedIdentity {
    etag: String,
    version: String,
}

impl StoredObject {
    fn identity(&self) -> CommittedIdentity {
        CommittedIdentity {
            etag: self.etag.clone(),
            version: self.version.clone(),
        }
    }

    fn meta(&self, location: Path) -> ObjectMeta {
        ObjectMeta {
            location,
            last_modified: (SystemTime::UNIX_EPOCH + Duration::from_millis(self.modified_ms))
                .into(),
            size: self.body.len(),
            e_tag: Some(self.etag.clone()),
            version: Some(self.version.clone()),
        }
    }
}

/// One persistent ordered-map node. Updates copy only the search path and
/// share every untouched subtree and immutable object body.
#[derive(Clone)]
struct MapNode {
    key: Path,
    value: Option<StoredObject>,
    left: Option<Arc<MapNode>>,
    right: Option<Arc<MapNode>>,
}

#[derive(Clone, Default)]
struct PersistentMap {
    root: Option<Arc<MapNode>>,
}

impl PersistentMap {
    fn get(&self, key: &Path) -> Option<StoredObject> {
        let mut node = self.root.as_ref();
        while let Some(current) = node {
            match key.cmp(&current.key) {
                std::cmp::Ordering::Less => node = current.left.as_ref(),
                std::cmp::Ordering::Greater => node = current.right.as_ref(),
                std::cmp::Ordering::Equal => return current.value.clone(),
            }
        }
        None
    }

    fn update(&self, key: Path, value: Option<StoredObject>) -> Self {
        fn insert(
            node: Option<&Arc<MapNode>>,
            key: Path,
            value: Option<StoredObject>,
        ) -> Arc<MapNode> {
            let Some(current) = node else {
                return Arc::new(MapNode {
                    key,
                    value,
                    left: None,
                    right: None,
                });
            };
            match key.cmp(&current.key) {
                std::cmp::Ordering::Less => Arc::new(MapNode {
                    key: current.key.clone(),
                    value: current.value.clone(),
                    left: Some(insert(current.left.as_ref(), key, value)),
                    right: current.right.clone(),
                }),
                std::cmp::Ordering::Greater => Arc::new(MapNode {
                    key: current.key.clone(),
                    value: current.value.clone(),
                    left: current.left.clone(),
                    right: Some(insert(current.right.as_ref(), key, value)),
                }),
                std::cmp::Ordering::Equal => Arc::new(MapNode {
                    key,
                    value,
                    left: current.left.clone(),
                    right: current.right.clone(),
                }),
            }
        }
        Self {
            root: Some(insert(self.root.as_ref(), key, value)),
        }
    }

    fn materialize(&self) -> BTreeMap<Path, StoredObject> {
        fn visit(node: Option<&Arc<MapNode>>, output: &mut BTreeMap<Path, StoredObject>) {
            let Some(node) = node else {
                return;
            };
            visit(node.left.as_ref(), output);
            match &node.value {
                Some(value) => {
                    output.insert(node.key.clone(), value.clone());
                }
                None => {
                    output.remove(&node.key);
                }
            }
            visit(node.right.as_ref(), output);
        }
        let mut output = BTreeMap::new();
        visit(self.root.as_ref(), &mut output);
        output
    }
}

struct CommittedRoot {
    version: StoreVersion,
    objects: PersistentMap,
}

#[derive(Clone)]
pub struct StoreSnapshot {
    pub version: StoreVersion,
    root: Arc<CommittedRoot>,
    pub journal_position: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotObject {
    pub body: Vec<u8>,
    pub created_at_ms: u64,
}

impl StoreSnapshot {
    pub fn object(&self, key: &str) -> Option<Vec<u8>> {
        self.root
            .objects
            .get(&Path::from(key))
            .map(|object| object.body.to_vec())
    }

    pub fn objects(&self) -> BTreeMap<String, Vec<u8>> {
        self.root
            .objects
            .materialize()
            .into_iter()
            .map(|(key, object)| (key.to_string(), object.body.to_vec()))
            .collect()
    }

    pub fn observed_objects(&self) -> BTreeMap<String, SnapshotObject> {
        self.root
            .objects
            .materialize()
            .into_iter()
            .map(|(key, object)| {
                (
                    key.to_string(),
                    SnapshotObject {
                        body: object.body.to_vec(),
                        created_at_ms: object.modified_ms,
                    },
                )
            })
            .collect()
    }
}

pub struct SimStoreBranch {
    base: StoreSnapshot,
    changes: BTreeMap<Path, Option<StoredObject>>,
}

impl SimStoreBranch {
    pub fn put(&mut self, key: impl Into<Path>, body: impl Into<Vec<u8>>) {
        let key = key.into();
        let body = Arc::<[u8]>::from(body.into());
        self.changes.insert(
            key,
            Some(StoredObject {
                body,
                attributes: Attributes::default(),
                etag: "scratch".to_string(),
                version: "scratch".to_string(),
                modified_ms: 0,
            }),
        );
    }

    pub fn delete(&mut self, key: impl Into<Path>) {
        self.changes.insert(key.into(), None);
    }

    pub fn object(&self, key: &str) -> Option<Vec<u8>> {
        let path = Path::from(key);
        if let Some(value) = self.changes.get(&path) {
            return value.as_ref().map(|object| object.body.to_vec());
        }
        self.base.object(key)
    }

    pub fn objects(&self) -> BTreeMap<String, Vec<u8>> {
        let mut output = self.base.objects();
        for (key, value) in &self.changes {
            match value {
                Some(object) => {
                    output.insert(key.to_string(), object.body.to_vec());
                }
                None => {
                    output.remove(key.as_ref());
                }
            }
        }
        output
    }
}

#[derive(Clone)]
enum Mutation {
    Put {
        key: Path,
        body: Arc<[u8]>,
        mode: PutMode,
        attributes: Attributes,
    },
    Delete {
        key: Path,
    },
    Copy {
        from: Path,
        to: Path,
        if_not_exists: bool,
    },
    MultipartInit {
        upload: u64,
        key: Path,
        attributes: Attributes,
    },
    MultipartPart {
        upload: u64,
        part: u64,
        body: Arc<[u8]>,
    },
    MultipartComplete {
        upload: u64,
        key: Path,
    },
    MultipartAbort {
        upload: u64,
    },
}

#[derive(Clone)]
enum Operation {
    Mutation(Mutation),
    Get {
        key: Path,
        options: GetOptions,
    },
    ListPage {
        prefix: Option<Path>,
        after: Option<Path>,
    },
    ListDelimiter {
        prefix: Option<Path>,
    },
}

impl Operation {
    fn class(&self) -> OperationClass {
        match self {
            Self::Mutation(Mutation::Put { .. }) => OperationClass::Put,
            Self::Mutation(Mutation::Delete { .. }) => OperationClass::Delete,
            Self::Mutation(Mutation::Copy { .. }) => OperationClass::Copy,
            Self::Mutation(Mutation::MultipartInit { .. }) => OperationClass::MultipartInit,
            Self::Mutation(Mutation::MultipartPart { .. }) => OperationClass::MultipartPart,
            Self::Mutation(Mutation::MultipartComplete { .. }) => OperationClass::MultipartComplete,
            Self::Mutation(Mutation::MultipartAbort { .. }) => OperationClass::MultipartAbort,
            Self::Get { .. } => OperationClass::Get,
            Self::ListPage { .. } => OperationClass::ListPage,
            Self::ListDelimiter { .. } => OperationClass::ListDelimiter,
        }
    }

    fn key(&self) -> Option<&Path> {
        match self {
            Self::Mutation(Mutation::Put { key, .. })
            | Self::Mutation(Mutation::Delete { key })
            | Self::Mutation(Mutation::MultipartInit { key, .. })
            | Self::Mutation(Mutation::MultipartComplete { key, .. })
            | Self::Get { key, .. } => Some(key),
            Self::Mutation(Mutation::Copy { to, .. }) => Some(to),
            Self::Mutation(Mutation::MultipartPart { .. })
            | Self::Mutation(Mutation::MultipartAbort { .. })
            | Self::ListPage { .. }
            | Self::ListDelimiter { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Terminal {
    Committed,
    RejectedEarly,
    RejectedAtCommit(ConditionError),
    Dropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConditionError {
    AlreadyExists,
    Precondition,
    NotFound,
    InvalidMultipart,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Submitted,
    BodyAccepted,
    Terminal(Terminal),
    HeadDelivered,
    WaitingBody,
    WaitingListPage,
}

struct PartSet {
    key: Path,
    attributes: Attributes,
    parts: BTreeMap<u64, Arc<[u8]>>,
    abandoned: bool,
}

struct PageResult {
    objects: Vec<ObjectMeta>,
    done: bool,
    observation_version: StoreVersion,
}

struct HeadResult {
    meta: ObjectMeta,
    attributes: Attributes,
    range: Range<usize>,
    head_only: bool,
}

enum OpResponse {
    Put(StoreResult<PutResult>),
    Unit(StoreResult<()>),
    Upload(StoreResult<u64>),
    Head(StoreResult<HeadResult>),
    Page(StoreResult<PageResult>),
    Delimiter(StoreResult<ListResult>),
}

struct InFlightOp {
    source: (String, u64),
    operation: Operation,
    phase: Phase,
    caller_alive: bool,
    response: Option<OpResponse>,
    response_waker: Option<Waker>,
    pinned_root: Option<Arc<CommittedRoot>>,
    pinned_body: Option<Arc<[u8]>>,
    body_response: Option<StoreResult<Bytes>>,
    body_waker: Option<Waker>,
    committed_version: Option<StoreVersion>,
    committed_identity: Option<CommittedIdentity>,
    observation_version: Option<StoreVersion>,
    blob_sha256: Option<String>,
}

struct WeakJournalMutation {
    version: StoreVersion,
    key: Path,
    body: Option<Weak<[u8]>>,
    metadata: Option<(Attributes, String, String, u64)>,
}

struct StoreState {
    committed: Arc<CommittedRoot>,
    roots: BTreeMap<StoreVersion, Weak<CommittedRoot>>,
    next_version: u64,
    next_etag: u64,
    next_upload: u64,
    op_ordinals: BTreeMap<(TaskId, SpawnSite), u64>,
    in_flight: BTreeMap<StoreOpId, InFlightOp>,
    multipart: BTreeMap<u64, PartSet>,
    journal: Vec<StoreJournalEntry>,
    mutations: Vec<WeakJournalMutation>,
    blobs: BTreeMap<String, Weak<[u8]>>,
    sabotages: BTreeSet<StoreSabotage>,
    quarantined: BTreeSet<(String, u64)>,
    partitioned: BTreeSet<(String, u64)>,
    held_prefixes: BTreeMap<(String, u64), BTreeSet<String>>,
}

impl Default for StoreState {
    fn default() -> Self {
        let root = Arc::new(CommittedRoot {
            version: StoreVersion(0),
            objects: PersistentMap::default(),
        });
        let mut roots = BTreeMap::new();
        roots.insert(StoreVersion(0), Arc::downgrade(&root));
        Self {
            committed: root,
            roots,
            next_version: 1,
            next_etag: 1,
            next_upload: 1,
            op_ordinals: BTreeMap::new(),
            in_flight: BTreeMap::new(),
            multipart: BTreeMap::new(),
            journal: Vec::new(),
            mutations: Vec::new(),
            blobs: BTreeMap::new(),
            sabotages: BTreeSet::new(),
            quarantined: BTreeSet::new(),
            partitioned: BTreeSet::new(),
            held_prefixes: BTreeMap::new(),
        }
    }
}

pub struct SimStore {
    state: Mutex<StoreState>,
    page_size: usize,
}

impl fmt::Debug for SimStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.state.lock().unwrap();
        formatter
            .debug_struct("SimStore")
            .field("version", &state.committed.version)
            .field("in_flight", &state.in_flight.len())
            .field("multipart", &state.multipart.len())
            .finish()
    }
}

impl Default for SimStore {
    fn default() -> Self {
        Self::new(2)
    }
}

impl SimStore {
    pub fn new(page_size: usize) -> Self {
        assert!(page_size > 0);
        Self {
            state: Mutex::new(StoreState::default()),
            page_size,
        }
    }

    pub fn node(self: &Arc<Self>, node: impl Into<String>, incarnation: u64) -> NodeStore {
        NodeStore {
            node: node.into(),
            incarnation,
            store: self.clone(),
            auto: false,
        }
    }

    pub fn automatic_node(
        self: &Arc<Self>,
        node: impl Into<String>,
        incarnation: u64,
    ) -> NodeStore {
        let mut node = self.node(node, incarnation);
        node.auto = true;
        node
    }

    pub fn version(&self) -> StoreVersion {
        self.state.lock().unwrap().committed.version
    }

    pub fn snapshot(&self) -> StoreSnapshot {
        let state = self.state.lock().unwrap();
        StoreSnapshot {
            version: state.committed.version,
            root: state.committed.clone(),
            journal_position: state.journal.len() as u64,
        }
    }

    pub fn pin(&self, at: StoreVersion) -> Option<StoreSnapshot> {
        let state = self.state.lock().unwrap();
        let root = state.roots.get(&at)?.upgrade()?;
        Some(StoreSnapshot {
            version: at,
            root,
            journal_position: state.journal.len() as u64,
        })
    }

    pub fn branch(&self, from: &StoreSnapshot) -> SimStoreBranch {
        SimStoreBranch {
            base: from.clone(),
            changes: BTreeMap::new(),
        }
    }

    /// Create an isolated mutable store whose initial truth is the exact
    /// immutable root held by `from`. Object bodies and the persistent map stay
    /// shared until the fork commits a change.
    pub fn fork(&self, from: &StoreSnapshot) -> Arc<Self> {
        let mut roots = BTreeMap::new();
        roots.insert(from.version, Arc::downgrade(&from.root));
        let mut blobs = BTreeMap::new();
        for object in from.root.objects.materialize().into_values() {
            blobs.insert(body_sha(&object.body), Arc::downgrade(&object.body));
        }
        Arc::new(Self {
            state: Mutex::new(StoreState {
                committed: from.root.clone(),
                roots,
                next_version: from.version.0.saturating_add(1),
                next_etag: from.version.0.saturating_add(1),
                next_upload: 1,
                op_ordinals: BTreeMap::new(),
                in_flight: BTreeMap::new(),
                multipart: BTreeMap::new(),
                journal: Vec::new(),
                mutations: Vec::new(),
                blobs,
                sabotages: BTreeSet::new(),
                quarantined: BTreeSet::new(),
                partitioned: BTreeSet::new(),
                held_prefixes: BTreeMap::new(),
            }),
            page_size: self.page_size,
        })
    }

    pub fn pending(&self) -> Vec<PendingStoreOp> {
        self.state
            .lock()
            .unwrap()
            .in_flight
            .iter()
            .map(|(id, operation)| PendingStoreOp {
                id: id.clone(),
                class: operation.operation.class(),
                key: operation.operation.key().map(ToString::to_string),
                phase: format!("{:?}", operation.phase),
                caller_alive: operation.caller_alive,
            })
            .collect()
    }

    /// Reject future facade calls from one dead incarnation while retaining
    /// every operation that already crossed the store boundary.
    pub fn quarantine_node(&self, node: &str, incarnation: u64) {
        let source = (node.to_string(), incarnation);
        let mut state = self.state.lock().unwrap();
        state.quarantined.insert(source.clone());
        for operation in state.in_flight.values_mut() {
            if operation.source == source {
                operation.caller_alive = false;
                operation.response_waker = None;
                operation.body_waker = None;
            }
        }
    }

    pub fn node_is_quarantined(&self, node: &str, incarnation: u64) -> bool {
        self.state
            .lock()
            .unwrap()
            .quarantined
            .contains(&(node.to_string(), incarnation))
    }

    /// Hold new automatic operations from one live incarnation at their
    /// submitted stage. The World can still apply their later stages in any
    /// order, which distinguishes a partition from a logical crash.
    pub fn partition_node(&self, node: &str, incarnation: u64) {
        self.state
            .lock()
            .unwrap()
            .partitioned
            .insert((node.to_string(), incarnation));
    }

    pub fn heal_node_partition(&self, node: &str, incarnation: u64) {
        self.state
            .lock()
            .unwrap()
            .partitioned
            .remove(&(node.to_string(), incarnation));
    }

    pub fn node_is_partitioned(&self, node: &str, incarnation: u64) -> bool {
        self.state
            .lock()
            .unwrap()
            .partitioned
            .contains(&(node.to_string(), incarnation))
    }

    /// Hold automatic operations whose object key starts with `prefix`.
    /// This permits a fleet tape to partition the bucket durability lane while
    /// leaving the log-record CAS lane available on the same node facade.
    pub fn hold_prefix(&self, node: &str, incarnation: u64, prefix: impl Into<String>) {
        self.state
            .lock()
            .unwrap()
            .held_prefixes
            .entry((node.to_string(), incarnation))
            .or_default()
            .insert(prefix.into());
    }

    pub fn release_prefix(&self, node: &str, incarnation: u64, prefix: &str) {
        let mut state = self.state.lock().unwrap();
        let source = (node.to_string(), incarnation);
        if let Some(prefixes) = state.held_prefixes.get_mut(&source) {
            prefixes.remove(prefix);
            if prefixes.is_empty() {
                state.held_prefixes.remove(&source);
            }
        }
    }

    fn automatic_allowed(&self, id: &StoreOpId) -> bool {
        let state = self.state.lock().unwrap();
        let Some(operation) = state.in_flight.get(id) else {
            return false;
        };
        if state.partitioned.contains(&operation.source) {
            return false;
        }
        let Some(key) = operation.operation.key() else {
            return true;
        };
        !state
            .held_prefixes
            .get(&operation.source)
            .is_some_and(|prefixes| prefixes.iter().any(|prefix| key.as_ref().starts_with(prefix)))
    }

    pub fn arm_sabotage(&self, sabotage: StoreSabotage) {
        self.state.lock().unwrap().sabotages.insert(sabotage);
    }

    pub fn journal(&self) -> Vec<StoreJournalEntry> {
        self.state.lock().unwrap().journal.clone()
    }

    pub fn abandoned_uploads(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .multipart
            .values()
            .filter(|parts| parts.abandoned)
            .count()
    }

    pub fn collect_garbage(&self) -> (usize, usize) {
        let mut state = self.state.lock().unwrap();
        state.roots.retain(|_, root| root.strong_count() > 0);
        state.blobs.retain(|_, body| body.strong_count() > 0);
        (state.roots.len(), state.blobs.len())
    }

    pub fn materialize_from_journal(
        &self,
        version: StoreVersion,
    ) -> Option<BTreeMap<String, Vec<u8>>> {
        let state = self.state.lock().unwrap();
        let mut objects: BTreeMap<Path, StoredObject> = BTreeMap::new();
        for mutation in state
            .mutations
            .iter()
            .filter(|mutation| mutation.version <= version)
        {
            match (&mutation.body, &mutation.metadata) {
                (Some(body), Some((attributes, etag, object_version, modified_ms))) => {
                    let body = body.upgrade()?;
                    objects.insert(
                        mutation.key.clone(),
                        StoredObject {
                            body,
                            attributes: attributes.clone(),
                            etag: etag.clone(),
                            version: object_version.clone(),
                            modified_ms: *modified_ms,
                        },
                    );
                }
                (None, None) => {
                    objects.remove(&mutation.key);
                }
                _ => return None,
            }
        }
        Some(
            objects
                .into_iter()
                .map(|(key, object)| (key.to_string(), object.body.to_vec()))
                .collect(),
        )
    }

    pub fn legal_stages(&self, id: &StoreOpId) -> Vec<StoreStage> {
        let state = self.state.lock().unwrap();
        let Some(operation) = state.in_flight.get(id) else {
            return Vec::new();
        };
        match (&operation.operation, &operation.phase) {
            (Operation::Mutation(_), Phase::Submitted) => {
                let mut stages = vec![StoreStage::RejectedEarly, StoreStage::Silence];
                if operation.caller_alive {
                    stages.insert(0, StoreStage::BodyAccepted);
                } else if state
                    .sabotages
                    .contains(&StoreSabotage::CommitDroppedBeforeBodyAccepted)
                {
                    stages.insert(0, StoreStage::Committed);
                }
                stages
            }
            (Operation::Mutation(mutation), Phase::BodyAccepted) => {
                let condition = condition_error(&state, mutation);
                let mut stages = vec![StoreStage::Dropped, StoreStage::Silence];
                stages.insert(
                    0,
                    if condition.is_some() {
                        StoreStage::RejectedAtCommit
                    } else {
                        StoreStage::Committed
                    },
                );
                stages
            }
            (Operation::Mutation(_), Phase::Terminal(_)) if operation.response.is_none() => vec![
                StoreStage::ResponseDelivered,
                StoreStage::ResponseLost,
                StoreStage::Silence,
            ],
            (Operation::Get { .. }, Phase::Submitted) if operation.response.is_none() => vec![
                StoreStage::HeadDelivered,
                StoreStage::RejectedEarly,
                StoreStage::Silence,
            ],
            (Operation::Get { .. }, Phase::WaitingBody | Phase::HeadDelivered)
                if operation.body_response.is_none() =>
            {
                vec![
                    StoreStage::BodyDelivered,
                    StoreStage::BodyError,
                    StoreStage::ResponseLost,
                    StoreStage::Silence,
                ]
            }
            (Operation::Get { .. } | Operation::ListDelimiter { .. }, Phase::Terminal(_))
                if operation.response.is_none() =>
            {
                vec![
                    StoreStage::ResponseDelivered,
                    StoreStage::ResponseLost,
                    StoreStage::Silence,
                ]
            }
            (Operation::ListPage { .. }, Phase::Submitted | Phase::WaitingListPage)
                if operation.response.is_none() =>
            {
                vec![
                    StoreStage::ListPageDelivered,
                    StoreStage::ListError,
                    StoreStage::Silence,
                ]
            }
            (Operation::ListDelimiter { .. }, Phase::Submitted) if operation.response.is_none() => {
                vec![
                    StoreStage::HeadDelivered,
                    StoreStage::RejectedEarly,
                    StoreStage::Silence,
                ]
            }
            _ => Vec::new(),
        }
    }

    pub fn apply(&self, id: &StoreOpId, stage: StoreStage) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let legal = {
            drop(state);
            self.legal_stages(id)
        };
        let truncated_body = matches!(stage, StoreStage::BodyTruncated { .. })
            && matches!(
                self.state
                    .lock()
                    .unwrap()
                    .in_flight
                    .get(id)
                    .map(|operation| &operation.phase),
                Some(Phase::HeadDelivered | Phase::WaitingBody)
            );
        if stage != StoreStage::Silence && !truncated_body && !legal.contains(&stage) {
            return Err(format!(
                "stage {stage:?} is not legal for {id:?}; legal stages: {legal:?}"
            ));
        }
        state = self.state.lock().unwrap();
        if stage == StoreStage::Silence {
            append_journal(&mut state, id, stage, None, None, None);
            return Ok(());
        }

        match stage.clone() {
            StoreStage::Submitted => {
                return Err("Submitted is recorded when an operation registers".to_string());
            }
            StoreStage::BodyAccepted => {
                state.in_flight.get_mut(id).unwrap().phase = Phase::BodyAccepted;
            }
            StoreStage::RejectedEarly => {
                state.in_flight.get_mut(id).unwrap().phase =
                    Phase::Terminal(Terminal::RejectedEarly);
            }
            StoreStage::Dropped => {
                state.in_flight.get_mut(id).unwrap().phase = Phase::Terminal(Terminal::Dropped);
            }
            StoreStage::Committed => commit_mutation(&mut state, id)?,
            StoreStage::RejectedAtCommit => reject_at_commit(&mut state, id)?,
            StoreStage::ResponseDelivered => deliver_terminal(&mut state, id, false)?,
            StoreStage::ResponseLost => {
                let is_body = matches!(
                    state.in_flight.get(id).map(|operation| &operation.phase),
                    Some(Phase::HeadDelivered | Phase::WaitingBody)
                );
                if is_body {
                    let operation = state.in_flight.get_mut(id).unwrap();
                    operation.body_response = Some(Err(generic_error("response lost")));
                    wake(&mut operation.body_waker);
                } else {
                    deliver_terminal(&mut state, id, true)?;
                }
            }
            StoreStage::HeadDelivered => deliver_head(&mut state, id)?,
            StoreStage::BodyDelivered => deliver_body(&mut state, id, None)?,
            StoreStage::BodyError => {
                let operation = state.in_flight.get_mut(id).unwrap();
                operation.body_response = Some(Err(generic_error("body delivery failed")));
                operation.phase = Phase::WaitingBody;
                wake(&mut operation.body_waker);
            }
            StoreStage::BodyTruncated { length } => {
                deliver_body(&mut state, id, Some(length))?;
            }
            StoreStage::ListPageDelivered => deliver_list_page(&mut state, id, self.page_size)?,
            StoreStage::ListError => {
                let operation = state.in_flight.get_mut(id).unwrap();
                operation.response = Some(OpResponse::Page(Err(generic_error(
                    "list page delivery failed",
                ))));
                wake(&mut operation.response_waker);
            }
            StoreStage::Silence => unreachable!(),
        }

        let operation = state.in_flight.get(id).unwrap();
        let committed = operation.committed_version;
        let observed = operation.observation_version;
        let blob = operation.blob_sha256.clone();
        append_journal(&mut state, id, stage, committed, observed, blob);
        Ok(())
    }

    fn register(
        &self,
        node: &str,
        incarnation: u64,
        operation: Operation,
    ) -> StoreResult<StoreOpId> {
        let submitting_task = asyncrt::current_task_id().unwrap_or_else(fallback_task);
        let class = operation.class();
        let site = SpawnSite {
            file: format!("sim_store/{class:?}"),
            line: 0,
            column: 0,
        };
        let mut state = self.state.lock().unwrap();
        let source = (node.to_string(), incarnation);
        if state.quarantined.contains(&source) {
            return Err(generic_error("store facade is quarantined"));
        }
        let ordinal = state
            .op_ordinals
            .entry((submitting_task.clone(), site.clone()))
            .or_default();
        let id = StoreOpId {
            submitting_task,
            site,
            ordinal: *ordinal,
        };
        *ordinal = ordinal.saturating_add(1);
        let key = operation.key().map(ToString::to_string);
        let class = operation.class();
        assert!(state
            .in_flight
            .insert(
                id.clone(),
                InFlightOp {
                    source,
                    operation,
                    phase: Phase::Submitted,
                    caller_alive: true,
                    response: None,
                    response_waker: None,
                    pinned_root: None,
                    pinned_body: None,
                    body_response: None,
                    body_waker: None,
                    committed_version: None,
                    committed_identity: None,
                    observation_version: None,
                    blob_sha256: None,
                },
            )
            .is_none());
        let sequence = state.journal.len() as u64;
        state.journal.push(StoreJournalEntry {
            sequence,
            operation: id.clone(),
            class,
            stage: StoreStage::Submitted,
            key,
            committed_version: None,
            observation_version: None,
            blob_sha256: None,
        });
        Ok(id)
    }

    fn mark_caller_dropped(&self, id: &StoreOpId) {
        if let Some(operation) = self.state.lock().unwrap().in_flight.get_mut(id) {
            operation.caller_alive = false;
            operation.response_waker = None;
            operation.body_waker = None;
        }
    }

    fn finish(&self, id: &StoreOpId) {
        self.state.lock().unwrap().in_flight.remove(id);
    }

    fn auto_mutation(&self, id: &StoreOpId) {
        self.apply(id, StoreStage::BodyAccepted).unwrap();
        let next = self
            .legal_stages(id)
            .into_iter()
            .next()
            .expect("accepted mutation has a terminal stage");
        self.apply(id, next).unwrap();
        self.apply(id, StoreStage::ResponseDelivered).unwrap();
    }
}

fn fallback_task() -> TaskId {
    TaskId {
        incarnation: crate::asyncrt::IncarnationId::new("conformance", 0),
        root: "ambient".to_string(),
        path: Vec::new(),
    }
}

fn append_journal(
    state: &mut StoreState,
    id: &StoreOpId,
    stage: StoreStage,
    committed_version: Option<StoreVersion>,
    observation_version: Option<StoreVersion>,
    blob_sha256: Option<String>,
) {
    let Some(operation) = state.in_flight.get(id) else {
        return;
    };
    let sequence = state.journal.len() as u64;
    state.journal.push(StoreJournalEntry {
        sequence,
        operation: id.clone(),
        class: operation.operation.class(),
        stage,
        key: operation.operation.key().map(ToString::to_string),
        committed_version,
        observation_version,
        blob_sha256,
    });
}

fn wake(waker: &mut Option<Waker>) {
    if let Some(waker) = waker.take() {
        waker.wake();
    }
}

fn condition_error(state: &StoreState, mutation: &Mutation) -> Option<ConditionError> {
    match mutation {
        Mutation::Put { key, mode, .. } => match mode {
            PutMode::Overwrite => None,
            PutMode::Create => state
                .committed
                .objects
                .get(key)
                .is_some()
                .then_some(ConditionError::AlreadyExists),
            PutMode::Update(update) => {
                if state.sabotages.contains(&StoreSabotage::ApplyStaleCas) {
                    return None;
                }
                let current = state.committed.objects.get(key);
                let matches = current.is_some_and(|current| {
                    update
                        .e_tag
                        .as_ref()
                        .is_none_or(|etag| etag == &current.etag)
                        && update
                            .version
                            .as_ref()
                            .is_none_or(|version| version == &current.version)
                });
                (!matches).then_some(ConditionError::Precondition)
            }
        },
        Mutation::Delete { .. } => None,
        Mutation::Copy {
            from,
            to,
            if_not_exists,
        } => {
            if state.committed.objects.get(from).is_none() {
                Some(ConditionError::NotFound)
            } else if *if_not_exists && state.committed.objects.get(to).is_some() {
                Some(ConditionError::AlreadyExists)
            } else {
                None
            }
        }
        Mutation::MultipartInit { .. } => None,
        Mutation::MultipartPart { upload, .. }
        | Mutation::MultipartComplete { upload, .. }
        | Mutation::MultipartAbort { upload } => {
            (!state.multipart.contains_key(upload)).then_some(ConditionError::InvalidMultipart)
        }
    }
}

fn commit_mutation(state: &mut StoreState, id: &StoreOpId) -> Result<(), String> {
    let mutation = match &state.in_flight.get(id).unwrap().operation {
        Operation::Mutation(mutation) => mutation.clone(),
        _ => return Err("Committed applies only to a mutating operation".to_string()),
    };
    if let Some(error) = condition_error(state, &mutation) {
        return Err(format!(
            "commit condition fails with {error:?}; use RejectedAtCommit"
        ));
    }

    let mut committed_version = state.committed.version;
    let mut committed_identity = None;
    let mut blob_sha256 = None;
    match mutation {
        Mutation::Put {
            key,
            body,
            attributes,
            ..
        } => {
            let object = new_object(state, body, attributes);
            blob_sha256 = Some(body_sha(&object.body));
            committed_identity = Some(object.identity());
            committed_version = install_change(state, key, Some(object));
        }
        Mutation::Delete { key } => {
            if state.committed.objects.get(&key).is_some() {
                committed_version = install_change(state, key, None);
            }
        }
        Mutation::Copy { from, to, .. } => {
            let source = state.committed.objects.get(&from).unwrap();
            let object = new_object(state, source.body, source.attributes);
            blob_sha256 = Some(body_sha(&object.body));
            committed_identity = Some(object.identity());
            committed_version = install_change(state, to, Some(object));
        }
        Mutation::MultipartInit {
            upload,
            key,
            attributes,
        } => {
            state.multipart.insert(
                upload,
                PartSet {
                    key,
                    attributes,
                    parts: BTreeMap::new(),
                    abandoned: false,
                },
            );
        }
        Mutation::MultipartPart { upload, part, body } => {
            let publish_early = state
                .sabotages
                .contains(&StoreSabotage::PublishMultipartPart);
            let early = {
                let parts = state.multipart.get_mut(&upload).unwrap();
                parts.parts.insert(part, body);
                publish_early.then(|| {
                    let length = parts.parts.values().map(|part| part.len()).sum();
                    let mut body = Vec::with_capacity(length);
                    for part in parts.parts.values() {
                        body.extend_from_slice(part);
                    }
                    (parts.key.clone(), parts.attributes.clone(), body)
                })
            };
            if let Some((key, attributes, body)) = early {
                let object = new_object(state, Arc::from(body), attributes);
                blob_sha256 = Some(body_sha(&object.body));
                committed_identity = Some(object.identity());
                committed_version = install_change(state, key, Some(object));
            }
        }
        Mutation::MultipartComplete { upload, key } => {
            let parts = state.multipart.remove(&upload).unwrap();
            if parts.key != key {
                return Err("multipart completion key changed".to_string());
            }
            let length = parts.parts.values().map(|part| part.len()).sum();
            let mut body = Vec::with_capacity(length);
            for part in parts.parts.values() {
                body.extend_from_slice(part);
            }
            let object = new_object(state, Arc::from(body), parts.attributes);
            blob_sha256 = Some(body_sha(&object.body));
            committed_identity = Some(object.identity());
            committed_version = install_change(state, key, Some(object));
        }
        Mutation::MultipartAbort { upload } => {
            state.multipart.remove(&upload);
        }
    }
    let operation = state.in_flight.get_mut(id).unwrap();
    operation.phase = Phase::Terminal(Terminal::Committed);
    operation.committed_version = Some(committed_version);
    operation.committed_identity = committed_identity;
    operation.blob_sha256 = blob_sha256;
    Ok(())
}

fn reject_at_commit(state: &mut StoreState, id: &StoreOpId) -> Result<(), String> {
    let error = match &state.in_flight.get(id).unwrap().operation {
        Operation::Mutation(mutation) => condition_error(state, mutation),
        _ => None,
    }
    .ok_or_else(|| "the operation's commit condition succeeds".to_string())?;
    state.in_flight.get_mut(id).unwrap().phase = Phase::Terminal(Terminal::RejectedAtCommit(error));
    Ok(())
}

fn new_object(state: &mut StoreState, body: Arc<[u8]>, attributes: Attributes) -> StoredObject {
    let etag = format!("sim-etag-{}", state.next_etag);
    let version = format!("sim-version-{}", state.next_etag);
    let modified_ms = 1_609_459_200_000_u64.saturating_add(state.next_etag);
    state.next_etag = state.next_etag.saturating_add(1);
    let sha = body_sha(&body);
    state.blobs.insert(sha, Arc::downgrade(&body));
    StoredObject {
        body,
        attributes,
        etag,
        version,
        modified_ms,
    }
}

fn install_change(state: &mut StoreState, key: Path, object: Option<StoredObject>) -> StoreVersion {
    let version = StoreVersion(state.next_version);
    state.next_version = state.next_version.saturating_add(1);
    let root = Arc::new(CommittedRoot {
        version,
        objects: state.committed.objects.update(key.clone(), object.clone()),
    });
    state.roots.insert(version, Arc::downgrade(&root));
    state.committed = root;
    let (body, metadata) = object.map_or((None, None), |object| {
        (
            Some(Arc::downgrade(&object.body)),
            Some((
                object.attributes,
                object.etag,
                object.version,
                object.modified_ms,
            )),
        )
    });
    state.mutations.push(WeakJournalMutation {
        version,
        key,
        body,
        metadata,
    });
    version
}

fn deliver_terminal(state: &mut StoreState, id: &StoreOpId, lost: bool) -> Result<(), String> {
    let (operation, terminal, identity) = {
        let operation = state.in_flight.get(id).unwrap();
        let Phase::Terminal(terminal) = operation.phase else {
            return Err("response delivery requires a terminal operation".to_string());
        };
        (
            operation.operation.clone(),
            terminal,
            operation.committed_identity.clone(),
        )
    };
    let response = if lost {
        response_error(&operation, generic_error("response lost"))
    } else if terminal == Terminal::Committed
        && state
            .sabotages
            .contains(&StoreSabotage::ReportCommittedAsCleanRejection)
    {
        response_error(
            &operation,
            condition_store_error(&operation, ConditionError::Precondition),
        )
    } else {
        match terminal {
            Terminal::Committed => success_response(&operation, identity),
            Terminal::RejectedEarly => {
                response_error(&operation, generic_error("rejected before body acceptance"))
            }
            Terminal::Dropped => {
                response_error(&operation, generic_error("accepted body was dropped"))
            }
            Terminal::RejectedAtCommit(error) => {
                response_error(&operation, condition_store_error(&operation, error))
            }
        }
    };
    let in_flight = state.in_flight.get_mut(id).unwrap();
    in_flight.response = Some(response);
    wake(&mut in_flight.response_waker);
    Ok(())
}

fn success_response(operation: &Operation, identity: Option<CommittedIdentity>) -> OpResponse {
    match operation {
        Operation::Mutation(Mutation::Put { .. })
        | Operation::Mutation(Mutation::Copy { .. })
        | Operation::Mutation(Mutation::MultipartComplete { .. }) => {
            let identity = identity.expect("visible commit minted an object identity");
            OpResponse::Put(Ok(PutResult {
                e_tag: Some(identity.etag),
                version: Some(identity.version),
            }))
        }
        Operation::Mutation(Mutation::MultipartInit { upload, .. }) => {
            OpResponse::Upload(Ok(*upload))
        }
        Operation::Mutation(_) => OpResponse::Unit(Ok(())),
        _ => unreachable!(),
    }
}

fn response_error(operation: &Operation, error: Error) -> OpResponse {
    match operation {
        Operation::Mutation(Mutation::Put { .. })
        | Operation::Mutation(Mutation::Copy { .. })
        | Operation::Mutation(Mutation::MultipartComplete { .. }) => OpResponse::Put(Err(error)),
        Operation::Mutation(Mutation::MultipartInit { .. }) => OpResponse::Upload(Err(error)),
        Operation::Mutation(_) => OpResponse::Unit(Err(error)),
        Operation::Get { .. } => OpResponse::Head(Err(error)),
        Operation::ListPage { .. } => OpResponse::Page(Err(error)),
        Operation::ListDelimiter { .. } => OpResponse::Delimiter(Err(error)),
    }
}

fn deliver_head(state: &mut StoreState, id: &StoreOpId) -> Result<(), String> {
    let operation = state.in_flight.get(id).unwrap().operation.clone();
    match operation {
        Operation::Get { key, options } => {
            let root = state.committed.clone();
            let Some(object) = root.objects.get(&key) else {
                let operation = state.in_flight.get_mut(id).unwrap();
                operation.response = Some(OpResponse::Head(Err(not_found(&key))));
                wake(&mut operation.response_waker);
                return Ok(());
            };
            if let Err(error) = check_get_preconditions(&key, &object, &options) {
                let operation = state.in_flight.get_mut(id).unwrap();
                operation.response = Some(OpResponse::Head(Err(error)));
                wake(&mut operation.response_waker);
                return Ok(());
            }
            let range = match &options.range {
                Some(range) => match resolve_range(range, object.body.len()) {
                    Ok(range) => range,
                    Err(error) => {
                        let operation = state.in_flight.get_mut(id).unwrap();
                        operation.response = Some(OpResponse::Head(Err(generic_error(error))));
                        wake(&mut operation.response_waker);
                        return Ok(());
                    }
                },
                None => 0..object.body.len(),
            };
            let operation = state.in_flight.get_mut(id).unwrap();
            operation.pinned_root = Some(root.clone());
            operation.pinned_body = Some(object.body.clone());
            operation.observation_version = Some(root.version);
            operation.phase = if options.head {
                Phase::HeadDelivered
            } else {
                Phase::WaitingBody
            };
            operation.response = Some(OpResponse::Head(Ok(HeadResult {
                meta: object.meta(key),
                attributes: object.attributes,
                range,
                head_only: options.head,
            })));
            wake(&mut operation.response_waker);
        }
        Operation::ListDelimiter { prefix } => {
            let root = state.committed.clone();
            let mut objects = Vec::new();
            let mut common_prefixes = BTreeSet::new();
            for (key, object) in root.objects.materialize() {
                if !matches_prefix(&key, prefix.as_ref()) {
                    continue;
                }
                let remainder: Vec<_> = match &prefix {
                    Some(prefix) => key.prefix_match(prefix).unwrap().collect(),
                    None => key.parts().collect(),
                };
                if remainder.len() <= 1 {
                    objects.push(object.meta(key));
                } else {
                    let base = prefix.clone().unwrap_or_default();
                    common_prefixes.insert(base.child(remainder[0].as_ref()));
                }
            }
            let operation = state.in_flight.get_mut(id).unwrap();
            operation.observation_version = Some(root.version);
            operation.response = Some(OpResponse::Delimiter(Ok(ListResult {
                common_prefixes: common_prefixes.into_iter().collect(),
                objects,
            })));
            operation.phase = Phase::HeadDelivered;
            wake(&mut operation.response_waker);
        }
        _ => return Err("HeadDelivered applies only to a GET or delimiter list".to_string()),
    }
    Ok(())
}

fn deliver_body(
    state: &mut StoreState,
    id: &StoreOpId,
    truncate: Option<usize>,
) -> Result<(), String> {
    let operation = state.in_flight.get_mut(id).unwrap();
    let body = operation
        .pinned_body
        .as_ref()
        .ok_or_else(|| "GET head has no pinned body".to_string())?;
    let Operation::Get { options, .. } = &operation.operation else {
        return Err("BodyDelivered applies only to a GET".to_string());
    };
    let range = options
        .range
        .as_ref()
        .map_or_else(
            || Ok(0..body.len()),
            |range| resolve_range(range, body.len()),
        )
        .map_err(|error| error.to_string())?;
    let mut bytes = Bytes::copy_from_slice(&body[range]);
    if let Some(length) = truncate {
        bytes.truncate(length.min(bytes.len()));
    }
    operation.body_response = Some(Ok(bytes));
    operation.phase = Phase::WaitingBody;
    wake(&mut operation.body_waker);
    Ok(())
}

fn deliver_list_page(
    state: &mut StoreState,
    id: &StoreOpId,
    page_size: usize,
) -> Result<(), String> {
    let (prefix, after) = match &state.in_flight.get(id).unwrap().operation {
        Operation::ListPage { prefix, after } => (prefix.clone(), after.clone()),
        _ => return Err("ListPageDelivered applies only to a list".to_string()),
    };
    let root = state.committed.clone();
    let all = root.objects.materialize();
    let mut candidates = all
        .into_iter()
        .filter(|(key, _)| matches_prefix(key, prefix.as_ref()))
        .filter(|(key, _)| after.as_ref().is_none_or(|after| key > after));
    let mut objects = Vec::new();
    for _ in 0..page_size {
        let Some((key, object)) = candidates.next() else {
            break;
        };
        objects.push(object.meta(key));
    }
    let done = candidates.next().is_none();
    let operation = state.in_flight.get_mut(id).unwrap();
    operation.observation_version = Some(root.version);
    operation.phase = Phase::WaitingListPage;
    operation.response = Some(OpResponse::Page(Ok(PageResult {
        objects,
        done,
        observation_version: root.version,
    })));
    wake(&mut operation.response_waker);
    Ok(())
}

fn matches_prefix(key: &Path, prefix: Option<&Path>) -> bool {
    prefix.is_none_or(|prefix| key.prefix_matches(prefix))
}

fn check_get_preconditions(
    key: &Path,
    object: &StoredObject,
    options: &GetOptions,
) -> StoreResult<()> {
    if let Some(version) = &options.version {
        if version != &object.version {
            return Err(not_found(key));
        }
    }
    let last_modified = object.meta(key.clone()).last_modified;
    if let Some(expected) = &options.if_match {
        if expected != "*"
            && expected
                .split(',')
                .map(str::trim)
                .all(|candidate| candidate != object.etag)
        {
            return Err(precondition(key, "etag did not match"));
        }
    } else if let Some(date) = options.if_unmodified_since {
        if last_modified > date {
            return Err(precondition(
                key,
                "object changed after if-unmodified-since",
            ));
        }
    }
    if let Some(excluded) = &options.if_none_match {
        if excluded == "*"
            || excluded
                .split(',')
                .map(str::trim)
                .any(|candidate| candidate == object.etag)
        {
            return Err(Error::NotModified {
                path: key.to_string(),
                source: boxed("etag matched if-none-match"),
            });
        }
    } else if let Some(date) = options.if_modified_since {
        if last_modified <= date {
            return Err(Error::NotModified {
                path: key.to_string(),
                source: boxed("object did not change after if-modified-since"),
            });
        }
    }
    Ok(())
}

fn resolve_range(range: &GetRange, length: usize) -> Result<Range<usize>, &'static str> {
    match range {
        GetRange::Bounded(range) if range.end <= range.start => Err("range is empty"),
        GetRange::Bounded(range) if range.start >= length => Err("range starts past the object"),
        GetRange::Bounded(range) => Ok(range.start..range.end.min(length)),
        GetRange::Offset(offset) if *offset >= length => Err("offset starts past the object"),
        GetRange::Offset(offset) => Ok(*offset..length),
        GetRange::Suffix(length_from_end) => Ok(length.saturating_sub(*length_from_end)..length),
    }
}

fn condition_store_error(operation: &Operation, error: ConditionError) -> Error {
    let path = operation.key().map(ToString::to_string).unwrap_or_default();
    match error {
        ConditionError::AlreadyExists => Error::AlreadyExists {
            path,
            source: boxed("destination already exists"),
        },
        ConditionError::Precondition => Error::Precondition {
            path,
            source: boxed("update token does not match"),
        },
        ConditionError::NotFound => Error::NotFound {
            path,
            source: boxed("source does not exist"),
        },
        ConditionError::InvalidMultipart => generic_error("multipart upload does not exist"),
    }
}

fn generic_error(message: &'static str) -> Error {
    Error::Generic {
        store: STORE_NAME,
        source: boxed(message),
    }
}

fn not_found(path: &Path) -> Error {
    Error::NotFound {
        path: path.to_string(),
        source: boxed("object does not exist"),
    }
}

fn precondition(path: &Path, message: &'static str) -> Error {
    Error::Precondition {
        path: path.to_string(),
        source: boxed(message),
    }
}

fn boxed(message: &'static str) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(std::io::Error::other(message))
}

fn body_sha(body: &[u8]) -> String {
    Sha256::digest(body)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

struct CallerGuard {
    store: Arc<SimStore>,
    operation: StoreOpId,
    armed: bool,
}

impl Drop for CallerGuard {
    fn drop(&mut self) {
        if self.armed {
            self.store.mark_caller_dropped(&self.operation);
        }
    }
}

async fn wait_response(store: Arc<SimStore>, operation: StoreOpId) -> OpResponse {
    let mut guard = CallerGuard {
        store: store.clone(),
        operation: operation.clone(),
        armed: true,
    };
    let response = poll_fn(|context| {
        let mut state = store.state.lock().unwrap();
        let operation = state
            .in_flight
            .get_mut(&operation)
            .expect("registered store operation disappeared");
        if let Some(response) = operation.response.take() {
            Poll::Ready(response)
        } else {
            operation.response_waker = Some(context.waker().clone());
            Poll::Pending
        }
    })
    .await;
    guard.armed = false;
    response
}

struct BodyStream {
    store: Arc<SimStore>,
    operation: StoreOpId,
    auto: bool,
    done: bool,
}

impl Stream for BodyStream {
    type Item = StoreResult<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        let automatic = self.auto && self.store.automatic_allowed(&self.operation);
        if automatic {
            self.store
                .apply(&self.operation, StoreStage::BodyDelivered)
                .expect("automatic body delivery");
            self.auto = false;
        }
        let response = {
            let mut state = self.store.state.lock().unwrap();
            let operation = state
                .in_flight
                .get_mut(&self.operation)
                .expect("GET disappeared before body delivery");
            if let Some(response) = operation.body_response.take() {
                Some(response)
            } else {
                operation.body_waker = Some(context.waker().clone());
                None
            }
        };
        let Some(response) = response else {
            return Poll::Pending;
        };
        self.done = true;
        self.store.finish(&self.operation);
        Poll::Ready(Some(response))
    }
}

impl Drop for BodyStream {
    fn drop(&mut self) {
        if !self.done {
            self.store.mark_caller_dropped(&self.operation);
        }
    }
}

#[derive(Clone)]
pub struct NodeStore {
    pub node: String,
    pub incarnation: u64,
    store: Arc<SimStore>,
    auto: bool,
}

impl fmt::Debug for NodeStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NodeStore")
            .field("node", &self.node)
            .field("incarnation", &self.incarnation)
            .field("auto", &self.auto)
            .finish()
    }
}

impl fmt::Display for NodeStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "sim://{}/i{}", self.node, self.incarnation)
    }
}

impl NodeStore {
    fn automatic(&self, id: &StoreOpId) -> bool {
        self.auto && self.store.automatic_allowed(id)
    }

    fn register(&self, operation: Operation) -> StoreResult<StoreOpId> {
        self.store
            .register(&self.node, self.incarnation, operation)
    }

    async fn mutation(&self, mutation: Mutation) -> StoreResult<OpResponse> {
        let id = self.register(Operation::Mutation(mutation))?;
        if self.automatic(&id) {
            self.store.auto_mutation(&id);
        }
        let response = wait_response(self.store.clone(), id.clone()).await;
        self.store.finish(&id);
        Ok(response)
    }

    async fn list_page(
        &self,
        prefix: Option<Path>,
        after: Option<Path>,
    ) -> StoreResult<PageResult> {
        let id = self.register(Operation::ListPage { prefix, after })?;
        if self.automatic(&id) {
            self.store
                .apply(&id, StoreStage::ListPageDelivered)
                .expect("automatic list page");
        }
        let response = wait_response(self.store.clone(), id.clone()).await;
        self.store.finish(&id);
        match response {
            OpResponse::Page(result) => result,
            _ => unreachable!(),
        }
    }

    async fn multipart_part(&self, upload: u64, part: u64, body: Arc<[u8]>) -> StoreResult<()> {
        match self
            .mutation(Mutation::MultipartPart { upload, part, body })
            .await?
        {
            OpResponse::Unit(result) => result,
            _ => unreachable!(),
        }
    }

    fn abandon(&self, upload: u64) {
        if let Some(parts) = self.store.state.lock().unwrap().multipart.get_mut(&upload) {
            parts.abandoned = true;
        }
    }
}

#[async_trait]
impl ObjectStore for NodeStore {
    async fn put_opts(
        &self,
        location: &Path,
        payload: PutPayload,
        options: PutOptions,
    ) -> StoreResult<PutResult> {
        let body = Arc::<[u8]>::from(Bytes::from(payload).to_vec());
        match self
            .mutation(Mutation::Put {
                key: location.clone(),
                body,
                mode: options.mode,
                attributes: options.attributes,
            })
            .await?
        {
            OpResponse::Put(result) => result,
            _ => unreachable!(),
        }
    }

    async fn put_multipart_opts(
        &self,
        location: &Path,
        options: PutMultipartOpts,
    ) -> StoreResult<Box<dyn MultipartUpload>> {
        let upload = {
            let mut state = self.store.state.lock().unwrap();
            let upload = state.next_upload;
            state.next_upload = state.next_upload.saturating_add(1);
            upload
        };
        let response = self
            .mutation(Mutation::MultipartInit {
                upload,
                key: location.clone(),
                attributes: options.attributes,
            })
            .await?;
        match response {
            OpResponse::Upload(result) => {
                result?;
                Ok(Box::new(SimMultipart {
                    node: self.clone(),
                    key: location.clone(),
                    upload,
                    next_part: 0,
                    finished: false,
                }))
            }
            _ => unreachable!(),
        }
    }

    async fn get_opts(&self, location: &Path, options: GetOptions) -> StoreResult<GetResult> {
        let id = self.register(Operation::Get {
            key: location.clone(),
            options,
        })?;
        if self.automatic(&id) {
            self.store
                .apply(&id, StoreStage::HeadDelivered)
                .expect("automatic GET head");
        }
        let response = wait_response(self.store.clone(), id.clone()).await;
        let head = match response {
            OpResponse::Head(Ok(result)) => result,
            OpResponse::Head(Err(error)) => {
                self.store.finish(&id);
                return Err(error);
            }
            _ => unreachable!(),
        };
        let payload = if head.head_only {
            self.store.finish(&id);
            GetResultPayload::Stream(stream::empty().boxed())
        } else {
            GetResultPayload::Stream(
                BodyStream {
                    store: self.store.clone(),
                    operation: id,
                    auto: self.auto,
                    done: false,
                }
                .boxed(),
            )
        };
        Ok(GetResult {
            payload,
            meta: head.meta,
            range: head.range,
            attributes: head.attributes,
        })
    }

    async fn delete(&self, location: &Path) -> StoreResult<()> {
        match self
            .mutation(Mutation::Delete {
                key: location.clone(),
            })
            .await?
        {
            OpResponse::Unit(result) => result,
            _ => unreachable!(),
        }
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'_, StoreResult<ObjectMeta>> {
        self.list_with_offset_inner(prefix.cloned(), None)
    }

    fn list_with_offset(
        &self,
        prefix: Option<&Path>,
        offset: &Path,
    ) -> BoxStream<'_, StoreResult<ObjectMeta>> {
        self.list_with_offset_inner(prefix.cloned(), Some(offset.clone()))
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> StoreResult<ListResult> {
        let id = self.register(Operation::ListDelimiter {
            prefix: prefix.cloned(),
        })?;
        if self.automatic(&id) {
            self.store
                .apply(&id, StoreStage::HeadDelivered)
                .expect("automatic delimiter list");
        }
        let response = wait_response(self.store.clone(), id.clone()).await;
        self.store.finish(&id);
        match response {
            OpResponse::Delimiter(result) => result,
            _ => unreachable!(),
        }
    }

    async fn copy(&self, from: &Path, to: &Path) -> StoreResult<()> {
        match self
            .mutation(Mutation::Copy {
                from: from.clone(),
                to: to.clone(),
                if_not_exists: false,
            })
            .await?
        {
            OpResponse::Put(result) => result.map(|_| ()),
            _ => unreachable!(),
        }
    }

    async fn copy_if_not_exists(&self, from: &Path, to: &Path) -> StoreResult<()> {
        match self
            .mutation(Mutation::Copy {
                from: from.clone(),
                to: to.clone(),
                if_not_exists: true,
            })
            .await?
        {
            OpResponse::Put(result) => result.map(|_| ()),
            _ => unreachable!(),
        }
    }
}

impl NodeStore {
    fn list_with_offset_inner(
        &self,
        prefix: Option<Path>,
        offset: Option<Path>,
    ) -> BoxStream<'_, StoreResult<ObjectMeta>> {
        struct Cursor {
            node: NodeStore,
            prefix: Option<Path>,
            after: Option<Path>,
            buffered: VecDeque<ObjectMeta>,
            done: bool,
            last_observation: StoreVersion,
        }
        let cursor = Cursor {
            node: self.clone(),
            prefix,
            after: offset,
            buffered: VecDeque::new(),
            done: false,
            last_observation: StoreVersion(0),
        };
        stream::try_unfold(cursor, |mut cursor| async move {
            loop {
                if let Some(object) = cursor.buffered.pop_front() {
                    cursor.after = Some(object.location.clone());
                    return Ok(Some((object, cursor)));
                }
                if cursor.done {
                    return Ok(None);
                }
                let page = cursor
                    .node
                    .list_page(cursor.prefix.clone(), cursor.after.clone())
                    .await?;
                cursor.done = page.done;
                cursor.last_observation = page.observation_version;
                cursor.buffered.extend(page.objects);
                if cursor.buffered.is_empty() && cursor.done {
                    return Ok(None);
                }
            }
        })
        .boxed()
    }
}

#[derive(Debug)]
struct SimMultipart {
    node: NodeStore,
    key: Path,
    upload: u64,
    next_part: u64,
    finished: bool,
}

#[async_trait]
impl MultipartUpload for SimMultipart {
    fn put_part(&mut self, data: PutPayload) -> UploadPart {
        let part = self.next_part;
        self.next_part = self.next_part.saturating_add(1);
        let node = self.node.clone();
        let upload = self.upload;
        let body = Arc::<[u8]>::from(Bytes::from(data).to_vec());
        async move { node.multipart_part(upload, part, body).await }.boxed()
    }

    async fn complete(&mut self) -> StoreResult<PutResult> {
        let response = self
            .node
            .mutation(Mutation::MultipartComplete {
                upload: self.upload,
                key: self.key.clone(),
            })
            .await?;
        match response {
            OpResponse::Put(result) => {
                self.finished = result.is_ok();
                result
            }
            _ => unreachable!(),
        }
    }

    async fn abort(&mut self) -> StoreResult<()> {
        let response = self
            .node
            .mutation(Mutation::MultipartAbort {
                upload: self.upload,
            })
            .await?;
        match response {
            OpResponse::Unit(result) => {
                self.finished = result.is_ok();
                result
            }
            _ => unreachable!(),
        }
    }
}

impl Drop for SimMultipart {
    fn drop(&mut self) {
        if !self.finished {
            self.node.abandon(self.upload);
        }
    }
}

#[tokio::test]
async fn automatic_store_passes_method_laws_and_ltx_client_suite() {
    let store = Arc::new(SimStore::new(2));
    let node = store.automatic_node("node-a", 0);
    let root = Path::from("laws/root");
    node.put(&root, Bytes::from_static(b"abcdef").into())
        .await
        .unwrap();
    assert_eq!(node.get_range(&root, 1..4).await.unwrap(), "bcd");
    let head = node.head(&root).await.unwrap();
    assert_eq!(head.size, 6);
    assert_eq!(head.e_tag, node.get(&root).await.unwrap().meta.e_tag);

    let created = node
        .put_opts(
            &Path::from("laws/create"),
            Bytes::from_static(b"first").into(),
            PutMode::Create.into(),
        )
        .await
        .unwrap();
    let duplicate = node
        .put_opts(
            &Path::from("laws/create"),
            Bytes::from_static(b"second").into(),
            PutMode::Create.into(),
        )
        .await;
    assert!(matches!(duplicate, Err(Error::AlreadyExists { .. })));
    node.put_opts(
        &Path::from("laws/create"),
        Bytes::from_static(b"updated").into(),
        PutMode::Update(created.into()).into(),
    )
    .await
    .unwrap();

    let mut upload = node.put_multipart(&Path::from("laws/multi")).await.unwrap();
    upload
        .put_part(Bytes::from_static(b"left-").into())
        .await
        .unwrap();
    upload
        .put_part(Bytes::from_static(b"right").into())
        .await
        .unwrap();
    upload.complete().await.unwrap();
    assert_eq!(
        node.get(&Path::from("laws/multi"))
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap(),
        "left-right"
    );

    let config = celld_ltx::ObjectStoreConfig {
        path: "client-suite".to_string(),
        ..Default::default()
    };
    let client = celld_ltx::ObjectStoreClient::with_store(config, Arc::new(node));
    celld_ltx::client::run_client_suite(&client).await;
}

#[tokio::test]
async fn automatic_store_passes_the_shipping_bucket_cas_probe() {
    let store = Arc::new(SimStore::new(2));
    let ordinary: Arc<dyn ObjectStore> = Arc::new(store.automatic_node("probe", 0));
    let conditional: Arc<dyn ObjectStore> = Arc::new(store.automatic_node("probe", 0));
    let bucket = crate::bucket::Bucket::with_stores(
        ordinary,
        conditional,
        crate::bucket::StorageBackend::S3,
        "sim-store-conformance".to_string(),
        String::new(),
    );
    bucket.probe_cas().await.unwrap();
}

#[derive(Debug, PartialEq, Eq)]
struct MethodLawOutcome {
    bounded: Vec<u8>,
    offset: Vec<u8>,
    suffix: Vec<u8>,
    token_consistent: bool,
    listed: Vec<String>,
    resumed: Vec<String>,
    delimiter_objects: Vec<String>,
    delimiter_prefixes: Vec<String>,
    deleted: Vec<String>,
    multipart: Vec<u8>,
    abandoned_visible: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum GetLawOutcome {
    Returned { range: Range<usize>, body: Vec<u8> },
    Precondition,
    NotModified,
    Generic,
}

async fn get_law_outcome(
    store: &Arc<dyn ObjectStore>,
    path: &Path,
    options: GetOptions,
) -> GetLawOutcome {
    match store.get_opts(path, options).await {
        Ok(result) => {
            let range = result.range.clone();
            let body = result.bytes().await.unwrap().to_vec();
            GetLawOutcome::Returned { range, body }
        }
        Err(Error::Precondition { .. }) => GetLawOutcome::Precondition,
        Err(Error::NotModified { .. }) => GetLawOutcome::NotModified,
        Err(Error::Generic { .. }) => GetLawOutcome::Generic,
        Err(error) => panic!("unexpected GET result: {error:?}"),
    }
}

async fn run_method_laws(store: Arc<dyn ObjectStore>) -> MethodLawOutcome {
    let root = Path::from("method/root");
    for (key, body) in [
        ("method/a", b"a".as_slice()),
        ("method/dir/one", b"one".as_slice()),
        ("method/dir/two", b"two".as_slice()),
        ("method/other/leaf", b"leaf".as_slice()),
        ("method/root", b"abcdef".as_slice()),
    ] {
        store
            .put(&Path::from(key), Bytes::copy_from_slice(body).into())
            .await
            .unwrap();
    }

    let bounded = store.get_range(&root, 1..4).await.unwrap().to_vec();
    let offset = store
        .get_opts(
            &root,
            GetOptions {
                range: Some(GetRange::Offset(3)),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap()
        .to_vec();
    let suffix = store
        .get_opts(
            &root,
            GetOptions {
                range: Some(GetRange::Suffix(2)),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap()
        .to_vec();
    let head = store.head(&root).await.unwrap();
    let get = store.get(&root).await.unwrap();
    let token_consistent = head.e_tag == get.meta.e_tag && head.version == get.meta.version;

    let mut listed = store
        .list(Some(&Path::from("method")))
        .map(|entry| entry.unwrap().location.to_string())
        .collect::<Vec<_>>()
        .await;
    listed.sort();
    let mut resumed = store
        .list_with_offset(Some(&Path::from("method")), &Path::from("method/dir/one"))
        .map(|entry| entry.unwrap().location.to_string())
        .collect::<Vec<_>>()
        .await;
    resumed.sort();
    let delimiter = store
        .list_with_delimiter(Some(&Path::from("method")))
        .await
        .unwrap();
    let mut delimiter_objects = delimiter
        .objects
        .into_iter()
        .map(|entry| entry.location.to_string())
        .collect::<Vec<_>>();
    delimiter_objects.sort();
    let mut delimiter_prefixes = delimiter
        .common_prefixes
        .into_iter()
        .map(|entry| entry.to_string())
        .collect::<Vec<_>>();
    delimiter_prefixes.sort();

    let delete_input = stream::iter([
        Ok(Path::from("method/dir/one")),
        Ok(Path::from("method/other/leaf")),
    ])
    .boxed();
    let mut deleted = store
        .delete_stream(delete_input)
        .map(|entry| entry.unwrap().to_string())
        .collect::<Vec<_>>()
        .await;
    deleted.sort();

    let mut multipart = store
        .put_multipart(&Path::from("method/multipart"))
        .await
        .unwrap();
    multipart
        .put_part(Bytes::from_static(b"left-").into())
        .await
        .unwrap();
    multipart
        .put_part(Bytes::from_static(b"right").into())
        .await
        .unwrap();
    multipart.complete().await.unwrap();
    let multipart = store
        .get(&Path::from("method/multipart"))
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap()
        .to_vec();

    let mut abandoned = store
        .put_multipart(&Path::from("method/abandoned"))
        .await
        .unwrap();
    abandoned
        .put_part(Bytes::from_static(b"not-visible").into())
        .await
        .unwrap();
    drop(abandoned);
    let abandoned_visible = store.head(&Path::from("method/abandoned")).await.is_ok();

    MethodLawOutcome {
        bounded,
        offset,
        suffix,
        token_consistent,
        listed,
        resumed,
        delimiter_objects,
        delimiter_prefixes,
        deleted,
        multipart,
        abandoned_visible,
    }
}

#[tokio::test]
async fn method_laws_match_upstream_in_memory() {
    let simulated = Arc::new(SimStore::new(2));
    let simulated: Arc<dyn ObjectStore> = Arc::new(simulated.automatic_node("method-laws", 0));
    let upstream: Arc<dyn ObjectStore> = Arc::new(object_store::memory::InMemory::new());
    let simulated = run_method_laws(simulated).await;
    let upstream = run_method_laws(upstream).await;
    assert_eq!(simulated, upstream);
    assert_eq!(simulated.bounded, b"bcd");
    assert_eq!(simulated.offset, b"def");
    assert_eq!(simulated.suffix, b"ef");
    assert!(simulated.token_consistent);
    assert!(!simulated.abandoned_visible);
}

async fn run_get_time_precondition_laws(store: Arc<dyn ObjectStore>) -> Vec<GetLawOutcome> {
    let path = Path::from("get-time-preconditions/object");
    store
        .put(&path, Bytes::from_static(b"abcdef").into())
        .await
        .unwrap();
    let meta = store.head(&path).await.unwrap();
    let modified = meta.last_modified;
    let earlier = modified - Duration::from_millis(1);
    let etag = meta.e_tag.unwrap();
    let cases = [
        GetOptions {
            if_unmodified_since: Some(earlier),
            ..Default::default()
        },
        GetOptions {
            if_unmodified_since: Some(modified),
            ..Default::default()
        },
        GetOptions {
            if_modified_since: Some(modified),
            ..Default::default()
        },
        GetOptions {
            if_modified_since: Some(earlier),
            ..Default::default()
        },
        GetOptions {
            if_match: Some(etag),
            if_unmodified_since: Some(earlier),
            ..Default::default()
        },
        GetOptions {
            if_none_match: Some("not-the-object-etag".to_string()),
            if_modified_since: Some(modified),
            ..Default::default()
        },
    ];
    let mut outcomes = Vec::with_capacity(cases.len());
    for options in cases {
        outcomes.push(get_law_outcome(&store, &path, options).await);
    }
    outcomes
}

#[tokio::test]
async fn get_time_preconditions_match_upstream_in_memory() {
    let simulated = Arc::new(SimStore::new(2));
    let simulated: Arc<dyn ObjectStore> =
        Arc::new(simulated.automatic_node("get-time-preconditions", 0));
    let upstream: Arc<dyn ObjectStore> = Arc::new(object_store::memory::InMemory::new());
    let simulated = run_get_time_precondition_laws(simulated).await;
    let upstream = run_get_time_precondition_laws(upstream).await;
    assert_eq!(simulated, upstream);
    assert!(matches!(simulated[0], GetLawOutcome::Precondition));
    assert!(matches!(simulated[1], GetLawOutcome::Returned { .. }));
    assert!(matches!(simulated[2], GetLawOutcome::NotModified));
    assert!(matches!(simulated[3], GetLawOutcome::Returned { .. }));
    assert!(matches!(simulated[4], GetLawOutcome::Returned { .. }));
    assert!(matches!(simulated[5], GetLawOutcome::Returned { .. }));
}

async fn run_get_range_error_laws(store: Arc<dyn ObjectStore>) -> Vec<GetLawOutcome> {
    let path = Path::from("get-range-errors/object");
    store
        .put(&path, Bytes::from_static(b"abcdef").into())
        .await
        .unwrap();
    let reversed_start = 3;
    let reversed_end = 2;
    let ranges = [
        GetRange::Bounded(2..2),
        GetRange::Bounded(reversed_start..reversed_end),
        GetRange::Bounded(6..7),
        GetRange::Offset(6),
        GetRange::Bounded(2..100),
        GetRange::Suffix(100),
        GetRange::Suffix(0),
    ];
    let mut outcomes = Vec::with_capacity(ranges.len());
    for range in ranges {
        outcomes.push(
            get_law_outcome(
                &store,
                &path,
                GetOptions {
                    range: Some(range),
                    ..Default::default()
                },
            )
            .await,
        );
    }
    outcomes
}

#[tokio::test]
async fn get_range_errors_match_upstream_in_memory() {
    let simulated = Arc::new(SimStore::new(2));
    let simulated: Arc<dyn ObjectStore> = Arc::new(simulated.automatic_node("get-range-errors", 0));
    let upstream: Arc<dyn ObjectStore> = Arc::new(object_store::memory::InMemory::new());
    let simulated = run_get_range_error_laws(simulated).await;
    let upstream = run_get_range_error_laws(upstream).await;
    assert_eq!(simulated, upstream);
    assert_eq!(
        simulated,
        vec![
            GetLawOutcome::Generic,
            GetLawOutcome::Generic,
            GetLawOutcome::Generic,
            GetLawOutcome::Generic,
            GetLawOutcome::Returned {
                range: 2..6,
                body: b"cdef".to_vec(),
            },
            GetLawOutcome::Returned {
                range: 0..6,
                body: b"abcdef".to_vec(),
            },
            GetLawOutcome::Returned {
                range: 6..6,
                body: Vec::new(),
            },
        ]
    );
}

async fn stale_cas_contract(sabotage: bool) -> Result<(), String> {
    let store = Arc::new(SimStore::new(2));
    if sabotage {
        store.arm_sabotage(StoreSabotage::ApplyStaleCas);
    }
    let ordinary: Arc<dyn ObjectStore> = Arc::new(store.automatic_node("stale-cas", 0));
    let conditional: Arc<dyn ObjectStore> = Arc::new(store.automatic_node("stale-cas", 0));
    let bucket = crate::bucket::Bucket::with_stores(
        ordinary,
        conditional,
        crate::bucket::StorageBackend::S3,
        "stale-cas".to_string(),
        String::new(),
    );
    bucket.probe_cas().await.map_err(|error| error.to_string())
}

async fn clean_rejection_contract(sabotage: bool) -> Result<(), String> {
    let store = Arc::new(SimStore::new(2));
    if sabotage {
        store.arm_sabotage(StoreSabotage::ReportCommittedAsCleanRejection);
    }
    let node = store.automatic_node("clean-rejection", 0);
    let key = Path::from("clean-rejection/key");
    let result = node
        .put(&key, Bytes::from_static(b"committed").into())
        .await;
    match (result, store.snapshot().object(key.as_ref())) {
        (Ok(_), Some(_)) => Ok(()),
        (Err(Error::Precondition { .. } | Error::AlreadyExists { .. }), Some(_)) => {
            Err("a clean rejection concealed committed object truth".to_string())
        }
        (result, object) => Err(format!(
            "unexpected clean-rejection outcome: result={result:?}, visible={}",
            object.is_some()
        )),
    }
}

async fn multipart_visibility_contract(sabotage: bool) -> Result<(), String> {
    let store = Arc::new(SimStore::new(2));
    if sabotage {
        store.arm_sabotage(StoreSabotage::PublishMultipartPart);
    }
    let node = store.automatic_node("multipart-visibility", 0);
    let key = Path::from("multipart-visibility/key");
    let mut upload = node
        .put_multipart(&key)
        .await
        .map_err(|error| error.to_string())?;
    upload
        .put_part(Bytes::from_static(b"part").into())
        .await
        .map_err(|error| error.to_string())?;
    let visible = node.head(&key).await.is_ok();
    drop(upload);
    if visible {
        Err("a multipart part became visible before complete".to_string())
    } else {
        Ok(())
    }
}

fn dropped_before_body_contract(sabotage: bool) -> Result<(), String> {
    let store = Arc::new(SimStore::new(1));
    if sabotage {
        store.arm_sabotage(StoreSabotage::CommitDroppedBeforeBodyAccepted);
    }
    let node = store.node("pre-body-drop", 0);
    let domain = crate::asyncrt::Domain::simulation(
        crate::asyncrt::IncarnationId::new("pre-body-drop", 0),
        0x51_d0,
        1_000,
        1_000,
    );
    let handle = domain.enter(|| {
        domain.spawn_root("drop/pre-body-contract", async move {
            node.put(
                &Path::from("pre-body-drop/key"),
                Bytes::from_static(b"must-not-commit").into(),
            )
            .await
        })
    });
    domain
        .poll_task(handle.id())
        .map_err(|error| error.to_string())?;
    let operation = store
        .pending()
        .into_iter()
        .next()
        .ok_or_else(|| "pre-body PUT did not register".to_string())?;
    if !domain.tasks().cancel(handle.id()) {
        return Err("pre-body caller was not cancellable".to_string());
    }
    drop(handle);
    if sabotage {
        store.apply(&operation.id, StoreStage::Committed)?;
    }
    if store.snapshot().object("pre-body-drop/key").is_some() {
        Err("a caller drop before BodyAccepted committed object truth".to_string())
    } else {
        Ok(())
    }
}

#[tokio::test]
async fn every_sim_store_model_tooth_reddens_its_boundary_contract() {
    stale_cas_contract(false).await.unwrap();
    clean_rejection_contract(false).await.unwrap();
    multipart_visibility_contract(false).await.unwrap();
    dropped_before_body_contract(false).unwrap();

    for _ in 0..2 {
        let stale = stale_cas_contract(true).await.unwrap_err();
        assert!(stale.contains("stale token") || stale.contains("conditional write"));
        assert_eq!(
            clean_rejection_contract(true).await.unwrap_err(),
            "a clean rejection concealed committed object truth"
        );
        assert_eq!(
            multipart_visibility_contract(true).await.unwrap_err(),
            "a multipart part became visible before complete"
        );
        assert_eq!(
            dropped_before_body_contract(true).unwrap_err(),
            "a caller drop before BodyAccepted committed object truth"
        );
    }
}

#[test]
fn persistent_roots_branches_journal_and_gc_obey_snapshot_laws() {
    let store = Arc::new(SimStore::new(2));
    let node = store.automatic_node("node-a", 0);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        node.put(&Path::from("a"), Bytes::from_static(b"one").into())
            .await
            .unwrap();
    });
    let version_one = store.version();
    let pinned = store.pin(version_one).unwrap();
    assert!(pinned.journal_position > 0);
    runtime.block_on(async {
        node.put(&Path::from("a"), Bytes::from_static(b"two").into())
            .await
            .unwrap();
        node.put(&Path::from("b"), Bytes::from_static(b"three").into())
            .await
            .unwrap();
    });
    assert_eq!(pinned.object("a").unwrap(), b"one");
    assert_eq!(store.snapshot().object("a").unwrap(), b"two");

    let mut branch = store.branch(&pinned);
    branch.put("a", b"scratch".to_vec());
    branch.delete("missing");
    assert_eq!(branch.object("a").unwrap(), b"scratch");
    assert_eq!(branch.objects().get("a").unwrap(), b"scratch");
    assert_eq!(pinned.object("a").unwrap(), b"one");
    assert_eq!(store.snapshot().object("a").unwrap(), b"two");

    let current = store.snapshot();
    assert_eq!(
        store.materialize_from_journal(current.version).unwrap(),
        current.objects()
    );
    assert!(store
        .journal()
        .iter()
        .any(|entry| entry.stage == StoreStage::Committed));
    drop(branch);
    drop(pinned);
    let (roots, blobs) = store.collect_garbage();
    assert_eq!(roots, 1, "only the live root remains pinned");
    assert_eq!(blobs, 2, "the live root retains its two object bodies");
}

#[test]
fn staged_store_evaluates_create_at_commit_and_preserves_both_ambiguous_truths() {
    let store = Arc::new(SimStore::new(1));
    let node = store.node("node-a", 0);
    let domain = crate::asyncrt::Domain::simulation(
        crate::asyncrt::IncarnationId::new("node-a", 0),
        7,
        1_000,
        1_000,
    );
    let first = domain.enter(|| {
        let node = node.clone();
        domain.spawn_root("put/first", async move {
            node.put_opts(
                &Path::from("same"),
                Bytes::from_static(b"first").into(),
                PutMode::Create.into(),
            )
            .await
        })
    });
    let second = domain.enter(|| {
        let node = node.clone();
        domain.spawn_root("put/second", async move {
            node.put_opts(
                &Path::from("same"),
                Bytes::from_static(b"second").into(),
                PutMode::Create.into(),
            )
            .await
        })
    });
    assert_eq!(
        domain.poll_task(first.id()).unwrap(),
        crate::asyncrt::TaskPoll::Pending
    );
    assert_eq!(
        domain.poll_task(second.id()).unwrap(),
        crate::asyncrt::TaskPoll::Pending
    );
    let pending = store.pending();
    assert_eq!(pending.len(), 2);
    for operation in &pending {
        store
            .apply(&operation.id, StoreStage::BodyAccepted)
            .unwrap();
    }
    store.apply(&pending[1].id, StoreStage::Committed).unwrap();
    store
        .apply(&pending[1].id, StoreStage::ResponseLost)
        .unwrap();
    store
        .apply(&pending[0].id, StoreStage::RejectedAtCommit)
        .unwrap();
    store
        .apply(&pending[0].id, StoreStage::ResponseDelivered)
        .unwrap();
    assert_eq!(
        domain.poll_task(first.id()).unwrap(),
        crate::asyncrt::TaskPoll::Complete
    );
    assert_eq!(
        domain.poll_task(second.id()).unwrap(),
        crate::asyncrt::TaskPoll::Complete
    );
    let first = domain.enter(|| first.now_or_never()).unwrap().unwrap();
    let second = domain.enter(|| second.now_or_never()).unwrap().unwrap();
    assert!(matches!(first, Err(Error::AlreadyExists { .. })));
    assert!(matches!(second, Err(Error::Generic { .. })));
    assert_eq!(store.snapshot().object("same").unwrap(), b"second");
}

#[test]
fn caller_drop_before_and_after_body_acceptance_has_distinct_commit_rules() {
    let store = Arc::new(SimStore::new(1));
    let node = store.node("node-a", 0);
    let domain = crate::asyncrt::Domain::simulation(
        crate::asyncrt::IncarnationId::new("node-a", 0),
        11,
        1_000,
        1_000,
    );
    let before = domain.enter(|| {
        let node = node.clone();
        domain.spawn_root("drop/before", async move {
            node.put(&Path::from("before"), Bytes::from_static(b"x").into())
                .await
        })
    });
    domain.poll_task(before.id()).unwrap();
    let before_op = store.pending().pop().unwrap();
    assert!(domain.tasks().cancel(before.id()));
    drop(before);
    assert!(!store
        .legal_stages(&before_op.id)
        .contains(&StoreStage::BodyAccepted));

    let after = domain.enter(|| {
        let node = node.clone();
        domain.spawn_root("drop/after", async move {
            node.put(&Path::from("after"), Bytes::from_static(b"y").into())
                .await
        })
    });
    domain.poll_task(after.id()).unwrap();
    let after_op = store
        .pending()
        .into_iter()
        .find(|operation| operation.key.as_deref() == Some("after"))
        .unwrap();
    store.apply(&after_op.id, StoreStage::BodyAccepted).unwrap();
    assert!(domain.tasks().cancel(after.id()));
    drop(after);
    store.apply(&after_op.id, StoreStage::Committed).unwrap();
    store.apply(&after_op.id, StoreStage::ResponseLost).unwrap();
    assert_eq!(store.snapshot().object("after").unwrap(), b"y");
}

#[test]
fn staged_get_pins_at_head_and_lists_are_page_at_delivery() {
    let store = Arc::new(SimStore::new(1));
    let automatic = store.automatic_node("seed", 0);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        automatic
            .put(&Path::from("p/a"), Bytes::from_static(b"old").into())
            .await
            .unwrap();
        automatic
            .put(&Path::from("p/c"), Bytes::from_static(b"c").into())
            .await
            .unwrap();
    });
    let staged = store.node("reader", 0);
    let domain = crate::asyncrt::Domain::simulation(
        crate::asyncrt::IncarnationId::new("reader", 0),
        13,
        1_000,
        1_000,
    );
    let get = domain.enter(|| {
        let staged = staged.clone();
        domain.spawn_root("get", async move {
            staged.get(&Path::from("p/a")).await?.bytes().await
        })
    });
    domain.poll_task(get.id()).unwrap();
    let get_op = store.pending().pop().unwrap();
    store.apply(&get_op.id, StoreStage::HeadDelivered).unwrap();
    domain.poll_task(get.id()).unwrap();
    runtime.block_on(async {
        automatic
            .put(&Path::from("p/a"), Bytes::from_static(b"new").into())
            .await
            .unwrap();
    });
    store.apply(&get_op.id, StoreStage::BodyDelivered).unwrap();
    assert_eq!(
        domain.poll_task(get.id()).unwrap(),
        crate::asyncrt::TaskPoll::Complete
    );
    assert_eq!(
        domain
            .enter(|| get.now_or_never())
            .unwrap()
            .unwrap()
            .unwrap(),
        "old"
    );

    let listing = domain.enter(|| {
        let staged = staged.clone();
        domain.spawn_root("list", async move {
            staged
                .list(Some(&Path::from("p")))
                .collect::<Vec<_>>()
                .await
        })
    });
    domain.poll_task(listing.id()).unwrap();
    let first_page = store.pending().pop().unwrap();
    store
        .apply(&first_page.id, StoreStage::ListPageDelivered)
        .unwrap();
    domain.poll_task(listing.id()).unwrap();
    runtime.block_on(async {
        automatic
            .put(&Path::from("p/b"), Bytes::from_static(b"b").into())
            .await
            .unwrap();
    });
    let second_page = store.pending().pop().unwrap();
    store
        .apply(&second_page.id, StoreStage::ListPageDelivered)
        .unwrap();
    domain.poll_task(listing.id()).unwrap();
    let third_page = store.pending().pop().unwrap();
    store
        .apply(&third_page.id, StoreStage::ListPageDelivered)
        .unwrap();
    assert_eq!(
        domain.poll_task(listing.id()).unwrap(),
        crate::asyncrt::TaskPoll::Complete
    );
    let listed = domain.enter(|| listing.now_or_never()).unwrap().unwrap();
    let keys: Vec<_> = listed
        .into_iter()
        .map(|result| result.unwrap().location.to_string())
        .collect();
    assert_eq!(keys, vec!["p/a", "p/b", "p/c"]);
}

#[test]
fn abandoned_multipart_parts_never_become_visible() {
    let store = Arc::new(SimStore::new(1));
    let node = store.automatic_node("node-a", 0);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut upload = node.put_multipart(&Path::from("abandoned")).await.unwrap();
        upload
            .put_part(Bytes::from_static(b"invisible").into())
            .await
            .unwrap();
        drop(upload);
        assert!(matches!(
            node.get(&Path::from("abandoned")).await,
            Err(Error::NotFound { .. })
        ));
    });
    assert_eq!(store.abandoned_uploads(), 1);
}

#[test]
fn lifecycle_vacuity_probe_executes_every_terminal_and_drop_phase() {
    let store = Arc::new(SimStore::new(1));
    let automatic = store.automatic_node("vacuity-seed", 0);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        automatic
            .put(
                &Path::from("existing"),
                Bytes::from_static(b"original").into(),
            )
            .await
            .unwrap();
        let mut upload = automatic
            .put_multipart(&Path::from("multipart-complete"))
            .await
            .unwrap();
        upload
            .put_part(Bytes::from_static(b"complete").into())
            .await
            .unwrap();
        upload.complete().await.unwrap();
    });

    let node = store.node("vacuity", 0);
    let domain = crate::asyncrt::Domain::simulation(
        crate::asyncrt::IncarnationId::new("vacuity", 0),
        0x51_f00d,
        1_000,
        1_000,
    );
    let start_put = |label: &'static str, key: &'static str, mode: PutMode| {
        let node = node.clone();
        domain.enter(|| {
            domain.spawn_root(label, async move {
                node.put_opts(
                    &Path::from(key),
                    Bytes::from_static(b"value").into(),
                    mode.into(),
                )
                .await
            })
        })
    };
    let pending = |key: &str| {
        store
            .pending()
            .into_iter()
            .find(|operation| operation.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no pending operation for {key}"))
            .id
    };

    let silence = start_put("vacuity/silence", "silence", PutMode::Overwrite);
    domain.poll_task(silence.id()).unwrap();
    let silence_op = pending("silence");
    store.apply(&silence_op, StoreStage::Silence).unwrap();
    assert!(store
        .legal_stages(&silence_op)
        .contains(&StoreStage::BodyAccepted));
    for stage in [
        StoreStage::BodyAccepted,
        StoreStage::Committed,
        StoreStage::ResponseDelivered,
    ] {
        store.apply(&silence_op, stage).unwrap();
    }
    domain.poll_task(silence.id()).unwrap();
    assert!(domain
        .enter(|| silence.now_or_never())
        .unwrap()
        .unwrap()
        .is_ok());

    let early = start_put("vacuity/rejected-early", "early", PutMode::Overwrite);
    domain.poll_task(early.id()).unwrap();
    let early_op = pending("early");
    store.apply(&early_op, StoreStage::RejectedEarly).unwrap();
    store
        .apply(&early_op, StoreStage::ResponseDelivered)
        .unwrap();
    domain.poll_task(early.id()).unwrap();
    assert!(domain
        .enter(|| early.now_or_never())
        .unwrap()
        .unwrap()
        .is_err());

    let dropped = start_put("vacuity/dropped", "dropped", PutMode::Overwrite);
    domain.poll_task(dropped.id()).unwrap();
    let dropped_op = pending("dropped");
    store.apply(&dropped_op, StoreStage::BodyAccepted).unwrap();
    store.apply(&dropped_op, StoreStage::Dropped).unwrap();
    store.apply(&dropped_op, StoreStage::ResponseLost).unwrap();
    domain.poll_task(dropped.id()).unwrap();
    assert!(domain
        .enter(|| dropped.now_or_never())
        .unwrap()
        .unwrap()
        .is_err());

    let noncommit = start_put("vacuity/noncommit", "existing", PutMode::Create);
    domain.poll_task(noncommit.id()).unwrap();
    let noncommit_op = pending("existing");
    store
        .apply(&noncommit_op, StoreStage::BodyAccepted)
        .unwrap();
    store
        .apply(&noncommit_op, StoreStage::RejectedAtCommit)
        .unwrap();
    store
        .apply(&noncommit_op, StoreStage::ResponseLost)
        .unwrap();
    domain.poll_task(noncommit.id()).unwrap();
    assert!(domain
        .enter(|| noncommit.now_or_never())
        .unwrap()
        .unwrap()
        .is_err());
    assert_eq!(store.snapshot().object("existing").unwrap(), b"original");

    let after_commit = start_put(
        "vacuity/drop-after-commit",
        "drop-after-commit",
        PutMode::Overwrite,
    );
    domain.poll_task(after_commit.id()).unwrap();
    let after_commit_op = pending("drop-after-commit");
    store
        .apply(&after_commit_op, StoreStage::BodyAccepted)
        .unwrap();
    store
        .apply(&after_commit_op, StoreStage::Committed)
        .unwrap();
    assert!(domain.tasks().cancel(after_commit.id()));
    drop(after_commit);
    store
        .apply(&after_commit_op, StoreStage::ResponseLost)
        .unwrap();
    assert_eq!(
        store.snapshot().object("drop-after-commit").unwrap(),
        b"value"
    );

    let journal = store.journal();
    for stage in [
        StoreStage::Silence,
        StoreStage::RejectedEarly,
        StoreStage::Dropped,
        StoreStage::RejectedAtCommit,
        StoreStage::Committed,
        StoreStage::ResponseDelivered,
        StoreStage::ResponseLost,
    ] {
        assert!(
            journal.iter().any(|entry| entry.stage == stage),
            "the vacuity probe missed {stage:?}"
        );
    }
    assert!(journal.iter().any(|entry| {
        entry.class == OperationClass::MultipartComplete && entry.stage == StoreStage::Committed
    }));
}

/// A commit and its response delivery are separate stages, so another
/// operation can move or remove the key in between. The response must still
/// answer the etag and version this operation's own write minted: `bucket.rs`
/// turns a put result into the CAS token the node-lease chain holds for its
/// next If-Match, so a response carrying a later writer's etag would let a
/// fenced node renew and would hide the ownership race this model exists to
/// expose.
#[test]
fn a_delivered_commit_answers_its_own_etag_after_the_key_moves() {
    let store = Arc::new(SimStore::new(1));
    let node = store.node("node-a", 0);
    let domain = crate::asyncrt::Domain::simulation(
        crate::asyncrt::IncarnationId::new("node-a", 0),
        13,
        1_000,
        1_000,
    );
    let put = |label: &'static str, body: &'static [u8]| {
        domain.enter(|| {
            let node = node.clone();
            domain.spawn_root(label, async move {
                node.put(&Path::from("same"), Bytes::from_static(body).into())
                    .await
            })
        })
    };
    let first = put("put/first", b"first");
    let second = put("put/second", b"second");
    domain.poll_task(first.id()).unwrap();
    domain.poll_task(second.id()).unwrap();
    let pending = store.pending();
    assert_eq!(pending.len(), 2);
    for operation in &pending {
        store
            .apply(&operation.id, StoreStage::BodyAccepted)
            .unwrap();
    }
    // Both commit before either response lands, and the second commit moves
    // the key away from the object the first one installed.
    store.apply(&pending[0].id, StoreStage::Committed).unwrap();
    store.apply(&pending[1].id, StoreStage::Committed).unwrap();
    store
        .apply(&pending[1].id, StoreStage::ResponseDelivered)
        .unwrap();
    store
        .apply(&pending[0].id, StoreStage::ResponseDelivered)
        .unwrap();
    domain.poll_task(first.id()).unwrap();
    domain.poll_task(second.id()).unwrap();
    let first = domain
        .enter(|| first.now_or_never())
        .unwrap()
        .unwrap()
        .unwrap();
    let second = domain
        .enter(|| second.now_or_never())
        .unwrap()
        .unwrap()
        .unwrap();
    assert_ne!(
        first.e_tag, second.e_tag,
        "the earlier commit answered the later writer's etag"
    );
    assert_ne!(
        first.version, second.version,
        "the earlier commit answered the later writer's version"
    );
    assert_eq!(store.snapshot().object("same").unwrap(), b"second");
}

/// The same rule under a delete: the key holds no object at delivery, and the
/// response still answers what the commit minted.
#[test]
fn a_delivered_commit_answers_after_a_delete_removes_its_key() {
    let store = Arc::new(SimStore::new(1));
    let node = store.node("node-a", 0);
    let domain = crate::asyncrt::Domain::simulation(
        crate::asyncrt::IncarnationId::new("node-a", 0),
        17,
        1_000,
        1_000,
    );
    let written = domain.enter(|| {
        let node = node.clone();
        domain.spawn_root("put/written", async move {
            node.put(&Path::from("gone"), Bytes::from_static(b"body").into())
                .await
        })
    });
    domain.poll_task(written.id()).unwrap();
    let write_op = store.pending().pop().unwrap().id;
    store.apply(&write_op, StoreStage::BodyAccepted).unwrap();
    store.apply(&write_op, StoreStage::Committed).unwrap();

    let removed = domain.enter(|| {
        let node = node.clone();
        domain.spawn_root("delete/removed", async move {
            node.delete(&Path::from("gone")).await
        })
    });
    domain.poll_task(removed.id()).unwrap();
    let delete_op = store
        .pending()
        .into_iter()
        .find(|operation| operation.class == OperationClass::Delete)
        .unwrap()
        .id;
    store.apply(&delete_op, StoreStage::BodyAccepted).unwrap();
    store.apply(&delete_op, StoreStage::Committed).unwrap();
    store
        .apply(&delete_op, StoreStage::ResponseDelivered)
        .unwrap();

    // The write's key is absent now. Delivering its response must not read the
    // key, so this neither panics nor invents an identity.
    store
        .apply(&write_op, StoreStage::ResponseDelivered)
        .unwrap();
    domain.poll_task(written.id()).unwrap();
    let written = domain
        .enter(|| written.now_or_never())
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(written.e_tag.is_some());
    assert!(written.version.is_some());
    assert!(store.snapshot().object("gone").is_none());
}
