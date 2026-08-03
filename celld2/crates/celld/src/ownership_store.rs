//! S3-compatible ownership effect adapter.
//!
//! This module deliberately contains serialization, wall-clock sampling, SDK
//! configuration and error classification only. Ownership decisions remain in
//! `celld-logic`.

use anyhow::Context;
use aws_sdk_s3::error::SdkError;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;
use celld_logic::{CasGuard, CasOutcome, LeaseCasOutcome, NodeLeaseRecord, OwnerRecord};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Serialize)]
struct OwnerWire<'a> {
    node: &'a str,
    epoch: u64,
}

#[derive(Deserialize)]
struct OwnerWireOwned {
    node: String,
    epoch: u64,
}

#[derive(Deserialize, Serialize)]
struct NodeLeaseWire {
    node: String,
    expires_ms: u64,
    #[serde(default)]
    addr: String,
    #[serde(default)]
    peer_protocol: u16,
    #[serde(default, rename = "ownership_index_generation")]
    generation: String,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// The production-compatible conditional object store used by ownership
/// effects. A failed write is always reported to the core as ambiguous unless
/// S3 definitively returned HTTP 412.
pub struct S3Ownership {
    client: Client,
    bucket: String,
    node: String,
}

impl S3Ownership {
    pub async fn from_environment(bucket: String, node: String) -> anyhow::Result<Self> {
        let endpoint = std::env::var("CELLD2_S3_ENDPOINT")
            .ok()
            .or_else(|| std::env::var("S3_ENDPOINT").ok());
        let region = std::env::var("AWS_REGION")
            .ok()
            .or_else(|| std::env::var("AWS_DEFAULT_REGION").ok())
            .unwrap_or_else(|| "us-east-1".into());

        // These bounds are a correctness condition for the node self-fence,
        // not merely tuning. Keep them aligned with celld while that lease
        // path is moved into the new core.
        let timeouts = aws_config::timeout::TimeoutConfig::builder()
            .connect_timeout(Duration::from_secs(3))
            .read_timeout(Duration::from_secs(10))
            .operation_attempt_timeout(Duration::from_secs(15))
            .operation_timeout(Duration::from_secs(30))
            .build();
        let mut loader = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .timeout_config(timeouts)
            .region(aws_config::Region::new(region));
        if let Some(endpoint) = endpoint.as_deref() {
            loader = loader.endpoint_url(endpoint);
        }
        let shared = loader.load().await;
        let config = aws_sdk_s3::config::Builder::from(&shared)
            .force_path_style(endpoint.is_some())
            .build();
        Ok(Self {
            client: Client::from_conf(config),
            bucket,
            node,
        })
    }

    pub async fn read_owner(&self, cell: &str) -> anyhow::Result<Option<OwnerRecord>> {
        let key = format!("cells/{cell}/own.json");
        let Some((owner, etag)) = self.read_json::<OwnerWireOwned>(&key).await? else {
            return Ok(None);
        };
        Ok(Some(OwnerRecord {
            node: (!owner.node.is_empty()).then_some(owner.node),
            epoch: owner.epoch,
            etag,
        }))
    }

    pub async fn read_node_lease(&self, owner: &str) -> anyhow::Result<Option<NodeLeaseRecord>> {
        let key = format!("nodes/{owner}.json");
        Ok(self
            .read_json::<NodeLeaseWire>(&key)
            .await?
            .map(|(lease, etag)| NodeLeaseRecord {
                node: lease.node,
                addr: lease.addr,
                expires_ms: lease.expires_ms,
                peer_protocol: lease.peer_protocol,
                generation: lease.generation,
                etag,
            }))
    }

    pub async fn cas_owner(
        &self,
        cell: &str,
        guard: CasGuard,
        epoch: u64,
    ) -> anyhow::Result<CasOutcome> {
        let key = format!("cells/{cell}/own.json");
        let body = ByteStream::from(serde_json::to_vec(&OwnerWire {
            node: &self.node,
            epoch,
        })?);
        let request = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(&key)
            .body(body);
        let request = match guard {
            CasGuard::Absent => request.if_none_match("*"),
            CasGuard::Match(etag) => request.if_match(etag),
        };
        match request.send().await {
            Ok(_) => Ok(CasOutcome::Applied),
            Err(SdkError::ServiceError(error)) if error.raw().status().as_u16() == 412 => {
                Ok(CasOutcome::Rejected)
            }
            Err(error) => Err(anyhow::anyhow!(error).context(format!(
                "conditional write s3://{}/{key} may have committed",
                self.bucket
            ))),
        }
    }

    pub async fn cas_node_lease(
        &self,
        guard: CasGuard,
        record: &NodeLeaseRecord,
    ) -> anyhow::Result<LeaseCasOutcome> {
        let key = format!("nodes/{}.json", self.node);
        let body = ByteStream::from(serde_json::to_vec(&NodeLeaseWire {
            node: record.node.clone(),
            expires_ms: record.expires_ms,
            addr: record.addr.clone(),
            peer_protocol: record.peer_protocol,
            generation: record.generation.clone(),
        })?);
        let request = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(&key)
            .body(body);
        let request = match guard {
            CasGuard::Absent => request.if_none_match("*"),
            CasGuard::Match(etag) => request.if_match(etag),
        };
        match request.send().await {
            Ok(output) => Ok(LeaseCasOutcome::Applied {
                etag: output.e_tag().unwrap_or_default().to_string(),
            }),
            Err(SdkError::ServiceError(error)) if error.raw().status().as_u16() == 412 => {
                Ok(LeaseCasOutcome::Rejected)
            }
            Err(error) => Err(anyhow::anyhow!(error).context(format!(
                "conditional write s3://{}/{key} may have committed",
                self.bucket
            ))),
        }
    }

    async fn read_json<T: for<'de> Deserialize<'de>>(
        &self,
        key: &str,
    ) -> anyhow::Result<Option<(T, String)>> {
        match self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
        {
            Ok(output) => {
                let etag = output.e_tag().unwrap_or_default().to_string();
                let bytes = output
                    .body
                    .collect()
                    .await
                    .with_context(|| format!("read body s3://{}/{key}", self.bucket))?
                    .into_bytes();
                let value = serde_json::from_slice(&bytes)
                    .with_context(|| format!("decode s3://{}/{key}", self.bucket))?;
                Ok(Some((value, etag)))
            }
            Err(SdkError::ServiceError(error)) if error.err().is_no_such_key() => Ok(None),
            Err(error) => {
                Err(anyhow::anyhow!(error).context(format!("read s3://{}/{key}", self.bucket)))
            }
        }
    }
}
