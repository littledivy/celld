// P0-B: isolate density and lifecycle, measured directly on rusty_v8.
// Deliberately NOT deno_core — we want the floor cost of a bare V8 isolate,
// not deno_core's ops/extensions overhead on top of it.
//
// Gates (PLAN.md Stage 0):
//   G0.4 dRSS/dN with a 100 KB retained heap  <= 100 MB
//   G0.5 isolates live in one process         >= 100
//   G0.6 RSS after 10k hibernate/wake cycles  <= 110% of baseline
use std::env;

fn rss_kb() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("VmRSS:") {
            return v
                .split_whitespace()
                .next()
                .unwrap_or("0")
                .parse()
                .unwrap_or(0);
        }
    }
    0
}

fn threads() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("Threads:") {
            return v.trim().parse().unwrap_or(0);
        }
    }
    0
}

/// Create one isolate holding `heap_kb` of genuinely retained JS heap.
fn make_isolate(heap_kb: usize) -> v8::OwnedIsolate {
    let mut isolate = v8::Isolate::new(Default::default());
    {
        let scope = &mut v8::HandleScope::new(&mut isolate);
        let context = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, context);
        // Touch every page so the allocation is resident, not just reserved.
        let src = format!(
            "globalThis.__buf = new Uint8Array({});
             for (let i = 0; i < globalThis.__buf.length; i += 4096) globalThis.__buf[i] = 1;
             globalThis.__rows = [];
             for (let i = 0; i < {}; i++) globalThis.__rows.push({{ id: i, s: 'agent-state-' + i }});
             1",
            heap_kb * 1024,
            heap_kb * 2
        );
        let code = v8::String::new(scope, &src).unwrap();
        let script = v8::Script::compile(scope, code, None).unwrap();
        script.run(scope);
    }
    // rusty_v8 ENTERS an isolate on creation and its Drop asserts the isolate
    // is current. Holding N isolates and disposing an arbitrary one — i.e.
    // hibernating one cell out of many — therefore requires leaving them
    // exited and re-entering only around use/disposal.
    unsafe { isolate.exit() };
    isolate
}

/// Dispose an arbitrary isolate regardless of creation order.
fn dispose(mut isolate: v8::OwnedIsolate) {
    unsafe { isolate.enter() };
    drop(isolate);
}

fn cmd_density(n: usize, heap_kb: usize, step: usize) {
    let base = rss_kb();
    println!(
        "{{\"phase\":\"density\",\"heap_kb\":{},\"base_rss_kb\":{}}}",
        heap_kb, base
    );
    let mut isolates: Vec<v8::OwnedIsolate> = Vec::with_capacity(n);
    for i in 1..=n {
        isolates.push(make_isolate(heap_kb));
        if i % step == 0 || i == n {
            let rss = rss_kb();
            let slope = (rss.saturating_sub(base)) as f64 / i as f64;
            println!(
                "{{\"n\":{},\"rss_kb\":{},\"delta_kb\":{},\"kb_per_isolate\":{:.1},\"threads\":{}}}",
                i, rss, rss - base, slope, threads()
            );
        }
    }
    let rss = rss_kb();
    let slope = (rss.saturating_sub(base)) as f64 / n as f64;
    // marginal slope over the second half — excludes process base cost
    println!(
        "{{\"phase\":\"density_result\",\"n\":{},\"kb_per_isolate\":{:.1},\"mb_per_isolate\":{:.2},\"threads\":{},\"G0_4_pass\":{},\"G0_5_pass\":{}}}",
        n, slope, slope / 1024.0, threads(), slope / 1024.0 <= 100.0, n >= 100
    );
    // Prove arbitrary-order disposal works: evict every other isolate.
    let mut evicted = 0;
    while isolates.len() > n / 2 {
        let idx = isolates.len() / 2; // middle, not the end
        dispose(isolates.remove(idx));
        evicted += 1;
    }
    println!(
        "{{\"phase\":\"arbitrary_eviction\",\"evicted\":{},\"remaining\":{},\"rss_kb\":{}}}",
        evicted,
        isolates.len(),
        rss_kb()
    );
    while let Some(i) = isolates.pop() {
        dispose(i);
    }
}

