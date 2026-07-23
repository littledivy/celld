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
[[global-topology]]. celld's current single-process dispatch is in
`crates/celld/src/js.rs`; multi-node routing at the `env.DO.get` seam is
inference, not yet built.
