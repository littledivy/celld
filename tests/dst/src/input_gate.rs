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
//! These tests are written against the failure modes gates actually have:
//! a lost wakeup, a starved waiter, a gate held forever by an event that
//! died.

#[cfg(test)]
mod tests {
    use celld_logic::gate::*;

    /// The overlap the whole design is for. A handler awaiting a timer or a
    /// fetch holds nothing, so another request to the same cell runs.
    #[test]
    fn an_ordinary_await_does_not_gate() {
        let gate = InputGate::new();
        assert_eq!(gate.may_deliver(1), Admission::Deliver);
        assert_eq!(gate.may_deliver(2), Admission::Deliver);
        assert!(!gate.is_held());
    }

    #[test]
    fn a_hold_shuts_the_gate_against_everyone_else() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        assert_eq!(gate.may_deliver(2), Admission::Wait);
        assert_eq!(gate.may_deliver(3), Admission::Wait);
    }

    /// The holder must keep running: it is the event doing the storage, and
    /// gating it would deadlock the gate it holds itself.
    #[test]
    fn the_holder_is_never_blocked_by_its_own_gate() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        assert_eq!(gate.may_deliver(1), Admission::Deliver);
    }

    #[test]
    fn releasing_wakes_the_parked_events() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        gate.park(2);
        gate.park(3);
        assert_eq!(gate.release(1), vec![2, 3]);
        assert!(!gate.is_held());
        assert_eq!(gate.may_deliver(2), Admission::Deliver);
    }

    /// Nested `blockConcurrencyWhile`: several holds for one event. The gate
    /// must stay shut until the last ends — a boolean would open on the first
    /// and admit another event while the rest were still outstanding.
    #[test]
    fn the_gate_stays_shut_until_the_last_hold_ends() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        gate.acquire(1);
        gate.acquire(1);
        gate.park(2);

        assert_eq!(gate.release(1), Vec::<EventId>::new());
        assert_eq!(gate.may_deliver(2), Admission::Wait);
        assert_eq!(gate.release(1), Vec::<EventId>::new());
        assert_eq!(gate.may_deliver(2), Admission::Wait);
        assert_eq!(gate.release(1), vec![2]);
        assert_eq!(gate.may_deliver(2), Admission::Deliver);
    }

    /// Waiters keep arrival order. A cell whose requests each take a hold
    /// would otherwise let a newcomer overtake an event that has been parked
    /// since before any of them started.
    #[test]
    fn waiters_are_woken_in_arrival_order() {
        let mut gate = InputGate::new();
        gate.acquire(9);
        for event in [4, 5, 6] {
            gate.park(event);
        }
        assert_eq!(gate.release(9), vec![4, 5, 6]);
    }

    /// A shell may consult the gate more than once for the same event
    /// without having been told to run it; that must not queue it twice and
    /// wake it twice.
    #[test]
    fn parking_the_same_event_twice_queues_it_once() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        gate.park(2);
        gate.park(2);
        assert_eq!(gate.waiting(), 1);
        assert_eq!(gate.release(1), vec![2]);
    }

    /// The failure that would wedge a cell permanently: a request cancelled
    /// or failed inside `blockConcurrencyWhile`. Nothing will ever release it, so the
    /// shell must be able to say the event is gone.
    #[test]
    fn an_event_that_dies_holding_the_gate_does_not_wedge_the_cell() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        gate.acquire(1);
        gate.park(2);
        gate.park(3);

        assert_eq!(gate.forget(1), vec![2, 3]);
        assert!(!gate.is_held());
        assert_eq!(gate.may_deliver(2), Admission::Deliver);
    }

    /// A parked event can also die, and must not be woken afterwards — the
    /// shell would have nothing to deliver it to.
    #[test]
    fn a_parked_event_that_dies_is_not_woken() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        gate.park(2);
        gate.park(3);

        assert_eq!(gate.forget(2), Vec::<EventId>::new());
        assert_eq!(gate.release(1), vec![3]);
    }

    /// Forgetting an event with no involvement changes nothing, so the shell
    /// can call it unconditionally when a request ends.
    #[test]
    fn forgetting_an_unrelated_event_is_harmless() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        gate.park(2);
        assert_eq!(gate.forget(77), Vec::<EventId>::new());
        assert_eq!(gate.release(1), vec![2]);
    }

    #[test]
    #[should_panic(expected = "input gate held by event 1")]
    fn acquiring_a_gate_another_event_holds_is_a_shell_bug() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        gate.acquire(2);
    }

    #[test]
    #[should_panic(expected = "input gate held by event 1")]
    fn releasing_a_gate_another_event_holds_is_a_shell_bug() {
        let mut gate = InputGate::new();
        gate.acquire(1);
        let _ = gate.release(2);
    }

    #[test]
    #[should_panic(expected = "while open")]
    fn releasing_an_open_gate_is_a_shell_bug() {
        let mut gate = InputGate::new();
        let _ = gate.release(1);
    }

    /// The sequence a cell actually runs: two overlapping requests, one of
    /// which enters `blockConcurrencyWhile`. The second runs while the first
    /// merely awaits a fetch, and waits once the first takes a hold.
    #[test]
    fn two_requests_overlap_except_across_a_hold() {
        let mut gate = InputGate::new();

        // Request 1 starts and awaits a fetch. Nothing is held.
        assert_eq!(gate.may_deliver(1), Admission::Deliver);
        // Request 2 arrives and runs alongside it.
        assert_eq!(gate.may_deliver(2), Admission::Deliver);

        // Request 1 enters blockConcurrencyWhile. Now the gate shuts.
        gate.acquire(1);
        assert_eq!(gate.may_deliver(2), Admission::Wait);
        gate.park(2);

        // The block ends; request 2 resumes and the cell is consistent.
        assert_eq!(gate.release(1), vec![2]);
        assert_eq!(gate.may_deliver(2), Admission::Deliver);
    }
}
