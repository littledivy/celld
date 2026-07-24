# The stateless Worker is the DO dispatch entrypoint (and it's ours to run)

**Summary.** ry, 2026-07-23, thinking about the runtime: "can we support
stateless workers that fire before the DOs — don't we have to, to dispatch to
DOs? DOs are only ever referenced through env?" Both yes, and together they pin
down celld's tier model. **A Durable Object is reachable ONLY through `env`,
`env` exists only inside a Worker handler, so every DO request begins with a
stateless Worker's `fetch` — which means we must run that Worker, and it is the
natural home for cross-node DO routing.**

## DOs are only referenced through env

There is no other handle. `env.NAME` (a binding) → `idFromName`/`idFromString`/
`newUniqueId` → `.get(id)` (a stub) → `.fetch()`/RPC. The namespace lives only
on `env`; `env` is passed only into Worker handlers (`fetch`, `scheduled`,
etc.). So **`env` is the sole seam to a DO.**

## Therefore the stateless Worker is ours to run

A deployed bundle is `export default { fetch(request, env) { … } }` plus DO
classes. That default-export `fetch` **is** the stateless Worker: it holds `env`
and dispatches into DOs. celld already runs it (`crates/celld/src/js.rs`) — the
harness calls the default `fetch` with an `env` whose bindings are DO
namespaces. We had been calling it "the cell's fetch"; it is more precisely the
**Worker entrypoint**, distinct from any DO's `fetch`.

⇒ Refines [[design-principles]] #4. "The stateless tier is not our problem"
means the _customer's own_ app tier / static hosting — **not** the deployed
Worker's `fetch`, which is the DO dispatch entrypoint and cannot live anywhere
else. We run the Worker; the customer's app (or the client SDK) is still their
ingress to the Worker.

## The three tiers, and where routing belongs

| tier                                | statefulness             | runs where                                                                 |
| ----------------------------------- | ------------------------ | -------------------------------------------------------------------------- |
| **Worker `fetch`** (default export) | stateless                | **any node** — it's the entrypoint that receives a request and holds `env` |
| **`env.DO.get(id)`**                | the dispatch decision    | resolves the id's owner via `own.json`                                     |
| **DO `fetch`/`alarm`**              | stateful (single-writer) | the node that owns that id                                                 |

**`env.DO.get(id)` is the routing seam.** Today (single-process celld) all three
collapse into one isolate and `get(id).fetch()` is a local call. The multi-node
version: `env.DO.get(id)` reads `cells/<id>/own.json`; if the id is owned
locally, call the resident instance; if owned by another node, **proxy the fetch
to that node** (the private-network hop in [[adding-nodes]]). The Worker is
stateless so it can run anywhere; the DO is pinned to its owner. This is exactly
Cloudflare's model — a Worker on the edge dispatching to a DO on its home
machine.

### Built and validated, 2026-07-23

The seam is now real code, not inference (`crates/celld/src/js.rs`,
`main.rs`, `ownership.rs`). `makeNamespace().get(id)` branches on a
node-local `owned` set injected at load: owned → the resident instance;
otherwise a blocking `__remote_fetch` op hands off to a tokio proxy task
that resolves the owner (`resolve_owner`: `cells/<id>/own.json` → node →
`nodes/<node>.json.addr`, cached) and HTTP-POSTs the fetch to the owner's
`/__do/<scope>` endpoint, which runs the object via `dispatch_to` and
returns its Response. The node lease now advertises a reachable `addr`.

Measured with two celld processes (node-a owns `Counter:alice`, node-b
owns `Counter:bob`, one bucket, `router` fixture that dispatches by path):

- `A:/alice` runs locally on A; `A:/bob` **proxies to B** and increments
  B's cell; `B:/alice` **proxies to A** — sequential, consistent counts.
- `alice.db` holds only `Counter:alice`, `bob.db` only `Counter:bob` —
  the remote mutation lands on the owner, zero cross-contamination.

Honest edges, each a named next step: ~~the proxy op **blocks the JS
thread**~~ (fixed — the [[async-op-layer]] made `__remote_fetch` await
off-thread); ~~an unowned id **rejects** rather than activating on demand~~
(**fixed 2026-07-23** — the on-demand router, see below); the
owner cache has **no invalidation beyond one retry on a failed hop**
(takeover mid-flight needs epoch-aware invalidation — but the stale-route
failure is subsumed by the already-bounded self-fence window, so not
urgent); ~~request/response **bodies are not forwarded**~~ (**fixed**
2026-07-23 — `Request` carries the body via `text()`/`json()` and it
survives the proxy hop, differential-tested vs workerd with a POST-echo
fixture). Remaining on bodies: **response headers** and **streaming**
(chunked bodies, the next op family). Routing itself — the thing that
turns N single-cell nodes into a fleet — works.

### On-demand ingress router, 2026-07-23 (`js.rs`, `main.rs`)

