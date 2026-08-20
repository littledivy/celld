// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// S2 extends the real single-node World with whole-node services and honest
// logical crash. A logical crash quarantines one incarnation at a rendezvous;
// it does not claim process-kill or file-persistence fidelity.

use crate::asyncrt::{self, Domain, IncarnationId, TaskHandle, TaskPoll};
use crate::bucket::{Bucket, StorageBackend};
use crate::conformance_sim_store::{OperationClass, SimStore, StoreStage};
use crate::dead_node_gc::DeadNodeGc;
use crate::conformance_sim_cell_host::{CellOp, ScriptEffect, SimCellHost};
use crate::host_services::EngineSabotage;
use crate::js::ArmGate;
use crate::wake::WakeFlusher;
use futures_util::FutureExt as _;
use object_store::ObjectStore as _;
use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const NODE: &str = "node-a";
const CELL: &str = "Counter:alpha";
const WALL_START: i64 = 1_800_000_000_000;
const MONO_START: u64 = 1_000;

fn bucket(store: &Arc<SimStore>, incarnation: u64, automatic: bool) -> Bucket {
    let ordinary: Arc<dyn object_store::ObjectStore> = if automatic {
        Arc::new(store.automatic_node(NODE, incarnation))
    } else {
        Arc::new(store.node(NODE, incarnation))
    };
    let conditional = ordinary.clone();
    Bucket::with_stores(
        ordinary,
        conditional,
        StorageBackend::S3,
        "world-s2".to_string(),
        String::new(),
    )
}

fn drive_handle<T>(
    domain: &Domain,
    handle: &mut TaskHandle<T>,
    limit: usize,
) -> Result<T, String> {
    for _ in 0..limit {
        if let Some(result) = domain.enter(|| (&mut *handle).now_or_never()) {
            return result.map_err(|panic| panic.to_string());
        }
        let ready = domain.tasks().ready();
        if ready.is_empty() {
            return Err(format!(
                "domain stalled with timers {:?}",
                domain.due_timers()
            ));
        }
        for task in ready {
            domain
                .poll_task(&task)
                .map_err(|error| error.to_string())?;
        }
    }
    Err(format!("domain exceeded {limit} task polls"))
}

fn complete_mutation(store: &SimStore, operation: &crate::conformance_sim_store::StoreOpId) {
    for stage in [
        StoreStage::BodyAccepted,
        StoreStage::Committed,
        StoreStage::ResponseDelivered,
    ] {
        store.apply(operation, stage).unwrap();
    }
}

struct LaneDropSignal(Arc<AtomicBool>);

impl Drop for LaneDropSignal {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn quarantined_blocking_lane_finishes_destructors_before_teardown_returns() {
    let domain = Domain::simulation(
        IncarnationId::new(NODE, 0),
        0x52_0000,
        WALL_START,
        MONO_START,
    );
    let dropped = Arc::new(AtomicBool::new(false));
    let signal = dropped.clone();
    let lane = domain.enter(|| {
        asyncrt::blocking(move || {
            let _signal = LaneDropSignal(signal);
            asyncrt::block_on(async {
                asyncrt::sleep(std::time::Duration::from_millis(1_000)).await;
            });
        })
    });
    assert_eq!(domain.poll_task(lane.id()).unwrap(), TaskPoll::Pending);

