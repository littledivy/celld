// toy4 — D1: one multi-threaded tokio runtime, isolates reached by Locker.
//
// Any worker serves any request by taking an isolate's v8::Locker, which
// installs that thread's per-isolate state. No accept thread, no connection
// handoff, no affinity to arrange. Isolates grow with demand.
//
// D2 lived here too and was dropped after losing the A/B; see
// wiki/designs/isolate-threading.md.

mod registry;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};

use celld_logic::isolate::PoolLimits;
use registry::Registry;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const SCRIPT: &str = r#"
  // Non-suspending, for the hello-world number.
  globalThis.handleSync = function () { return "Hello from " + globalThis.__slot; };
  globalThis.handle = function () {
    // Suspends: the isolate is released while this is outstanding and must
    // be re-entered to deliver the result and run the continuation.
    return __delay(1).then(function () {
      return "Hello from " + globalThis.__slot;
    });
  };
  "ok"
"#;

static V8_INIT: std::sync::Once = std::sync::Once::new();

fn init_v8() {
    V8_INIT.call_once(|| {
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
    });
}

/// Ops this isolate has started and not yet delivered, plus the resolvers
/// waiting on them. Lives in an isolate slot because it is only ever touched
/// with the isolate entered.
#[derive(Default)]
struct Pending {
    next_op: u64,
    /// Started this turn, drained by the request task so it knows what to
    /// await. The op is plain tokio work with no isolate held.
    started: Vec<(u64, u64)>,
    resolvers: std::collections::HashMap<u64, v8::Global<v8::PromiseResolver>>,
}

/// The context, parked in an isolate slot rather than beside the isolate in
/// the pool. `Global<T>` is not `Send` — the Locker patch makes its *drop*
/// safe from any thread, not the handle itself — so this keeps the pool free
/// of anything that would need an `unsafe impl Send`.
struct Ctx(v8::Global<v8::Context>);

/// Build an isolate, run the script once, and stash its context.
fn build_isolate(slot: usize) -> v8::OwnedIsolate {
    init_v8();
    let mut isolate = v8::Isolate::new(v8::CreateParams::default());
    let context = {
        v8::scope!(let hs, &mut isolate);
        let context = v8::Context::new(hs, Default::default());
        let scope = &mut v8::ContextScope::new(hs, context);
        let key = v8::String::new(scope, "__slot").unwrap();
        let value = v8::Integer::new(scope, slot as i32);
        let global = context.global(scope);
        global.set(scope, key.into(), value.into()).unwrap();
        let name = v8::String::new(scope, "__delay").unwrap();
        let tmpl = v8::FunctionTemplate::new(scope, op_delay);
        let func = tmpl.get_function(scope).unwrap();
        global.set(scope, name.into(), func.into()).unwrap();

        let code = v8::String::new(scope, SCRIPT).unwrap();
        let script = v8::Script::compile(scope, code, None).unwrap();
        script.run(scope).unwrap();
        v8::Global::new(scope, context)
    };
    isolate.set_slot(Ctx(context));
    isolate.set_slot(std::cell::RefCell::new(Pending::default()));
    isolate
}

/// `__delay(ms)` — hands JS a pending promise and records the op. The host
/// resolves it on a later turn, which is the whole point: the isolate is not
/// held while the op runs.
fn op_delay(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let ms = args.get(0).integer_value(scope).unwrap_or(0).max(0) as u64;
    let resolver = v8::PromiseResolver::new(scope).unwrap();
    let promise = resolver.get_promise(scope);
    let global = v8::Global::new(scope, resolver);
    let pending = scope.get_slot::<std::cell::RefCell<Pending>>().unwrap();
    let mut pending = pending.borrow_mut();
    let op = pending.next_op;
    pending.next_op += 1;
    pending.started.push((op, ms));
    pending.resolvers.insert(op, global);
    rv.set(promise.into());
}

/// Start the handler. Returns the response promise and the ops it began.
fn begin(isolate: &mut v8::Isolate) -> (v8::Global<v8::Promise>, Vec<(u64, u64)>) {
    let (promise, started) = {
        let context_g = isolate.get_slot::<Ctx>().unwrap().0.clone();
        v8::scope!(let hs, isolate);
        let context = v8::Local::new(hs, context_g);
        let scope = &mut v8::ContextScope::new(hs, context);
        let global = context.global(scope);
        let name = v8::String::new(scope, "handle").unwrap();
        let function = global.get(scope, name.into()).unwrap();
        let function = v8::Local::<v8::Function>::try_from(function).unwrap();
        let undefined = v8::undefined(scope).into();
        let result = function.call(scope, undefined, &[]).unwrap();
        let promise = v8::Local::<v8::Promise>::try_from(result).unwrap();
        let started = {
            let pending = scope.get_slot::<std::cell::RefCell<Pending>>().unwrap();
            std::mem::take(&mut pending.borrow_mut().started)
        };
        (v8::Global::new(scope, promise), started)
    };
    isolate.perform_microtask_checkpoint();
    (promise, started)
}

