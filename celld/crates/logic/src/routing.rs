//! Whether a failed peer dispatch may be re-sent.
//!
//! A cell runs on exactly one node, so every other node forwards to the
//! owner. When that forward fails, celld must decide between two bad
//! options: fail the caller, or re-send and risk running the request twice.
//! The deciding fact is how far the attempt got. A connection that was never
//! established carried no request bytes, so the owner's cell is untouched and
//! a fresh attempt cannot double-apply. Every other failure — a timeout after
//! the request was written, a truncated body, a decode error — leaves the
//! outcome ambiguous: the owner may have run it and lost the reply. Re-sending
//! those would break at-most-once execution.
//!
//! The lab found the case this exists for: under a burst of cold activations,
//! 57 forwards died with `connect=true timeout=true` — TCP handshakes stalling
//! past the client's 3s connect timeout. Those never reached the owner, and
//! surfacing them to the caller was a self-inflicted error.

/// How far a dispatch attempt got before it failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attempt {
    /// The peer answered that it no longer owns the cell. Nothing ran.
    NotOwner,
    /// The connection was never established. No bytes reached the owner.
    NeverConnected,
    /// The request was on the wire when the attempt failed. The owner may or
    /// may not have run it.
    Ambiguous,
}

/// Redispatches allowed per failure class, counted separately so a route that
/// is both stale and unreachable still terminates. The unreachable budget is
/// deliberately one: every attempt of that class costs a full connect timeout,
/// so each retry is also the latency a caller pays when the owner is genuinely
/// down, not just briefly congested.
pub const MAX_NOT_OWNER: u32 = 1;
pub const MAX_NEVER_CONNECTED: u32 = 1;

/// May a request that failed with `attempt` be dispatched again, given how
/// many redispatches of that class it has already spent?
pub fn may_redispatch(attempt: Attempt, spent: u32) -> bool {
    match attempt {
        Attempt::Ambiguous => false,
        Attempt::NotOwner => spent < MAX_NOT_OWNER,
        Attempt::NeverConnected => spent < MAX_NEVER_CONNECTED,
    }
}

/// What the router does after a failed attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Resolve the owner again and re-send. `forget_node` additionally drops
    /// the cached node record, whose address is otherwise trusted until the
    /// node's lease expires — re-resolving without it returns the identical
    /// failed route, so the redispatch is wasted.
    Redispatch { forget_node: bool },
    /// Give up and answer the caller.
    Fail,
}

/// Per-request redispatch state. Budgets are counted per failure class so a
/// route that is both stale and unreachable still terminates.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dispatcher {
    spent_not_owner: u32,
    spent_never_connected: u32,
}

impl Dispatcher {
    /// Record a failed attempt and decide what happens next.
    pub fn on_failure(&mut self, attempt: Attempt) -> Next {
        let spent = match attempt {
            Attempt::NotOwner => self.spent_not_owner,
            _ => self.spent_never_connected,
        };
        if !may_redispatch(attempt, spent) {
            return Next::Fail;
        }
        match attempt {
            Attempt::NotOwner => {
                self.spent_not_owner += 1;
                // Ownership moved; the address is still good.
                Next::Redispatch { forget_node: false }
            }
            _ => {
                self.spent_never_connected += 1;
                Next::Redispatch { forget_node: true }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Attempt;
    use super::MAX_NEVER_CONNECTED;
    use super::MAX_NOT_OWNER;
    use super::may_redispatch;

    const CLASSES: [Attempt; 3] =
        [Attempt::NotOwner, Attempt::NeverConnected, Attempt::Ambiguous];

    /// SAFETY. An attempt that reached the wire is never re-sent, no matter
    /// how few retries the request has spent. This is the whole point.
    #[test]
    fn ambiguous_is_never_redispatched() {
        for spent in 0..8 {
            assert!(!may_redispatch(Attempt::Ambiguous, spent));
        }
    }

    /// PROGRESS. Both recoverable classes buy at least one redispatch, so the
    /// decision is not vacuously "give up".
    #[test]
    fn recoverable_classes_get_a_retry() {
        assert!(may_redispatch(Attempt::NotOwner, 0));
        assert!(may_redispatch(Attempt::NeverConnected, 0));
    }

    /// BOUNDED. Every class refuses eventually, so a loop driven by this
    /// decision terminates even against a peer that fails forever.
    #[test]
    fn every_class_is_bounded() {
        let bound = MAX_NOT_OWNER.max(MAX_NEVER_CONNECTED);
        for attempt in CLASSES {
            assert!(!may_redispatch(attempt, bound));
        }
    }

    /// The outcome a modelled owner produces, and whether it ran the request.
    fn ran(attempt: Option<Attempt>) -> bool {
        // `None` is a clean success. Ambiguous is modelled at its worst case:
        // the owner ran it and the reply was lost.
        matches!(attempt, None | Some(Attempt::Ambiguous))
    }

    /// Drive the decision against every fault sequence up to length four and
    /// count how often a modelled owner ran the request. Exhaustive rather
    /// than seeded: the space is small enough to close completely.
    fn executions(faults: &[Option<Attempt>], optimistic: bool) -> u32 {
        let mut executed = 0;
        let mut spent_not_owner = 0;
        let mut spent_unreachable = 0;
        for &fault in faults {
            if ran(fault) {
                executed += 1;
            }
            let Some(attempt) = fault else { break };
            // The tooth mistakes an ambiguous failure for a clean miss.
            let attempt = match (optimistic, attempt) {
                (true, Attempt::Ambiguous) => Attempt::NeverConnected,
                _ => attempt,
            };
            let spent = match attempt {
                Attempt::NotOwner => &mut spent_not_owner,
                _ => &mut spent_unreachable,
            };
            if !may_redispatch(attempt, *spent) {
                break;
            }
            *spent += 1;
        }
        executed
    }

    fn sequences() -> Vec<Vec<Option<Attempt>>> {
        let alphabet =
            [None, Some(CLASSES[0]), Some(CLASSES[1]), Some(CLASSES[2])];
        let mut all = vec![vec![]];
        for _ in 0..4 {
            let mut next = vec![];
            for sequence in &all {
                for fault in alphabet {
                    let mut extended = sequence.clone();
                    extended.push(fault);
                    next.push(extended);
                }
            }
            all.extend(next);
        }
        all
    }

    /// AT-MOST-ONCE. Across every fault sequence, the request reaches a
    /// modelled owner at most once.
    #[test]
    fn dispatch_runs_at_most_once() {
        for sequence in sequences() {
            assert!(
                executions(&sequence, false) <= 1,
                "double execution on {sequence:?}",
            );
        }
    }

    /// TOOTH. Reclassifying an ambiguous failure as a clean miss — the
    /// tempting "just retry, it probably didn't land" shortcut — double-runs
    /// the request. Proves the safety test above has teeth.
    #[test]
    fn optimistic_retry_double_runs() {
        let double = sequences()
            .into_iter()
            .any(|sequence| executions(&sequence, true) > 1);
        assert!(double, "optimistic retry must break at-most-once");
    }

    /// A transient unreachable peer is survived, which is what the lab's
    /// connect-timeout burst needed: the request still reaches the owner once.
    #[test]
    fn transient_unreachability_is_survived() {
        let mut faults =
            vec![Some(Attempt::NeverConnected); MAX_NEVER_CONNECTED as usize];
        faults.push(None);
        assert_eq!(executions(&faults, false), 1);
    }
}