    let quarantine = domain.quarantine();
    assert!(quarantine.tasks.contains(lane.id()));
    assert!(!dropped.load(Ordering::SeqCst));
    domain.teardown_quarantined();
    assert!(dropped.load(Ordering::SeqCst));
    drop(lane);
}

#[test]
fn logical_crash_quarantines_scheduling_and_preserves_registered_store_operations() {
    let domain = Domain::simulation(
        IncarnationId::new(NODE, 0),
        0x52_0001,
        WALL_START,
        MONO_START,
    );
    let store = Arc::new(SimStore::new(2));
    let node = store.node(NODE, 0);

    let pre_node = node.clone();
    let pre = domain.enter(|| {
        domain.spawn_root("s2/crash/pre-body", async move {
            pre_node
                .put(
                    &object_store::path::Path::from("crash/pre"),
                    bytes::Bytes::from_static(b"pre").into(),
                )
                .await
        })
    });
    let post_node = node.clone();
    let post = domain.enter(|| {
        domain.spawn_root("s2/crash/post-body", async move {
            post_node
                .put(
                    &object_store::path::Path::from("crash/post"),
                    bytes::Bytes::from_static(b"post").into(),
                )
                .await
        })
    });
    let sleeper = domain.enter(|| {
        domain.spawn_root("s2/crash/timer", async {
            asyncrt::sleep(std::time::Duration::from_millis(500)).await;
        })
    });

    assert_eq!(domain.poll_task(pre.id()).unwrap(), TaskPoll::Pending);
    assert_eq!(domain.poll_task(post.id()).unwrap(), TaskPoll::Pending);
    assert_eq!(domain.poll_task(sleeper.id()).unwrap(), TaskPoll::Pending);
    let pending = store.pending();
    let pre_op = pending
        .iter()
        .find(|operation| operation.key.as_deref() == Some("crash/pre"))
        .unwrap()
        .id
        .clone();
    let post_op = pending
        .iter()
        .find(|operation| operation.key.as_deref() == Some("crash/post"))
        .unwrap()
        .id
        .clone();
    store.apply(&post_op, StoreStage::BodyAccepted).unwrap();

    store.quarantine_node(NODE, 0);
    let quarantined = domain.quarantine();
    assert!(store.node_is_quarantined(NODE, 0));
    assert_eq!(quarantined.tasks.len(), 3);
    assert_eq!(quarantined.timers.len(), 1);
    assert!(domain.tasks().ready().is_empty());
    domain.set_clock(WALL_START + 1_000, MONO_START + 1_000);
    assert!(domain.due_timers().is_empty());
    assert!(domain.poll_task(pre.id()).is_err());
    assert!(domain.fire_timer(&quarantined.timers[0]).is_err());

    let rejected = domain.enter(|| {
        node.put(
            &object_store::path::Path::from("crash/rejected"),
            bytes::Bytes::from_static(b"new").into(),
        )
        .now_or_never()
        .expect("a quarantined facade rejects synchronously")
    });
    assert!(rejected.is_err());
    assert!(!store
        .legal_stages(&pre_op)
        .contains(&StoreStage::Committed));
    assert!(store
        .legal_stages(&post_op)
        .contains(&StoreStage::Committed));
    store.apply(&post_op, StoreStage::Committed).unwrap();
    assert_eq!(store.snapshot().object("crash/post"), Some(b"post".to_vec()));
    assert!(store.snapshot().object("crash/pre").is_none());

    // The verdict above is final. Teardown can now run destructors without
    // changing any asserted observation.
    domain.teardown_quarantined();
    drop((pre, post, sleeper));
}

#[test]
fn wake_flusher_reconcile_uses_staged_store_and_domain_retry_timers() {
    let domain = Domain::simulation(
        IncarnationId::new(NODE, 0),
        0x52_0002,
        WALL_START,
        MONO_START,
    );
    let store = Arc::new(SimStore::new(2));
    let bucket = bucket(&store, 0, false);
    let flusher = Arc::new(WakeFlusher::new());
    let due_ms = WALL_START + 60_000;

    let arm_flusher = flusher.clone();
    let arm_bucket = bucket.clone();
    let mut arm = domain.enter(|| {
        domain.spawn_root("s2/wake/arm", async move {
            arm_flusher
                .reconcile(&arm_bucket, CELL, due_ms, true)
                .await;
        })
    });
    assert_eq!(domain.poll_task(arm.id()).unwrap(), TaskPoll::Pending);
    let put = store.pending().pop().unwrap();
    assert_eq!(put.class, OperationClass::Put);
    complete_mutation(&store, &put.id);
    assert_eq!(domain.poll_task(arm.id()).unwrap(), TaskPoll::Complete);
    domain.enter(|| (&mut arm).now_or_never()).unwrap().unwrap();
    assert!(flusher.covered(CELL, due_ms));

    let consume_flusher = flusher.clone();
    let consume_bucket = bucket.clone();
    let mut consume = domain.enter(|| {
        domain.spawn_root("s2/wake/consume", async move {
            consume_flusher
                .reconcile(&consume_bucket, CELL, -1, true)
                .await;
        })
    });
    for attempt in 0..3_u64 {
        assert_eq!(domain.poll_task(consume.id()).unwrap(), TaskPoll::Pending);
        let delete = store
            .pending()
            .into_iter()
            .find(|operation| operation.class == OperationClass::Delete)
            .unwrap();
        store
            .apply(&delete.id, StoreStage::BodyAccepted)
            .unwrap();
        if attempt < 2 {
            store.apply(&delete.id, StoreStage::Dropped).unwrap();
            store
                .apply(&delete.id, StoreStage::ResponseDelivered)
                .unwrap();
            assert_eq!(domain.poll_task(consume.id()).unwrap(), TaskPoll::Pending);
            let delay = 100_u64 << attempt;
            domain.set_clock(
                WALL_START + delay as i64,
                MONO_START + (100_u64 << (attempt + 1)) - 100,
            );
            let timer = domain.due_timers().into_iter().next().unwrap();
            domain.fire_timer(&timer).unwrap();
        } else {
            store.apply(&delete.id, StoreStage::Committed).unwrap();
            store
                .apply(&delete.id, StoreStage::ResponseDelivered)
                .unwrap();
        }
    }
    assert_eq!(domain.poll_task(consume.id()).unwrap(), TaskPoll::Complete);
    domain
        .enter(|| (&mut consume).now_or_never())
        .unwrap()
        .unwrap();
    assert!(!flusher.tracks(CELL));
    assert!(store
        .snapshot()
        .object(&celld_logic::wake::entry_key(due_ms, CELL))
        .is_none());
}

fn arm_time_wake_invariant(sabotage: bool) -> Result<(), String> {
    let domain = Domain::simulation(
        IncarnationId::new(NODE, u64::from(sabotage)),
        0x52_0003,
        WALL_START,
        MONO_START,
    );
    if sabotage {
        domain.arm_sabotage(EngineSabotage::SkipArmTimeWakePut);
    }
    let store = Arc::new(SimStore::new(2));
    let bucket = bucket(&store, u64::from(sabotage), false);
    let flusher = Arc::new(WakeFlusher::new());
    domain.enter(|| {
        crate::js::set_arm_gate(ArmGate {
            bucket,
            flusher: flusher.clone(),
        });
        crate::js::spawn_arm_gate_for_test(CELL, WALL_START + 30_000);
    });
    for _ in 0..8 {
        let ready = domain.tasks().ready();
        if ready.is_empty() {
            break;
        }
        for task in ready {
            domain.poll_task(&task).map_err(|error| error.to_string())?;
        }
        for operation in store.pending() {
            complete_mutation(&store, &operation.id);
        }
    }
    let due_ms = WALL_START + 30_000;
    let key = celld_logic::wake::entry_key(due_ms, CELL);
    if !flusher.covered(CELL, due_ms) || store.snapshot().object(&key).is_none() {
        return Err("INV-NO-STRANDED-ALARM: arm has no durable wake entry".to_string());
    }
    Ok(())
}

#[test]
fn skipped_arm_time_put_tooth_reddens_the_real_wake_adapter() {
    arm_time_wake_invariant(false).unwrap();
    let first = arm_time_wake_invariant(true).unwrap_err();
    let second = arm_time_wake_invariant(true).unwrap_err();
    assert_eq!(first, second);
    assert!(first.contains("INV-NO-STRANDED-ALARM"));
}

fn consumed_alarm_restore_invariant(sabotage: bool) -> Result<(), String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = directory.path().join("consumed.sqlite");
    let connection = rusqlite::Connection::open(&path).map_err(|error| error.to_string())?;
    connection
        .execute_batch(
            "CREATE TABLE _cf_ALARM (\
                 scope TEXT PRIMARY KEY,\
                 at_ms INTEGER,\
                 retry INTEGER DEFAULT 0,\
                 counted_retry INTEGER NOT NULL DEFAULT 0,\
                 generation INTEGER NOT NULL DEFAULT 0\
             );",
        )
        .map_err(|error| error.to_string())?;
    drop(connection);

