// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// The private scripted arm of CellHost. It chooses cell behavior, but it uses
// the shipping LTX replicator and real SQLite commits for durable state.

use crate::asyncrt;
use crate::ltx_repl::{CompactionConfig, LtxRepl};
use crate::replication::{ActivationOptions, SyncWait};
use anyhow::{anyhow, Context as _};
use object_store::ObjectStore;
use rusqlite::{params, Connection, OptionalExtension as _};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ROW_TABLE: &str = "__celld_world_rows";
const ALARM_TABLE: &str = "__celld_world_alarm";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceKind {
    Rpc,
    Fetch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellRpcKind {
    Fetch,
    Rpc,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CellOp {
    Write {
        rows: u32,
    },
    WriteBlob {
        bytes: u32,
    },
    Read,
    DeleteAll,
    SetAlarm {
        in_ms: i64,
    },
    DeleteAlarm,
    OutboundFetch,
    ServiceCall {
        kind: ServiceKind,
        cancellable: bool,
    },
    CellRpc {
        target: String,
        kind: CellRpcKind,
        cancellable: bool,
    },
    WsSend {
        frames: u32,
    },
    WsSelfSend {
        frames: u32,
    },
    Sleep {
        ms: u64,
    },
    Trap,
    /// A driver settle marker, not a cell operation: settle this request
    /// through the read side of the output gate, `gate_output(request, None)`.
    ///
    /// The shell reports the request's OWN write position, so a handler that
    /// wrote nothing settles with `None` and trails whatever gate the cell
    /// already has open. The driver's default settle reports the CELL's
    /// position instead, so a reader that ran across someone else's write
    /// gates on that write as if it were its own — which cannot tell a
    /// registered gate from a missing one (issue #159).
    ReadGate,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscapeChannel {
    Fetch,
    ServiceRpc,
    ServiceFetch,
    CellFetch,
    CellRpc,
    WsHibernatable,
    WsSelf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CancellationContract {
    IncomingHandlerAbort,
    NoRegistry,
    OptionalRegistry { armed: bool },
    RoutingGuard { deliver_handler_abort: bool },
    QueuedBarrierContinues,
    DetachedGate,
}

/// One row in the pinned Scripted-versus-V8 boundary corpus. The World checks
/// the Scripted observation fields directly. The named process twin executes
/// the V8-side path in the existing Workerd-derived corpus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundaryContractRow {
    pub channel: &'static str,
    pub actor_input: &'static str,
    pub gate_observation: &'static str,
    pub alarm_observation: &'static str,
    pub escape_observation: &'static str,
    pub cancellation: CancellationContract,
    pub v8_process_twin: &'static str,
}

pub fn boundary_contract_rows() -> Vec<BoundaryContractRow> {
    vec![
        BoundaryContractRow {
            channel: "response",
            actor_input: "request/gate_write",
            gate_observation: "rpc_outcome.write_position",
            alarm_observation: "message.alarm_observed",
            escape_observation: "response_released/client_observed",
            cancellation: CancellationContract::QueuedBarrierContinues,
            v8_process_twin: "workerd_s1_response_and_alarm_boundary_reports_positions",
        },
        BoundaryContractRow {
            channel: "fetch",
            actor_input: "gate_write",
            gate_observation: "http_response.write_position",
            alarm_observation: "message.alarm_observed",
            escape_observation: "outbound_fetch",
            cancellation: CancellationContract::IncomingHandlerAbort,
            v8_process_twin: "workerd_canceling_response_reader_aborts_the_producing_request",
        },
        BoundaryContractRow {
            channel: "service_rpc",
            actor_input: "gate_write",
            gate_observation: "rpc_outcome.write_position",
            alarm_observation: "message.alarm_observed",
            escape_observation: "service_rpc",
            cancellation: CancellationContract::NoRegistry,
            v8_process_twin: "workerd_js_rpc_suite_runs_through_raw_v8",
        },
        BoundaryContractRow {
            channel: "service_fetch",
            actor_input: "gate_write",
            gate_observation: "http_response.write_position",
            alarm_observation: "message.alarm_observed",
            escape_observation: "service_fetch",
            cancellation: CancellationContract::OptionalRegistry { armed: true },
            v8_process_twin: "stored_stubs_round_trip_through_do_kv",
        },
        BoundaryContractRow {
            channel: "cell_fetch",
            actor_input: "gate_write",
            gate_observation: "http_response.write_position",
            alarm_observation: "message.alarm_observed",
            escape_observation: "cell_fetch",
            cancellation: CancellationContract::RoutingGuard {
                deliver_handler_abort: true,
            },
            v8_process_twin: "workerd_abort_signal_cancels_an_owned_inline_durable_object_fetch",
        },
        BoundaryContractRow {
            channel: "cell_rpc",
            actor_input: "gate_write",
            gate_observation: "rpc_outcome.write_position",
            alarm_observation: "message.alarm_observed",
            escape_observation: "cell_rpc",
            cancellation: CancellationContract::NoRegistry,
            v8_process_twin: "structured_clone_do_rpc_survives_the_host_channel",
        },
        BoundaryContractRow {
            channel: "ws_hibernatable",
            actor_input: "ws_output",
            gate_observation: "ws_dispatch.write_position",
            alarm_observation: "message.alarm_observed",
            escape_observation: "ws_frame_delivered",
            cancellation: CancellationContract::QueuedBarrierContinues,
            v8_process_twin: "workerd_regular_and_hibernatable_websockets_use_distinct_event_paths",
        },
        BoundaryContractRow {
            channel: "ws_self",
            actor_input: "gate_write",
            gate_observation: "ws_dispatch.write_position",
            alarm_observation: "message.alarm_observed",
            escape_observation: "ws_self_frame",
            cancellation: CancellationContract::DetachedGate,
            v8_process_twin: "workerd_regular_and_hibernatable_websockets_use_distinct_event_paths",
        },
    ]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscapeIntent {
    pub channel: EscapeChannel,
    pub target: Option<String>,
    pub frames: u32,
    pub write_set: BTreeSet<String>,
    pub position: u64,
    pub cancellable: bool,
    pub cancellation: CancellationContract,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkloadMutation {
    Insert { tags: Vec<String> },
    DeleteAll { deleted: Vec<String> },
}

impl WorkloadMutation {
    pub fn affected_tags(&self) -> &[String] {
        match self {
            Self::Insert { tags } => tags,
            Self::DeleteAll { deleted } => deleted,
        }
    }

    pub fn apply_to(&self, rows: &mut BTreeSet<String>) {
        match self {
            Self::Insert { tags } => rows.extend(tags.iter().cloned()),
            Self::DeleteAll { .. } => rows.clear(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScriptEffect {
    Mutation {
        position: u64,
        transformation: WorkloadMutation,
    },
    Read {
        position: u64,
        tags: Vec<String>,
    },
    Alarm {
        position: u64,
        at_ms: Option<i64>,
    },
    Escape(EscapeIntent),
    Slept {
        ms: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HostObservation {
    Restored {
        cell: String,
        epoch: u64,
        restored: bool,
        alarm_at_ms: Option<i64>,
    },
    Started {
        cell: String,
        epoch: u64,
    },
    Published {
        cell: String,
        epoch: u64,
    },
    Stopped {
        cell: String,
        epoch: u64,
        preserve_local: bool,
    },
    DurabilityProof {
        cell: String,
        epoch: u64,
        requested: u64,
        durable: Option<u64>,
        source: Option<String>,
    },
    EnsureDurable {
        cell: String,
        epoch: u64,
        epoch_replicated: bool,
    },
    Escape(EscapeIntent),
    AlarmFired {
        cell: String,
        scheduled_ms: i64,
        position: Option<u64>,
    },
}

struct ScriptedCell {
    connection: Connection,
    published: bool,
    next_tag: u64,
}

struct Inner {
    root: PathBuf,
    replication: Arc<LtxRepl>,
    cells: Mutex<BTreeMap<(String, u64), ScriptedCell>>,
    observations: Mutex<Vec<HostObservation>>,
}

#[derive(Clone)]
pub struct SimCellHost {
    inner: Arc<Inner>,
}

impl SimCellHost {
    pub fn new(
        root: impl Into<PathBuf>,
        store: Arc<dyn ObjectStore>,
        compaction: Option<CompactionConfig>,
        flush_ms: u64,
    ) -> Self {
        let root = root.into();
        let vfs = crate::fault::host_vfs_name();
        let replication = Arc::new(LtxRepl::start_with_store_on_vfs(
            &root, store, compaction, flush_ms, vfs,
        ));
        Self {
            inner: Arc::new(Inner {
                root,
                replication,
                cells: Mutex::new(BTreeMap::new()),
                observations: Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn take_observations(&self) -> Vec<HostObservation> {
        std::mem::take(&mut *self.inner.observations.lock().unwrap())
    }

    /// The shipping replicator owned by this host. Fleet World installs the
    /// real node-log shipper on this exact instance. The Actor owns the
    /// takeover-recovery interlock.
    pub fn replication_for_world(&self) -> Arc<LtxRepl> {
        self.inner.replication.clone()
    }

    pub fn db_path(&self, cell: &str, epoch: u64) -> PathBuf {
        self.inner
            .root
            .join(cell)
            .join("ltx")
            .join(format!("e{epoch}"))
            .join("db.sqlite")
    }

    pub fn local_reload_cells(&self) -> anyhow::Result<Vec<celld_logic::LocalCell>> {
        Ok(self.inner.replication.local_cells())
    }

    pub async fn prepare_clean_reload(&self, cell: &str, epoch: u64) -> anyhow::Result<()> {
        self.stop_cell(cell, epoch, false, true).await;
        self.inner.replication.close_for_reload(cell, epoch)
    }

    pub async fn restore_cell(
        &self,
        cell: &str,
        spec: &celld_logic::RestoreSpec,
    ) -> anyhow::Result<celld_logic::RestoreOutcome> {
        let activated = self
            .inner
            .replication
            .activate(ActivationOptions {
                cell,
                epoch: spec.epoch,
                fresh: spec.fresh,
                took_over: spec.took_over,
                resume_local: spec.resume_local,
                prior: spec.prior.clone(),
            })
            .await?;
        let expected = self.db_path(cell, spec.epoch);
        anyhow::ensure!(
            activated.path == expected,
            "scripted replication restored {} instead of {}",
            activated.path.display(),
            expected.display()
        );
        let alarm_at_ms = read_alarm(activated.path).await?;
        self.observe(HostObservation::Restored {
            cell: cell.to_string(),
            epoch: spec.epoch,
            restored: activated.restored,
            alarm_at_ms,
        });
        Ok(celld_logic::RestoreOutcome {
            restored: activated.restored,
            alarm: alarm_at_ms.map(|at_ms| celld_logic::RestoredAlarm {
                at_ms,
                covered: false,
            }),
        })
    }

    pub async fn start_cell(
        &self,
        cell: String,
        epoch: u64,
        _fresh: bool,
    ) -> anyhow::Result<celld_logic::isolate::IsolateId> {
        let path = self.db_path(&cell, epoch);
        let path_text = path.to_string_lossy().into_owned();
        let connection = asyncrt::blocking(move || -> anyhow::Result<Connection> {
            let connection = crate::fault::open_host_database_as(&path_text, "scripted_writer")
                .with_context(|| format!("open scripted cell database {path_text}"))?;
            connection.busy_timeout(Duration::from_secs(1))?;
            initialize_schema(&connection)?;
            Ok(connection)
        })
        .await
        .map_err(|error| anyhow!("scripted cell open task failed: {error}"))??;
        let mut cells = self.inner.cells.lock().unwrap();
        anyhow::ensure!(
            !cells.contains_key(&(cell.clone(), epoch)),
            "scripted cell already exists: {cell} epoch {epoch}"
        );
        cells.insert(
            (cell.clone(), epoch),
            ScriptedCell {
                connection,
                published: false,
                next_tag: 1,
            },
        );
        drop(cells);
        self.observe(HostObservation::Started { cell, epoch });
        // The scripted host models one executor heap. It does not model the
        // V8 isolate pool, so every resident scripted cell reports that heap.
        Ok(0)
    }

    pub fn publish_cell(&self, cell: &str, epoch: u64) -> anyhow::Result<()> {
        let mut cells = self.inner.cells.lock().unwrap();
        let scripted = cells
            .get_mut(&(cell.to_string(), epoch))
            .with_context(|| format!("no started scripted cell {cell} epoch {epoch}"))?;
        anyhow::ensure!(
            !scripted.published,
            "scripted cell already published: {cell}"
        );
        scripted.published = true;
        drop(cells);
        self.observe(HostObservation::Published {
            cell: cell.to_string(),
            epoch,
        });
        Ok(())
    }

    pub async fn ensure_durable(&self, cell: &str, epoch: u64) -> anyhow::Result<()> {
        match self
            .inner
            .replication
            .sync_wait(cell, epoch, Duration::from_secs(10))
            .await
        {
            SyncWait::Durable => {}
            SyncWait::Unsupported | SyncWait::Failed => {
                return Err(anyhow!(
                    "scripted replica durability could not be proved for {cell} epoch {epoch}"
                ));
            }
        }
        let epoch_replicated = self.inner.replication.epoch_replicated(cell, epoch).await;
        self.observe(HostObservation::EnsureDurable {
            cell: cell.to_string(),
            epoch,
            epoch_replicated,
        });
        anyhow::ensure!(
            epoch_replicated,
            "no replica objects for {cell} epoch {epoch}"
        );
        Ok(())
    }

    pub async fn await_durable(
        &self,
        cell: &str,
        epoch: u64,
        position: u64,
    ) -> anyhow::Result<(u64, celld_logic::ProofSource)> {
        let result = self
            .inner
            .replication
            .await_durable(cell, epoch, position)
            .await;
        self.observe(HostObservation::DurabilityProof {
            cell: cell.to_string(),
            epoch,
            requested: position,
            durable: result.as_ref().ok().map(|(durable, _)| *durable),
            source: result
                .as_ref()
                .ok()
                .map(|(_, source)| format!("{source:?}")),
        });
        result
    }

    pub async fn stop_cell(&self, cell: &str, epoch: u64, evict: bool, preserve_local: bool) {
        let removed = self
            .inner
            .cells
            .lock()
            .unwrap()
            .remove(&(cell.to_string(), epoch));
        if let Some(scripted) = removed {
            let _ = asyncrt::blocking(move || drop(scripted.connection)).await;
        }
        if evict {
            self.inner
                .replication
                .evict(cell, epoch, preserve_local)
                .await
                .expect("the scripted eviction durability barrier failed");
        } else if preserve_local {
            self.inner.replication.release(cell, epoch);
        } else {
            self.inner.replication.discard(cell, epoch);
        }
        self.observe(HostObservation::Stopped {
            cell: cell.to_string(),
            epoch,
            preserve_local,
        });
    }

    pub async fn fire_alarm(
        &self,
        cell: String,
        scheduled_ms: i64,
    ) -> anyhow::Result<(Option<i64>, bool, Option<u64>)> {
        let epoch = self.published_epoch_for_test(&cell)?;
        let cell_ = cell.clone();
        let (next, position, consumed) = self
            .with_cell(cell.clone(), epoch, move |scripted| {
                let current: Option<i64> = scripted
                    .connection
                    .query_row(
                        &format!("SELECT at_ms FROM {ALARM_TABLE} WHERE id = 1"),
                        [],
                        |row| row.get(0),
                    )
                    .optional()?;
                let consumed = current == Some(scheduled_ms);
                if consumed {
                    scripted
                        .connection
                        .execute(&format!("DELETE FROM {ALARM_TABLE} WHERE id = 1"), [])?;
                }
                let position = write_position(&scripted.connection)?;
                Ok((if consumed { None } else { current }, position, consumed))
            })
            .await?;
        let wrote = consumed.then_some(position);
        self.observe(HostObservation::AlarmFired {
            cell: cell_,
            scheduled_ms,
            position: wrote,
        });
        Ok((next, false, wrote))
    }

    pub async fn execute_op(
        &self,
        cell: &str,
        epoch: u64,
        op: CellOp,
    ) -> anyhow::Result<ScriptEffect> {
        match op {
            CellOp::Sleep { ms } => {
                asyncrt::sleep(Duration::from_millis(ms)).await;
                Ok(ScriptEffect::Slept { ms })
            }
            CellOp::Trap => Err(anyhow!("scripted handler trapped")),
            CellOp::ReadGate => Err(anyhow!(
                "ReadGate is a driver settle marker, not a cell operation"
            )),
            CellOp::OutboundFetch => self.escape(cell, epoch, EscapeChannel::Fetch, None, 0, false),
            CellOp::ServiceCall { kind, cancellable } => self.escape(
                cell,
                epoch,
                match kind {
                    ServiceKind::Rpc => EscapeChannel::ServiceRpc,
                    ServiceKind::Fetch => EscapeChannel::ServiceFetch,
                },
                None,
                0,
                cancellable,
            ),
            CellOp::CellRpc {
                target,
                kind,
                cancellable,
            } => self.escape(
                cell,
                epoch,
                match kind {
                    CellRpcKind::Fetch => EscapeChannel::CellFetch,
                    CellRpcKind::Rpc => EscapeChannel::CellRpc,
                },
                Some(target),
                0,
                cancellable,
            ),
            CellOp::WsSend { frames } => self.escape(
                cell,
                epoch,
                EscapeChannel::WsHibernatable,
                None,
                frames,
                false,
            ),
            CellOp::WsSelfSend { frames } => {
                self.escape(cell, epoch, EscapeChannel::WsSelf, None, frames, false)
            }
            CellOp::Write { rows } => {
                let cell_name = cell.to_string();
                let tags = self
                    .with_cell(cell.to_string(), epoch, move |scripted| {
                        let tags = (0..rows)
                            .map(|_| {
                                let tag = format!("{}@e{}#{}", cell_name, epoch, scripted.next_tag);
                                scripted.next_tag = scripted.next_tag.saturating_add(1);
                                tag
                            })
                            .collect::<Vec<_>>();
                        let transaction = scripted.connection.transaction()?;
                        for tag in &tags {
                            transaction.execute(
                                &format!("INSERT INTO {ROW_TABLE}(tag) VALUES (?1)"),
                                params![tag],
                            )?;
                        }
                        transaction.commit()?;
                        Ok((write_position(&scripted.connection)?, tags))
                    })
                    .await?;
                Ok(ScriptEffect::Mutation {
                    position: tags.0,
                    transformation: WorkloadMutation::Insert { tags: tags.1 },
                })
            }
            CellOp::WriteBlob { bytes } => {
                let cell_name = cell.to_string();
                let (position, tag) = self
                    .with_cell(cell.to_string(), epoch, move |scripted| {
                        let tag = format!("{}@e{}#{}", cell_name, epoch, scripted.next_tag);
                        scripted.next_tag = scripted.next_tag.saturating_add(1);
                        let payload = vec![(scripted.next_tag & 0xff) as u8; bytes as usize];
                        scripted.connection.execute(
                            &format!("INSERT INTO {ROW_TABLE}(tag, payload) VALUES (?1, ?2)"),
                            params![&tag, payload],
                        )?;
                        Ok((write_position(&scripted.connection)?, tag))
                    })
                    .await?;
                Ok(ScriptEffect::Mutation {
                    position,
                    transformation: WorkloadMutation::Insert { tags: vec![tag] },
                })
            }
            CellOp::Read => {
                let (position, tags) = self
                    .with_cell(cell.to_string(), epoch, |scripted| {
                        Ok((
                            write_position(&scripted.connection)?,
                            read_tags(&scripted.connection)?,
                        ))
                    })
                    .await?;
                Ok(ScriptEffect::Read { position, tags })
            }
            CellOp::DeleteAll => {
                let (position, tags) = self
                    .with_cell(cell.to_string(), epoch, |scripted| {
                        let tags = read_tags(&scripted.connection)?;
                        scripted.connection.execute_batch(&format!(
                            "DROP TABLE {ROW_TABLE};\
                             CREATE TABLE {ROW_TABLE} (\
                                 tag TEXT PRIMARY KEY NOT NULL,\
                                 payload BLOB NOT NULL DEFAULT X''\
                             );"
                        ))?;
                        Ok((write_position(&scripted.connection)?, tags))
                    })
                    .await?;
                Ok(ScriptEffect::Mutation {
                    position,
                    transformation: WorkloadMutation::DeleteAll { deleted: tags },
                })
            }
            CellOp::SetAlarm { in_ms } => {
                let at_ms = asyncrt::wall_ms().saturating_add(in_ms);
                let position = self
                    .with_cell(cell.to_string(), epoch, move |scripted| {
                        scripted.connection.execute(
                            &format!(
                                "INSERT INTO {ALARM_TABLE}(id, at_ms) VALUES (1, ?1) \
                                 ON CONFLICT(id) DO UPDATE SET at_ms = excluded.at_ms"
                            ),
                            params![at_ms],
                        )?;
                        write_position(&scripted.connection)
                    })
                    .await?;
                Ok(ScriptEffect::Alarm {
                    position,
                    at_ms: Some(at_ms),
                })
            }
            CellOp::DeleteAlarm => {
                let position = self
                    .with_cell(cell.to_string(), epoch, |scripted| {
                        scripted
                            .connection
                            .execute(&format!("DELETE FROM {ALARM_TABLE} WHERE id = 1"), [])?;
                        write_position(&scripted.connection)
                    })
                    .await?;
                Ok(ScriptEffect::Alarm {
                    position,
                    at_ms: None,
                })
            }
        }
    }

    /// Publish an escape only after the World has resolved the real gate.
    pub fn record_escape(&self, intent: EscapeIntent) {
        self.observe(HostObservation::Escape(intent));
    }

    fn escape(
        &self,
        cell: &str,
        epoch: u64,
        channel: EscapeChannel,
        target: Option<String>,
        frames: u32,
        cancellable: bool,
    ) -> anyhow::Result<ScriptEffect> {
        let cells = self.inner.cells.lock().unwrap();
        let scripted = cells
            .get(&(cell.to_string(), epoch))
            .with_context(|| format!("no scripted cell {cell} epoch {epoch}"))?;
        anyhow::ensure!(scripted.published, "scripted cell is not published: {cell}");
        Ok(ScriptEffect::Escape(EscapeIntent {
            cancellation: match channel {
                EscapeChannel::Fetch => CancellationContract::IncomingHandlerAbort,
                EscapeChannel::ServiceRpc | EscapeChannel::CellRpc => {
                    CancellationContract::NoRegistry
                }
                EscapeChannel::ServiceFetch => {
                    CancellationContract::OptionalRegistry { armed: cancellable }
                }
                EscapeChannel::CellFetch => CancellationContract::RoutingGuard {
                    deliver_handler_abort: cancellable,
                },
                EscapeChannel::WsHibernatable => CancellationContract::QueuedBarrierContinues,
                EscapeChannel::WsSelf => CancellationContract::DetachedGate,
            },
            channel,
            target,
            frames,
            // The driver fills this field from the current request's mutation
            // delta. An activated cell can serve concurrent requests, so the
            // write set cannot live on the activation.
            write_set: BTreeSet::new(),
            position: write_position(&scripted.connection)?,
            cancellable,
        }))
    }

    pub fn published_epoch_for_test(&self, cell: &str) -> anyhow::Result<u64> {
        self.inner
            .cells
            .lock()
            .unwrap()
            .iter()
            .find_map(|((candidate, epoch), scripted)| {
                (candidate == cell && scripted.published).then_some(*epoch)
            })
            .with_context(|| format!("no published scripted cell {cell}"))
    }

    pub async fn current_position(&self, cell: &str, epoch: u64) -> anyhow::Result<u64> {
        self.with_cell(cell.to_string(), epoch, |scripted| {
            write_position(&scripted.connection)
        })
        .await
    }

    pub fn alarm_for_test(&self, cell: &str) -> anyhow::Result<Option<i64>> {
        let cells = self.inner.cells.lock().unwrap();
        let Some(scripted) = cells
            .iter()
            .find_map(|((candidate, _), scripted)| {
                (candidate == cell && scripted.published).then_some(scripted)
            })
        else {
            return Ok(None);
        };
        scripted
            .connection
            .query_row(
                &format!("SELECT at_ms FROM {ALARM_TABLE} WHERE id = 1"),
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    async fn with_cell<T, F>(&self, cell: String, epoch: u64, operation: F) -> anyhow::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut ScriptedCell) -> anyhow::Result<T> + Send + 'static,
    {
        let inner = self.inner.clone();
        asyncrt::blocking(move || {
            let mut cells = inner.cells.lock().unwrap();
            let scripted = cells
                .get_mut(&(cell.clone(), epoch))
                .with_context(|| format!("no scripted cell {cell} epoch {epoch}"))?;
            anyhow::ensure!(scripted.published, "scripted cell is not published: {cell}");
            operation(scripted)
        })
        .await
        .map_err(|error| anyhow!("scripted SQLite task failed: {error}"))?
    }

    fn observe(&self, observation: HostObservation) {
        self.inner.observations.lock().unwrap().push(observation);
    }
}

async fn read_alarm(path: PathBuf) -> anyhow::Result<Option<i64>> {
    let path = path.to_string_lossy().into_owned();
    asyncrt::blocking(move || {
        let connection = crate::fault::open_host_database_as(&path, "scripted_alarm_reader")?;
        let exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
            params![ALARM_TABLE],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        connection
            .query_row(
                &format!("SELECT at_ms FROM {ALARM_TABLE} WHERE id = 1"),
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    })
    .await
    .map_err(|error| anyhow!("restored alarm read task failed: {error}"))?
}

fn initialize_schema(connection: &Connection) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {ROW_TABLE} (\
             tag TEXT PRIMARY KEY NOT NULL,\
             payload BLOB NOT NULL DEFAULT X''\
         );\
         CREATE TABLE IF NOT EXISTS {ALARM_TABLE} (\
             id INTEGER PRIMARY KEY CHECK (id = 1),\
             at_ms INTEGER NOT NULL\
         );"
    ))?;
    Ok(())
}

fn read_tags(connection: &Connection) -> anyhow::Result<Vec<String>> {
    let mut statement = connection.prepare(&format!("SELECT tag FROM {ROW_TABLE} ORDER BY tag"))?;
    let tags = statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(tags)
}

fn write_position(connection: &Connection) -> anyhow::Result<u64> {
    let changes = unsafe { rusqlite::ffi::sqlite3_total_changes64(connection.handle()) } as u64;
    let schema: i64 = connection.query_row("PRAGMA schema_version", [], |row| row.get(0))?;
    Ok(changes.saturating_add(schema.max(0) as u64))
}

#[test]
fn host_callback_vfs_reads_domain_time_and_entropy() {
    fn sample(seed: u64) -> (f64, [u8; 16]) {
        let directory = tempfile::tempdir().unwrap();
        let domain = asyncrt::Domain::simulation(
            asyncrt::IncarnationId::new("sqlite-node", 0),
            seed,
            1_800_000_123_000,
            10,
        );
        let path = directory.path().join("host.sqlite");
        let task = domain.enter(|| {
            asyncrt::blocking(move || {
                let name = std::ffi::CString::new(crate::fault::host_vfs_name()).unwrap();
                let mut entropy = [0_u8; 16];
                unsafe {
                    let vfs = rusqlite::ffi::sqlite3_vfs_find(name.as_ptr());
                    assert!(!vfs.is_null());
                    ((*vfs).xRandomness.unwrap())(
                        vfs,
                        entropy.len() as std::ffi::c_int,
                        entropy.as_mut_ptr().cast(),
                    );
                }
                let connection = crate::fault::open_host_database(&path.to_string_lossy()).unwrap();
                let now: f64 = connection
                    .query_row("SELECT julianday('now')", [], |row| row.get(0))
                    .unwrap();
                (now, entropy)
            })
        });
        assert_eq!(
            domain.poll_task(task.id()).unwrap(),
            asyncrt::TaskPoll::Complete
        );
        domain
            .enter(|| futures_util::FutureExt::now_or_never(task))
            .unwrap()
            .unwrap()
    }

    let first = sample(41);
    let again = sample(41);
    let different = sample(42);
    let expected = 1_800_000_123_000_f64 / 86_400_000.0 + 2_440_587.5;
    assert!((first.0 - expected).abs() < 0.000_001);
    assert_eq!(first, again);
    assert_ne!(first.1, different.1);
}

/// A reset keeps nothing. `stop_cell` discards rather than releases when
/// `preserve_local` is false, so the local database must be gone when the call
/// returns. The restore assertions elsewhere re-fetch from the bucket and are
/// blind to keep-versus-discard, so without this a silent revert to `release`
/// would still pass green.
#[test]
fn a_reset_stop_discards_the_local_database() {
    use crate::conformance_sim_store::SimStore;
    use futures_util::FutureExt as _;

    let directory = tempfile::tempdir().unwrap();
    let domain = asyncrt::Domain::simulation(
        asyncrt::IncarnationId::new("reset-node", 0),
        0x51_5710,
        1_800_000_123_000,
        10,
    );
    let store = Arc::new(SimStore::new(2));
    let backing: Arc<dyn ObjectStore> = Arc::new(store.automatic_node("reset-node", 0));
    let host = domain.enter(|| SimCellHost::new(directory.path(), backing, None, 0));
    let db_path = host.db_path("Counter:reset", 1);
    let worker = host.clone();
    let handle = domain.enter(|| {
        domain.spawn_root("scripted-host/stop-reset", async move {
            worker
                .restore_cell(
                    "Counter:reset",
                    &celld_logic::RestoreSpec {
                        epoch: 1,
                        fresh: true,
                        took_over: false,
                        resume_local: false,
                        prior: None,
                    },
                )
                .await?;
            anyhow::ensure!(worker.db_path("Counter:reset", 1).is_file());
            worker.stop_cell("Counter:reset", 1, false, false).await;
            anyhow::Ok(())
        })
    });
    let root = handle.id().clone();
    let mut complete = false;
    for _ in 0..20_000 {
        let ready = domain.tasks().ready();
        assert!(!ready.is_empty(), "scripted reset task stalled");
        for task in ready {
            let status = domain.poll_task(&task).unwrap();
            if task == root && status == asyncrt::TaskPoll::Complete {
                complete = true;
                break;
            }
        }
        if complete {
            break;
        }
    }
    assert!(complete, "scripted reset task exceeded its poll bound");
    domain
        .enter(|| handle.now_or_never())
        .expect("scripted reset handle was ready")
        .expect("scripted reset task did not panic")
        .expect("scripted reset task succeeded");
    assert!(
        !db_path.exists(),
        "a reset kept the local database at {}",
        db_path.display()
    );
    for suffix in ["-wal", "-shm"] {
        let sidecar = db_path.with_file_name(format!(
            "{}{suffix}",
            db_path.file_name().unwrap().to_string_lossy()
        ));
        assert!(!sidecar.exists(), "a reset kept {}", sidecar.display());
    }
}

#[test]
fn stop_releases_replication_without_a_started_scripted_cell() {
    use crate::conformance_sim_store::SimStore;
    use futures_util::FutureExt as _;

    let directory = tempfile::tempdir().unwrap();
    let domain = asyncrt::Domain::simulation(
        asyncrt::IncarnationId::new("stop-node", 0),
        0x51_570f,
        1_800_000_123_000,
        10,
    );
    let store = Arc::new(SimStore::new(2));
    let backing: Arc<dyn ObjectStore> = Arc::new(store.automatic_node("stop-node", 0));
    let host = domain.enter(|| SimCellHost::new(directory.path(), backing, None, 0));
    let db_path = host.db_path("Counter:stop", 1);
    let worker = host.clone();
    let handle = domain.enter(|| {
        domain.spawn_root("scripted-host/stop-without-runtime", async move {
            worker
                .restore_cell(
                    "Counter:stop",
                    &celld_logic::RestoreSpec {
                        epoch: 1,
                        fresh: true,
                        took_over: false,
                        resume_local: false,
                        prior: None,
                    },
                )
                .await?;
            worker.stop_cell("Counter:stop", 1, false, true).await;
            anyhow::ensure!(matches!(
                worker
                    .inner
                    .replication
                    .sync_wait("Counter:stop", 1, Duration::ZERO)
                    .await,
                SyncWait::Unsupported
            ));
            anyhow::Ok(())
        })
    });
    let root = handle.id().clone();
    let mut complete = false;
    for _ in 0..20_000 {
        let ready = domain.tasks().ready();
        assert!(!ready.is_empty(), "scripted stop task stalled");
        for task in ready {
            let status = domain.poll_task(&task).unwrap();
            if task == root && status == asyncrt::TaskPoll::Complete {
                complete = true;
                break;
            }
        }
        if complete {
            break;
        }
    }
    assert!(complete, "scripted stop task exceeded its poll bound");
    domain
        .enter(|| handle.now_or_never())
        .expect("scripted stop handle was ready")
        .expect("scripted stop task did not panic")
        .expect("scripted stop task succeeded");
    assert!(db_path.is_file(), "release removed the preserved database");
    assert_eq!(
        host.take_observations()
            .into_iter()
            .filter(|observation| matches!(observation, HostObservation::Stopped { .. }))
            .count(),
        1
    );
}
