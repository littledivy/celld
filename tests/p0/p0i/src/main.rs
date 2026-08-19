// P0-I: what an isolate-per-cell actually costs, split into its parts, on the
// same V8 the engine links (v8 150 — p0b still pins 130 and measures the 2026-
// 07 floor). One process, N isolates, RSS sampled as they are created.
//
//   p0i bare N STEP            empty isolate + context
//   p0i heap N STEP KB         + KB of touched JS heap
//   p0i prelude N STEP DIR     + celld's eager per-isolate prelude, compiled
//                              and run exactly as js.rs does. DIR is
//                              celld/src/js.
//
// The gap between `bare` and `prelude` is the price of not sharing compiled
// Web-API code between cells.
use std::cell::Cell;
use std::cell::RefCell;
use std::env;

/// The eager set `js.rs::install_prelude` runs in every isolate, in order.
const PRELUDE: &[&str] = &[
    "text_encoding.js",
    "url_search_params.js",
    "url.js",
    "atob_btoa.js",
    "headers.js",
    "streams.js",
    "writable_stream.js",
    "text_encoding_streams.js",
];

fn rss_kb() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("VmRSS:") {
            return v.split_whitespace().next().unwrap().parse().unwrap();
        }
    }
    0
}

fn threads() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("Threads:") {
            return v.trim().parse().unwrap();
        }
    }
    0
}

struct Mode {
    heap_kb: usize,
    prelude: Vec<(String, String)>,
    /// Deserialize each isolate from this blob instead of running the prelude
    /// into it. Leaked, so every isolate borrows one buffer rather than
    /// carrying its own copy — V8 requires the blob to outlive the isolate.
    snapshot: Option<&'static [u8]>,
    /// Install the prelude's globals as deferred accessors and never read
    /// them: what a cell pays for a Web API it does not touch.
    lazy: bool,
}

/// The prelude calls into Rust ops at load time. We are measuring memory, not
/// behaviour, so stub them: the scripts then evaluate to completion and build
/// the same class and prototype graph a real isolate holds.
const OP_STUBS: &str = "for (const name of ['$$aesDecrypt','$$aesEncrypt',\
'$$atob','$$btoa','$$digest','$$hkdf','$$hmacSign','$$hmacVerify',\
'$$randomValues','$$textDecoderDecode','$$textDecoderDecodeOnce',\
'$$textDecoderFree','$$textDecoderLabel','$$textDecoderNew','$$urlParse',\
'$$urlPatternMatchInput','$$urlPatternParse'])\n\
  globalThis[name] = () => ({});\n1";

/// Run the op stubs and the prelude into a fresh context, then serialize it.
/// `Keep` retains compiled function code; `Clear` drops it and lets each
/// isolate recompile lazily — the two answer different questions about where
/// the per-isolate cost lives.
fn build_snapshot(prelude: &[(String, String)], keep_code: bool) -> &'static [u8] {
    let mut creator = v8::Isolate::snapshot_creator(None, None);
    {
        v8::scope!(let hs, &mut creator);
        let context = v8::Context::new(hs, Default::default());
        {
            let scope = &mut v8::ContextScope::new(hs, context);
            let code = v8::String::new(scope, OP_STUBS).unwrap();
            v8::Script::compile(scope, code, None).unwrap().run(scope);
            for (name, src) in prelude {
                let code = v8::String::new(scope, src).unwrap();
                let script = v8::Script::compile(scope, code, None)
                    .unwrap_or_else(|| panic!("snapshot compile {name}"));
                script
                    .run(scope)
                    .unwrap_or_else(|| panic!("snapshot run {name}"));
            }
        }
        hs.set_default_context(context);
    }
    let handling = if keep_code {
        v8::FunctionCodeHandling::Keep
    } else {
        v8::FunctionCodeHandling::Clear
    };
    let blob = creator.create_blob(handling).unwrap();
    println!("{{\"phase\":\"snapshot\",\"bytes\":{}}}", blob.len());
    Box::leak(blob.to_vec().into_boxed_slice())
}

