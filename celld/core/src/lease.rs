//! The node-lease lifecycle decision, reified sans-IO.
//!
//! `ownership.rs`'s `renewal_loop` is a tokio task that reads the monotonic
//! clock, CAS-renews an S3 object, and calls `std::process::exit(3)` inline
//! when the lease lapses. The DECISION buried in it — hold / renew / fence /
//! release — is a pure function of a few scalars; only the clock read and the
//! effects are I/O. Here that decision is extracted so it runs identically in
//! production (executor: tokio renew, real `process::exit`) and in the
//! simulator (executor: a state transition, no process dies).
//!
//! Authority is modeled at the NODE level, as production ships it: one lease
//! per node, and a lapse fences every cell the node owns at once. This is the
//! topology a per-cell CAS model idealizes away (wiki/designs/true-dst.md).

/// The monotonic, already-sampled inputs to one renewal tick. The clock reads
/// (`Instant::elapsed`) happen at the edge; the core sees only deltas, so it is
/// pure and replayable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeaseTick {
    /// Is a lease currently held? (`lease.as_ref().is_some()`)
    pub lease_held: bool,
    /// Cells this node is actively serving — the fence blast radius.
    pub active_cells: usize,
    /// `active_cells == 0 && idle >= linger`: a lazy node may shed here.
    pub idle_long_enough: bool,
    /// Monotonic ms since the last SUCCESSFUL renewal — the fence is measured
    /// on this, never the wall clock (a backward wall step must not suppress it).
    pub elapsed_since_ok_ms: u64,
    /// Monotonic ms since the last renewal ATTEMPT (renewal cadence is ttl/3).
    pub elapsed_since_renew_ms: u64,
    pub ttl_ms: u64,
    /// Lazy mode releases an idle lease instead of holding it; Continuous and
    /// Shadow both fence on lapse and never lazily release.
    pub lazy: bool,
}

/// What the executor must perform this tick. `Fence` is the effect that was
/// `std::process::exit(3)` inline; the core names it instead of causing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseAction {
    /// No lease held — nothing to do.
    NoLease,
    /// Nothing this tick: lease is live and not yet due for renewal.
    Hold,
    /// CAS-renew the lease now.
    Renew,
    /// Drop the lease gracefully (idle lazy node, or a lapsed lease on a lazy
    /// node with nothing to protect). No halt.
    Release,
    /// Halt: authority was lost while cells still depend on it. In production
    /// the executor turns this into `process::exit(3)`.
    Fence,
}

/// The pre-renewal decision — a total function of one tick.
pub fn decide(t: &LeaseTick) -> LeaseAction {
    if !t.lease_held {
        return LeaseAction::NoLease;
    }
    // A lazy node with no active cells past its linger sheds proactively.
    if t.lazy && t.idle_long_enough {
        return LeaseAction::Release;
    }
    // Monotonic self-fence: too long since our own last successful renewal.
    if t.elapsed_since_ok_ms > t.ttl_ms {
        return fence_or_release(t.active_cells, t.lazy);
    }
    if t.elapsed_since_renew_ms >= t.ttl_ms / 3 {
        return LeaseAction::Renew;
    }
    LeaseAction::Hold
}

/// A renewal CAS returned 412 — another process holds our node id. Same choice
/// as a fence: halt if anything depends on us, else release quietly. Called by
/// the executor after it performs a `Renew` and sees the rejection.
pub fn on_renew_rejected(active_cells: usize, lazy: bool) -> LeaseAction {
    fence_or_release(active_cells, lazy)
}

/// Lost authority: fence when cells depend on it (any active cell, or a
/// non-lazy node that must stay authoritative), otherwise release.
fn fence_or_release(active_cells: usize, lazy: bool) -> LeaseAction {
    if active_cells > 0 || !lazy {
        LeaseAction::Fence
    } else {
        LeaseAction::Release
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick() -> LeaseTick {
        LeaseTick {
            lease_held: true,
            active_cells: 1,
            idle_long_enough: false,
            elapsed_since_ok_ms: 0,
            elapsed_since_renew_ms: 0,
            ttl_ms: 3_000,
            lazy: false,
        }
    }

    #[test]
    fn no_lease_is_inert() {
        let t = LeaseTick { lease_held: false, ..tick() };
        assert_eq!(decide(&t), LeaseAction::NoLease);
    }

    #[test]
    fn holds_until_a_third_of_ttl_then_renews() {
        let mut t = tick();
        t.elapsed_since_renew_ms = 999; // < ttl/3 = 1000
        assert_eq!(decide(&t), LeaseAction::Hold);
        t.elapsed_since_renew_ms = 1_000;
        assert_eq!(decide(&t), LeaseAction::Renew);
    }

    #[test]
    fn fences_past_ttl_when_cells_depend_on_it() {
        let mut t = tick();
        t.elapsed_since_ok_ms = 3_001;
        assert_eq!(decide(&t), LeaseAction::Fence); // active_cells > 0
        t.active_cells = 0;
        assert_eq!(decide(&t), LeaseAction::Fence); // still non-lazy
        t.lazy = true;
        assert_eq!(decide(&t), LeaseAction::Release); // lazy + nothing to protect
    }

    #[test]
    fn lazy_idle_node_releases_before_any_renew() {
        let t = LeaseTick {
            lazy: true,
            active_cells: 0,
            idle_long_enough: true,
            elapsed_since_renew_ms: 10_000, // would renew, but release wins
            ..tick()
        };
        assert_eq!(decide(&t), LeaseAction::Release);
    }

    // The fence is monotonic by construction: it reads only elapsed_since_ok_ms,
    // so no wall-clock value can appear here to suppress it.
    #[test]
    fn renew_rejection_mirrors_the_fence_choice() {
        assert_eq!(on_renew_rejected(1, true), LeaseAction::Fence);
        assert_eq!(on_renew_rejected(0, false), LeaseAction::Fence);
        assert_eq!(on_renew_rejected(0, true), LeaseAction::Release);
    }
}
