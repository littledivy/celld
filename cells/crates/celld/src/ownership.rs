//! Cell ownership, per-node-lease model (object-storage-cas.md,
//! design-a-runtime.md): the ONLY thing renewed is one `nodes/<node>.json`
//! lease per NODE. `cells/<cell>/own.json` is written ONCE on acquisition and
//! references the node. A cell is live iff its ownership record exists AND the
//! owner node's lease is fresh. Cost scales with nodes + activations, not
//! cells × time — so an idle cell generates zero bucket ops of its own.
//!
//! The self-fence is per-NODE and monotonic: a node halts (dropping all its
//! cells) when it cannot renew its own lease within the TTL — immune to
//! wall-clock steps (p0/P0D-PROTOCOL.md §4).
use aws_sdk_s3::error::SdkError;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;
use serde::{Deserialize, Serialize};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NodeRec {
    pub node: String,
    pub expires_ms: u64,
    /// Reachable HTTP address (host:port) for cross-node dispatch.
    #[serde(default)]
    pub addr: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Own {
    pub node: String,
    pub epoch: u64,
}

/// The per-node lease — the single heartbeat for a node, shared by all its cells.
pub struct NodeLease {
    c: Client,
    bucket: String,
    node: String,
    addr: String,
    ttl_ms: u64,
    etag: String,
    last_ok: Instant,
}

async fn read<T: for<'de> Deserialize<'de>>(c: &Client, bucket: &str, key: &str) -> anyhow::Result<Option<(T, String)>> {
    match c.get_object().bucket(bucket).key(key).send().await {
        Ok(o) => {
            let etag = o.e_tag().unwrap_or_default().to_string();
            let v: T = serde_json::from_slice(&o.body.collect().await?.into_bytes())?;
            Ok(Some((v, etag)))
        }
        Err(SdkError::ServiceError(e)) if e.err().is_no_such_key() => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl NodeLease {
    /// Acquire (or take over a stale) node lease.
    pub async fn acquire(c: &Client, bucket: &str, node: &str, addr: &str, ttl_ms: u64) -> anyhow::Result<NodeLease> {
        let key = format!("nodes/{node}.json");
        let rec = NodeRec { node: node.into(), expires_ms: now_ms() + ttl_ms, addr: addr.into() };
        let body = || ByteStream::from(serde_json::to_vec(&rec).unwrap());
        // create-if-absent, else overwrite our own (nodes are singletons by id)
        let etag = match read::<NodeRec>(c, bucket, &key).await? {
            None => c.put_object().bucket(bucket).key(&key).if_none_match("*").body(body()).send().await
                .map(|r| r.e_tag().unwrap_or_default().to_string())
                .or_else(|_| Err(anyhow::anyhow!("node lease create race")))?,
            Some((_, etag)) => c.put_object().bucket(bucket).key(&key).if_match(&etag).body(body()).send().await
                .map(|r| r.e_tag().unwrap_or_default().to_string())?,
        };
        Ok(NodeLease { c: c.clone(), bucket: bucket.into(), node: node.into(), addr: addr.into(),
                       ttl_ms, etag, last_ok: Instant::now() })
    }

    pub async fn renew(&mut self) -> anyhow::Result<bool> {
        let key = format!("nodes/{}.json", self.node);
        let rec = NodeRec { node: self.node.clone(), expires_ms: now_ms() + self.ttl_ms, addr: self.addr.clone() };
        match self.c.put_object().bucket(&self.bucket).key(&key).if_match(&self.etag)
            .body(ByteStream::from(serde_json::to_vec(&rec)?)).send().await
        {
            Ok(r) => { self.etag = r.e_tag().unwrap_or_default().into(); self.last_ok = Instant::now(); Ok(true) }
            Err(SdkError::ServiceError(e)) if e.raw().status().as_u16() == 412 => Ok(false), // someone else took our id
            Err(e) => Err(e.into()),
        }
    }

    /// Monotonic self-fence: too long since our own last successful renewal.
    pub fn should_fence(&self) -> bool {
        self.last_ok.elapsed().as_millis() as u64 > self.ttl_ms
    }
}

/// Acquire a cell for `node`. Writes `own.json` ONCE (no per-cell renewal).
/// Returns the epoch if acquired, None if a live node still owns it.
pub async fn acquire_cell(
    c: &Client, bucket: &str, cell: &str, node: &str,
) -> anyhow::Result<Option<u64>> {
    let key = format!("cells/{cell}/own.json");
    match read::<Own>(c, bucket, &key).await? {
        None => {
            let own = Own { node: node.into(), epoch: 1 };
            match c.put_object().bucket(bucket).key(&key).if_none_match("*")
                .body(ByteStream::from(serde_json::to_vec(&own)?)).send().await
            {
                Ok(_) => Ok(Some(1)),
                Err(_) => Ok(None), // lost create race
            }
        }
        Some((cur, etag)) => {
            if cur.node == node {
                return Ok(Some(cur.epoch)); // resume our own cell
            }
            // owned by another node — is that node still alive?
            let owner_live = match read::<NodeRec>(c, bucket, &format!("nodes/{}.json", cur.node)).await? {
                Some((rec, _)) => rec.expires_ms > now_ms(),
                None => false,
            };
            if owner_live {
                return Ok(None); // live owner; back off
            }
            // stale owner — take over, epoch++
            let next = Own { node: node.into(), epoch: cur.epoch + 1 };
            match c.put_object().bucket(bucket).key(&key).if_match(&etag)
                .body(ByteStream::from(serde_json::to_vec(&next)?)).send().await
            {
                Ok(_) => Ok(Some(next.epoch)),
                Err(_) => Ok(None), // fenced by concurrent takeover
            }
        }
    }
}

/// Advance our own cell to a fresh epoch (a new data-path prefix). Used on
/// local wake: litestream must see a brand-new db file at a never-used prefix,
/// or it resumes stale replica state at the old prefix and drops writes. CAS on
/// own.json keyed by our current etag; must still be ours.
pub async fn bump_epoch(
    c: &Client, bucket: &str, cell: &str, node: &str,
) -> anyhow::Result<u64> {
    let key = format!("cells/{cell}/own.json");
    let (cur, etag) = read::<Own>(c, bucket, &key).await?
        .ok_or_else(|| anyhow::anyhow!("bump_epoch: no own.json for {cell}"))?;
    if cur.node != node {
        anyhow::bail!("bump_epoch: {cell} now owned by {}", cur.node);
    }
    let next = Own { node: node.into(), epoch: cur.epoch + 1 };
    c.put_object().bucket(bucket).key(&key).if_match(&etag)
        .body(ByteStream::from(serde_json::to_vec(&next)?)).send().await?;
    Ok(next.epoch)
}

/// Resolve the reachable address of the node currently owning `cell` — the
/// cross-node routing lookup. `None` if unowned or the owner's lease is stale.
/// Two bucket GETs; the caller caches so the warm local path stays at zero ops.
pub async fn resolve_owner(c: &Client, bucket: &str, cell: &str) -> anyhow::Result<Option<String>> {
    let own = match read::<Own>(c, bucket, &format!("cells/{cell}/own.json")).await? {
        Some((o, _)) => o,
        None => return Ok(None),
    };
    match read::<NodeRec>(c, bucket, &format!("nodes/{}.json", own.node)).await? {
        Some((rec, _)) if rec.expires_ms > now_ms() && !rec.addr.is_empty() => Ok(Some(rec.addr)),
        _ => Ok(None),
    }
}
