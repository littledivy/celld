//! Node-level LTX replication: ONE litestream process per node in
//! directory-watch mode (litestream HEAD — fsnotify + Store.Register/
//! UnregisterDB). Each cell db lives at
//! `<watch>/<cell>/ltx/e<epoch>/db.sqlite` and replicates to
//! `cells/<cell>/ltx/e<epoch>/db.sqlite/` in the bucket — epoch-in-prefix is
//! the data-path fence: a stale owner writes a dead prefix.
//!
//! `activate` restores the highest non-empty epoch into a temp file, then
//! atomically renames it into the watched tree; litestream registers it live
//! (~250ms debounce). `hibernate` deliberately does NOT checkpoint (litestream
//! owns the WAL); it waits out the sync interval, then removes the file;
//! litestream unregisters it and frees the per-database process memory. One directory-watching process serves every cell on a node.
use aws_sdk_s3::Client;
use fs2::FileExt;
use rusqlite::Connection;
use std::fs::{File, OpenOptions};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;
use tracing::{info, warn};

const RUNTIME_LOCK: &str = ".celld-runtime.lock";

pub struct NodeRepl {
    watch: PathBuf,
    child: Option<Child>,
    _runtime_lock: File,
}

struct LocalRecovery {
    epoch: u64,
    path: PathBuf,
    _runtime_lock: Option<File>,
}

#[derive(Clone)]
pub struct StorageCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
}

fn ep_host(endpoint: &str) -> &str {
    endpoint
        .trim_start_matches("http://")
        .trim_start_matches("https://")
}

/// Restore URL for a specific epoch: the per-cell prefix a directory-watch
/// replica writes to (base `s3://<bucket>/cells` + relPath `<cell>/ltx/eN/
/// db.sqlite`).
fn storage_url(base: String, endpoint: Option<&str>, region: &str) -> String {
    match endpoint {
        Some(endpoint) => format!(
            "{base}?endpoint={}&region={region}&force-path-style=true",
            ep_host(endpoint)
        ),
        None => format!("{base}?region={region}"),
    }
}

fn restore_url(
    bucket: &str,
    cell: &str,
    epoch: u64,
    endpoint: Option<&str>,
    region: &str,
) -> String {
    storage_url(
        format!("s3://{bucket}/cells/{cell}/ltx/e{epoch}/db.sqlite"),
        endpoint,
        region,
    )
}

/// Highest epoch prefix under `cells/<cell>/ltx/` that contains objects.
/// Fail-closed hibernation check: does the bucket hold ANY replica data for
/// this cell at this epoch? Hibernation deletes the local files; doing that
/// with an empty replica strands the cell (restore finds "no matching backup
/// files"). One LIST per eviction attempt — evictions are rare.
pub async fn epoch_replicated(
    c: &Client,
    bucket: &str,
    cell: &str,
    epoch: u64,
) -> bool {
    let prefix = format!("cells/{cell}/ltx/e{epoch}/");
    match c.list_objects_v2().bucket(bucket).prefix(prefix).max_keys(1)
        .send().await {
        Ok(page) => !page.contents().is_empty(),
        Err(error) => {
            tracing::warn!(%error, cell, epoch, "replica check failed");
            false
        }
    }
}

async fn highest_nonempty_epoch(
    c: &Client,
    bucket: &str,
    cell: &str,
) -> anyhow::Result<Option<u64>> {
    let base = format!("cells/{cell}/ltx/");
    let mut best: Option<u64> = None;
    let mut continuation_token: Option<String> = None;
    loop {
        let mut request = c
            .list_objects_v2()
            .bucket(bucket)
            .prefix(&base)
            .delimiter("/");
        if let Some(token) = continuation_token.as_deref() {
            request = request.continuation_token(token);
        }
        let response = request.send().await?;
        for prefix in response.common_prefixes() {
            if let Some(epoch) = prefix
                .prefix()
                .and_then(|value| value.trim_end_matches('/').rsplit("/e").next())
                .and_then(|value| value.parse::<u64>().ok())
            {
                best = Some(best.map_or(epoch, |current| current.max(epoch)));
            }
        }
        if !response.is_truncated().unwrap_or(false) {
            break;
        }
        continuation_token = response.next_continuation_token().map(str::to_owned);
        if continuation_token.is_none() {
            anyhow::bail!("truncated replication listing omitted its continuation token");
        }
    }
    Ok(best)
}