    let domain = Domain::simulation(
        IncarnationId::new(NODE, u64::from(sabotage)),
        0x52_0004,
        WALL_START,
        MONO_START,
    );
    if sabotage {
        domain.arm_sabotage(EngineSabotage::IgnoreAlarmConsumeOnRestore);
    }
    let store = Arc::new(SimStore::new(2));
    let due_ms = WALL_START + 45_000;
    let key = celld_logic::wake::entry_key(due_ms, CELL);
    store
        .automatic_node("setup", 99)
        .put(
            &object_store::path::Path::from(key.clone()),
            bytes::Bytes::from_static(b"stale-wake").into(),
        )
        .now_or_never()
        .unwrap()
        .map_err(|error| error.to_string())?;
    let flusher = Arc::new(WakeFlusher::new());
    flusher.confirm_arm(CELL, due_ms, key.clone());
    let reconcile_flusher = flusher.clone();
    let reconcile_store = store.clone();
    domain.enter(|| {
        crate::js::set_arm_gate(ArmGate {
            bucket: bucket(&reconcile_store, 1, true),
            flusher: reconcile_flusher,
        });
    });
    let restored = domain.enter(|| crate::runtime::restored_alarm_for_test(CELL, &path, true));
    if restored.is_some() {
        return Err("INV-ALARM-CONSUME-MONO: a consumed generation refired".to_string());
    }
    for _ in 0..32 {
        let ready = domain.tasks().ready();
        if ready.is_empty() {
            break;
        }
        for task in ready {
            domain.poll_task(&task).map_err(|error| error.to_string())?;
        }
    }
    if flusher.tracks(CELL) || store.snapshot().object(&key).is_some() {
        return Err("INV-ALARM-CONSUME-MONO: a consumed wake entry survived restore".to_string());
    }
    Ok(())
}

#[test]
fn ignored_alarm_consume_restore_tooth_reddens_the_shipping_adapter() {
    consumed_alarm_restore_invariant(false).unwrap();
    let first = consumed_alarm_restore_invariant(true).unwrap_err();
    let second = consumed_alarm_restore_invariant(true).unwrap_err();
    assert_eq!(first, second);
    assert!(first.contains("INV-ALARM-CONSUME-MONO"));
}

fn takeover_eviction_reuse_invariant(sabotage: bool) -> Result<(), String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let incarnation = u64::from(sabotage);
    let domain = Domain::simulation(
        IncarnationId::new(NODE, incarnation),
        0x52_0005,
        WALL_START,
        MONO_START,
    );
    if sabotage {
        domain.arm_sabotage(EngineSabotage::IgnoreTookOver);
    }
    let store = Arc::new(SimStore::new(2));
    let object_store: Arc<dyn object_store::ObjectStore> =
        Arc::new(store.automatic_node(NODE, incarnation));
    let host = domain.enter(|| SimCellHost::new(directory.path(), object_store, None, 2_000));
    let previous = host.db_path(CELL, 1).with_extension("evicted");
    std::fs::create_dir_all(previous.parent().unwrap()).map_err(|error| error.to_string())?;
    let connection = rusqlite::Connection::open(&previous).map_err(|error| error.to_string())?;
    connection
        .execute_batch("CREATE TABLE takeover_tooth (value TEXT); INSERT INTO takeover_tooth VALUES ('stale');")
        .map_err(|error| error.to_string())?;
    drop(connection);

    let restore_host = host.clone();
    let mut restore = domain.enter(|| {
        domain.spawn_root("s2/evict/takeover", async move {
            restore_host
                .restore_cell(
                    CELL,
                    &celld_logic::RestoreSpec {
                        epoch: 2,
                        fresh: false,
                        took_over: true,
                        resume_local: false,
                        prior: Some("other-node".to_string()),
                    },
                )
                .await
        })
    });
    let outcome = drive_handle(&domain, &mut restore, 256)?
        .map_err(|error| format!("restore failed: {error:#}"))?;
    let destination = host.db_path(CELL, 2);
    let stale_reused = rusqlite::Connection::open(&destination)
        .and_then(|connection| {
            connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='takeover_tooth')",
                [],
                |row| row.get::<_, bool>(0),
            )
        })
        .map_err(|error| error.to_string())?;
    let quarantine = domain.quarantine();
    domain.teardown_quarantined();
    drop((host, quarantine));
    if outcome.restored && stale_reused {
        return Err("R6: a takeover reused the previous epoch .evicted snapshot".to_string());
    }
    Ok(())
}

