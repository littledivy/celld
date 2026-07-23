//! LTX replication: each cell's SQLite streams to `cells/<cell>/ltx/e<epoch>/`
//! in the bucket via a litestream sidecar (the quiet config from p0/RESULTS.md
//! G0.1 — zero idle bucket ops). The epoch in the prefix is the data-path
//! fence (p0/P0C Finding 3): a stale owner writes into a dead prefix.
//!
//! On acquire, restore from the highest NON-EMPTY epoch prefix (p0/P0C Finding
//! 5: a node claims epoch N+1 before writing, so "restore from N" is wrong —
//! scan for the highest prefix that actually has objects).
//!
//! Shells out to the litestream binary for now (LTX-in-Rust is the later hedge).
use aws_sdk_s3::Client;
use std::process::{Child, Command};
use tracing::{info, warn};

pub struct Replication {
    child: Option<Child>,
}

fn s3_url(bucket: &str, cell: &str, epoch: u64, endpoint: &str) -> String {
    let ep = endpoint.trim_start_matches("http://").trim_start_matches("https://");
    format!("s3://{bucket}/cells/{cell}/ltx/e{epoch}?endpoint={ep}&region=us-east-1&force-path-style=true")
}

/// Find the highest epoch prefix under `cells/<cell>/ltx/` that contains objects.
async fn highest_nonempty_epoch(c: &Client, bucket: &str, cell: &str) -> Option<u64> {
    let base = format!("cells/{cell}/ltx/");
    let resp = c.list_objects_v2().bucket(bucket).prefix(&base).delimiter("/").send().await.ok()?;
    let mut best: Option<u64> = None;
    for p in resp.common_prefixes() {
        // ".../ltx/eN/" -> N
        if let Some(e) = p.prefix().and_then(|s| s.trim_end_matches('/').rsplit("/e").next())
            .and_then(|n| n.parse::<u64>().ok())
        {
            // confirm it actually has objects
            let sub = format!("{base}e{e}/");
            let n = c.list_objects_v2().bucket(bucket).prefix(&sub).max_keys(1).send().await.ok()?;
            if n.key_count().unwrap_or(0) > 0 {
                best = Some(best.map_or(e, |b| b.max(e)));
            }
        }
    }
    best
}

impl Replication {
    /// Restore the cell's SQLite from the highest non-empty epoch (if any), then
    /// start replicating to THIS epoch's prefix. Returns after restore completes
    /// so the caller can open the DB with committed state present.
    pub async fn start(
        c: &Client,
        litestream: &str,
        bucket: &str,
        cell: &str,
        epoch: u64,
        db_path: &str,
        endpoint: &str,
    ) -> anyhow::Result<Replication> {
        // 1. restore from the highest non-empty prefix (state handoff)
        if let Some(src_epoch) = highest_nonempty_epoch(c, bucket, cell).await {
            let url = s3_url(bucket, cell, src_epoch, endpoint);
            let out = Command::new(litestream)
                .args(["restore", "-o", db_path, &url])
                .env("AWS_ACCESS_KEY_ID", "minioadmin")
                .env("AWS_SECRET_ACCESS_KEY", "minioadmin")
                .env("AWS_REGION", "us-east-1")
                .output()?;
            if out.status.success() {
                info!(cell, from_epoch = src_epoch, to_epoch = epoch, "restored cell state on acquire");
            } else {
                warn!(cell, "restore failed: {}", String::from_utf8_lossy(&out.stderr));
            }
        } else {
            info!(cell, "no prior LTX; fresh cell");
        }

        // 2. write the quiet litestream config (G0.1: zero idle bucket ops)
        let cfg_path = format!("{db_path}.litestream.yml");
        let url = s3_url(bucket, cell, epoch, endpoint);
        std::fs::write(&cfg_path, format!(
            "access-key-id: minioadmin\nsecret-access-key: minioadmin\n\
             l0-retention: 24h\nl0-retention-check-interval: 24h\n\
             levels:\n  - interval: 24h\nsnapshot:\n  interval: 168h\n\
             dbs:\n  - path: {db_path}\n    replica:\n      url: {url}\n      sync-interval: 1s\n"
        ))?;

        // 3. spawn the replicate sidecar
        let child = Command::new(litestream)
            .args(["replicate", "-config", &cfg_path])
            .env("AWS_REGION", "us-east-1")
            .spawn()?;
        info!(cell, epoch, "replicating to e{epoch}");
        Ok(Replication { child: Some(child) })
    }
}

impl Drop for Replication {
    fn drop(&mut self) {
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
        }
    }
}
