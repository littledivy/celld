// Copyright 2026 Deno Land Inc. Apache-2.0 license.

//! The isolate pool: the shell around `celld_logic::isolate`.
//!
//! One multi-threaded tokio runtime owns every socket and timer. Isolates
//! belong to no thread — `v8::Locker` installs the entering thread's
//! per-isolate state, so any worker can take an isolate and run a turn in it.
//! This module owns the isolates and the counters; every choice about which
//! isolate, when to grow, what to shed and what to retire is made by
//! `celld_logic::isolate` and merely performed here.
//!
//! See `wiki/designs/isolate-threading.md`.
//!
//! **The gate exists so nothing blocks.** `SharedIsolate::lock()` blocks
//! until its holder releases. Every path here takes the slot's async permit
//! first, so that blocking lock is uncontended by construction. A `lock()`
//! reached without the permit would park a tokio worker on V8, which is the
//! one thing this runtime refuses to do.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::sync::RwLock;

use anyhow::Result;
use celld_logic::isolate::IsolateId;
use celld_logic::isolate::IsolateLoad;
use celld_logic::isolate::IsolateType;
use celld_logic::isolate::Placement;
use celld_logic::isolate::PoolLimits;
use celld_logic::isolate::PoolLoad;
use celld_logic::isolate::Refusal;

use crate::js;

/// One isolate, and everything the decision core needs to know about it.
pub struct Slot {
    pub id: IsolateId,
    pub kind: IsolateType,
    /// The async gate, holding the isolate it guards. Locking this is what
    /// makes the V8 `Locker` beneath it uncontended.
    ///
    /// `None` once the isolate has been retired and freed. Retirement only
    /// frees a slot that is drained — no turns, no affiliations — and a
    /// retiring slot is filtered out of every placement decision, so nothing
    /// can arrive afterwards. Entering one would be a bug in this module.
    worker: tokio::sync::Mutex<Option<js::Worker>>,
    turns: AtomicUsize,
    requests: AtomicUsize,
    cells: AtomicUsize,
    retiring: AtomicBool,
}

impl Slot {
    fn observe(&self) -> IsolateLoad {
        IsolateLoad {
            kind: self.kind,
            turns: self.turns.load(Ordering::Relaxed),
            requests: self.requests.load(Ordering::Relaxed),
            cells: self.cells.load(Ordering::Relaxed),
            retiring: self.retiring.load(Ordering::Relaxed),
        }
    }

    /// Enter the isolate for one turn. Awaits the gate, so the caller must be
    /// in async context; the returned guard holds the isolate until dropped,
    /// and nothing may await while it is alive.
    pub async fn enter(&self) -> Turn<'_> {
        self.turns.fetch_add(1, Ordering::Relaxed);
        let worker = self.worker.lock().await;
        assert!(worker.is_some(), "entered isolate {} after it was freed", self.id);
        Turn { slot: self, worker }
    }

    /// Mark a request as living in this isolate. Held for the request's whole
    /// life, including while it is suspended, because its promise stays in
    /// this heap and every later turn must come back here.
    pub fn affiliate(self: &Arc<Self>) -> Affiliation {
        self.requests.fetch_add(1, Ordering::Relaxed);
        Affiliation(self.clone())
    }

    pub fn is_retiring(&self) -> bool {
        self.retiring.load(Ordering::Relaxed)
    }
}

/// The isolate, entered. Dropping it releases the gate and drops the turn
/// count, so an early return cannot strand either.
pub struct Turn<'a> {
    slot: &'a Slot,
    worker: tokio::sync::MutexGuard<'a, Option<js::Worker>>,
}

impl std::ops::Deref for Turn<'_> {
    type Target = js::Worker;

    fn deref(&self) -> &js::Worker {
        self.worker.as_ref().expect("turn on a freed isolate")
    }
}

