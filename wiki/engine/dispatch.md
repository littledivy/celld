# Dispatch: the stateless Worker is the DO entrypoint (and it's ours to run)

**Summary.** A Durable Object is reachable ONLY through `env`: `env.NAME`
(a binding) → `idFromName`/`idFromString`/`newUniqueId` → `.get(id)` (a
stub) → `.fetch()`/RPC. The namespace lives only on `env`, and `env` is
passed only into Worker handlers (`fetch`, `scheduled`, …). So every DO
request begins with a stateless Worker's `fetch` — which means celld must
run that Worker, and it is the natural home for cross-node DO routing.
This refines [[design-principles]] #4: "the stateless tier is not our
problem" means the customer's own app tier, not the deployed Worker's
`fetch`, which cannot live anywhere else.

## The tier model

| tier                                | statefulness             | runs where                                                    |
| ----------------------------------- | ------------------------ | ------------------------------------------------------------- |
| **Worker `fetch`** (default export) | stateless                | **any node** — receives the request, holds `env`              |
| **`env.DO.get(id)`**                | the dispatch decision    | resolves the id's owner via the ownership record              |
| **DO `fetch`/`alarm`**              | stateful (single-writer) | the node that owns that id                                    |

`env.DO.get(id)` is the routing seam: owned locally → the resident
instance; owned by a peer → proxy the fetch to the owner over the
private network. The Worker is stateless so it can run anywhere; the DO
is pinned to its owner. This is Cloudflare's own model. Routing hints
stay an optimisation — correctness is the CAS'd ownership record and the
fencing epoch.

## Current shape

One isolate/thread per active cell, plus a pool of stateless Worker
isolates (`CELLD_WORKERS`, round-robin). `env.DO.get(id).fetch()` is a
single universal op — `__do_call` → host `run_do` → the cell's own
isolate (local) or a proxy to the owner (remote). The Worker awaits the
DO call across threads; each cell thread self-polls its own alarm
between jobs. Nodes need no pre-configured cell set: any id activates
its cell on first touch, and a request to a hibernated cell wakes and
restores it at the dispatch boundary.

Two earlier architectures are superseded and kept only as history: the
single-isolate design (Worker + all DOs in one isolate, everything
serial, with a throw-and-retry `__ACTIVATE__` hack that could run a
side-effecting Worker twice on a cold cell), and the blocking
`__remote_fetch` proxy (made async by the [[async-ops]] layer). The
current measured dispatch path — where the round-trip cost actually is,
and why the single core loop is the cap — is
[../designs/do-fast-path.md](../designs/do-fast-path.md).

## Measured concurrency (road-crib, `conc` fixture, 1 s DO sleep)

- 10 requests to **10 different cells → 1032 ms** (parallel — own
  isolates, own threads).
- 10 requests to the **same cell → 10043 ms** (serial — single-writer
  preserved, the DO contract).

Real DO semantics: cross-cell parallelism, per-cell single-writer
serialization. Cross-node routing validated with two processes sharing
one bucket: each node serves its own cells locally and proxies the
other's, with zero cross-contamination between the cells' databases.
Hibernation drops the whole isolate+thread — see [[replication]] for the
per-active-cell RAM this costs.

## Consequences

- Cross-node routing lands at `env.DO.get(id)`, not a separate proxy
  layer. The Worker running on any node is why round-robin ingress works
  ([[global-topology]]).
- A request that never touches a DO is stateless and needs no ownership
  at all — a latent optimisation: pure stateless requests skip the lease.
- Alarms and WebSocket hibernation fire on the DO tier (the owner node),
  independent of which node ran the Worker `fetch`
  ([[websocket-hibernation]]).

## Sources

The DO API contract (`raw/do-docs-2026-07-23/api__base.md`,
`api__namespace.md`, `api__stub.md`); built and measured 2026-07-23
(road-crib, two-node proxy test). Current code:
`celld/crates/celld/{js,main}.rs`, `celld/crates/logic/routing.rs`.
Cross-ref [../designs/do-fast-path.md](../designs/do-fast-path.md)
(measured dispatch path), [[adding-nodes]], [[global-topology]],
[[async-ops]].
