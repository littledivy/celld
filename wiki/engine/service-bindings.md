# Service bindings

`[[services]]` — a Worker calling another Worker directly through
`env.NAME.fetch()` rather than over the network. Complete design; Tier 2
(narrowed) is implemented.

## Why

Splitting a monolith into a few Workers behind a shared auth/middleware Worker
is a standard Wrangler pattern, and before this a bundle doing it got
`env.AUTH === undefined`. It is also the largest single blocker in the Workerd
conformance corpus: `env.MyService` (134 references), `env.subrequest` (50),
`env.SERVICE` (30) and `env.self` (22) — roughly 236 of the binding references
across `src/workerd/api/tests`. See [[tests/workerd/PORT-CHECKLIST]].

Deliberately **not** an option: faking the binding in the test harness. A suite
passing against a test-only stub asserts conformance for machinery the runtime
does not have — the trap `node:assert` hid in before it was implemented.

## What a service binding is

A capability, not an address. The target is named in config, so the caller can
only reach what it was granted; the target needs no route and no public
hostname; and the call never leaves the process, so there is no DNS, TLS or
network hop. That last property is the whole point, and it is what makes
co-hosting (Tier 2) the right default rather than a shortcut.

Contrast with a Durable Object binding: `env.NS.get(id)` addresses a
*specific, stateful instance*, and Cells does real work to find which node owns
it. A service binding is the stateless sibling — no id, no ownership lookup, no
single-writer constraint, any instance will do. It is strictly the easier
routing problem.

## Implemented: Tier 2, narrowed

One level of `services`, `fetch()` only, same node.

- **Config.** `worker_services()` in `main.rs` reads bindings of type
  `service` from the deployed metadata into `(binding, target_script)`, held on
  `WorkerConfig::services`.
- **Co-hosting.** At startup each distinct target script is resolved from the
  same bucket with `load_deploy()`, given its own `WorkerConfig`, and gets a
  small pool via `spawn_worker_with()`. A target equal to the primary script
  reuses the primary pool, so a self-binding costs nothing extra. A target that
  fails to load is logged and its calls fail — it is not silently dropped.
- **Surface.** `build_env()` emits
  `e["AUTH"] = __makeServiceBinding("auth-worker")`, a `Fetcher` with
  `fetch()`.
- **Dispatch.** `__svc_call(script, url, method, body, headers)` mirrors
  `__do_call`: hand off to the tokio router, park the isolate on an async op,
  resume with the response. Bodies use the same encoding — text as a JS string,
  binary as bytes, streams by id. No identity to resolve and no cancellation
  token, so it is strictly simpler than the DO path.
- **Router.** A task owns `script -> WorkerPool` and picks round-robin. An
  unknown target rejects rather than resolving empty.
- **Caller-side cancellation.** When the calling request's signal aborts, the
  call rejects with the signal's reason and the router stops waiting, sharing
  the Durable Object cancel registry so `__do_call_cancel` works unchanged.

Cost: **~34 us per isolate load** (op registration plus the harness function),
measured as a controlled A/B — the same binary with and without the change,
4424 us against 4458 us median over five rounds of 60 loads. Worth recording
that the naive before/after across the session read as +200 us; most of that
was machine drift, and only the A/B separated the two.

## Not yet built

### Transitive targets and co-hosting policy — done

Resolution is breadth-first over the whole service graph, so a target's own
bindings work; leaving it at one level meant `env.OTHER` inside a target was
silently undefined. A visited set breaks cycles — A→B→A is legal at runtime,
it is just a nested fetch, but must not loop while loading — and
`CELLD_MAX_COHOSTED` (default 8) bounds how many isolates one manifest can pull
into the process, since each co-hosted script needs its own and cells-per-box
is a headline number ([[spec-sheet]]).

Policy settled as automatic-with-a-cap rather than an explicit script list:
it matches Wrangler semantics, and the cap gives the predictability the
explicit list would have bought.

A co-hosted target also keeps its own Durable Object, R2 and AI bindings. The
first cut handed it empty vectors, so `env.NS` inside it was undefined even
though its DO classes were registered; the derivations are now shared helpers
used by the primary and every target so the two cannot drift again.

### The resident fast path — done for self-bindings

