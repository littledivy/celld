// Copyright 2026 Deno Land Inc. Apache-2.0 license.

//! Shared replication primitives for the in-process LTX backend
//! ([`crate::ltx_repl::LtxRepl`]). Each cell db lives at
//! `<watch>/<cell>/ltx/e<epoch>/db.sqlite` and replicates to
//! `cells/<cell>/ltx/e<epoch>/` in the bucket — epoch-in-prefix is the
//! data-path fence: a stale owner writes a dead prefix.
use rusqlite::Connection;
use std::path::PathBuf;
use std::time::Duration;

/// Outcome of a blocking replication wait on one cell db.
pub enum SyncWait {
    /// The latest local commit is in the bucket.
    Durable,
    /// The replicator does not track this cell; the caller decides its
    /// fallback.
    Unsupported,
    /// The wait failed or timed out.
    Failed,
}

pub struct RestoredSnapshot {
    pub epoch: u64,
    path: PathBuf,
    directory: PathBuf,
}

impl RestoredSnapshot {
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Construct a snapshot whose `directory` is removed on drop, handing the
    /// caller an inspection copy with RAII cleanup.
    pub(crate) fn new(epoch: u64, path: PathBuf, directory: PathBuf) -> Self {
        Self {
            epoch,
            path,
            directory,
        }
    }
}

impl Drop for RestoredSnapshot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[derive(Clone)]
pub struct StorageCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
}

pub struct ActivationOptions<'a> {
    pub cell: &'a str,
    pub epoch: u64,
    /// The epoch-one ownership record was created conditionally by this
    /// activation. No earlier replica can exist for this cell.
    pub fresh: bool,
    /// This activation seized the cell from a DIFFERENT node. When false the
    /// ownership record still named us at `epoch - 1`, so no other process
    /// has written the cell since we evicted it and our preserved local
    /// state is authoritative.
    pub took_over: bool,
    /// Open the exact existing local epoch after a certified node-level
    /// handoff. This path performs no remote discovery or restore.
    pub resume_local: bool,
    /// The owner a takeover displaced, from the record version the acquire
    /// consumed. The node-log takeover interlock recovers that node's log
    /// before the restore reads or seals anything; `None` means the record
    /// was released or absent, which the release path already proved
    /// durable.
    pub prior: Option<String>,
}

pub struct ActivationResult {
    pub path: PathBuf,
    pub restored: bool,
}

/// Is this a preserved eviction snapshot? `.hibernated` is the pre-2026-08-05
/// name and is still recognised, or a node upgrading would keep those files
/// forever without counting them.
fn is_snapshot(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext == "evicted" || ext == "hibernated")
}

/// The preserved-snapshot cache, held in memory so the prune does not have to
/// walk the data directory to discover it has nothing to do.
///
/// `celld_logic::cache::plan_eviction` states the contract this exists to
/// honour: "An empty result means the cache already fits — the common case,
/// and it must never do I/O-worthy work then." The walk that used to feed it
/// broke that promise, because finding out the cache already fits meant
/// reading every directory under the watch root and stat-ing every entry in
/// them, once a minute, forever.
///
/// Keyed by path rather than by cell and epoch: a reactivation may consume the
/// *previous* epoch's snapshot, and either the current or the legacy name, so
/// the path is the only key that covers every case uniformly.
#[derive(Default)]
pub(crate) struct PreservedCache {
    entries: std::collections::BTreeMap<PathBuf, celld_logic::cache::CacheEntry>,
    bytes: u64,
    /// Prunes served since the index was last rebuilt from the filesystem.
    /// `None` until the first adoption.
    since_resync: Option<u32>,
}

/// Rebuild after this many prunes. The index is maintained at every point that
/// creates or consumes a snapshot, but a failed rename or a file removed from
/// outside would drift it. Over-counting is harmless -- the node evicts a
/// little early -- while under-counting would let the cache grow past its
/// ceiling unnoticed, which is the whole thing this bounds, so the truth is
/// re-read periodically. At the 60 s prune period this is hourly.
const RESYNC_EVERY: u32 = 60;

