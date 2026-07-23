//! Host async runtime for the JS thread — structured-concurrency shape
//! (wiki/async-op-hazards.md). Ops never spawn detached: they ENQUEUE a future,
//! and `js::run_loop` owns a per-request tokio `JoinSet` (the "region") that
//! spawns, drives, and — on every exit path — aborts whatever is still pending.
//! Orphan tasks, leaked bookkeeping, and panic-hangs are impossible by
//! construction, not patched. The region is the one asupersync idea we take:
//! a task cannot outlive the scope that owns it.
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub type OpFuture = Pin<Box<dyn Future<Output = Result<String, String>> + Send>>;

thread_local! {
    // Ops push (id, future); run_loop drains and spawns them into its region.
    static SPAWNS: RefCell<Vec<(u64, OpFuture)>> = const { RefCell::new(Vec::new()) };
}

pub fn init() {
    RT.set(tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()).ok();
}

pub fn handle() -> tokio::runtime::Handle { RT.get().unwrap().handle().clone() }
pub fn block_on<F: Future>(f: F) -> F::Output { RT.get().unwrap().block_on(f) }

/// Register an async op's future; returns its promise id. NOT spawned here — the
/// region in `run_loop` owns spawning, so a task is never detached.
pub fn enqueue(fut: impl Future<Output = Result<String, String>> + Send + 'static) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    SPAWNS.with(|s| s.borrow_mut().push((id, Box::pin(fut))));
    id
}

pub fn drain_spawns() -> Vec<(u64, OpFuture)> {
    SPAWNS.with(|s| s.borrow_mut().drain(..).collect())
}
