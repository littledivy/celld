# Service bindings

What it would take for Cells to support `[[services]]` — a Worker calling
another Worker directly through `env.NAME.fetch()` rather than over the
network. Research notes and a staged plan; nothing implemented yet.

## Why it matters

Splitting a monolith into a few Workers behind a shared auth/middleware Worker
is a standard Wrangler pattern. Today a bundle doing that gets `env.AUTH ===
undefined`. It is also the single largest blocker in the Workerd conformance
corpus: `env.MyService` (134 references), `env.subrequest` (50), `env.SERVICE`
(30) and `env.self` (22) — roughly 236 of the binding references across
`src/workerd/api/tests`, including `streams-test`, `http-test` and
`compression-streams-test`. See [[workerd-tests]].

Deliberately **not** an option: faking the binding in the test harness. A suite
passing against a test-only stub asserts conformance for machinery the runtime
does not have — the same trap `node:assert` hid in before it was implemented.

## What exists today

- **One process serves one Worker.** `CELLS_SCRIPT` selects it,
  `load_deploy(client, bucket, script)` resolves it, and `Ctx` holds a single
  `worker_config: Arc<WorkerConfig>` (`main.rs`).
- **The bucket is already multi-script.** Deploys live at
  `deploy/<script>/current.json` → `<prefix>/manifest.json`. Nothing about
  storage assumes one Worker.
- **`env` is generated JS.** `build_env()` in `js.rs` emits lines into
  `__cell.env` — `e["NS"] = __cell.makeNamespace("Class")`,
  `e["BUCKET"] = __makeR2Bucket(...)`. A service binding is one more line.
- **Cross-isolate dispatch is a solved shape.** DO calls resolve an owner
  (`resolve_owner_cached`) and either run in-isolate when the target is
  resident (`__cell.owned[scope]` → `__dispatchTo`) or proxy over HTTP to
  `POST /__do/<scope>` on the owning node (`proxy()`, route `/__do/:scope`).
- **Node registry is per node, not per script.** `nodes/<node>.json` carries a
  reachable `addr`. There is no index answering "which nodes run script X".
- **DO namespace keys already include the script name**
  (`cells:v1:<len>:<script>:<class>`), so two co-hosted Workers cannot collide
  on Durable Object identity. This is the one piece that needs no work.

## The actual gap

Not plumbing. `Ctx` is single-Worker, and a service binding means "invoke a
*different* Worker". Everything else — config parsing, the `env` line, the
dispatch seam — is small next to that.

## Three tiers

### Tier 1 — self binding (`env.SELF`)

Target script is the calling script. Dispatch invokes this Worker's own
default-export `fetch` as a nested event. No deployment-model change, no
discovery, no second isolate.

Covers Workerd's `env.self` pattern. Must go through the async op path used by
`__do_call`, not a synchronous call — celld already services reentrant events
(`service_reentrant`), but a blocking wait inside the isolate would deadlock.

Small. Useful mostly as a proving step for the seam.

### Tier 2 — same-node multi-script (the real one)

The process co-hosts the Worker *and* every Worker it binds to.
`env.AUTH.fetch()` runs the target's handler in a local isolate. This is the
tier that delivers the property service bindings exist for: no network, no
DNS, no TLS, target needs no public route. It is also exactly what the
conformance suites model — a `.wd-test` defines several services in one
config.

Work:

- Parse `services` out of the manifest into
  `(binding, target_script, entrypoint?)`.
- Resolve targets at startup: for each bound script, `load_deploy()` it from
  the same bucket and build a `WorkerConfig`. Recursive, so it needs cycle
  detection at load (A→B→A is legal at runtime — nested fetch — but must not
  loop while loading).
- `Ctx` grows from one `worker_config` to a map `script_name -> WorkerConfig`,
  plus a worker pool per co-hosted script. **This is the architectural
  change**; ingress still serves only the primary script.
- `build_env()` emits `e["AUTH"] = __makeServiceBinding("auth-worker")`,
  returning a `Fetcher` whose `fetch()` crosses to the target's isolate.
- Deploy watching currently follows one script; it must follow each co-hosted
  script so a target redeploy is picked up.

Costs to weigh:

- **Density.** Each co-hosted script needs its own isolate(s). A node's cell
  budget is a headline number ([[spec-sheet]]), and co-hosting multiplies the
  baseline. Worth measuring before committing to auto-loading the full
  transitive closure.
- **Dispatch cost.** The lesson from in-isolate DO dispatch applies directly:
  if the target is resident on the calling thread, call it there and skip the
  cross-thread hop, which was worth ~4x on DO dispatch
  ([[http-performance]]).

### Tier 3 — cross-node

Target runs on other nodes. Needs a discovery index that does not exist —
`nodes/<node>.json` is keyed by node, so either it grows a "scripts served"
field or a `scripts/<script>/nodes/` index appears — plus an HTTP entry point
mirroring `/__do/<scope>`, say `POST /__svc/<script>`.

Defer. It reintroduces the network hop that makes the feature worth having,
and Tier 2 is the better answer for most deployments.

## Open questions

1. **Who chooses what a node co-hosts?** Following the manifest's `services`
   transitively is automatic and matches Wrangler semantics. An explicit
   `CELLS_SCRIPTS` list is predictable and bounds density. Leaning automatic
   with a depth/size cap.
2. **RPC over the binding.** `entrypoint = "AuthService"` turns
   `env.AUTH.method(args)` into JS RPC against a `WorkerEntrypoint`. Cells has
   the RPC machinery for Durable Objects (`__rpc_call` / `__dispatchRpc`) but
   no `WorkerEntrypoint`. Separable from `fetch()`; ship `fetch()` first.
3. **Does a co-hosted target get its own bindings?** It must — including its
   own DO namespaces, whose keys already isolate correctly by script name.

## Suggested first step

Tier 2, narrowed: support a single level of `services` (no transitive
closure), `fetch()` only, same node, with the resident-isolate fast path. That
exercises the whole seam — manifest → `Ctx` map → `env` line → cross-isolate
dispatch — while leaving discovery, RPC and multi-hop for later. Tier 1 falls
out of it as the case where target == self.