#[test]
fn ignored_took_over_tooth_reddens_the_real_eviction_reuse_guard() {
    takeover_eviction_reuse_invariant(false).unwrap();
    let first = takeover_eviction_reuse_invariant(true).unwrap_err();
    let second = takeover_eviction_reuse_invariant(true).unwrap_err();
    assert_eq!(first, second);
    assert!(first.contains("R6"));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CrashHarnessSabotage {
    ImmediateDrop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum S2Step {
    CrashLogical {
        incarnation: u64,
        retain_disk: bool,
        quarantined_tasks: usize,
        quarantined_timers: usize,
    },
    Restart {
        incarnation: u64,
        retained_disk: bool,
    },
}

struct LogicalNode {
    incarnation: u64,
    root: PathBuf,
    domain: Domain,
    host: SimCellHost,
}

struct GraveyardEntry {
    node: ManuallyDrop<LogicalNode>,
}

struct LogicalCrashWorld {
    _directory: tempfile::TempDir,
    store: Arc<SimStore>,
    live: Option<LogicalNode>,
    graveyard: Vec<GraveyardEntry>,
    snapshots: BTreeMap<u64, PathBuf>,
    steps: Vec<S2Step>,
    observations: Vec<String>,
    sabotage: Option<CrashHarnessSabotage>,
}

impl LogicalCrashWorld {
    fn new(seed: u64, sabotage: Option<CrashHarnessSabotage>) -> Result<Self, String> {
        let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
        let store = Arc::new(SimStore::new(2));
        let live = Self::node(directory.path(), store.clone(), 0, seed, None)?;
        Ok(Self {
            _directory: directory,
            store,
            live: Some(live),
            graveyard: Vec::new(),
            snapshots: BTreeMap::new(),
            steps: Vec::new(),
            observations: Vec::new(),
            sabotage,
        })
    }

    fn node(
        world_root: &Path,
        store: Arc<SimStore>,
        incarnation: u64,
        seed: u64,
        snapshot: Option<&Path>,
    ) -> Result<LogicalNode, String> {
        let root = world_root.join(format!("node-{incarnation}"));
        if let Some(snapshot) = snapshot {
            copy_data_dir(snapshot, &root)?;
        } else {
            std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        }
        let domain = Domain::simulation(
            IncarnationId::new(NODE, incarnation),
            seed,
            WALL_START,
            MONO_START,
        );
        let object_store: Arc<dyn object_store::ObjectStore> =
            Arc::new(store.automatic_node(NODE, incarnation));
        let host = domain.enter(|| SimCellHost::new(&root, object_store, None, 2_000));
        Ok(LogicalNode {
            incarnation,
            root,
            domain,
            host,
        })
    }

    fn initialize(&mut self) -> Result<(), String> {
        let node = self.live.as_ref().unwrap();
        let host = node.host.clone();
        let mut task = node.domain.enter(|| {
            node.domain.spawn_root("s2/crash/initialize", async move {
                host.restore_cell(
                    CELL,
                    &celld_logic::RestoreSpec {
                        epoch: 1,
                        fresh: true,
                        took_over: false,
                        resume_local: false,
                        prior: None,
                    },
                )
                .await?;
                host.start_cell(CELL.to_string(), 1, true).await?;
                host.publish_cell(CELL, 1)?;
                anyhow::Ok(())
            })
        });
        drive_handle(&node.domain, &mut task, 512)?
            .map_err(|error| format!("initialize crash node: {error:#}"))?;
        self.observations
            .push(format!("initialized:i{}", node.incarnation));
        Ok(())
    }

    fn write_durable_and_local_only(&mut self) -> Result<(String, String), String> {
        let node = self.live.as_ref().unwrap();
        let path = node.host.db_path(CELL, 1);
        let host = node.host.clone();
        let mut write = node.domain.enter(|| {
            node.domain.spawn_root("s2/crash/wal-write", async move {
                host.execute_op(CELL, 1, CellOp::WriteBlob { bytes: 64 * 1024 })
                    .await
            })
        });
        let effect = drive_handle(&node.domain, &mut write, 512)?
            .map_err(|error| format!("write crash WAL: {error:#}"))?;
        let ScriptEffect::Mutation { transformation, .. } = effect else {
            return Err("WAL workload did not mutate the cell".to_string());
        };
        let durable_tag = transformation
            .affected_tags()
            .first()
            .cloned()
            .ok_or_else(|| "WAL workload produced no tag".to_string())?;

        let host = node.host.clone();
        let mut durable = node.domain.enter(|| {
            node.domain.spawn_root("s2/crash/replicate", async move {
                host.ensure_durable(CELL, 1).await
            })
        });
        drive_handle(&node.domain, &mut durable, 2_048)?
            .map_err(|error| format!("replicate crash WAL: {error:#}"))?;

        let host = node.host.clone();
        let mut local_only = node.domain.enter(|| {
            node.domain.spawn_root("s2/crash/local-only-wal-write", async move {
                host.execute_op(CELL, 1, CellOp::WriteBlob { bytes: 96 * 1024 })
                    .await
            })
        });
        let effect = drive_handle(&node.domain, &mut local_only, 512)?
            .map_err(|error| format!("write local-only crash sentinel: {error:#}"))?;
        let ScriptEffect::Mutation { transformation, .. } = effect else {
            return Err("local-only WAL workload did not mutate the cell".to_string());
        };
        let local_only_tag = transformation
            .affected_tags()
            .first()
            .cloned()
            .ok_or_else(|| "local-only WAL workload produced no tag".to_string())?;

        let wal = path.with_extension("sqlite-wal");
        let wal_len = std::fs::metadata(&wal)
            .map_err(|error| format!("live WAL missing: {error}"))?
            .len();
        if wal_len == 0 {
            return Err("live WAL is empty before logical crash".to_string());
        }
        self.observations.push(format!(
            "wal-live:{wal_len}:durable={durable_tag}:local-only={local_only_tag}"
        ));
        Ok((durable_tag, local_only_tag))
    }

    fn crash_logical(&mut self, retain_disk: bool) -> Result<(), String> {
        let node = self.live.take().ok_or_else(|| "no live node".to_string())?;
        self.store
            .quarantine_node(NODE, node.incarnation);
        let quarantine = node.domain.quarantine();
        let snapshot = self
            ._directory
            .path()
            .join(format!("snapshot-{}", node.incarnation));

        if self.sabotage == Some(CrashHarnessSabotage::ImmediateDrop) {
            let root = node.root.clone();
            node.domain.teardown_quarantined();
            drop(node);
            copy_data_dir(&root, &snapshot)?;
        } else {
            let grave = GraveyardEntry {
                node: ManuallyDrop::new(node),
            };
            copy_data_dir(&grave.node.root, &snapshot)?;
            self.graveyard.push(grave);
        }
        self.snapshots.insert(0, snapshot);
        self.steps.push(S2Step::CrashLogical {
            incarnation: 0,
            retain_disk,
            quarantined_tasks: quarantine.tasks.len(),
            quarantined_timers: quarantine.timers.len(),
        });
        Ok(())
    }

    fn restart(&mut self, incarnation: u64, retained_disk: bool, seed: u64) -> Result<(), String> {
        // A clean same-disk successor keeps the database and complete LTX
        // metadata, so it resumes epoch 1. A fresh-disk successor restores the
        // remote image into a new writer generation at epoch 2 (#158).
        let epoch = if retained_disk { 1 } else { 2 };
        let snapshot = retained_disk
            .then(|| self.snapshots.get(&0).map(PathBuf::as_path))
            .flatten();
        let node = Self::node(
            self._directory.path(),
            self.store.clone(),
            incarnation,
            seed,
            snapshot,
        )?;
        let host = node.host.clone();
        let mut task = node.domain.enter(|| {
            node.domain.spawn_root("s2/crash/restart", async move {
                let restored = host
                    .restore_cell(
                        CELL,
                        &celld_logic::RestoreSpec {
                            epoch,
                            fresh: false,
                            took_over: false,
                            resume_local: retained_disk,
                            prior: None,
                        },
                    )
                    .await?;
                host.start_cell(CELL.to_string(), epoch, false).await?;
                host.publish_cell(CELL, epoch)?;
                let read = host.execute_op(CELL, epoch, CellOp::Read).await?;
                anyhow::Ok((restored, read))
            })
        });
        let (restored, read) = drive_handle(&node.domain, &mut task, 2_048)?
            .map_err(|error| format!("restart crash node: {error:#}"))?;
        let ScriptEffect::Read { tags, .. } = read else {
            return Err("restart did not execute a SQLite read".to_string());
        };
        self.observations.push(format!(
            "restart:i{incarnation}:retained={retained_disk}:epoch={epoch}:restored={}:rows={tags:?}",
            restored.restored
        ));
        self.steps.push(S2Step::Restart {
            incarnation,
            retained_disk,
        });
        self.live = Some(node);
        Ok(())
    }

    fn rows(&self, epoch: u64) -> Result<Vec<String>, String> {
        let node = self.live.as_ref().unwrap();
        let host = node.host.clone();
        let mut task = node.domain.enter(|| {
            node.domain.spawn_root("s2/crash/read", async move {
                host.execute_op(CELL, epoch, CellOp::Read).await
            })
        });
        let effect = drive_handle(&node.domain, &mut task, 512)?
            .map_err(|error| format!("read restarted node: {error:#}"))?;
        match effect {
            ScriptEffect::Read { tags, .. } => Ok(tags),
            _ => Err("restart read returned a non-read effect".to_string()),
        }
    }

    fn trace_hash(&self) -> String {
        let mut hash = Sha256::new();
        for step in &self.steps {
            hash.update(serde_json::to_vec(step).unwrap());
            hash.update(b"\n");
        }
        for observation in &self.observations {
            hash.update(observation.as_bytes());
            hash.update(b"\n");
        }
        format!("{:x}", hash.finalize())
    }

    fn finish(mut self) -> String {
        let hash = self.trace_hash();
        for mut grave in self.graveyard.drain(..) {
            // SAFETY: the node entered the graveyard exactly once. Its domain
            // stayed quarantined until after the hash above became final.
            let node = unsafe { ManuallyDrop::take(&mut grave.node) };
            node.domain.teardown_quarantined();
            drop(node);
        }
        hash
    }
}

fn copy_data_dir(source: &Path, destination: &Path) -> Result<(), String> {
    std::fs::create_dir_all(destination).map_err(|error| error.to_string())?;
    let mut entries = std::fs::read_dir(source)
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let source_path = entry.path();
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if name_text.ends_with("-shm") {
            continue;
        }
        let destination_path = destination.join(name);
        if entry.file_type().map_err(|error| error.to_string())?.is_dir() {
            copy_data_dir(&source_path, &destination_path)?;
        } else {
            std::fs::copy(&source_path, &destination_path)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn snapshot_contains_suffix(root: &Path, suffix: &str) -> Result<bool, String> {
    for entry in std::fs::read_dir(root).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.file_type().map_err(|error| error.to_string())?.is_dir() {
            if snapshot_contains_suffix(&entry.path(), suffix)? {
                return Ok(true);
            }
        } else if entry.file_name().to_string_lossy().ends_with(suffix) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn data_dir_manifest(root: &Path) -> Result<BTreeMap<String, String>, String> {
    fn visit(
        base: &Path,
        current: &Path,
        manifest: &mut BTreeMap<String, String>,
    ) -> Result<(), String> {
        let mut entries = std::fs::read_dir(current)
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            if entry.file_type().map_err(|error| error.to_string())?.is_dir() {
                visit(base, &path, manifest)?;
                continue;
            }
            if entry.file_name().to_string_lossy().ends_with("-shm") {
                continue;
            }
            let relative = path
                .strip_prefix(base)
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .into_owned();
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            manifest.insert(relative, format!("{:x}", Sha256::digest(bytes)));
        }
        Ok(())
    }

    let mut manifest = BTreeMap::new();
    visit(root, root, &mut manifest)?;
    Ok(manifest)
}

fn db_only_contains_tag(snapshot: &Path, relative: &Path, tag: &str) -> Result<bool, String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let target = directory.path().join("db.sqlite");
    std::fs::copy(snapshot.join(relative), &target).map_err(|error| error.to_string())?;
    let connection = rusqlite::Connection::open(target).map_err(|error| error.to_string())?;
    let integrity = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
        .map_err(|error| format!("check DB-only crash image: {error}"))?;
    if integrity != "ok" {
        return Err(format!("DB-only crash image is corrupt: {integrity}"));
    }
    let has_table = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='dst_rows')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|error| format!("inspect DB-only crash image schema: {error}"))?;
    if !has_table {
        return Ok(false);
    }
    let found = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM dst_rows WHERE tag=?1)",
            [tag],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|error| format!("query DB-only crash image: {error}"))?;
    Ok(found)
}

