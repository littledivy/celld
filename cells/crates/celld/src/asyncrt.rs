//! Host-owned async runtime for the JS thread (modelled on deno3's async_rt).
//! An async op spawns a future here and returns a promise id; when the future
//! settles it pushes a `Completion` the event loop drains to resolve the JS
//! promise. One current-thread tokio runtime per cell drives fetch and timers;
//! it is ticked by `js::run_loop` while a handler awaits.
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::task::{Context, Poll};
use std::cell::RefCell;

static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static WAKE: OnceLock<tokio::sync::Notify> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static PENDING: RefCell<u32> = const { RefCell::new(0) };
    pub static COMPLETIONS: RefCell<Vec<Completion>> = const { RefCell::new(Vec::new()) };
}

/// A settled async op: `id` matches the JS promise resolver; `value` is the
/// resolve value or, when `!ok`, the rejection message.
pub struct Completion {
    pub id: u64,
    pub ok: bool,
    pub value: String,
}

// tokio::spawn wants Send; current-thread futures run on this thread, so the
// bound is a formality we uphold with an unsafe wrapper (as deno3 does).
struct UnsafeSendFut<F>(F);
unsafe impl<F> Send for UnsafeSendFut<F> {}
impl<F: Future> Future for UnsafeSendFut<F> {
    type Output = F::Output;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        unsafe { self.map_unchecked_mut(|s| &mut s.0).poll(cx) }
    }
}

pub fn init() {
    RT.set(tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()).ok();
    WAKE.get_or_init(tokio::sync::Notify::new);
}

/// Runs the bookkeeping on EVERY exit path of an op future — normal, panic, or
/// abort — via `Drop`. Without this, a panicked/cancelled op skips the
/// decrement, leaks `PENDING`, and parks `run_loop` forever: v1's class-6 hang
/// (wiki/async-op-hazards.md). The guard turns that into a promise rejection.
struct Obligation { id: u64, done: bool }
impl Drop for Obligation {
    fn drop(&mut self) {
        PENDING.with(|p| { let mut v = p.borrow_mut(); *v = v.saturating_sub(1); });
        if !self.done {
            COMPLETIONS.with(|c| c.borrow_mut().push(
                Completion { id: self.id, ok: false, value: "op aborted".into() }));
        }
        if let Some(n) = WAKE.get() { n.notify_one(); }
    }
}

/// Spawn an async op; returns its promise id. On completion the result is
/// queued for the event loop and the loop is woken.
pub fn submit_future(fut: impl Future<Output = Result<String, String>> + 'static) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    PENDING.with(|p| *p.borrow_mut() += 1);
    let _g = RT.get().unwrap().enter();
    tokio::spawn(UnsafeSendFut(async move {
        let mut ob = Obligation { id, done: false };
        let (ok, s) = match fut.await { Ok(v) => (true, v), Err(e) => (false, e) };
        COMPLETIONS.with(|c| c.borrow_mut().push(Completion { id, ok, value: s }));
        ob.done = true; // real completion queued; the guard now only wakes
    }));
    id
}

pub fn pending() -> u32 { PENDING.with(|p| *p.borrow()) }

/// One non-blocking poll of the runtime (progress ready futures).
pub fn tick() {
    if pending() == 0 { return; }
    let rt = RT.get().unwrap();
    let _g = rt.enter();
    rt.block_on(async { tokio::task::yield_now().await; });
}

/// Park in the IO driver until a future completes or 100ms elapses — so the
/// reactor runs (sockets, timers) while a handler awaits.
pub fn tick_block() {
    let rt = RT.get().unwrap();
    let _g = rt.enter();
    let notify = WAKE.get().unwrap();
    rt.block_on(async {
        tokio::select! {
            biased;
            _ = notify.notified() => {}
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
        }
    });
}
