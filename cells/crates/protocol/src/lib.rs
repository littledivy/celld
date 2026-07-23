//! Shared types on the bucket contract between the control plane and celld.
//! These objects ARE the interface — nothing else is exchanged.
use serde::{Deserialize, Serialize};

/// `deploy/<script>/<version>/manifest.json` — the normalised thing celld reads
/// to know what to run. Derived from wrangler's upload metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub script_name: String,
    pub main_module: String,
    /// Durable Object classes exported by the worker.
    pub do_classes: Vec<String>,
    /// Subset of `do_classes` that are SQLite-backed (from migrations).
    pub sqlite_classes: Vec<String>,
    pub modules: Vec<ModuleRef>,
    /// wrangler's raw metadata, retained verbatim for anything we don't yet model.
    pub raw_metadata: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleRef {
    pub name: String,
    pub bytes: usize,
    /// content hash of this module's bytes (hex, truncated)
    pub sha256: String,
}

/// `deploy/<script>/current.json` — the CAS'd pointer a node reads on
/// activation. Changing this is a deploy; nodes converge to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeployPointer {
    pub version: String,
    pub prefix: String,
    pub rollout: Rollout,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rollout {
    pub percent: u8,
}