fn wal_recovery_schedule(sabotage: Option<CrashHarnessSabotage>) -> Result<String, String> {
    let seed = 0x52_0006;
    let mut world = LogicalCrashWorld::new(seed, sabotage)?;
    let identity0 = world.live.as_ref().unwrap().domain.enter(|| {
        (
            asyncrt::rng("generation").next_u64(),
            asyncrt::next_core_request(),
        )
    });
    world.initialize()?;
    let (durable_tag, local_only_tag) = world.write_durable_and_local_only()?;
    let original_db = world.live.as_ref().unwrap().host.db_path(CELL, 1);
    let relative = original_db
        .strip_prefix(&world.live.as_ref().unwrap().root)
        .map_err(|error| error.to_string())?
        .to_path_buf();
    world.crash_logical(true)?;
    let snapshot = world.snapshots.get(&0).unwrap();
    let predecessor = world._directory.path().join("node-0");
    if data_dir_manifest(&predecessor)? != data_dir_manifest(snapshot)? {
        return Err("logical crash did not copy data_dir byte-for-byte".to_string());
    }
    if snapshot_contains_suffix(snapshot, "-shm")? {
        return Err("logical crash copied SQLite -shm state".to_string());
    }
    if !snapshot_contains_suffix(snapshot, "-wal")? {
        return Err("WAL-recovery vacuity probe: crash snapshot has no WAL".to_string());
    }
    let db_only_has_local_only =
        db_only_contains_tag(snapshot, &relative, &local_only_tag)?;
    if db_only_has_local_only {
        return Err(
            "WAL-recovery vacuity probe: crash image was cleanly checkpointed".to_string(),
        );
    }

    let retained_journal = world.store.journal().len();
    world.restart(1, true, seed)?;
    let retained_root = world.live.as_ref().unwrap().root.clone();
    if retained_root == world._directory.path().join("node-0") {
        return Err("same-name successor reused the predecessor path".to_string());
    }
    let identity1 = world.live.as_ref().unwrap().domain.enter(|| {
        (
            asyncrt::rng("generation").next_u64(),
            asyncrt::next_core_request(),
        )
    });
    if identity0.0 == identity1.0 || identity0.1 != 1 || identity1.1 != 1 {
        return Err("successor did not receive fresh identity streams and counters".to_string());
    }
    let retained_rows = world.rows(1)?;
    if !retained_rows.contains(&durable_tag) || !retained_rows.contains(&local_only_tag) {
        return Err(format!(
            "same-name successor did not recover durable and local-only WAL rows: {retained_rows:?}"
        ));
    }
    let retained_remote_reads = world
        .store
        .journal()
        .into_iter()
        .skip(retained_journal)
        .filter(|entry| {
            matches!(
                entry.class,
                OperationClass::Get | OperationClass::ListPage | OperationClass::ListDelimiter
            )
        })
        .count();
    if retained_remote_reads != 0 {
        return Err(format!(
            "same-disk successor issued {retained_remote_reads} object-store reads"
        ));
    }

    let retained = world.live.take().unwrap();
    retained.domain.quarantine();
    world
        .store
        .quarantine_node(NODE, retained.incarnation);
    world.graveyard.push(GraveyardEntry {
        node: ManuallyDrop::new(retained),
    });
    world.restart(2, false, seed)?;
    let fresh_rows = world.rows(2)?;
    if !fresh_rows.contains(&durable_tag) {
        return Err("fresh-disk replacement did not restore the durable row".to_string());
    }
    if fresh_rows.contains(&local_only_tag) {
        return Err("fresh-disk replacement restored the local-only WAL row".to_string());
    }
    Ok(world.finish())
}

