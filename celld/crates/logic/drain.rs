// Copyright 2026 Deno Land Inc. Apache-2.0 license.

//! Sans-I/O policy for the fleet drain token.
//!
//! One well-known bucket object serializes concurrent donors: a draining
//! node claims the token before it releases cells, so simultaneous stop
//! signals (a node drain, a cluster upgrade, a spot reclaim) hand off one
//! node at a time instead of flooding the survivors. The same object is the
//! fleet-settled signal for a fresh node's first readiness: a live token
//! means a donor is mid-handoff, so the fleet cannot yet afford to lose
//! another node.
//!
//! The token is advisory. Correctness never depends on it: a donor that
//! cannot claim it within a bounded wait proceeds unserialized, a fresh
//! node's gate falls open after a bounded wait, and a dead holder's claim
//! lapses by TTL. Every failure path degrades to the unserialized behavior
//! that existed before the token, never to something worse.

/// The fleet drain token as stored at its well-known bucket key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrainToken {
    pub node: String,
    pub expires_ms: u64,
}

/// Whether another node holds a live claim. A claim is live while
/// `expires_ms > now_ms`, matching the node-lease liveness rule.
pub fn held_by_another(existing: Option<&DrainToken>, node: &str, now_ms: u64) -> bool {
    existing.is_some_and(|token| token.node != node && token.expires_ms > now_ms)
}

/// Whether a draining node may claim the token: it is absent, expired, or
/// already its own, so a restarted logical node resumes its earlier claim.
pub fn may_claim(existing: Option<&DrainToken>, node: &str, now_ms: u64) -> bool {
    !held_by_another(existing, node, now_ms)
}

/// Whether the fleet is settled from a fresh node's point of view: no other
/// donor is mid-handoff. A token this node itself left behind (a crash
/// during an earlier drain of the same logical node) does not hold its own
/// replacement's readiness.
pub fn fleet_settled(existing: Option<&DrainToken>, node: &str, now_ms: u64) -> bool {
    !held_by_another(existing, node, now_ms)
}