A binding whose target is *this same script* now calls the handler directly in
the calling isolate, skipping the op and the pool-thread hop entirely. It runs
inside its own `__beginEvent`/`__endEvent` pair, so the target's `waitUntil`
does not attach to the caller's event, and a depth counter refuses runaway
self-recursion at 8 rather than exhausting the stack.

Safe precisely because the target is the same script: module state is shared
either way, so running in the caller's isolate changes nothing observable. A
*cross-script* target still crosses to its own pool, and must — it is a
different module.

Costs nothing at load: ~4441 us against a 4422 us control, five rounds of 60,
which is inside the noise. The throughput win is structural (an op park plus a
thread handoff removed); the DO precedent measured 2.5–5.4x for the same shape
([[http-performance]]), but that multiple has not been measured for services
and is not claimed.

Still open: a *cross-script* target that happens to be resident on the calling
thread could also be called directly, which needs the router to know thread
affinity.

### WorkerEntrypoint RPC — done

`entrypoint = "AuthService"` makes `env.AUTH.method(args)` a real RPC call
against that class, alongside the binding's `fetch()`.

`cloudflare:workers` exports a `WorkerEntrypoint` base class, and
`register_entrypoints` records every exported class deriving from it into
`__cell.entrypoints` at load — a prototype walk, not a call into user code.
`__dispatchEntrypointRpc` resolves the class, caches one instance per
entrypoint (stateless across calls the way a Worker is, so re-constructing per
call would only add allocation) and invokes the method. The caller-side stub is
a Proxy: `fetch()` stays a Fetcher and any other property becomes an RPC
callable, with `then` never exposed so a stub cannot be mistaken for a promise.
A same-script target dispatches in the calling isolate; a cross-script target
goes through `__svc_rpc` to a `WorkerJob::Rpc` arm on the target's pool.

Costs ~20 us per isolate load against an origin/main control, inside the noise.

Still open: arguments and return values cross as JSON, so the lossy-marshalling
limits noted for Durable Object RPC apply here too — `undefined` becomes
`null`, and `Date`/`Map`/`Set`/`BigInt`/typed arrays do not survive. Capability
passing (returning a stub from an RPC method) is not supported.

### Cross-node (Tier 3)

If the target runs only on other nodes, dispatch has to leave the process. The
discovery index does not exist: `nodes/<node>.json` is keyed by node, so it
would grow a "scripts served" field or a `scripts/<script>/nodes/` index would
appear, plus an entry point mirroring `/__do/<scope>` — say
`POST /__svc/<script>`.

Deferred on purpose. It reintroduces the network hop the feature exists to
avoid, so it is a fallback for when co-hosting is impossible (a target too
large to co-host, or one pinned elsewhere), not the primary path.

### Other gaps

- **Deploy watching.** Redeploy polling follows the primary script only; a
  co-hosted target's new deploy is not picked up until restart. Unlike the
  cancellation gap this is **invisible to the conformance suites** — no JS test
  reloads a deployment — so it needs its own coverage or it will only be found
  in production.
- **Bindings of the target.** A co-hosted target currently gets its vars and
  its own DO classes but not R2/AI bindings. Its DO namespace keys already
  isolate correctly, since they include the script name
  (`cells:v1:<len>:<script>:<class>`) — the one piece that needed no work.
- **Target-side abort — done.** A disconnecting caller now reaches the
  target's `request.signal`. A Durable Object abort arrives as a reentrant
  `CellJob::AbortFetch`, which works because a cell thread services its own
  channel; a pool worker is blocked inside its handler, so the abort travels
  through a cross-thread pending-abort registry guarded by a relaxed atomic
  counter — one load per loop turn, and the mutex is never taken when nothing
  is pending.

  The subtle part: the run loop blocked for the whole handler budget whenever
  there was no cell receiver, so a worker fetch could never notice the abort.
  The wait is bounded only for requests carrying an id, so an ordinary ingress
  fetch keeps the uncapped wait and pays nothing.

## Testing

`service_binding_surfaces_on_env` asserts the binding is present, is a Fetcher,
and that a call with no router **rejects** rather than resolving — a missing
target must not look like success. End-to-end dispatch needs the router in
`main`, so it is exercised by the conformance suites once they are unblocked
rather than by that unit test.