#[test]
fn logical_crash_copies_bytes_and_successors_perform_real_wal_recovery() {
    let first = wal_recovery_schedule(None).unwrap();
    let second = wal_recovery_schedule(None).unwrap();
    assert_eq!(first, second, "the same S2 crash schedule must hash identically");
}

#[test]
fn immediate_drop_crash_tooth_reddens_the_wal_recovery_probe() {
    let first = wal_recovery_schedule(Some(CrashHarnessSabotage::ImmediateDrop)).unwrap_err();
    let second = wal_recovery_schedule(Some(CrashHarnessSabotage::ImmediateDrop)).unwrap_err();
    assert_eq!(first, second);
    assert_eq!(
        first,
        "WAL-recovery vacuity probe: crash snapshot has no WAL"
    );
}

#[test]
fn every_data_filesystem_must_fit_the_fleet_scope_limit() {
    let required = celld_logic::cell::MAX_CELL_SCOPE;
    crate::runtime::require_cell_scope_name_max(required).unwrap();
    let error = crate::runtime::require_cell_scope_name_max(required - 1).unwrap_err();
    assert!(
        error.to_string().contains(&format!(
            "supports {}-byte names, but celld requires {required}",
            required - 1
        )),
        "unexpected refusal: {error:#}"
    );
}

#[test]
fn clean_reload_preparation_preserves_local_state_and_marker_is_one_shot() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(SimStore::new(2));
    let first = Domain::simulation(
        IncarnationId::new(NODE, 0),
        0x52_0007,
        WALL_START,
        MONO_START,
    );
    let first_store: Arc<dyn object_store::ObjectStore> =
        Arc::new(store.automatic_node(NODE, 0));
    let first_host = first.enter(|| SimCellHost::new(directory.path(), first_store, None, 2_000));
    let host = first_host.clone();
    let mut prepare = first.enter(|| {
        first.spawn_root("s2/clean-reload/prepare", async move {
            host.restore_cell(
                CELL,
                &celld_logic::RestoreSpec {
                    epoch: 1,
                    fresh: true,
                    took_over: false,
                    resume_local: false,
                    prior: None,
                },
            )
            .await?;
            host.start_cell(CELL.to_string(), 1, true).await?;
            host.publish_cell(CELL, 1)?;
            let write = host.execute_op(CELL, 1, CellOp::Write { rows: 1 }).await?;
            host.ensure_durable(CELL, 1).await?;
            host.prepare_clean_reload(CELL, 1).await?;
            anyhow::Ok(write)
        })
    });
    let write = drive_handle(&first, &mut prepare, 2_048)
        .unwrap()
        .unwrap();
    let ScriptEffect::Mutation { transformation, .. } = write else {
        panic!("clean reload setup did not write")
    };
    let tag = transformation.affected_tags()[0].clone();
    assert_eq!(
        first_host.local_reload_cells().unwrap(),
        [celld_logic::LocalCell {
            id: CELL.to_string(),
            epoch: 1,
        }]
    );
    assert!(first_host.db_path(CELL, 1).is_file());
    crate::runtime::write_clean_reload_marker(directory.path(), NODE, "generation-0").unwrap();
    let resume_generation =
        crate::runtime::take_clean_reload_generation(directory.path(), NODE).unwrap();
    assert_eq!(resume_generation, "generation-0");
    assert!(crate::runtime::take_clean_reload_generation(directory.path(), NODE).is_none());
    first.quarantine();
    first.teardown_quarantined();
    drop(first_host);

    let journal_before_resume = store.journal().len();
    let second = Domain::simulation(
        IncarnationId::new(NODE, 1),
        0x52_0007,
        WALL_START,
        MONO_START,
    );
    let second_store: Arc<dyn object_store::ObjectStore> =
        Arc::new(store.automatic_node(NODE, 1));
    let second_host =
        second.enter(|| SimCellHost::new(directory.path(), second_store, None, 2_000));
    let host = second_host.clone();
    let mut resume = second.enter(|| {
        second.spawn_root("s2/clean-reload/resume", async move {
            let restored = host
                .restore_cell(
                    CELL,
                    &celld_logic::RestoreSpec {
                        epoch: 1,
                        fresh: false,
                        took_over: false,
                        resume_local: resume_generation == "generation-0",
                        prior: None,
                    },
                )
                .await?;
            host.start_cell(CELL.to_string(), 1, false).await?;
            host.publish_cell(CELL, 1)?;
            let read = host.execute_op(CELL, 1, CellOp::Read).await?;
            anyhow::Ok((restored, read))
        })
    });
    let (restored, read) = drive_handle(&second, &mut resume, 1_024)
        .unwrap()
        .unwrap();
    assert!(restored.restored);
    assert!(matches!(read, ScriptEffect::Read { ref tags, .. } if tags.contains(&tag)));
    assert!(
        !store
            .journal()
            .into_iter()
            .skip(journal_before_resume)
            .any(|entry| matches!(
                entry.class,
                OperationClass::Get | OperationClass::ListPage | OperationClass::ListDelimiter
            )),
        "clean local resume must not read the object store"
    );
    second.quarantine();
    second.teardown_quarantined();
    drop(second_host);
}

