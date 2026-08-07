//! Unit tests for celld_logic::gate — the input gate that makes concurrent
//! requests to one cell safe.
//!
//! The contract being pinned (workerd `io-gate.h`): while one event holds
//! the gate, no other event of any kind is delivered to that cell. Not just
//! new requests — a subrequest's response, a timer, a stream wakeup. And,
//! just as important, an event that holds nothing leaves the gate open, so
//! two requests to one cell overlap.
//!
//! In celld the holder is `blockConcurrencyWhile`, not storage: every
//! storage path is local SQLite and completes inside its own turn, so it
//! never yields to another event and has no window to close.
//!
//! The gate has no waiting list. An event it refuses stays on the cell's job
//! channel, which is a queue the shell already owns; the earlier version
//! mirrored that queue here and the two could disagree. So the tests below
//! are about one thing — who holds, and when it opens.

#[cfg(test)]
mod tests {
    use celld_logic::gate::*;

    /// The overlap the whole design is for. A handler awaiting a timer or a
    /// fetch holds nothing, so another request to the same cell runs.
    #[test]
    fn an_ordinary_await_does_not_gate() {
        assert!(InputGate::new().is_open());
    }

    #[test]
    fn a_hold_shuts_the_gate_against_everyone_else() {
        let mut gate = InputGate::new();
        assert!(gate.acquire(1));
        assert!(!gate.is_open());
    }

    #[test]
    fn releasing_opens_the_gate() {
        let mut gate = InputGate::new();
        assert!(gate.acquire(1));
        gate.release(1);
        assert!(gate.is_open());
    }

    /// The gate is reusable: whoever runs next may hold it in turn. A gate
    /// that opened once and stayed open would be worse than none at all.
    #[test]
    fn a_later_event_may_hold_the_gate_in_turn() {
        let mut gate = InputGate::new();
        assert!(gate.acquire(1));
        gate.release(1);
        assert!(gate.acquire(2));
        assert!(!gate.is_open());
        gate.release(2);
        assert!(gate.is_open());
    }

    /// Nested `blockConcurrencyWhile`: several holds for one event. The gate
    /// must stay shut until the last ends — a boolean would open on the first
    /// and admit another event while the rest were still outstanding.
    #[test]
    fn the_gate_stays_shut_until_the_last_hold_ends() {
        let mut gate = InputGate::new();
        assert!(gate.acquire(1));
        assert!(gate.acquire(1));
        assert!(gate.acquire(1));

        gate.release(1);
        assert!(!gate.is_open());
        gate.release(1);
        assert!(!gate.is_open());
        gate.release(1);
        assert!(gate.is_open());
    }

    /// The failure that would wedge a cell permanently: a request killed
    /// inside `blockConcurrencyWhile` by a timeout or a cancellation. Its
    /// JS `finally` never runs, so nothing will ever release the gate and
    /// the shell must be able to say the holder is gone.
    #[test]
    fn an_event_that_dies_holding_the_gate_does_not_wedge_the_cell() {
        let mut gate = InputGate::new();
        assert!(gate.acquire(1));
        assert!(gate.acquire(1));

        gate.abandon();
        assert!(gate.is_open());
        assert!(gate.acquire(2));
        gate.release(2);
        assert!(gate.is_open());
    }

    /// Abandoning drops every outstanding hold at once, not one. A count
    /// left behind would shut the gate against the next event to acquire.
    #[test]
    fn abandoning_an_open_gate_is_harmless() {
        let mut gate = InputGate::new();
        gate.abandon();
        assert!(gate.is_open());
        assert!(gate.acquire(1));
        gate.release(1);
        assert!(gate.is_open());
    }

    /// A second event asking for a gate another one holds is refused, not
    /// refused loudly.
    ///
    /// This used to panic, and that was right while a cell's events came off
    /// one channel: only one ran at a time, and a delivery point had already
    /// found the gate open, so a second acquire meant the shell had stopped
    /// asking. Events are independent tasks now and several are in flight by
    /// design, so two can reach a `blockConcurrencyWhile` together. The
    /// second waits — which is a state to represent, not a bug to report.
    #[test]
    fn a_gate_another_event_holds_refuses_the_second_acquirer() {
        let mut gate = InputGate::new();
        assert!(gate.acquire(1), "an open gate is taken by the first asker");
        assert!(!gate.acquire(2), "a held gate refuses the second");
        assert!(!gate.is_open(), "and stays shut while the first holds it");
        gate.release(1);
        assert!(gate.is_open(), "releasing reopens it for the waiter");
        assert!(gate.acquire(2), "which can then take it");
    }

    #[test]
    #[should_panic(expected = "input gate held by event 1")]
    fn releasing_a_gate_another_event_holds_is_a_shell_bug() {
        let mut gate = InputGate::new();
        assert!(gate.acquire(1));
        gate.release(2);
    }

    #[test]
    #[should_panic(expected = "while open")]
    fn releasing_an_open_gate_is_a_shell_bug() {
        let mut gate = InputGate::new();
        gate.release(1);
    }

    /// The sequence a cell actually runs: two overlapping requests, one of
    /// which enters `blockConcurrencyWhile`. The second runs while the first
    /// merely awaits a fetch, and is held off once the first takes a hold.
    #[test]
    fn two_requests_overlap_except_across_a_hold() {
        let mut gate = InputGate::new();

        // Request 1 starts and awaits a fetch. Nothing is held, so request
        // 2 arrives and runs alongside it.
        assert!(gate.is_open());

        // Request 1 enters blockConcurrencyWhile. The cell now delivers
        // nothing, and request 2 stays on the job channel.
        assert!(gate.acquire(1));
        assert!(!gate.is_open());

        // The block ends; request 2 is delivered and the cell is consistent.
        gate.release(1);
        assert!(gate.is_open());
    }
}