/// Deliver one completed op and run the microtasks it unblocks. Returns the
/// response body once the promise has settled.
fn deliver(
    isolate: &mut v8::Isolate,
    op: u64,
    promise: &v8::Global<v8::Promise>,
) -> Option<String> {
    {
        let context_g = isolate.get_slot::<Ctx>().unwrap().0.clone();
        let resolver = {
            let pending = isolate.get_slot::<std::cell::RefCell<Pending>>().unwrap();
            let r = pending.borrow_mut().resolvers.remove(&op);
            r.expect("op completed twice")
        };
        v8::scope!(let hs, isolate);
        let context = v8::Local::new(hs, context_g);
        let scope = &mut v8::ContextScope::new(hs, context);
        let resolver = v8::Local::new(scope, resolver);
        let undefined = v8::undefined(scope).into();
        resolver.resolve(scope, undefined);
    }
    isolate.perform_microtask_checkpoint();

    let context_g = isolate.get_slot::<Ctx>().unwrap().0.clone();
    v8::scope!(let hs, isolate);
    let context = v8::Local::new(hs, context_g);
    let scope = &mut v8::ContextScope::new(hs, context);
    let promise = v8::Local::new(scope, promise);
    match promise.state() {
        v8::PromiseState::Pending => None,
        _ => Some(promise.result(scope).to_rust_string_lossy(scope)),
    }
}

/// Unused now that the handler suspends; kept so the no-JS comparison still
/// has something to call.
fn turn(isolate: &mut v8::Isolate) -> String {
    let context_g = isolate.get_slot::<Ctx>().unwrap().0.clone();
    v8::scope!(let hs, isolate);
    let context = v8::Local::new(hs, context_g);
    let scope = &mut v8::ContextScope::new(hs, context);
    let global = context.global(scope);
    let name = v8::String::new(scope, "handle").unwrap();
    let function = global.get(scope, name.into()).unwrap();
    let function = v8::Local::<v8::Function>::try_from(function).unwrap();
    let undefined = v8::undefined(scope).into();
    function
        .call(scope, undefined, &[])
        .unwrap()
        .to_rust_string_lossy(scope)
}

static SERVED: AtomicU64 = AtomicU64::new(0);

fn response(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/plain\r\n\r\n{}",
        body.len(),
        body
    )
}

// ---------------------------------------------------------------------------
// D1: one multi-threaded runtime, isolates reached by Locker.
// ---------------------------------------------------------------------------

mod design {
    use super::*;

    /// `grow_at` is turns in flight — CPU occupancy — not a session count,
    /// so it is small: a couple of turns queued on an isolate already means
    /// another would help.
    pub fn limits(max: usize) -> PoolLimits {
        PoolLimits {
            grow_at: 2,
            shrink_under: 1,
            max_stateless: max,
            max_cell: max,
            max_requests: None,
        }
    }

    /// `SharedIsolate::lock()` blocks until the holder releases it, and
    /// blocking a tokio worker is what this codebase refuses to do. The async
    /// gate is taken first, so the blocking lock is always uncontended.
    fn build_shared(slot: usize) -> v8::SharedIsolate {
        build_isolate(slot).into_shared()
    }

    async fn serve(mut stream: TcpStream, registry: &'static Registry) {
        let _ = stream.set_nodelay(true);
        let mut buffer = [0u8; 1024];
        loop {
            match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            if std::env::var_os("TOY4_SYNC").is_some() {
                let slot = registry.place(build_shared);
                slot.affiliate();
                slot.enter_turn();
                let body = {
                    let gate = slot.gate.lock().await;
                    let mut locker = gate.lock();
                    turn(&mut locker)
                };
                slot.leave_turn();
                slot.release();
                SERVED.fetch_add(1, Ordering::Relaxed);
                if stream.write_all(response(&body).as_bytes()).await.is_err() {
                    return;
                }
                continue;
            }

            // Placement happens once per request. The isolate chosen here is
            // the isolate every later turn of this request must use, because
            // its promise lives in that heap — so `slot` is held for the
            // whole request even though the isolate is not.
            let slot = registry.place(build_shared);
            slot.affiliate();

            // Turn one: start the handler. The isolate is released as soon
            // as it returns, whether or not the response is ready.
            slot.enter_turn();
            let (promise, mut ops) = {
                let gate = slot.gate.lock().await;
                let mut locker = gate.lock();
                begin(&mut locker)
            };
            slot.leave_turn();

            let mut settled = None;
            while settled.is_none() {
                let Some((op, ms)) = ops.pop() else { break };
                // Nothing is held here — no gate, no Locker, no isolate. This
                // is the await the whole design exists to make cheap: other
                // requests run in this isolate while this one is suspended.
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;

                slot.enter_turn();
                settled = {
                    let gate = slot.gate.lock().await;
                    let mut locker = gate.lock();
                    deliver(&mut locker, op, &promise)
                };
                slot.leave_turn();
            }

            let body = settled.unwrap_or_else(|| "unsettled".to_string());
            // Dropped off-lock, which is exactly the deferred-release path.
            drop(promise);
            slot.release();
            SERVED.fetch_add(1, Ordering::Relaxed);
            if stream.write_all(response(&body).as_bytes()).await.is_err() {
                return;
            }
        }
    }

    pub fn run(port: u16, max: usize) {
        println!("toy4/D1: multi-threaded runtime + up to {max} shared isolates, :{port}");
        let registry: &'static Registry = Box::leak(Box::new(Registry::new(limits(max))));

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(max)
            .enable_all()
            .build()
            .unwrap();

        runtime.block_on(async move {
            let address: SocketAddr = ([0, 0, 0, 0], port).into();
            let listener = tokio::net::TcpListener::bind(address).await.unwrap();
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                tokio::spawn(serve(stream, registry));
            }
        });
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let port: u16 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(3003);
    let isolates: usize = args
        .get(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().unwrap().get());

    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        println!("served: {}", SERVED.load(Ordering::Relaxed));
    });

    design::run(port, isolates);
}
