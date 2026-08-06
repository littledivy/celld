// Copyright 2026 Deno Land Inc. Apache-2.0 license.

//! The input gate, reified sans-IO.
//!
//! A cell serves several requests at once — that is the Durable Object
//! contract, and D1 restores it by deleting the per-cell thread that
//! accidentally forbade it. Concurrency is only safe if a handler that
//! awaits *storage* cannot be interrupted, or it would resume to find its
//! own state changed underneath it by whatever ran while it waited.
//!
//! workerd's rule (`io-gate.h`): while the gate is held, **no incoming
//! event of any kind is delivered** to that cell except the event holding
//! it. Not just new requests — a subrequest's response, a timer, a stream
//! read. Anything that would run JS and observe state.
//!
//! **What holds it here is not storage.** In workerd the async KV API
//! (`actor-state.h:49`, `jsg::Promise<...> get`) can genuinely suspend on an
//! `ActorCache` miss, so storage is what gates; the SQL API (`sql.h:41`,
//! `exec` returning a `Cursor`) is synchronous and does not. In celld every
//! storage path is local SQLite underneath, including the async-shaped one,
//! whose `await Promise.resolve()` drains in the same microtask checkpoint.
//! A read or a write therefore completes inside the turn that started it and
//! never yields to another event, so there is no window for the gate to
//! close.
//!
//! Its user is **`blockConcurrencyWhile`** (`harness.js:1001`), which holds
//! across arbitrary user code — including real awaits like `fetch` — and
//! whose entire purpose is that nothing else runs meanwhile. Today it is a
//! JS promise chain that serialises blocks against each other while the
//! per-cell thread supplies the actual exclusion; D1 deletes that thread, so
//! this is what must replace it. Alarms and other delivered events gate the
//! same way.
//!
//! The naming stays workerd's because the mechanism is identical. celld is
//! not expected to grow a suspending storage operation — the synchronous
//! SQLite model is deliberate (ry) — so `blockConcurrencyWhile` is the
//! holder in practice, and anything else that must not be interrupted
//! acquires here without the gate needing to change.
//!
//! This is the decision half. The shell owns the queue's wakeups and calls
//! [`InputGate::release`] to learn who to wake; it never decides who runs.

use std::collections::VecDeque;

/// An event awaiting delivery to a cell: a request turn, an alarm, a
/// subrequest response, a stream wakeup. The shell assigns the ids and only
/// needs them to be unique among a cell's live events.
pub type EventId = u64;

/// Whether an event may run now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// Nothing holds the gate, or this event holds it. Run.
    Deliver,
    /// Storage is in flight for another event. The shell parks this one and
    /// runs it when [`InputGate::release`] names it.
    Wait,
}

/// One cell's input gate.
///
/// Default is open, which is the common case: a cell with no storage in
/// flight delivers everything immediately and this costs a branch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputGate {
    /// The event holding the gate, if any.
    holder: Option<EventId>,
    /// How many holds the holder has taken at once.
    ///
    /// Not a nesting depth in the call-stack sense: `blockConcurrencyWhile`
    /// nests, and a future suspending storage operation could put several in
    /// flight for one event. Opening the gate when the first ends would admit
    /// another event while the rest are still outstanding, which a boolean
    /// would do.
    outstanding: u32,
    /// Events parked while the gate is shut, oldest first.
    ///
    /// FIFO because a cell's events must not starve: a stream of storage
    /// operations from one request would otherwise keep re-shutting the gate
    /// ahead of a request that has been waiting since before any of them.
    waiting: VecDeque<EventId>,
}

impl InputGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Is the gate shut against everyone?
    pub fn is_held(&self) -> bool {
        self.holder.is_some()
    }

    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// May this event run now?
    ///
    /// The holder always may: it is the event that is doing the storage, and
    /// blocking it would deadlock the gate it is itself holding.
    pub fn may_deliver(&self, event: EventId) -> Admission {
        match self.holder {
            None => Admission::Deliver,
            Some(holder) if holder == event => Admission::Deliver,
            Some(_) => Admission::Wait,
        }
    }

    /// Park an event the gate refused. Idempotent, because a shell may ask
    /// twice for the same event without having been told to run it.
    pub fn park(&mut self, event: EventId) {
        if !self.waiting.contains(&event) {
            self.waiting.push_back(event);
        }
    }

    /// `event` took a hold — entering `blockConcurrencyWhile`, or any
    /// operation that must not be interrupted. Shuts the gate.
    ///
    /// Called only for an event that may run, so the caller has already
    /// consulted [`may_deliver`](Self::may_deliver). Acquiring on behalf of a
    /// second event while another holds the gate is a bug in the shell, not a
    /// condition to recover from, so it panics rather than corrupting the
    /// count.
    pub fn acquire(&mut self, event: EventId) {
        match self.holder {
            None => {
                self.holder = Some(event);
                self.outstanding = 1;
            }
            Some(holder) if holder == event => self.outstanding += 1,
            Some(holder) => {
                panic!("input gate held by event {holder}, acquired by {event}")
            }
        }
    }

    /// One of `event`'s holds ended.
    ///
    /// Returns the events to wake, which is empty until the last hold ends. Every parked event is woken at once rather than one
    /// at a time: the gate is open at that moment and whichever of them runs
    /// first will shut it again if it touches storage, re-parking the rest in
    /// their original order. Waking one and holding the rest would need this
    /// to know which of them intends to write, which it cannot.
    pub fn release(&mut self, event: EventId) -> Vec<EventId> {
        match self.holder {
            Some(holder) if holder == event => {}
            // Releasing something not held is a shell bug. Say so rather than
            // silently opening a gate somebody else is depending on.
            Some(holder) => panic!("input gate held by event {holder}, released by {event}"),
            None => panic!("input gate released by {event} while open"),
        }
        self.outstanding -= 1;
        if self.outstanding > 0 {
            return Vec::new();
        }
        self.holder = None;
        self.waiting.drain(..).collect()
    }

    /// An event ended — answered, cancelled, or failed — and will never
    /// release what it holds.
    ///
    /// Without this a request cancelled mid-hold would shut its cell's
    /// gate forever, and every later event would park behind an event that is
    /// gone. Returns the events to wake, exactly as [`release`](Self::release)
    /// does.
    pub fn forget(&mut self, event: EventId) -> Vec<EventId> {
        self.waiting.retain(|waiter| *waiter != event);
        match self.holder {
            Some(holder) if holder == event => {
                self.holder = None;
                self.outstanding = 0;
                self.waiting.drain(..).collect()
            }
            _ => Vec::new(),
        }
    }
}
