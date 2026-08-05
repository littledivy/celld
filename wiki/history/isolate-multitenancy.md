# Isolate multi-tenancy: security, density, hibernation

**Summary.** Running untrusted JS densely is a solved-but-layered problem:
nobody trusts the V8 isolate boundary alone. Cloudflare layers isolates + jailed
processes + cordons-by-trust-level + Spectre mitigations; Deno Deploy runs
process-per-isolate; Deno chose microVMs (not isolates) for AI-generated code
in 2026. For Cells v2 this confirms [[design-principles]] #7 (tenant = process +
cgroup first) and settles hibernation: you cannot checkpoint a running V8 heap —
the proven pattern is DO-style evict + persist + rehydrate, which Cells gets for
free because cell state lives in SQLite, not the heap.

## Facts — security

- workerd README: does NOT contain "suitable defense-in-depth";
  possibly-malicious code requires "an appropriate secure sandbox, such as a
  virtual machine"; production CPU/memory limit enforcement was not open-sourced
  (IsolateLimitEnforcer has no real impl; issue #49 open). [1]
- Cloudflare production layering: isolates → runtime process jailed
  (namespaces + seccomp, no fs/network, I/O brokered via supervisor over Cap'n
  Proto) → "cordons" = separate processes per trust level. Process-per-tenant
  rejected at THEIR scale (~10x CPU overhead). Spectre: no local timers, no
  SharedArrayBuffer; perf-counter detection reschedules suspicious workers to
  dedicated processes. TU Graz demonstrated remote Spectre on Workers @ 120
  bits/hour. V8 patch rollout <24h. V8 sandbox enabled in prod Aug 2025 + Memory
  Protection Keys (per-isolate pkeys, traps 92% of cross-isolate reads). [2]
- V8 is the weak boundary: 60% of exploited-in-wild Chrome bugs 2021-23 were V8,
  mostly logic bugs; ≥3 exploited type confusions in 2025, another June 2026.
  [3]
- Deno: Deploy/Subhosting = process PER isolate + seccomp + cgroups (opposite
  density tradeoff from CF). rusty_v8 stable, tracks Chrome every 4 weeks
  (v150.2.0 Jul 2026); V8 sandbox experimental/off by default in rusty_v8.
  @deno/sandbox (Feb 2026) chose Linux microVMs for untrusted AI code —
  $0.05/CPU-hr. [4]
- Stock V8 pointer-compression cage: ~4GB aggregate heap PER PROCESS; Cloudflare
  runs an unsupported per-isolate-cage build; stock deno_core hits this wall
  (workerd discussion #351). [5]

## Facts — density and cold start

- V8 isolate: ~3-5 MB baseline → ~200-300 idle isolates/GB; <5ms creation
  (near-0 with shared startup snapshot; deno_core context from snapshot <2-5ms).
  [6]
- QuickJS(-ng): sub-MB, <300µs lifecycle, no JIT attack surface. wasmtime +
  StarlingMonkey: 5µs instantiation (CoW + pooling), JS at ~2.8x interpreter
  speed. Firecracker: <125ms boot, tens of MB real overhead. [6]

## Facts — hibernation

- V8 snapshots are STARTUP-ONLY: cannot snapshot a running isolate with external
  state/handles. CRIU never landed for Node/V8. [7]
- The proven model is DO hibernation: evict isolate after ~10s idle, keep
  server-side WebSockets in the runtime, wake on message by re-running
  constructor; in-memory state lost; survives: durable storage, alarms, 16KB
  per-socket serializeAttachment. No billing while hibernated. [8]
- Real memory-snapshotting exists only at VM/Wasm level: Fly machine suspend
  (Firecracker), Lambda SnapStart, CF Python Workers (Pyodide Wasm linear
  memory), DeltaBox paper (14ms checkpoint). [9]

## Design consequences (inference)

1. **Tenant = OS process (+cgroup, seccomp) is not just pragmatic, it is the
   industry floor.** Everyone treats the isolate boundary as one layer. CF's
   10x-CPU objection applies at millions-of-tenants scale, not ours. Bonus:
   per-tenant processes sidestep the 4GB pointer-cage ceiling of stock
   deno_core/rusty_v8.
2. **Hibernation is eviction, and Cells is pre-adapted**: cell state is in
   SQLite by design, heap is disposable. "10k sleeping cells per node" = 10k
   SQLite files (local cache + bucket), zero isolates. Wake =
   context-from-snapshot (<5ms) + SQLite open (hot) or LTX restore (cold). The
   in-memory-state-lost contract must be explicit in the API from day one (DO
   learned this).
3. **V8 patch treadmill is a real operational cost** of running untrusted JS;
   rusty_v8's 4-week Chrome tracking makes it feasible. Alternative corner if
   multi-tenant hosted tier demands it later: QuickJS-in-Wasm / StarlingMonkey
   trades speed for a radically smaller attack surface + 1000x faster
   instantiation. Keep the isolate host behind a trait; don't marry V8 in the
   core.
4. Deno picking microVMs for AI code cuts both ways: it validates distrust of
   isolate boundaries for ARBITRARY code, but cells run constrained-surface code
   (no fs/net syscalls to escape through except brokered fetch) — closer to
   Workers' model than to "run any binary."

## Sources

- [1] https://github.com/cloudflare/workerd ;
  https://github.com/cloudflare/workerd/issues/49
- [2]
  https://blog.cloudflare.com/mitigating-spectre-and-other-security-threats-the-cloudflare-workers-security-model/
  ; https://developers.cloudflare.com/workers/reference/security-model/ ;
  https://blog.cloudflare.com/safe-in-the-sandbox-security-hardening-for-cloudflare-workers/
  ; https://arxiv.org/abs/2110.04751
- [3] https://v8.dev/blog/sandbox ;
  https://thehackernews.com/2026/06/chrome-v8-zero-day-cve-2026-11645.html
- [4] https://deno.com/blog/anatomy-isolate-cloud ;
  https://deno.com/blog/rusty-v8-stabilized ;
  https://deno.com/blog/introducing-deno-sandbox
- [5] https://github.com/cloudflare/workerd/discussions/351
- [6] https://blog.cloudflare.com/cloud-computing-without-containers/ ;
  https://bellard.org/quickjs/quickjs.html ;
  https://bytecodealliance.org/articles/wasmtime-1-0-fast-safe-and-production-ready
  ; https://www.usenix.org/system/files/nsdi20-paper-agache.pdf
- [7] https://v8.dev/blog/custom-startup-snapshots ;
  https://github.com/nodejs/node/issues/17103
- [8] https://developers.cloudflare.com/durable-objects/api/websockets/ ;
  https://thomasgauvin.com/writing/how-cloudflare-durable-objects-websocket-hibernation-works/
- [9] https://fly.io/docs/reference/suspend-resume/ ;
  https://aws.amazon.com/blogs/compute/under-the-hood-how-aws-lambda-snapstart-optimizes-function-startup-latency/
  ; https://blog.cloudflare.com/python-workers-advancements/ ;
  https://arxiv.org/abs/2605.22781

(All fetched 2026-07-16 via research agent.)


