//! Node-level LTX replication: ONE litestream process per node in
//! directory-watch mode (litestream HEAD — fsnotify + Store.Register/
//! UnregisterDB). Each cell db lives at
//! `<watch>/<cell>/ltx/e<epoch>/db.sqlite` and replicates to
//! `cells/<cell>/ltx/e<epoch>/db.sqlite/` in the bucket — epoch-in-prefix is
//! the data-path fence (p0/P0C Finding 3): a stale owner writes a dead prefix.
//!
//! `activate` restores the highest non-empty epoch (p0/P0C Finding 5) into a
//! temp file, then atomically renames it into the watched tree; litestream
//! registers it live (~250ms debounce). `hibernate` checkpoints, lets the
//! final state flush, then removes the file; litestream unregisters it and
//! frees the ~2.5MB/db RSS. This replaces the per-cell sidecar (which did not
//! scale past a few hundred active cells/node — see wiki/replication-density).
use aws_sdk_s3::Client;
use rusqlite::Connection;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;
use tracing::info;

pub struct NodeRepl {
    watch: PathBuf,
    child: Option<Child>,
}

fn ep_host(endpoint: &str) -> &str {
    endpoint.trim_start_matches("http://").trim_start_matches("https://")
}

/// Restore URL for a specific epoch: the per-cell prefix a directory-watch
/// replica writes to (base `s3://<bucket>/cells` + relPath `<cell>/ltx/eN/
/// db.sqlite`).
fn restore_url(bucket: &str, cell: &str, epoch: u64, endpoint: &str) -> String {
    let ep = ep_host(endpoint);
    format!(
        "s3://{bucket}/cells/{cell}/ltx/e{epoch}/db.sqlite\
         ?endpoint={ep}&region=us-east-1&force-path-style=true"
    )
}

/// Highest epoch prefix under `cells/<cell>/ltx/` that contains objects.
async fn highest_nonempty_epoch(
    c: &Client, bucket: &str, cell: &str,
) -> Option<u64> {
    let base = format!("cells/{cell}/ltx/");
    let resp = c.list_objects_v2().bucket(bucket).prefix(&base)
        .delimiter("/").send().await.ok()?;
    let mut best: Option<u64> = None;
    for p in resp.common_prefixes() {
        if let Some(e) = p.prefix()
            .and_then(|s| s.trim_end_matches('/').rsplit("/e").next())
            .and_then(|n| n.parse::<u64>().ok())
        {
            let sub = format!("{base}e{e}/");
            let n = c.list_objects_v2().bucket(bucket).prefix(&sub)
                .max_keys(1).send().await.ok()?;
            if n.key_count().unwrap_or(0) > 0 {
                best = Some(best.map_or(e, |b| b.max(e)));
            }
        }
    }
    best
}

impl NodeRepl {
    /// Spawn the node's single litestream process in directory-watch mode.
    /// It replicates every `*.sqlite` under `watch` and tracks membership as
    /// files come and go. Quiet levels (G0.1: zero idle bucket ops).
    pub fn start(
        litestream: &str, watch: &str, bucket: &str, endpoint: &str,
    ) -> anyhow::Result<NodeRepl> {
        let watch = PathBuf::from(watch);
        std::fs::create_dir_all(&watch)?;
        let ep = ep_host(endpoint);
        let cfg = watch.join("node.litestream.yml");
        let url = format!(
            "s3://{bucket}/cells?endpoint={ep}\
             &region=us-east-1&force-path-style=true");
        std::fs::write(&cfg, format!(
            r#"access-key-id: minioadmin
secret-access-key: minioadmin
l0-retention: 24h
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
        ))?;
        let child = Command::new(litestream)
            .args(["replicate", "-config"]).arg(&cfg)
            .env("AWS_REGION", "us-east-1")
            .spawn()?;
        info!(watch = %watch.display(), "node litestream watching");
        Ok(NodeRepl { watch, child: Some(child) })
    }

    fn db_path(&self, cell: &str, epoch: u64) -> PathBuf {
        self.watch.join(cell).join("ltx").join(format!("e{epoch}"))
            .join("db.sqlite")
    }

    /// Restore committed state (highest non-empty epoch) and place the db into
    /// the watched tree so litestream begins replicating THIS epoch. Returns
    /// the db path for the caller to open. The restore lands on a temp file
    /// and is renamed in atomically, so the watcher only ever sees a complete
    /// db.
    pub async fn activate(
        &self, c: &Client, litestream: &str, bucket: &str, cell: &str,
        epoch: u64, endpoint: &str,
    ) -> anyhow::Result<PathBuf> {
        let dst = self.db_path(cell, epoch);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        let tmp = dst.with_extension("restoring");
        if let Some(src) = highest_nonempty_epoch(c, bucket, cell).await {
            let url = restore_url(bucket, cell, src, endpoint);
            let out = Command::new(litestream)
                .args(["restore", "-o"]).arg(&tmp).arg(&url)
                .env("AWS_ACCESS_KEY_ID", "minioadmin")
                .env("AWS_SECRET_ACCESS_KEY", "minioadmin")
                .env("AWS_REGION", "us-east-1")
                .output()?;
            if out.status.success() {
                std::fs::rename(&tmp, &dst)?;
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

impl Drop for NodeRepl {
    fn drop(&mut self) {
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
        }
    }
}