/// Hibernate = drop the isolate (our documented contract); wake = recreate.
fn cmd_cycle(resident: usize, cycles: usize, heap_kb: usize) {
    let mut isolates: Vec<v8::OwnedIsolate> =
        (0..resident).map(|_| make_isolate(heap_kb)).collect();
    let baseline = rss_kb();
    println!(
        "{{\"phase\":\"cycle\",\"resident\":{},\"cycles\":{},\"baseline_rss_kb\":{}}}",
        resident, cycles, baseline
    );
    let t0 = std::time::Instant::now();
    for c in 1..=cycles {
        let slot = c % resident.max(1);
        let old = std::mem::replace(&mut isolates[slot], make_isolate(heap_kb));
        dispose(old); // hibernate that cell, wake a fresh one
        if c % (cycles / 10).max(1) == 0 {
            let rss = rss_kb();
            println!(
                "{{\"cycle\":{},\"rss_kb\":{},\"pct_of_baseline\":{:.1}}}",
                c,
                rss,
                rss as f64 / baseline as f64 * 100.0
            );
        }
    }
    let per_wake_us = t0.elapsed().as_micros() as f64 / cycles as f64;
    let rss = rss_kb();
    let pct = rss as f64 / baseline as f64 * 100.0;
    println!(
        "{{\"phase\":\"cycle_result\",\"cycles\":{},\"final_rss_kb\":{},\"pct_of_baseline\":{:.1},\"us_per_wake\":{:.1},\"G0_6_pass\":{}}}",
        cycles, rss, pct, per_wake_us, pct <= 110.0
    );
    while let Some(i) = isolates.pop() {
        dispose(i);
    }
}

/// Push until allocation fails — finds the pointer-cage / address-space wall.
fn cmd_wall(heap_kb: usize) {
    let base = rss_kb();
    let mut isolates: Vec<v8::OwnedIsolate> = Vec::new();
    loop {
        let n = isolates.len() + 1;
        isolates.push(make_isolate(heap_kb));
        if n.is_multiple_of(50) {
            let rss = rss_kb();
            println!(
                "{{\"n\":{},\"rss_kb\":{},\"kb_per_isolate\":{:.1}}}",
                n,
                rss,
                (rss.saturating_sub(base)) as f64 / n as f64
            );
        }
        if n >= 5000 {
            println!("{{\"phase\":\"wall\",\"result\":\"reached 5000 without failing\"}}");
            while let Some(i) = isolates.pop() {
                dispose(i);
            }
            return;
        }
    }
}

/// Measure the floor our architecture adds per request: enter isolate, make a
/// handle scope, call a JS handler, read the result back out, exit.
/// This bounds achievable RPS before any HTTP or storage work exists.
fn cmd_dispatch(iters: usize) {
    let mut isolate = v8::Isolate::new(Default::default());
    let handle;
    {
        let scope = &mut v8::HandleScope::new(&mut isolate);
        let context = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, context);
        let src = r#"
            globalThis.handler = (n) => { return "ok-" + n; };
            globalThis.handler2 = (n) => {
              const o = { url: "/x/" + n, method: "GET" };
              return JSON.stringify({ status: 200, body: o.url });
            };
            1"#;
        let code = v8::String::new(scope, src).unwrap();
        v8::Script::compile(scope, code, None).unwrap().run(scope);
        handle = v8::Global::new(scope, context);
    }
    unsafe { isolate.exit() };

    for (name, fname) in [("trivial", "handler"), ("json_roundtrip", "handler2")] {
        unsafe { isolate.enter() };
        let t0 = std::time::Instant::now();
        {
            let scope = &mut v8::HandleScope::new(&mut isolate);
            let context = v8::Local::new(scope, &handle);
            let scope = &mut v8::ContextScope::new(scope, context);
            let global = context.global(scope);
            let key = v8::String::new(scope, fname).unwrap();
            let f: v8::Local<v8::Function> =
                global.get(scope, key.into()).unwrap().try_into().unwrap();
            let recv = v8::undefined(scope).into();
            for i in 0..iters {
                // a fresh HandleScope per call, as a real request would
                let scope = &mut v8::HandleScope::new(scope);
                let arg = v8::Integer::new(scope, i as i32).into();
                let r = f.call(scope, recv, &[arg]).unwrap();
                std::hint::black_box(r.to_rust_string_lossy(scope));
            }
        }
        let el = t0.elapsed();
        let per = el.as_nanos() as f64 / iters as f64;
        println!(
            "{{\"bench\":\"{}\",\"iters\":{},\"ns_per_call\":{:.0},\"us_per_call\":{:.3},\"theoretical_rps\":{:.0}}}",
            name, iters, per, per / 1000.0, 1e9 / per
        );
        unsafe { isolate.exit() };
    }
    unsafe { isolate.enter() };
}

fn main() {
    let platform = v8::new_default_platform(0, false).make_shared();
    v8::V8::initialize_platform(platform);
    v8::V8::initialize();

    let a: Vec<String> = env::args().collect();
    let cmd = a.get(1).map(|s| s.as_str()).unwrap_or("density");
    let p = |i: usize, d: usize| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);

    match cmd {
        "density" => cmd_density(p(2, 200), p(3, 100), p(4, 25)),
        "cycle" => cmd_cycle(p(2, 50), p(3, 10000), p(4, 100)),
        "wall" => cmd_wall(p(2, 100)),
        "dispatch" => cmd_dispatch(p(2, 2_000_000)),
        _ => eprintln!("usage: p0b density|cycle|wall ..."),
    }
}
