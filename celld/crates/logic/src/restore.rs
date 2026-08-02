//! Restore-source durability predicates, reified sans-IO. Activation restores a
//! cell's SQLite from the newest SAFE source — a local hibernation snapshot, a
//! local crash epoch, or the replicated bucket. Which source is a durability
//! decision: pick a stale one over a newer replica and the cell serves lost
//! writes; pick a needlessly-remote one and pay dozens of sequential round trips
//! (measured: 46, 0 local reuses in 910 activations, before the previous-epoch
//! lookup). The AVAILABILITY of each source is I/O (file checks, S3 LIST); these
//! predicates are the pure choices among them, and the safety fences within.

pub type Epoch = u64;

/// May a hibernation snapshot from the PREVIOUS epoch be reused? Ordinary idle
/// hibernation is followed by an epoch advance, so its cache sits under
/// `epoch - 1` — safe to reuse only when we did NOT take the cell over from
/// another node. A takeover means someone else may have written the cell while
/// we slept, so their newer durable state, not our stale snapshot, is
/// authoritative. Epoch 1 has no previous epoch.
pub fn previous_epoch_reusable(epoch: Epoch, took_over: bool) -> bool {
    epoch > 1 && !took_over
}

/// Restore the LOCAL crash epoch instead of the replicated bucket? Yes when
/// there is no replica, or the local epoch is at least as new as the newest
/// replicated one — a local restore is cheap, and a same-or-newer local epoch
/// carries every durable write the replica holds. A replica STRICTLY newer than
/// the local epoch wins: it may hold writes this node never saw.
pub fn local_epoch_wins(local_epoch: Epoch, remote_epoch: Option<Epoch>) -> bool {
    remote_epoch.is_none_or(|remote| local_epoch >= remote)
}

/// May a discovered local epoch be recovered during activation of `activating`?
/// Only when STRICTLY before it. Recovering an epoch `>= activating` would
/// reopen the ownership the activation just advanced past, letting two processes
/// open the same db — the strict `<` is the fence, not an optimization.
pub fn recoverable(candidate: Epoch, activating: Epoch) -> bool {
    candidate < activating
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_epoch_reuse_needs_an_advance_and_no_takeover() {
        assert!(previous_epoch_reusable(2, false));
        assert!(!previous_epoch_reusable(1, false), "epoch 1 has no previous");
        assert!(
            !previous_epoch_reusable(5, true),
            "a takeover invalidates our stale snapshot"
        );
    }

    #[test]
    fn a_strictly_newer_replica_beats_the_local_epoch() {
        assert!(local_epoch_wins(5, None), "no replica: local wins");
        assert!(local_epoch_wins(5, Some(5)), "equal: local carries the same writes, and is cheaper");
        assert!(local_epoch_wins(6, Some(5)), "local newer: wins");
        assert!(
            !local_epoch_wins(4, Some(5)),
            "replica strictly newer: it may hold writes we never saw"
        );
    }

    #[test]
    fn recovery_is_fenced_strictly_below_the_activation_epoch() {
        assert!(recoverable(4, 5), "strictly before: recoverable");
        assert!(!recoverable(5, 5), "the activation epoch itself is fenced off");
        assert!(!recoverable(6, 5), "a later epoch must never be recovered");
    }

    // The two boundary strictnesses are load-bearing, not cosmetic. A `>=`→`>`
    // at the replica boundary needlessly pays a remote restore on an equal
    // epoch; a `<`→`<=` at the fence recovers the very epoch ownership advanced
    // past (two processes, one db). Each buggy variant disagrees at the boundary.
    #[test]
    fn the_equality_boundaries_are_observable() {
        assert_ne!(local_epoch_wins(5, Some(5)), 5 > 5, "equal-epoch reuse must hold");
        assert_ne!(recoverable(5, 5), 5 <= 5, "the fence must exclude the activation epoch");
    }
}