The `env.DO.get(id).fetch()` seam is now genuinely on-demand: a node needs no
pre-configured cell set (`CELLS_CELLS=""`), and a request for **any** id
activates the cell on first touch. The mechanism is **throw-and-retry**,
forced by the single-isolate design: the Worker and its DOs share one
isolate, so the Worker cannot block mid-request to run an async restore (it
is inside `run_loop`, a nested runtime would panic). Instead:

1. `get(scope).fetch()` checks `__resident(scope)` (a sync op over the
   storage map). Resident → run inline. Known-remote (`__cell.remote`) →
   proxy. Otherwise **`throw "__ACTIVATE__:" + scope`**.
2. The throw rejects the Worker promise and unwinds to the host. `handle`
   (async, OUTSIDE `run_loop`) parses the scope and calls `route_cell`:
   owned-by-a-live-peer → `MarkRemote`; else acquire-or-`bump_epoch` +
   `NodeRepl::activate` → `Activate` (open storage on the JS thread).
3. Retry the request. Now the cell is resident (or marked remote) → it
   serves. One retry per distinct cold cell the request touches.

Validated on road-crib: with `CELLS_CELLS=""`, `/alice` `/bob` `/default`
each activate on first request; after idle-hibernation, a **local ingress**
`POST /alice` (not the `/__do` path) wakes+restores it (7→107) — the same
throw-retry closes the old local-ingress-wake gap. Cross-node proxy
(`route_cell`→`MarkRemote`→`__remote_fetch`) still green (bodytest).

### Per-cell isolates + Worker pool, 2026-07-23 (the current model)

Replaced the single-isolate design (Worker + all DOs sharing one isolate,
everything serial) with **one isolate/thread per active cell** + a **pool of
stateless Worker isolates** (`CELLS_WORKERS`, round-robin). `env.DO.get(id)
.fetch()` is now a single universal op — `__do_call` → host `run_do` → the
cell's own isolate (local) or a proxy to the owner (remote). Because the
Worker and the DO are on different threads, the Worker simply *awaits* the DO
call; the throw-retry hack is gone. Each cell thread also self-polls its own
alarm between jobs (no central scheduler; fixes on-demand-cell alarms).

**True concurrency validated** (road-crib, `conc` fixture, 1s DO sleep):
- 10 requests to **10 different cells → 1032 ms** (parallel — they run in
  their own isolates on their own threads).
- 10 requests to the **same cell → 10043 ms** (serial — single-writer
  preserved, the DO contract).

So the architecture delivers real DO semantics: cross-cell parallelism,
per-cell single-writer serialization. Hibernation now drops the whole
isolate+thread (not just the db) — see [[replication-density]] for the
measured per-active-cell RAM (~2.9 MB) this costs.

Known edge: **concurrent cold-start of the SAME cell** thunders — the losers
of the `acquire_cell` race self-proxy until the winner's isolate registers
(the test pre-warms to avoid it). Harden with a per-scope activation latch.

**Historical cost (single-isolate era) — the Worker ran up to twice on a cold cell** (once to discover the
scope and throw, once to serve). Fine for the common thin-router Worker
(`return env.NS.get(id).fetch(req)`), but a Worker with side effects BEFORE
the DO call would double-execute them. The clean fix is one isolate per cell
(the aspiration in `js.rs` line 1) so the Worker's DO call is a real
cross-context dispatch that can await activation without unwinding — a later
build. Until then: keep ingress Workers thin.

## Consequences for v2 (inference)

- **`env.DO.get(id)` is where cross-node routing lands**, not a separate proxy
  layer. A stub is "call locally if owned here, else proxy to the owner." This
  is the internal counterpart to the client-SDK routing already in
  [[adding-nodes]].
- The Worker `fetch` running on any node means a request can arrive anywhere and
  reach the right DO — the geo-DNS / round-robin ingress story
  ([[global-topology]]) works because the _Worker_ is stateless.
- A cell that is _only_ a Worker (no DO classes, or a request that never touches
  a DO) is stateless and needs no ownership at all — a latent optimisation: pure
  stateless requests skip the lease entirely.
- Alarms and WebSocket hibernation fire on the **DO tier** (the owner node),
  independent of which node ran the Worker `fetch` — consistent with the alarm
  scheduler running on the owner ([[durable-execution-fibers]],
  [[websocket-hibernation]]).

## Sources

ry's runtime observation 2026-07-23; the DO API contract
(`raw/do-docs-2026-07-23/api__base.md`, `api__namespace.md`, `api__stub.md`);
cross-referenced to [[design-principles]] #4, [[adding-nodes]],
[[global-topology]]. Multi-node routing at the `env.DO.get` seam is now
built and validated (`crates/celld/src/{js,main,ownership}.rs`, two-node
proxy test, 2026-07-23) — see "Built and validated" above.