impl std::ops::DerefMut for Turn<'_> {
    fn deref_mut(&mut self) -> &mut js::Worker {
        self.worker.as_mut().expect("turn on a freed isolate")
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.slot.turns.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A request's claim on the isolate that ran its first turn.
pub struct Affiliation(Arc<Slot>);

impl Affiliation {
    pub fn slot(&self) -> &Arc<Slot> {
        &self.0
    }
}

impl Drop for Affiliation {
    fn drop(&mut self) {
        self.0.requests.fetch_sub(1, Ordering::Relaxed);
    }
}

type Build = Box<dyn Fn(IsolateType) -> Result<js::Worker> + Send + Sync>;

pub struct Pool {
    slots: RwLock<Vec<Arc<Slot>>>,
    /// Where each resident cell lives. A cell's JS object is in exactly one
    /// isolate, so this is the affinity every later turn of that cell obeys.
    cells: RwLock<HashMap<String, IsolateId>>,
    limits: PoolLimits,
    build: Build,
}

impl Pool {
    pub fn new(limits: PoolLimits, build: Build) -> Self {
        Pool {
            slots: RwLock::new(Vec::new()),
            cells: RwLock::new(HashMap::new()),
            limits,
            build,
        }
    }

    fn load(&self) -> PoolLoad {
        let slots = self.slots.read().expect("pool poisoned");
        PoolLoad {
            isolates: slots.iter().map(|s| s.observe()).collect(),
            limits: self.limits,
        }
    }

    pub fn len(&self) -> usize {
        self.slots.read().expect("pool poisoned").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn get(&self, id: IsolateId) -> Arc<Slot> {
        self.slots.read().expect("pool poisoned")[id].clone()
    }

    /// Build an isolate and admit it to the pool.
    ///
    /// The isolate is constructed before the lock is taken: loading a script
    /// runs JS and can take milliseconds, and holding the pool lock across it
    /// would stall every other placement on the node.
    fn grow(&self, kind: IsolateType) -> Result<Arc<Slot>> {
        let worker = (self.build)(kind)?;
        let mut slots = self.slots.write().expect("pool poisoned");
        let id = slots.len();
        let slot = Arc::new(Slot {
            id,
            kind,
            worker: tokio::sync::Mutex::new(Some(worker)),
            turns: AtomicUsize::new(0),
            requests: AtomicUsize::new(0),
            cells: AtomicUsize::new(0),
            retiring: AtomicBool::new(false),
        });
        slots.push(slot.clone());
        tracing::info!(isolate = id, ?kind, total = slots.len(), "isolate started");
        Ok(slot)
    }

    fn resolve(&self, placement: Placement) -> Result<Arc<Slot>> {
        match placement {
            Placement::Existing(id) => Ok(self.get(id)),
            Placement::Grow(kind) => self.grow(kind),
        }
    }

    /// Build one isolate up front.
    ///
    /// The pool is otherwise lazy, and an idle node holding no isolates is the
    /// point. But the first isolate is built at startup for two reasons that
    /// laziness cannot serve: a node whose script does not load must fail
    /// *then*, not once per request forever after; and compiling the script
    /// inside the first request adds its whole cost to that request's latency,
    /// which a startup probe reads as a node that never came up.
    pub fn warm(&self, kind: IsolateType) -> Result<()> {
        self.grow(kind)?;
        Ok(())
    }

    /// Take a stateless request, or refuse it.
    ///
    /// One call against one snapshot: admission and placement are the same
    /// decision, so the node cannot admit a request it then fails to place.
    pub fn admit(&self, shedding: bool) -> Result<Arc<Slot>, AdmitError> {
        let placement = celld_logic::isolate::admit(&self.load(), shedding)?;
        self.resolve(placement).map_err(AdmitError::Build)
    }

    /// The isolate a cell lives in, placing it on first touch.
    ///
    /// Placement is remembered: a cell's JS object cannot move, so every
    /// later turn for that cell must return to the same isolate.
    pub fn for_cell(&self, cell: &str) -> Result<Arc<Slot>> {
        if let Some(id) = self.cells.read().expect("pool poisoned").get(cell) {
            return Ok(self.get(*id));
        }
        let slot = self.resolve(celld_logic::isolate::place_cell(&self.load()))?;
        let mut cells = self.cells.write().expect("pool poisoned");
        // Another task may have placed it while the isolate was being built.
        if let Some(id) = cells.get(cell) {
            return Ok(self.get(*id));
        }
        cells.insert(cell.to_string(), slot.id);
        slot.cells.fetch_add(1, Ordering::Relaxed);
        Ok(slot)
    }

    /// Forget a cell's placement, freeing its isolate to be retired.
    pub fn release_cell(&self, cell: &str) {
        let Some(id) = self.cells.write().expect("pool poisoned").remove(cell) else {
            return;
        };
        let slots = self.slots.read().expect("pool poisoned");
        if let Some(slot) = slots.get(id) {
            slot.cells.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Which isolate to take memory back from, under pressure. Stateless work
    /// drains first: it gives memory back on its own, where evicting a cell
    /// destroys a working set that has to be rebuilt.
    pub fn shed_target(&self) -> Option<Arc<Slot>> {
        celld_logic::isolate::shed_from(&self.load()).map(|id| self.get(id))
    }

    /// One maintenance pass: give back an isolate the pool no longer needs,
    /// and free whatever has finished draining.
    ///
    /// Without this the pool only grows. A burst takes it to `max_stateless`
    /// and every one of those V8 heaps is held for the life of the process,
    /// which is the whole reason `celld_logic::isolate::retire` exists —
    /// and, until this existed, the reason it was dead code hiding a leak.
    ///
    /// At most one retirement per pass, because the decision is made against
    /// one snapshot: retiring two would judge the second against a pool that
    /// still contained the first.
    pub fn reap(&self) {
        if let Some(id) = celld_logic::isolate::retire(&self.load()) {
            let slot = self.get(id);
            if !slot.retiring.swap(true, Ordering::Relaxed) {
                tracing::info!(isolate = id, kind = ?slot.kind, "isolate retiring");
            }
        }
        // A retiring isolate takes no new work, so once its counters reach
        // zero nothing can enter it again and its heap can go. `try_lock`
        // rather than blocking: if a turn holds it, it is not drained and
        // this pass has nothing to do.
        for slot in self.slots.read().expect("pool poisoned").iter() {
            if !slot.is_retiring() || slot.observe().turns > 0 || slot.observe().requests > 0 {
                continue;
            }
            let Ok(mut worker) = slot.worker.try_lock() else {
                continue;
            };
            if worker.take().is_some() {
                tracing::info!(isolate = slot.id, "isolate freed");
            }
        }
    }

    /// Live isolates, for tests and diagnostics.
    pub fn live(&self) -> usize {
        self.slots
            .read()
            .expect("pool poisoned")
            .iter()
            .filter(|slot| !slot.is_retiring())
            .count()
    }
}

/// Refused by policy, or the isolate could not be built. Distinct because the
/// first is a 503 the caller may retry elsewhere and the second is a fault.
#[derive(Debug)]
pub enum AdmitError {
    Refused(Refusal),
    Build(anyhow::Error),
}

impl From<Refusal> for AdmitError {
    fn from(refusal: Refusal) -> Self {
        AdmitError::Refused(refusal)
    }
}

impl std::fmt::Display for AdmitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdmitError::Refused(Refusal::NodeFull) => {
                write!(f, "node is at its stateless request limit")
            }
            AdmitError::Refused(Refusal::NodePressured) => write!(f, "node is shedding load"),
            AdmitError::Build(error) => write!(f, "isolate could not be started: {error}"),
        }
    }
}

impl std::error::Error for AdmitError {}

/// The property the whole design rests on: an isolate and everything hanging
/// off it can be reached from any tokio worker. This is what `v8::Locker` and
/// `Send` Globals buy (denoland/rusty_v8#2044, #2045); without them
/// `js::Worker` would not be `Send` and the pool could not exist.
///
/// A compile-time check rather than a comment, because losing it would show
/// up as a confusing error somewhere far away.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Pool>();
    assert_send_sync::<Slot>();
    assert_send_sync::<Affiliation>();
};
