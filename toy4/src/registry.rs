// The shell side of the pool: what the pure decisions in celld_logic::isolate
// act on. Counters live here; every choice is made there.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use celld_logic::isolate::{IsolateId, IsolateLoad, IsolateType, Placement, PoolLimits, PoolLoad};

pub struct Slot {
    pub gate: tokio::sync::Mutex<v8::SharedIsolate>,
    turns: AtomicUsize,
    requests: AtomicUsize,
    cells: AtomicUsize,
    retiring: AtomicBool,
}

impl Slot {
    /// A turn is now in flight on this isolate. Counted from *before* the
    /// gate is awaited, not from when JS starts: an isolate runs one turn at
    /// a time, so counting only the runner would cap this at one and the
    /// pool could never learn that another isolate would help.
    pub fn enter_turn(&self) {
        self.turns.fetch_add(1, Ordering::Relaxed);
    }

    pub fn leave_turn(&self) {
        self.turns.fetch_sub(1, Ordering::Relaxed);
    }

    /// A request has become affiliated: its promise now lives in this
    /// isolate's heap and every later turn must come back here.
    pub fn affiliate(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
    }

    pub fn release(&self) {
        self.requests.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Registry {
    slots: Mutex<Vec<Arc<Slot>>>,
    limits: PoolLimits,
}

impl Registry {
    pub fn new(limits: PoolLimits) -> Self {
        Registry {
            slots: Mutex::new(Vec::new()),
            limits,
        }
    }

    fn load(&self) -> PoolLoad {
        let slots = self.slots.lock().unwrap();
        PoolLoad {
            isolates: slots
                .iter()
                .map(|s| IsolateLoad {
                    kind: IsolateType::Stateless,
                    turns: s.turns.load(Ordering::Relaxed),
                    requests: s.requests.load(Ordering::Relaxed),
                    cells: s.cells.load(Ordering::Relaxed),
                    retiring: s.retiring.load(Ordering::Relaxed),
                })
                .collect(),
            limits: self.limits,
        }
    }

    fn grow(&self, build: impl FnOnce(IsolateId) -> v8::SharedIsolate) -> Arc<Slot> {
        let mut slots = self.slots.lock().unwrap();
        let id = slots.len();
        let slot = Arc::new(Slot {
            gate: tokio::sync::Mutex::new(build(id)),
            turns: AtomicUsize::new(0),
            requests: AtomicUsize::new(0),
            cells: AtomicUsize::new(0),
            retiring: AtomicBool::new(false),
        });
        slots.push(slot.clone());
        println!("grew: isolate {id} ({} total)", id + 1);
        slot
    }

    /// Choose the isolate for a request's first turn, growing if the decision
    /// says so. The caller affiliates and, when the request completes,
    /// releases. Later turns of that request must reuse the same slot rather
    /// than calling this again.
    pub fn place(&self, build: impl FnOnce(IsolateId) -> v8::SharedIsolate) -> Arc<Slot> {
        match celld_logic::isolate::place(&self.load()) {
            Placement::Grow(_) => self.grow(build),
            Placement::Existing(id) => self.slots.lock().unwrap()[id].clone(),
        }
    }
}