fn make_isolate(mode: &Mode, ran: &mut usize) -> v8::OwnedIsolate {
    let params = match mode.snapshot {
        Some(blob) => v8::CreateParams::default().snapshot_blob(blob.into()),
        None => v8::CreateParams::default(),
    };
    let mut isolate = v8::Isolate::new(params);
    {
        v8::scope!(let hs, &mut isolate);
        // A context created on a snapshot-backed isolate is restored from the
        // snapshot's default context, so the prelude is already installed.
        let context = v8::Context::new(hs, Default::default());
        let scope = &mut v8::ContextScope::new(hs, context);
        if mode.lazy {
            let code = v8::String::new(scope, OP_STUBS).unwrap();
            v8::Script::compile(scope, code, None).unwrap().run(scope);
            let global = context.global(scope);
            for (name, index) in PRELUDE_GLOBALS {
                let key = v8::String::new(scope, name).unwrap();
                let data = v8::Integer::new(scope, *index as i32);
                global.set_lazy_data_property_with_data(
                    scope,
                    key.into(),
                    lazy_getter,
                    data.into(),
                    v8::PropertyAttribute::NONE,
                    v8::SideEffectType::HasSideEffect,
                    v8::SideEffectType::HasSideEffect,
                );
            }
            *ran += 1;
        } else if mode.snapshot.is_none() && !mode.prelude.is_empty() {
            let code = v8::String::new(scope, OP_STUBS).unwrap();
            v8::Script::compile(scope, code, None).unwrap().run(scope);
            for (_name, src) in &mode.prelude {
                let code = v8::String::new(scope, src).unwrap();
                if let Some(s) = v8::Script::compile(scope, code, None) {
                    if s.run(scope).is_some() {
                        *ran += 1;
                    }
                }
            }
        }
        // Prove the isolate really carries the prelude, however it got there:
        // an empty isolate would otherwise measure beautifully.
        if *ran == 0 && mode.snapshot.is_some() {
            let probe = "typeof URL === 'function' && typeof Headers === \
                'function' && typeof TextEncoder === 'function'";
            let code = v8::String::new(scope, probe).unwrap();
            let ok = v8::Script::compile(scope, code, None)
                .unwrap()
                .run(scope)
                .unwrap()
                .is_true();
            println!("{{\"phase\":\"snapshot_probe\",\"prelude_present\":{ok}}}");
            assert!(ok, "snapshot did not carry the prelude");
            *ran += 1;
        }
        if mode.heap_kb > 0 {
            // Touch every page so the allocation is resident, not reserved.
            let src = format!(
                "globalThis.__buf = new Uint8Array({});
                 for (let i = 0; i < globalThis.__buf.length; i += 4096)
                   globalThis.__buf[i] = 1;
                 1",
                mode.heap_kb * 1024
            );
            let code = v8::String::new(scope, &src).unwrap();
            v8::Script::compile(scope, code, None).unwrap().run(scope);
        }
    }
    isolate
}

/// Globals the eager prelude defines, and the script index that defines each.
/// Lazy installation needs the mapping up front — that is the whole trade:
/// you must know the names to defer the work behind them.
const PRELUDE_GLOBALS: &[(&str, usize)] = &[
    ("TextEncoder", 0),
    ("TextDecoder", 0),
    ("URLSearchParams", 1),
    ("URL", 2),
    ("atob", 3),
    ("btoa", 3),
    ("Headers", 4),
    ("ReadableStream", 5),
    ("ReadableStreamDefaultReader", 5),
    ("ByteLengthQueuingStrategy", 5),
    ("CountQueuingStrategy", 5),
    ("WritableStream", 6),
    ("WritableStreamDefaultWriter", 6),
    ("TransformStream", 6),
    ("TextEncoderStream", 7),
    ("TextDecoderStream", 7),
];

thread_local! {
    static LAZY_SOURCES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static LAZY_FIRED: Cell<usize> = const { Cell::new(0) };
}