impl PreservedCache {
    /// Record a snapshot this process just created.
    ///
    /// The size and mtime are read from the file rather than assumed: `rename`
    /// carries the original modification time, so stamping "now" here would
    /// quietly reorder the LRU against what the filesystem actually holds.
    pub(crate) fn insert(&mut self, path: PathBuf) {
        let Ok(meta) = std::fs::metadata(&path) else {
            return;
        };
        let entry = celld_logic::cache::CacheEntry {
            last_used_ms: modified_ms(&meta),
            bytes: meta.len(),
        };
        if let Some(previous) = self.entries.insert(path, entry) {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        self.bytes = self.bytes.saturating_add(entry.bytes);
    }

    /// Drop a snapshot that has been consumed or deleted.
    pub(crate) fn forget(&mut self, path: &std::path::Path) {
        if let Some(entry) = self.entries.remove(path) {
            self.bytes = self.bytes.saturating_sub(entry.bytes);
        }
    }

    /// Bring the cache under `max_bytes`, returning (kept, evicted, bytes).
    ///
    /// Answers without touching the filesystem whenever the cache already
    /// fits, which is the steady state.
    pub(crate) fn prune(&mut self, watch: &std::path::Path, max_bytes: u64) -> (usize, usize, u64) {
        match self.since_resync {
            // First prune of the process: adopt whatever a previous process
            // left behind. The walk rebuilds from ground truth, so anything
            // inserted before now is corrected rather than double-counted.
            None => self.adopt(watch),
            Some(count) if count >= RESYNC_EVERY => self.adopt(watch),
            Some(count) => self.since_resync = Some(count + 1),
        }
        if self.bytes <= max_bytes {
            return (self.entries.len(), 0, self.bytes);
        }
        let paths: Vec<PathBuf> = self.entries.keys().cloned().collect();
        let entries: Vec<celld_logic::cache::CacheEntry> = self.entries.values().copied().collect();
        let evict = celld_logic::cache::plan_eviction(&entries, max_bytes);
        for &index in &evict {
            let _ = std::fs::remove_file(&paths[index]);
            self.forget(&paths[index]);
        }
        (self.entries.len(), evict.len(), self.bytes)
    }

    /// Read the preserved snapshots off disk and replace the index with them.
    ///
    /// The only walk left, and it runs once per process plus a periodic
    /// resync. `file_type` answers the recursion question from the directory
    /// entry itself, so a `stat` is spent only on the files that are actually
    /// candidates -- the live databases, their WALs, their shared-memory
    /// indexes and the meta directories are skipped on their names.
    fn adopt(&mut self, watch: &std::path::Path) {
        self.entries.clear();
        self.bytes = 0;
        self.since_resync = Some(0);
        let mut stack = vec![watch.to_path_buf()];
        while let Some(directory) = stack.pop() {
            let Ok(read) = std::fs::read_dir(&directory) else {
                continue;
            };
            for item in read.flatten() {
                let Ok(kind) = item.file_type() else { continue };
                let path = item.path();
                if kind.is_dir() {
                    stack.push(path);
                    continue;
                }
                if !is_snapshot(&path) {
                    continue;
                }
                let Ok(meta) = item.metadata() else { continue };
                let entry = celld_logic::cache::CacheEntry {
                    last_used_ms: modified_ms(&meta),
                    bytes: meta.len(),
                };
                self.bytes = self.bytes.saturating_add(entry.bytes);
                self.entries.insert(path, entry);
            }
        }
    }
}

fn modified_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0)
}

/// Copy a live database into a standalone snapshot. SQLite's backup API
/// includes committed WAL state without checkpointing or interfering with the
/// replicator's ownership of the WAL.
pub(crate) fn sqlite_snapshot(
    source: &std::path::Path,
    destination: &std::path::Path,
    vfs: Option<&str>,
) -> anyhow::Result<()> {
    {
        let open = |path: &std::path::Path, flags, role| {
            #[cfg(all(test, celld_internal_tests))]
            {
                match vfs {
                    Some(vfs) => crate::fault::with_connection_role(role, || {
                        Connection::open_with_flags_and_vfs(path, flags, vfs)
                    }),
                    None => Connection::open_with_flags(path, flags),
                }
            }
            #[cfg(not(all(test, celld_internal_tests)))]
            {
                let _ = role;
                debug_assert!(vfs.is_none());
                Connection::open_with_flags(path, flags)
            }
        };
        let source = open(
            source,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            "sqlite_snapshot_source",
        )?;
        let mut destination = open(
            destination,
            rusqlite::OpenFlags::default(),
            "sqlite_snapshot_destination",
        )?;
        let backup = rusqlite::backup::Backup::new(&source, &mut destination)?;
        backup.run_to_completion(64, Duration::from_millis(5), None)?;
    }
    Ok(())
}

/// Exercise the shipping snapshot helper through a named VFS in a
/// persistence-order test. Ordinary callers keep `None` through `LtxRepl`.
#[cfg(all(test, celld_internal_tests))]
pub(crate) fn sqlite_snapshot_on_vfs_for_test(
    source: &std::path::Path,
    destination: &std::path::Path,
    vfs: &str,
) -> anyhow::Result<()> {
    sqlite_snapshot(source, destination, Some(vfs))
}
