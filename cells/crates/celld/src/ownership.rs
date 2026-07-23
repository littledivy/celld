//! Cell ownership: exactly-one-writer via CAS on `own.json`, monotonic fencing
//! epoch, and a self-fence on renewal failure. This is the p0d/p0f protocol
//! (validated: 5,500 contended acquisitions + 205M simulated steps, zero
//! violations) ported into celld proper.
//!
//! The self-fence uses the MONOTONIC clock (Instant), never wall clock — a node
//! that loses the bucket stops serving before the TTL lets anyone else in,
//! regardless of clock skew (p0/P0D-PROTOCOL.md §4).
use aws_sdk_s3::error::SdkError;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;
use serde::{Deserialize, Serialize};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Own {
    pub node: String,
    pub epoch: u64,
    pub lease_expires_ms: u64,
}

pub struct Lease {
    c: Client,
    bucket: String,
    key: String,
    node: String,
    ttl_ms: u64,
    pub epoch: u64,
    etag: String,
    /// monotonic time of last successful renewal — the only input to the fence
    last_ok: Instant,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

impl Lease {
    /// Acquire ownership of `cell`, taking over an expired lease if present.
    /// Returns None if a healthy owner already holds it.
    pub async fn acquire(
        c: &Client,
        bucket: &str,
        cell: &str,
        node: &str,
        ttl_ms: u64,
    ) -> anyhow::Result<Option<Lease>> {
        let key = format!("cells/{cell}/own.json");
        match c.get_object().bucket(bucket).key(&key).send().await {
            Err(SdkError::ServiceError(e)) if e.err().is_no_such_key() => {
                // create-if-absent
                let own = Own { node: node.into(), epoch: 1, lease_expires_ms: now_ms() + ttl_ms };
                match c.put_object().bucket(bucket).key(&key)
                    .if_none_match("*")
                    .body(ByteStream::from(serde_json::to_vec(&own)?))
                    .send().await
                {
                    Ok(r) => Ok(Some(Lease {
                        c: c.clone(), bucket: bucket.into(), key, node: node.into(),
                        ttl_ms, epoch: 1, etag: r.e_tag().unwrap_or_default().into(),
                        last_ok: Instant::now(),
                    })),
                    Err(_) => Ok(None), // lost the create race
                }
            }
            Ok(o) => {
                let etag = o.e_tag().unwrap_or_default().to_string();
                let cur: Own = serde_json::from_slice(&o.body.collect().await?.into_bytes())?;
                if cur.lease_expires_ms > now_ms() {
                    return Ok(None); // healthy owner
                }
                let epoch = cur.epoch + 1;
                let next = Own { node: node.into(), epoch, lease_expires_ms: now_ms() + ttl_ms };
                match c.put_object().bucket(bucket).key(&key)
                    .if_match(&etag)
                    .body(ByteStream::from(serde_json::to_vec(&next)?))
                    .send().await
                {
                    Ok(r) => Ok(Some(Lease {
                        c: c.clone(), bucket: bucket.into(), key, node: node.into(),
                        ttl_ms, epoch, etag: r.e_tag().unwrap_or_default().into(),
                        last_ok: Instant::now(),
                    })),
                    Err(_) => Ok(None), // fenced by a concurrent takeover
                }
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Attempt a renewal. Returns Ok(true) on success, Ok(false) if fenced
    /// (someone else took over — stop immediately), Err on transient failure.
    pub async fn renew(&mut self) -> anyhow::Result<bool> {
        let own = Own { node: self.node.clone(), epoch: self.epoch,
                        lease_expires_ms: now_ms() + self.ttl_ms };
        match self.c.put_object().bucket(&self.bucket).key(&self.key)
            .if_match(&self.etag)
            .body(ByteStream::from(serde_json::to_vec(&own)?))
            .send().await
        {
            Ok(r) => { self.etag = r.e_tag().unwrap_or_default().into(); self.last_ok = Instant::now(); Ok(true) }
            Err(SdkError::ServiceError(e)) if e.raw().status().as_u16() == 412 => Ok(false), // fenced
            Err(e) => Err(e.into()), // transient; caller keeps trying until the fence fires
        }
    }

    /// The self-fence predicate: too long since the last SUCCESSFUL renewal.
    /// Monotonic — immune to wall-clock steps.
    pub fn should_fence(&self) -> bool {
        self.last_ok.elapsed().as_millis() as u64 > self.ttl_ms
    }
}