/// Runs the script behind a deferred global the first time one is read. V8
/// then swaps the accessor for the returned value, so this fires at most once
/// per name per isolate.
fn lazy_getter(
    scope: &mut v8::PinScope,
    name: v8::Local<v8::Name>,
    args: v8::PropertyCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    LAZY_FIRED.with(|c| c.set(c.get() + 1));
    let index = args.data().integer_value(scope).unwrap() as usize;
    let src = LAZY_SOURCES.with(|s| s.borrow()[index].clone());
    // The script assigns `globalThis.X = ...`, and assigning to the very
    // accessor whose getter is running is a fatal V8 CHECK. Shadow globalThis
    // with a parameter so the assignments land in a sandbox we can read back
    // — the same effect as rewriting each script to return its exports, with
    // no edit to the script.
    let wrapped = format!("(function (globalThis) {{\n{src}\n;return globalThis;\n}})({{}})");
    let code = v8::String::new(scope, &wrapped).unwrap();
    let Some(script) = v8::Script::compile(scope, code, None) else {
        return rv.set_undefined();
    };
    let Some(exports) = script.run(scope) else {
        return rv.set_undefined();
    };
    let exports: v8::Local<v8::Object> = exports.try_into().unwrap();
    // Siblings from the same script are still accessors; define them now or
    // reading one would run the script a second time. Never this one — V8
    // requires it to still be an accessor when the getter returns.
    let global = scope.get_current_context().global(scope);
    for (other, other_index) in PRELUDE_GLOBALS {
        if *other_index != index {
            continue;
        }
        let key = v8::String::new(scope, other).unwrap();
        let Some(value) = exports.get(scope, key.into()) else {
            continue;
        };
        if name.strict_equals(key.into()) {
            return rv.set(value);
        }
        global.create_data_property(scope, key.into(), value);
    }
    rv.set_undefined();
}

/// Does deferring actually defer? Prove that `in` and key enumeration leave a
/// lazy global untouched and a plain read materializes it — the stub loop in
/// `celld/src/js/harness.js` probes with `!globalThis[n]`, which would defeat
/// the whole thing.
fn lazy_probe(prelude: &[(String, String)]) {
    LAZY_SOURCES.with(|s| *s.borrow_mut() = prelude.iter().map(|(_, src)| src.clone()).collect());
    let mut isolate = v8::Isolate::new(Default::default());
    v8::scope!(let hs, &mut isolate);
    let context = v8::Context::new(hs, Default::default());
    let scope = &mut v8::ContextScope::new(hs, context);
    let code = v8::String::new(scope, OP_STUBS).unwrap();
    v8::Script::compile(scope, code, None).unwrap().run(scope);
    let global = context.global(scope);
    for (name, index) in PRELUDE_GLOBALS {
        let key = v8::String::new(scope, name).unwrap();
        let data = v8::Integer::new(scope, *index as i32);
        global.set_lazy_data_property_with_data(
            scope,
            key.into(),
            lazy_getter,
            data.into(),
            v8::PropertyAttribute::NONE,
            v8::SideEffectType::HasSideEffect,
            v8::SideEffectType::HasSideEffect,
        );
    }
    let check = |what: &str, src: &str| {
        LAZY_FIRED.with(|c| c.set(0));
        let code = v8::String::new(scope, src).unwrap();
        let value = v8::Script::compile(scope, code, None).unwrap().run(scope);
        let fired = LAZY_FIRED.with(|c| c.get());
        let result = value
            .map(|v| v.to_rust_string_lossy(scope))
            .unwrap_or_else(|| "<threw>".into());
        println!("{{\"probe\":\"{what}\",\"result\":\"{result}\",\"getters_fired\":{fired}}}");
    };
    check("has_in", "'ReadableStream' in globalThis");
    check("own_keys", "Object.keys(globalThis).length");
    check(
        "get_own_property_names",
        "Object.getOwnPropertyNames(globalThis).length",
    );
    check("harness_probe_today", "!globalThis['ReadableStream']");
    check("harness_probe_fixed", "!('WritableStream' in globalThis)");
    check("plain_read", "typeof URL");
}

