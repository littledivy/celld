//! Unit tests for celld_logic::routing, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::routing::may_redispatch;
    use celld_logic::routing::Attempt;
    use celld_logic::routing::MAX_NEVER_CONNECTED;
    use celld_logic::routing::MAX_NOT_OWNER;

    const CLASSES: [Attempt; 3] = [
        Attempt::NotOwner,
        Attempt::NeverConnected,
        Attempt::Ambiguous,
    ];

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
        let alphabet = [None, Some(CLASSES[0]), Some(CLASSES[1]), Some(CLASSES[2])];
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
        let mut faults = vec![Some(Attempt::NeverConnected); MAX_NEVER_CONNECTED as usize];
        faults.push(None);
        assert_eq!(executions(&faults, false), 1);
    }
}
