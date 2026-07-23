//! The JS engine: rusty_v8 directly (NOT deno_core — we want the bare-isolate
//! floor cost, p0/RESULTS.md G0.4). One isolate per cell. This is the minimal
//! slice: compile the worker as an ES module, find `export default { fetch }`,
//! provide just enough Web API (Response) to run a hello-world fetch handler,
//! call it, and read the response body back out.
//!
//! Deliberately NOT yet: Request richness, env/bindings, Durable Object classes,
//! streaming bodies, async handlers that actually await I/O. Those are the next
//! steps; this proves the deploy → compile → dispatch → serve path end to end.
use anyhow::{anyhow, Result};

pub struct Engine;

impl Engine {
    /// Call once per process.
    pub fn init() {
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
    }
}

/// A loaded worker in its own isolate. `!Send` — pinned to one thread, as a
/// cell is single-threaded by contract.
pub struct Worker {
    isolate: v8::OwnedIsolate,
    context: v8::Global<v8::Context>,
    fetch: v8::Global<v8::Function>,
}

impl Worker {
    /// Compile the ES module `src` and extract its default-export `fetch`.
    pub fn load(src: &str) -> Result<Worker> {
        let mut isolate = v8::Isolate::new(Default::default());
        let (context, fetch) = {
            let scope = &mut v8::HandleScope::new(&mut isolate);
            let context = v8::Context::new(scope, Default::default());
            let scope = &mut v8::ContextScope::new(scope, context);

            install_web_api(scope, context)?;

            let module = compile_module(scope, "worker.js", src)
                .ok_or_else(|| anyhow!("compile_module failed"))?;
            module
                .instantiate_module(scope, resolve_noop)
                .ok_or_else(|| anyhow!("instantiate failed"))?;
            let ev = module.evaluate(scope).ok_or_else(|| anyhow!("evaluate returned none"))?;
            if let Ok(p) = ev.try_cast::<v8::Promise>() {
                if p.state() == v8::PromiseState::Rejected {
                    return Err(anyhow!("module top-level rejected"));
                }
            }

            let ns = module.get_module_namespace();
            let ns = ns.to_object(scope).ok_or_else(|| anyhow!("namespace not object"))?;
            let key = v8::String::new(scope, "default").unwrap();
            let default = ns.get(scope, key.into()).ok_or_else(|| anyhow!("no default export"))?;
            let default = default.to_object(scope).ok_or_else(|| anyhow!("default not object"))?;
            let fkey = v8::String::new(scope, "fetch").unwrap();
            let f = default.get(scope, fkey.into()).ok_or_else(|| anyhow!("no fetch on default"))?;
            let f: v8::Local<v8::Function> = f.try_into().map_err(|_| anyhow!("fetch not a function"))?;

            (v8::Global::new(scope, context), v8::Global::new(scope, f))
        };
        Ok(Worker { isolate, context, fetch })
    }

    /// Dispatch one request. `url`/`method` become a minimal Request; the return
    /// is the Response body as a string. Synchronous handlers only for now; an
    /// async handler returning a Promise is resolved by pumping the microtask
    /// queue (no real I/O yet, so it settles immediately).
    pub fn fetch(&mut self, url: &str, method: &str) -> Result<(u16, String)> {
        let context = self.context.clone();
        let fetch = self.fetch.clone();
        let scope = &mut v8::HandleScope::with_context(&mut self.isolate, context.clone());
        let context = v8::Local::new(scope, context);
        let scope = &mut v8::ContextScope::new(scope, context);
        let tc = &mut v8::TryCatch::new(scope);

        let req = make_request(tc, url, method);
        let env = v8::Object::new(tc); // empty env for now (no bindings)
        let recv = v8::undefined(tc).into();
        let f = v8::Local::new(tc, fetch);
        let ret = f.call(tc, recv, &[req.into(), env.into()]);

        let ret = match ret {
            Some(v) => v,
            None => return Err(anyhow!("fetch threw: {}", exc(tc))),
        };
        // resolve if the handler was async
        let ret = if let Ok(p) = ret.try_cast::<v8::Promise>() {
            while p.state() == v8::PromiseState::Pending {
                tc.perform_microtask_checkpoint();
            }
            match p.state() {
                v8::PromiseState::Fulfilled => p.result(tc),
                _ => return Err(anyhow!("fetch promise rejected: {}", exc(tc))),
            }
        } else {
            ret
        };

        read_response(tc, ret)
    }
}