fn density(label: &str, n: usize, step: usize, mode: Mode) {
    let base = rss_kb();
    let mut ran = 0;
    println!("{{\"phase\":\"{label}\",\"base_rss_kb\":{base}}}");
    let mut live: Vec<v8::OwnedIsolate> = Vec::with_capacity(n);
    let mut prev = (0_usize, base);
    for i in 1..=n {
        live.push(make_isolate(&mode, &mut ran));
        if i % step == 0 || i == n {
            let rss = rss_kb();
            let marginal = (rss - prev.1) as f64 / (i - prev.0) as f64;
            println!(
                "{{\"n\":{},\"rss_kb\":{},\"kb_per_isolate\":{:.1},\
\"marginal_kb\":{:.1},\"threads\":{}}}",
                i,
                rss,
                (rss - base) as f64 / i as f64,
                marginal,
                threads()
            );
            prev = (i, rss);
        }
    }
    let rss = rss_kb();
    println!(
        "{{\"phase\":\"{}_result\",\"n\":{},\"kb_per_isolate\":{:.1},\
\"mb_per_isolate\":{:.2},\"prelude_scripts_run\":{}}}",
        label,
        n,
        (rss - base) as f64 / n as f64,
        (rss - base) as f64 / n as f64 / 1024.0,
        ran
    );
    // `OwnedIsolate` is entered on creation and its Drop asserts it is
    // current, so dropping a vector of them aborts. Density is all we want
    // here; the process is about to exit anyway.
    std::mem::forget(live);
}

/// `P0I_PRELUDE_COUNT=k` keeps only the first k scripts. They are order-
/// dependent (url.js needs URLSearchParams), so pricing them individually
/// means measuring prefixes and differencing.
fn read_prelude(dir: &str) -> Vec<(String, String)> {
    let count = env::var("P0I_PRELUDE_COUNT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(PRELUDE.len());
    PRELUDE
        .iter()
        .take(count)
        .map(|name| {
            let path = format!("{dir}/{name}");
            (name.to_string(), std::fs::read_to_string(&path).unwrap())
        })
        .collect()
}

fn main() {
    // V8 sizes some per-isolate arenas (notably the young generation) from
    // flags, so sweeping them is part of pricing an isolate.
    if let Ok(flags) = env::var("P0I_V8_FLAGS") {
        println!("{{\"phase\":\"flags\",\"v8_flags\":\"{flags}\"}}");
        v8::V8::set_flags_from_string(&flags);
    }
    let platform = v8::new_default_platform(0, false).make_shared();
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();

    let a: Vec<String> = env::args().collect();
    let cmd = a.get(1).map(|s| s.as_str()).unwrap_or("bare");
    let p = |i: usize, d: usize| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let n = p(2, 500);
    let step = p(3, 100);
    let empty = Mode {
        heap_kb: 0,
        prelude: vec![],
        snapshot: None,
        lazy: false,
    };
    match cmd {
        "lazy" | "lazyprobe" => {
            let dir = a.get(4).cloned().unwrap_or_else(|| "prelude".into());
            let prelude = read_prelude(&dir);
            LAZY_SOURCES
                .with(|s| *s.borrow_mut() = prelude.iter().map(|(_, src)| src.clone()).collect());
            if cmd == "lazyprobe" {
                return lazy_probe(&prelude);
            }
            density(
                "lazy",
                n,
                step,
                Mode {
                    prelude,
                    lazy: true,
                    ..empty
                },
            )
        }
        "bare" => density("bare", n, step, empty),
        "heap" => density(
            "heap",
            n,
            step,
            Mode {
                heap_kb: p(4, 100),
                ..empty
            },
        ),
        "prelude" => {
            let dir = a.get(4).cloned().unwrap_or_else(|| "prelude".into());
            let prelude = read_prelude(&dir);
            density("prelude", n, step, Mode { prelude, ..empty })
        }
        "snapshot" | "snapshot-clear" => {
            let dir = a.get(4).cloned().unwrap_or_else(|| "prelude".into());
            let prelude = read_prelude(&dir);
            let blob = build_snapshot(&prelude, cmd == "snapshot");
            density(
                cmd,
                n,
                step,
                Mode {
                    snapshot: Some(blob),
                    ..empty
                },
            )
        }
        _ => eprintln!(
            "usage: p0i bare|heap|prelude|snapshot|snapshot-clear|lazy|lazyprobe \
             N STEP [KB|DIR]"
        ),
    }
}