#[test]
fn actor_timer_arm_tooth_reddens_fence_and_alarm_liveness() {
    crate::conformance_world_s1_tests::s2_actor_timer_contract(0x52_0010, &[]).unwrap();
    let first = crate::conformance_world_s1_tests::s2_actor_timer_contract(
        0x52_0010,
        &[EngineSabotage::DropTimerArm],
    )
    .unwrap_err();
    let second = crate::conformance_world_s1_tests::s2_actor_timer_contract(
        0x52_0010,
        &[EngineSabotage::DropTimerArm],
    )
    .unwrap_err();
    assert_eq!(first, second);
    assert!(first.contains("liveness"));
    assert!(first.contains("node_lease_fence"));
    assert!(first.contains("cell_alarm"));
}

#[test]
fn due_alarm_fires_through_the_real_actor_and_sqlite_host() {
    let first = crate::conformance_world_s1_tests::s2_alarm_fire(0x52_0017).unwrap();
    let second = crate::conformance_world_s1_tests::s2_alarm_fire(0x52_0017).unwrap();
    assert_eq!(first, second);
}

#[test]
fn scripted_metrics_drive_real_pressure_and_fail_closed_eviction() {
    let first = crate::conformance_world_s1_tests::s2_pressure_eviction(0x52_0011).unwrap();
    let second = crate::conformance_world_s1_tests::s2_pressure_eviction(0x52_0011).unwrap();
    assert_eq!(first, second);
}

#[test]
fn local_eviction_snapshot_is_reused_and_crash_during_evict_keeps_accepted_io() {
    let reuse = crate::conformance_world_s1_tests::s2_local_eviction_reuse(0x52_0012).unwrap();
    assert_eq!(
        reuse,
        crate::conformance_world_s1_tests::s2_local_eviction_reuse(0x52_0012).unwrap()
    );
    let crash = crate::conformance_world_s1_tests::s2_crash_during_evict(0x52_0013).unwrap();
    assert_eq!(
        crash,
        crate::conformance_world_s1_tests::s2_crash_during_evict(0x52_0013).unwrap()
    );
    let failed =
        crate::conformance_world_s1_tests::s2_failed_eviction_stays_resident(0x52_0018).unwrap();
    assert_eq!(
        failed,
        crate::conformance_world_s1_tests::s2_failed_eviction_stays_resident(0x52_0018).unwrap()
    );
}

#[test]
fn node_lease_fence_emits_exit_code_three_and_halts_the_incarnation() {
    let first =
        crate::conformance_world_s1_tests::s2_halt_terminates_incarnation(0x52_0014).unwrap();
    let second =
        crate::conformance_world_s1_tests::s2_halt_terminates_incarnation(0x52_0014).unwrap();
    assert_eq!(first, second);
}

#[test]
fn real_actor_executor_holds_publish_once_and_progress() {
    let first = crate::conformance_world_s1_tests::s2_executor_invariants(0x52_0015).unwrap();
    let second = crate::conformance_world_s1_tests::s2_executor_invariants(0x52_0015).unwrap();
    assert_eq!(first, second);
}

fn next_success_stage(
    store: &SimStore,
    operation: &crate::conformance_sim_store::StoreOpId,
) -> Option<StoreStage> {
    let legal = store.legal_stages(operation);
    [
        StoreStage::BodyAccepted,
        StoreStage::Committed,
        StoreStage::ResponseDelivered,
        StoreStage::HeadDelivered,
        StoreStage::BodyDelivered,
        StoreStage::ListPageDelivered,
    ]
    .into_iter()
    .find(|stage| legal.contains(stage))
}