impl NodeRepl {
    /// Spawn the node's single litestream process in directory-watch mode.
    /// It replicates every `*.sqlite` under `watch` and tracks membership as
    /// files come and go. Quiet levels (G0.1: zero idle bucket ops).
    pub fn start(
        litestream: &str,
        watch: &str,
        bucket: &str,
        endpoint: Option<&str>,
        region: &str,
        credentials: Option<&StorageCredentials>,
    ) -> anyhow::Result<NodeRepl> {
        let watch = PathBuf::from(watch);
        std::fs::create_dir_all(&watch)?;
        let runtime_lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(watch.join(RUNTIME_LOCK))?;
        runtime_lock.try_lock_exclusive().map_err(|error| {
            anyhow::anyhow!(
                "runtime directory {} is already in use: {error}",
                watch.display()
            )
        })?;
        let cfg = watch.join("node.litestream.yml");
        let url = storage_url(format!("s3://{bucket}/cells"), endpoint, region);
        std::fs::write(
            &cfg,
            format!(
                r#"l0-retention: 24h
l0-retention-check-interval: 24h
levels:
  - interval: 24h
snapshot:
  interval: 168h
dbs:
  - dir: {}
    pattern: "*.sqlite"
    recursive: true
    watch: true
    replica:
      url: {url}
      sync-interval: 1s
"#,
                watch.display(),
            ),
        )?;
        let mut command = Command::new(litestream);
        command
            .args(["replicate", "-config"])
            .arg(&cfg)
            .env("AWS_REGION", region);
        apply_credentials(&mut command, credentials);
        let child = command.spawn()?;
        info!(watch = %watch.display(), "node litestream watching");
        Ok(NodeRepl {
            watch,
            child: Some(child),
            _runtime_lock: runtime_lock,
        })
    }

    fn db_path(&self, cell: &str, epoch: u64) -> PathBuf {
        self.watch
            .join(cell)
            .join("ltx")
            .join(format!("e{epoch}"))
            .join("db.sqlite")
    }