fn compile_module<'s>(
    scope: &mut v8::HandleScope<'s>,
    name: &str,
    src: &str,
) -> Option<v8::Local<'s, v8::Module>> {
    let name = v8::String::new(scope, name)?;
    let source = v8::String::new(scope, src)?;
    let origin = v8::ScriptOrigin::new(
        scope,
        name.into(),
        0,     // line offset
        0,     // column offset
        false, // shared cross-origin
        0,     // script id
        None,  // source map url
        false, // is opaque
        false, // is wasm
        true,  // is module
        None,  // host-defined options
    );
    let mut src = v8::script_compiler::Source::new(source, Some(&origin));
    v8::script_compiler::compile_module(scope, &mut src)
}

fn resolve_noop<'s>(
    _context: v8::Local<'s, v8::Context>,
    _specifier: v8::Local<'s, v8::String>,
    _attrs: v8::Local<'s, v8::FixedArray>,
    _referrer: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Module>> {
    None // single-module worker; no imports to resolve yet
}

/// Define a minimal `Response` class and `console` on the global. Enough to run
/// `return new Response(body, { status })`.
fn install_web_api(scope: &mut v8::ContextScope<v8::HandleScope>, context: v8::Local<v8::Context>) -> Result<()> {
    let global = context.global(scope);
    // We implement Response in JS itself, injected as a bootstrap script — far
    // simpler than hand-building the class in Rust, and identical semantics.
    let boot = r#"
      globalThis.Response = class Response {
        constructor(body, init) {
          this._body = body === undefined || body === null ? "" : String(body);
          this.status = (init && init.status) || 200;
          this.headers = (init && init.headers) || {};
        }
        async text() { return this._body; }
      };
      globalThis.console = { log(...a){ /* swallow for now */ } };
      globalThis.__readResponse = (r) => {
        if (r instanceof Response) return { status: r.status, body: r._body };
        return { status: 200, body: String(r) };
      };
    "#;
    let code = v8::String::new(scope, boot).unwrap();
    let script = v8::Script::compile(scope, code, None).ok_or_else(|| anyhow!("boot compile"))?;
    script.run(scope).ok_or_else(|| anyhow!("boot run"))?;
    let _ = global;
    Ok(())
}

fn make_request<'s>(scope: &mut v8::TryCatch<v8::HandleScope<'s>>, url: &str, method: &str) -> v8::Local<'s, v8::Object> {
    let o = v8::Object::new(scope);
    let k = v8::String::new(scope, "url").unwrap();
    let v = v8::String::new(scope, url).unwrap();
    o.set(scope, k.into(), v.into());
    let k = v8::String::new(scope, "method").unwrap();
    let v = v8::String::new(scope, method).unwrap();
    o.set(scope, k.into(), v.into());
    o
}

fn read_response(scope: &mut v8::TryCatch<v8::HandleScope>, ret: v8::Local<v8::Value>) -> Result<(u16, String)> {
    // call globalThis.__readResponse(ret)
    let ctx = scope.get_current_context();
    let global = ctx.global(scope);
    let key = v8::String::new(scope, "__readResponse").unwrap();
    let f = global.get(scope, key.into()).ok_or_else(|| anyhow!("no __readResponse"))?;
    let f: v8::Local<v8::Function> = f.try_into().map_err(|_| anyhow!("__readResponse not fn"))?;
    let recv = v8::undefined(scope).into();
    let out = f.call(scope, recv, &[ret]).ok_or_else(|| anyhow!("readResponse threw: {}", exc(scope)))?;
    let out = out.to_object(scope).ok_or_else(|| anyhow!("readResponse not object"))?;
    let sk = v8::String::new(scope, "status").unwrap();
    let bk = v8::String::new(scope, "body").unwrap();
    let status = out.get(scope, sk.into()).and_then(|v| v.uint32_value(scope)).unwrap_or(200) as u16;
    let body = out.get(scope, bk.into())
        .map(|v| v.to_rust_string_lossy(scope)).unwrap_or_default();
    Ok((status, body))
}

fn exc(scope: &mut v8::TryCatch<v8::HandleScope>) -> String {
    scope.exception().map(|e| e.to_rust_string_lossy(scope)).unwrap_or_else(|| "<none>".into())
}