#[test]
fn legacy_dead_node_gc_runs_renewal_list_retry_and_retirement_on_domain_time() {
    let store = Arc::new(SimStore::new(2));
    let setup = store.automatic_node("setup", 99);
    let dead_node = "dead-node";
    let marker = format!("node-cells/{dead_node}/generation-a/{CELL}");
    let record = format!(
        "{{\"node\":\"{dead_node}\",\"expires_ms\":{},\
         \"ownership_index_generation\":\"generation-a\"}}",
        WALL_START - 1
    );
    setup
        .put(
            &object_store::path::Path::from(format!("nodes/{dead_node}.json")),
            bytes::Bytes::from(record).into(),
        )
        .now_or_never()
        .unwrap()
        .unwrap();
    setup
        .put(
            &object_store::path::Path::from(marker.clone()),
            bytes::Bytes::from_static(b"legacy-index").into(),
        )
        .now_or_never()
        .unwrap()
        .unwrap();

    let domain = Domain::simulation(
        IncarnationId::new(NODE, 0),
        0x52_0016,
        WALL_START,
        MONO_START,
    );
    let bucket = bucket(&store, 0, false);
    let tick_ms = 100_u64;
    let mut gc_task = domain.enter(|| {
        domain.spawn_root("s2/dead-node-gc", async move {
            let mut gc = DeadNodeGc::default();
            gc.run_elected_pass(&bucket, NODE, tick_ms).await;
            // The retry_at guard must suppress this immediate pass.
            gc.run_elected_pass(&bucket, NODE, tick_ms).await;
            asyncrt::sleep(std::time::Duration::from_millis(tick_ms)).await;
            gc.run_elected_pass(&bucket, NODE, tick_ms).await;
        })
    });
    let mut held_list = None;
    let mut renewal_started = false;
    let mut renewal_proved = false;
    let mut marker_failed = false;
    let mut retry_time_advanced = false;
    let mut completed = false;

    for _ in 0..20_000 {
        if let Some(result) = domain.enter(|| (&mut gc_task).now_or_never()) {
            result.unwrap();
            completed = true;
            break;
        }
        let mut progressed = false;
        for task in domain.tasks().ready() {
            domain.poll_task(&task).unwrap();
            progressed = true;
        }

        if held_list.is_none() && !renewal_started {
            held_list = store
                .pending()
                .into_iter()
                .find(|operation| operation.class == OperationClass::ListPage)
                .map(|operation| operation.id);
            if held_list.is_some() {
                let now_wall = domain.enter(asyncrt::wall_ms);
                let now_mono = domain.enter(asyncrt::mono_ms);
                domain.set_clock(
                    now_wall.saturating_add(tick_ms as i64),
                    now_mono.saturating_add(tick_ms),
                );
                for timer in domain.due_timers() {
                    domain.fire_timer(&timer).unwrap();
                }
                renewal_started = true;
                progressed = true;
            }
        }

        let waker_commits = store
            .journal()
            .iter()
            .filter(|entry| {
                entry.key.as_deref() == Some("wake/waker.json")
                    && entry.stage == StoreStage::Committed
            })
            .count();
        if renewal_started && waker_commits >= 2 {
            renewal_proved = true;
        }
        let pending = store.pending();
        for operation in pending {
            if held_list.as_ref() == Some(&operation.id) && !renewal_proved {
                continue;
            }
            let legal = store.legal_stages(&operation.id);
            if !marker_failed
                && operation.key.as_deref() == Some(marker.as_str())
                && legal.contains(&StoreStage::Dropped)
            {
                store.apply(&operation.id, StoreStage::Dropped).unwrap();
                marker_failed = true;
                progressed = true;
                continue;
            }
            if let Some(stage) = next_success_stage(&store, &operation.id) {
                store.apply(&operation.id, stage).unwrap();
                progressed = true;
            }
        }

        if marker_failed
            && !retry_time_advanced
            && store.pending().is_empty()
            && domain.tasks().ready().is_empty()
        {
            let marker_submissions = store
                .journal()
                .iter()
                .filter(|entry| {
                    entry.key.as_deref() == Some(marker.as_str())
                        && entry.class == OperationClass::Delete
                        && entry.stage == StoreStage::Submitted
                })
                .count();
            assert_eq!(
                marker_submissions, 1,
                "the immediate pass must honor retry_at"
            );
            let now_wall = domain.enter(asyncrt::wall_ms);
            let now_mono = domain.enter(asyncrt::mono_ms);
            domain.set_clock(
                now_wall.saturating_add(tick_ms as i64),
                now_mono.saturating_add(tick_ms),
            );
            for timer in domain.due_timers() {
                domain.fire_timer(&timer).unwrap();
            }
            retry_time_advanced = true;
            progressed = true;
        }
        assert!(progressed, "dead-node GC stalled: {:?}", store.pending());
    }

    assert!(renewal_proved, "the elected pass never renewed its role");
    assert!(completed, "the dead-node GC task did not complete");
    assert!(marker_failed, "the marker retry fault never executed");
    assert!(retry_time_advanced, "the retry interval never advanced");
    let snapshot = store.snapshot();
    assert!(snapshot.object(&marker).is_none());
    assert!(snapshot
        .object(&format!("nodes/{dead_node}.json"))
        .is_none());
    let journal = store.journal();
    assert!(journal
        .iter()
        .any(|entry| entry.class == OperationClass::ListPage));
    assert!(journal.iter().any(|entry| {
        entry.key.as_deref() == Some(marker.as_str()) && entry.stage == StoreStage::Dropped
    }));
    assert_eq!(
        journal
            .iter()
            .filter(|entry| {
                entry.key.as_deref() == Some(marker.as_str())
                    && entry.class == OperationClass::Delete
                    && entry.stage == StoreStage::Submitted
            })
            .count(),
        2
    );
}

#[test]
fn s2_whole_node_seed_sweep() {
    let Some(count) = std::env::var("CELLD_S2_SEEDS")
        .ok()
        .map(|value| value.parse::<u64>().expect("CELLD_S2_SEEDS is an integer"))
    else {
        eprintln!("SKIP S2 seed sweep: set CELLD_S2_SEEDS=64");
        return;
    };
    if count < 64 && std::env::var("CELLD_S2_ALLOW_SHORT_SWEEP").as_deref() != Ok("1") {
        panic!("the accepted S2 sweep requires at least 64 seeds, got {count}");
    }
    let mut cases = [0_usize; 4];
    let mut branching = [0_usize; 4];
    let mut non_first = [0_usize; 4];
    let mut fingerprints: [BTreeSet<String>; 4] = std::array::from_fn(|_| BTreeSet::new());
    let mut trace_hashes: [BTreeSet<String>; 4] = std::array::from_fn(|_| BTreeSet::new());
    for offset in 0..count {
        let family = (offset % 4) as usize;
        let world_seed = 0x52_1000_0000_u64.saturating_add(family as u64);
        let schedule_seed = 0x52_2000_0000_u64.saturating_add(offset / 4);
        let run = || match family {
            0 => crate::conformance_world_s1_tests::s2_actor_timer_contract_scheduled(
                world_seed,
                schedule_seed,
                &[],
            ),
            1 => crate::conformance_world_s1_tests::s2_pressure_eviction_scheduled(
                world_seed,
                schedule_seed,
            ),
            2 => crate::conformance_world_s1_tests::s2_local_eviction_reuse_scheduled(
                world_seed,
                schedule_seed,
            ),
            _ => crate::conformance_world_s1_tests::s2_executor_invariants_scheduled(
                world_seed,
                schedule_seed,
            ),
        };
        let first = run().unwrap_or_else(|error| {
            panic!("S2 schedule {schedule_seed:#x}, family {family}: {error}")
        });
        let second = run().unwrap_or_else(|error| {
            panic!("repeat S2 schedule {schedule_seed:#x}, family {family}: {error}")
        });
        assert_eq!(
            first, second,
            "S2 schedule {schedule_seed:#x}, family {family}"
        );
        cases[family] += 1;
        branching[family] += first.schedule.branching;
        non_first[family] += first.schedule.non_first;
        fingerprints[family].insert(first.schedule.fingerprint);
        trace_hashes[family].insert(first.trace_hash);
    }
    if count >= 64 {
        for family in 0..4 {
            assert!(cases[family] >= 16, "S2 family {family} has too few cases");
            assert!(
                branching[family] > 0,
                "S2 family {family} observed no branching ready set"
            );
            assert!(
                non_first[family] > 0,
                "S2 family {family} never selected a non-first ready step"
            );
            assert!(
                fingerprints[family].len() > 1,
                "S2 family {family} produced one schedule fingerprint"
            );
            assert!(
                trace_hashes[family].len() > 1,
                "S2 family {family} produced one trace hash"
            );
        }
    }
}