    /// Find the newest prior epoch left by a dead process on this host.
    ///
    /// A sibling runtime directory is eligible only while its process lock can
    /// be held exclusively. This prevents recovery from reading a database
    /// that another local celld process may still mutate. Ownership has
    /// already advanced to `epoch` before this runs, so only lower epochs are
    /// candidates.
    fn local_recovery(&self, cell: &str, epoch: u64) -> Option<LocalRecovery> {
        let root = self.watch.parent()?;
        let mut best: Option<LocalRecovery> = None;
        for entry in std::fs::read_dir(root).ok()?.flatten() {
            if !entry
                .file_type()
                .map(|file_type| file_type.is_dir())
                .unwrap_or(false)
            {
                continue;
            }
            let candidate_watch = entry.path();
            let runtime_lock = if candidate_watch == self.watch {
                None
            } else {
                let lock = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(candidate_watch.join(RUNTIME_LOCK))
                    .ok();
                let Some(lock) = lock else {
                    continue;
                };
                if lock.try_lock_exclusive().is_err() {
                    continue;
                }
                Some(lock)
            };
            let Some((candidate_epoch, path)) = newest_epoch_in(&candidate_watch, cell, epoch)
            else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|current| candidate_epoch > current.epoch)
            {
                best = Some(LocalRecovery {
                    epoch: candidate_epoch,
                    path,
                    _runtime_lock: runtime_lock,
                });
            }
        }
        best
    }

    /// Restore committed state (highest non-empty epoch) and place the db into
    /// the watched tree so litestream begins replicating THIS epoch. Returns
    /// the db path for the caller to open. The restore lands on a temp file
    /// and is renamed in atomically, so the watcher only ever sees a complete
    /// db.
    pub async fn activate(
        &self,
        c: &Client,
        litestream: &str,
        bucket: &str,
        cell: &str,
        epoch: u64,
        endpoint: Option<&str>,
        region: &str,
        credentials: Option<&StorageCredentials>,
    ) -> anyhow::Result<PathBuf> {
        let dst = self.db_path(cell, epoch);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        let tmp = dst.with_extension("restoring");
        let remote = highest_nonempty_epoch(c, bucket, cell).await?;
        let local = self.local_recovery(cell, epoch);
        if let Some(local) = local
            .as_ref()
            .filter(|local| remote.is_none_or(|remote| local.epoch >= remote))
        {
            let _ = std::fs::remove_file(&tmp);
            match sqlite_snapshot(&local.path, &tmp) {
                Ok(()) => {
                    std::fs::rename(&tmp, &dst)?;
                    crate::advisory_activity().record_restore();
                    info!(
                        cell,
                        from = local.epoch,
                        to = epoch,
                        source = %local.path.display(),
                        "restored local crash epoch + activated"
                    );
                    return Ok(dst);
                }
                Err(error) if remote.is_some() => {
                    let _ = std::fs::remove_file(&tmp);
                    warn!(
                        cell,
                        from = local.epoch,
                        %error,
                        "local crash recovery failed; falling back to replicated epoch"
                    );
                }
                Err(error) => {
                    let _ = std::fs::remove_file(&tmp);
                    anyhow::bail!(
                        "local crash recovery failed for cell {cell} epoch {}: {error}",
                        local.epoch
                    );
                }
            }
        }
        if let Some(src) = remote {
            let url = restore_url(bucket, cell, src, endpoint, region);
            let mut command = Command::new(litestream);
            command
                .args(["restore", "-o"])
                .arg(&tmp)
                .arg(&url)
                .env("AWS_REGION", region);
            apply_credentials(&mut command, credentials);
            let out = command.output()?;
            if out.status.success() {
                std::fs::rename(&tmp, &dst)?;
                crate::advisory_activity().record_restore();
                info!(cell, from = src, to = epoch, "restored + activated");
            } else {
                let _ = std::fs::remove_file(&tmp);
                anyhow::bail!(
                    "restore failed for cell {cell} epoch {src}: {}",
                    String::from_utf8_lossy(&out.stderr).trim(),
                );
            }
        } else {
            Connection::open(&dst)?; // no prior LTX: fresh db in place
            info!(cell, epoch, "fresh cell activated");
        }
        Ok(dst)
    }

    /// Hibernate a cell: let litestream copy the final WAL frames, then remove
    /// the file so litestream unregisters it and releases its RSS. The caller
    /// MUST have closed its own db handle first (isolate torn down).
    ///
    /// Crucially we do NOT checkpoint: litestream owns the WAL, and an external
    /// `wal_checkpoint(TRUNCATE)` truncates frames it has not yet copied — the
    /// classic footgun that loses the last writes. Cells hibernate only after
    /// idle_evict seconds, so the periodic sync (1s) has long since captured
    /// them; the wait below is belt-and-suspenders for a fresh write.
    pub async fn hibernate(&self, cell: &str, epoch: u64) -> anyhow::Result<()> {
        let db = self.db_path(cell, epoch);
        tokio::time::sleep(Duration::from_millis(1500)).await; // > sync-interval
        for suf in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suf}", db.display()));
        }
        info!(cell, epoch, "hibernated (replication released)");
        Ok(())
    }
}

fn newest_epoch_in(watch: &std::path::Path, cell: &str, before: u64) -> Option<(u64, PathBuf)> {
    let epochs = watch.join(cell).join("ltx");
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in std::fs::read_dir(epochs).ok()?.flatten() {
        if !entry
            .file_type()
            .map(|file_type| file_type.is_dir())
            .unwrap_or(false)
        {
            continue;
        }
        let name = entry.file_name();
        let Some(epoch) = name
            .to_str()
            .and_then(|name| name.strip_prefix('e'))
            .and_then(|epoch| epoch.parse::<u64>().ok())
        else {
            continue;
        };
        if epoch >= before {
            continue;
        }
        let path = entry.path().join("db.sqlite");
        if !path
            .symlink_metadata()
            .map(|metadata| metadata.file_type().is_file())
            .unwrap_or(false)
        {
            continue;
        }
        if best.as_ref().is_none_or(|(current, _)| epoch > *current) {
            best = Some((epoch, path));
        }
    }
    best
}

