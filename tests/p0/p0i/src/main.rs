// P0-I: what an isolate-per-cell actually costs, split into its parts, on the
// same V8 the engine links (v8 150 — p0b still pins 130 and measures the 2026-
// 07 floor). One process, N isolates, RSS sampled as they are created.
//
//   p0i bare N STEP            empty isolate + context
//   p0i heap N STEP KB         + KB of touched JS heap
//   p0i prelude N STEP DIR     + celld's eager per-isolate prelude, compiled
//                              and run exactly as js.rs does
//
// The gap between `bare` and `prelude` is the price of not sharing compiled
// Web-API code between cells.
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
}

/// The prelude calls into Rust ops at load time. We are measuring memory, not
/// behaviour, so stub them: the scripts then evaluate to completion and build
/// the same class and prototype graph a real isolate holds.
const OP_STUBS: &str = "for (const name of ['$$aesDecrypt','$$aesEncrypt',\
'$$atob','$$btoa','$$digest','$$hkdf','$$hmacSign','$$hmacVerify',\
'$$randomValues','$$textDecoderDecode','$$textDecoderFree',\
'$$textDecoderLabel','$$textDecoderNew','$$urlParse',\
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
        if mode.snapshot.is_none() && !mode.prelude.is_empty() {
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
            let marginal =
                (rss - prev.1) as f64 / (i - prev.0) as f64;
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

fn read_prelude(dir: &str) -> Vec<(String, String)> {
    PRELUDE
        .iter()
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
    let empty = Mode { heap_kb: 0, prelude: vec![], snapshot: None };
    match cmd {
        "bare" => density("bare", n, step, empty),
        "heap" => density("heap", n, step, Mode { heap_kb: p(4, 100), ..empty }),
        "prelude" => {
            let dir = a.get(4).cloned().unwrap_or_else(|| "prelude".into());
            let prelude = read_prelude(&dir);
            density("prelude", n, step, Mode { prelude, ..empty })
        }
        "snapshot" | "snapshot-clear" => {
            let dir = a.get(4).cloned().unwrap_or_else(|| "prelude".into());
            let prelude = read_prelude(&dir);
            let blob = build_snapshot(&prelude, cmd == "snapshot");
            density(cmd, n, step, Mode { snapshot: Some(blob), ..empty })
        }
        _ => eprintln!(
            "usage: p0i bare|heap|prelude|snapshot|snapshot-clear N STEP [KB|DIR]"
        ),
    }
}