fn sqlite_snapshot(source: &std::path::Path, destination: &std::path::Path) -> anyhow::Result<()> {
    {
        let source =
            Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut destination = Connection::open(destination)?;
        let backup = rusqlite::backup::Backup::new(&source, &mut destination)?;
        backup.run_to_completion(64, Duration::from_millis(5), None)?;
    }
    Ok(())
}

fn apply_credentials(command: &mut Command, credentials: Option<&StorageCredentials>) {
    let Some(credentials) = credentials else {
        return;
    };
    command
        .env("AWS_ACCESS_KEY_ID", &credentials.access_key_id)
        .env("AWS_SECRET_ACCESS_KEY", &credentials.secret_access_key);
    if let Some(session_token) = credentials.session_token.as_deref() {
        command.env("AWS_SESSION_TOKEN", session_token);
    } else {
        command.env_remove("AWS_SESSION_TOKEN");
    }
}

impl Drop for NodeRepl {
    fn drop(&mut self) {
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "cells-replication-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn create_db(watch: &std::path::Path, cell: &str, epoch: u64, value: i64) -> PathBuf {
        let path = watch
            .join(cell)
            .join("ltx")
            .join(format!("e{epoch}"))
            .join("db.sqlite");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let connection = Connection::open(&path).unwrap();
        connection
            .execute("CREATE TABLE state (value INTEGER NOT NULL)", [])
            .unwrap();
        connection
            .execute("INSERT INTO state VALUES (?)", [value])
            .unwrap();
        path
    }

    fn lock_runtime(watch: &std::path::Path) -> File {
        std::fs::create_dir_all(watch).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(watch.join(RUNTIME_LOCK))
            .unwrap();
        lock.try_lock_exclusive().unwrap();
        lock
    }

    #[test]
    fn newest_local_epoch_is_strictly_before_activation() {
        let root = temp_root("epochs");
        let watch = root.join("node");
        create_db(&watch, "cell", 1, 1);
        create_db(&watch, "cell", 3, 3);
        create_db(&watch, "cell", 5, 5);
        std::fs::create_dir_all(watch.join("cell/ltx/not-an-epoch")).unwrap();

        assert_eq!(newest_epoch_in(&watch, "cell", 5).unwrap().0, 3);
        assert_eq!(newest_epoch_in(&watch, "cell", 6).unwrap().0, 5);
        assert!(newest_epoch_in(&watch, "cell", 1).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn local_recovery_ignores_a_live_runtime_directory() {
        let root = temp_root("locks");
        let current = root.join("current");
        let dead = root.join("dead");
        let live = root.join("live");
        create_db(&current, "cell", 1, 1);
        create_db(&dead, "cell", 2, 2);
        create_db(&live, "cell", 3, 3);
        let current_lock = lock_runtime(&current);
        let dead_lock = lock_runtime(&dead);
        dead_lock.unlock().unwrap();
        drop(dead_lock);
        let live_lock = lock_runtime(&live);
        let repl = NodeRepl {
            watch: current,
            child: None,
            _runtime_lock: current_lock,
        };

        let recovery = repl.local_recovery("cell", 4).unwrap();
        assert_eq!(recovery.epoch, 2);
        assert!(recovery.path.starts_with(&dead));
        drop(recovery);
        drop(repl);
        drop(live_lock);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sqlite_snapshot_includes_committed_wal_state() {
        let root = temp_root("snapshot");
        let source = root.join("source.sqlite");
        let destination = root.join("destination.sqlite");
        let connection = Connection::open(&source).unwrap();
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .unwrap();
        connection
            .execute("CREATE TABLE state (value INTEGER NOT NULL)", [])
            .unwrap();
        connection
            .execute("INSERT INTO state VALUES (42)", [])
            .unwrap();

        sqlite_snapshot(&source, &destination).unwrap();
        let restored = Connection::open(destination)
            .unwrap()
            .query_row("SELECT value FROM state", [], |row| row.get::<_, i64>(0))
            .unwrap();
        assert_eq!(restored, 42);
        drop(connection);
        std::fs::remove_dir_all(root).unwrap();
    }
}
