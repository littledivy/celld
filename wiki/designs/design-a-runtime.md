# Design A — celld: the bucket-native cell runtime

One sentence: a single Rust binary that turns N stateless machines and one
S3-compatible bucket into a fleet of addressable, exactly-once, durable JS/TS
actors ("cells"), self-hosted or hosted, with the bucket as the sole source of
truth for data AND ownership.

## Shape

```
                 ┌──────────── bucket ────────────┐
                 │ tenants/<t>/cells/<id>/         │
                 │   own.json      (CAS, epoch)    │
                 │   ltx/...       (litestream)    │
                 │ nodes/<node>.json (lease, TTL)  │
                 └────────────▲───────────────────┘
         CAS + LTX only      │      no node↔node coordination
   ┌─────────────────────────┼─────────────────────────┐
celld (node 1)          celld (node 2)            celld (node N)
├ gateway (HTTP/WS)     ...                       ...
├ lifecycle core (sans-IO state machines)
├ V8 isolates (raw rusty_v8), 1/cell, evictable
├ local NVMe: <cell>.db (SQLite)
└ litestream sidecar: directory replication → bucket
```

## Mechanics

- **Node lease**: one CAS'd object per node, TTL ~30s, heartbeat- renewed. Cost:
  ~$0.43/node/mo on S3 Standard — economics per [[object-storage-cas]]; per-cell
  renewal is banned by design.
- **Cell ownership record** (`own.json`): written ONCE per acquisition via CAS;
  `{node, epoch, lease_key}`. Liveness derived: owner alive ⟺ its node lease is
  fresh. Takeover = CAS with epoch+1. Epoch is the fencing token.
- **Fencing extends to the data path** (SlateDB lesson): the litestream replica
  path embeds the epoch (`.../ltx/e<epoch>/`). ~~litestream's own native lease
  (v0.5.8+) guards the destination as a second, independent layer.~~ **CORRECTED
  2026-07-23 by measurement (`p0/P0C-FENCING.md`): litestream's Leaser is dead
  code in the daemon** — `NewLeaser()` is called only from its own test, nothing
  in `replica.go`/`db.go`/`cmd/` constructs one, and there is no YAML key to
  enable it. **There is no second layer.** Epoch-in-prefix is the ONLY fencing
  mechanism and is therefore correctness-critical: measured, two writers sharing
  a prefix silently lose one writer's committed data while passing
  `integrity_check`; with epoch prefixes the zombie is fully isolated and no
  committed write is lost.
- **Activation**: request hits any node → GET own.json → owner fresh?
  proxy/redirect : CAS-take (epoch++) → litestream restore (LTX, ~dozen objects)
  → spawn isolate → serve. No consistent hashing; routing-hint cache is a later
  optimization, never correctness.
- **Hibernation** = eviction ([[isolate-multitenancy]]): idle isolate destroyed;
  SQLite stays on NVMe (warm) and in bucket (cold); ownership retained while
  node lives. Wake: context from V8 snapshot (<5ms) + open DB.
  In-memory-state-lost is an explicit, documented contract (DO's lesson).
  Target: 10k+ hibernated cells per node (a TARGET, never measured — and every
  cost claim scales with it, [[do-cost-crossover]]).
- **Release: one mechanism, three triggers** (added 2026-07-22). Dropping
  ownership is a single code path, already required for clean shutdown, driven
  by: **time** (`linger` — ∞ sticky / 30-60s / 0 for zero idle footprint,
  [[idle-economics]]); **pressure** (an overloaded node sheds its LRU cells;
  coarse load is published in the node lease object it already rewrites every
  30s — this is the fix for "a new node absorbs no existing load",
  [[adding-nodes]]); **version** (a cell running the wrong bundle is released at
  its next safe point, [[deployments]]). Released cells are re-acquired on
  demand, which under geo-DNS naturally lands them on the nearest node with
  capacity — locality for free, and the reason consistent hashing would be a
  regression ([[global-topology]]).
- **Takeover restores by scan, never by epoch arithmetic** (added 2026-07-23,
  measured): a node claims epoch N+1 in `own.json` _before_ it has written any
  data at that epoch, so "restore from epoch N" is wrong — a crash between
  claiming and the first write leaves the claimed prefix empty. **Restore from
  the highest epoch prefix that actually contains objects** (one LIST per
  takeover). Recovering data from a `last_durable_epoch` field in `own.json`
  instead has a write-then-crash race; the scan does not (`p0/P0C-FENCING.md`
  Finding 5).
- **Alarms: claim durably before running, at your epoch** (added 2026-07-23,
  simulated): before an alarm's handler runs, write its completion record with
  create-if-absent at the current epoch; run only if the claim lands and the
  epoch is still held. A fenced node's claim is rejected, so its handler never
  runs. This is the opposite of v1's run-then-reconcile, which double-fired on
  takeover ([[v1-failure-modes]] class 5). **The guarantee is DO's:
  at-least-once execution, no cross-node/cross-epoch duplication** — the current
  owner MAY retry on failure and exposes `retryCount`/`isRetry`, matching the
  documented contract (`raw/do-docs-2026-07-23/api__alarms.md`). Claim-then-run
  provides the cross-node bound; per-owner retry sits on top
  (`p0/P0F-SIMULATION.md`).
- **WebSocket ownership lives in the gateway, not the isolate** (added
  2026-07-23): a hibernatable socket must survive isolate eviction, and a
  destroyed V8 isolate cannot hold a TCP connection. The gateway owns the
  socket, its ≤2 KB attachment and its tags; on message arrival it wakes the
  isolate and dispatches to a class-level `webSocketMessage` handler with a
  proxy socket. On takeover, sockets do not move — drop-and-reconnect (clients
  already reconnect). This is what makes the reconnect storm demand-paced
  ([[websocket-hibernation]]).
- **Region homing** (added 2026-07-22): for multi-region, the cell ID carries
  its region (`tok_…`) and each region has its own bucket. **Acquisition is only
  legal for cells homed to this node's bucket** — a hard precondition in the
  activation state machine, because the naive fall-through ("no own.json ⇒
  acquire") would create a second empty cell in the wrong region and diverge
  silently ([[global-topology]]).
- **Deploy** (added 2026-07-22): a versioned bundle written to the bucket
  (`deploy/<version>/`) plus a CAS'd pointer with rollout state; nodes resolve a
  cell's target version on activation via a stable hash of the cell ID. Modes:
  `--now` / `--drain` / `--canary N%`. Red/green is impossible for singletons;
  this is canary-by-population ([[deployments]]).
- **Alarms** (built 2026-07-25, [[alarms]]): truth in the cell's SQLite;
  durable `wake/<minute>/<cell>` entries commit with truth replication; the
  owner's in-memory heap fires owned cells. Orphans are found by a
  per-fleet advisory waker doing an O(due) LIST of the time-bucketed index
  per tick — NOT the O(cells) ownership scan this page originally
  sketched, which was rejected (cost shape, and own.json cannot carry
  alarm state without a hot-path PUT). Workflows = userland TS library
  over alarms (v1's workflow API ports over).
- **In-cell API (frozen small)**: `cell.id`, `cell.db` (SQLite),
  `cell.request/ws` handlers, `cell.alarm`, `fetch` (egress-scoped), timers.
  Nothing else. Agent "computers" (fs/bash) are userland JS over SQLite
  ([[agent-tooling-signals]]), not runtime API.
- **Client SDK (TS)**: `cells.get(id).fetch()/ws()/schedule()`. The stateless
  tier is the customer's existing app. No static hosting, no Host-header
  tenancy.
- **Checkpoint/fork**: `cells fork <id> <new-id>` — LTX PITR + branch.
  First-class, CLI + SDK. The agent killer feature DO lacks.
- **Tenancy**: ~~tenant = OS process + cgroup + seccomp; isolates within a
  tenant share it. Per-tenant bucket prefix = quota/billing unit. Spend caps
  default-on (anti-$34k).~~ **Superseded 2026-07-22 — single tenant.** Operator
  and tenant are the same party, so the process/cgroup/seccomp tier, quotas and
  spend caps are all deleted, and isolate escape leaves the risk register.
  Isolates are kept for density only. Retain the tenant-prefixed bucket layout
  anyway (closed but unlocked) ([[product-shape]]).
- **DST**: lifecycle core is sans-IO over a CAS-KV trait + clock trait;
  simulator with 412/409 races, ABA ETags, skew, crashes at every await
  ([[deterministic-sim-testing]]). Public harness; seeds in bug reports.

## What it is NOT (permanent)

No stateless request tier, static hosting, deploy pipeline, image building,
autoscaler, service mesh, npm-compat-in-cell, gossip. Local dev = same binary,
same protocol, `file://` store backend passing the same conformance suite
(answer to MinIO's death).

## Dependencies and risks

- litestream sidecar (Go) for replication: wildcard mode stable, but the restore
  path has an open data-loss issue cluster ([[litestream-05]]) → always run
  built-in post-restore integrity check; pin versions; keep LTX-reader-in-Rust
  as a hedge (litepages exists; spec is small).
- raw `rusty_v8`: stable, 4-week Chrome cadence — a patch treadmill we must
  staff (agents can automate the bumps). `deno_core` is reference material, not
  the runtime.
- ~~V8 isolate ≠ hard boundary: tenant-process + seccomp is the floor; hosted
  multi-tenant for FREE tiers may need cordons later.~~ **Retired 2026-07-22**
  by single tenancy ([[product-shape]]).
- Biggest schedule risk: the isolate host (eviction, WS proxying through
  hibernation, ~~egress scoping~~) — runtime work, not distributed-systems work.
  Reduced 2026-07-22: egress scoping and tenant-process supervision leave the
  critical path entirely.
- **New risk (2026-07-22)**: `agents`-package compatibility scope is unknown —
  thin adapter or reimplementation? It gates both the migration promise
  ([[do-migration]]) and wrangler deploys ([[deployments]]). Highest-value open
  research item.

## Effort (agent-built)

Crates: `store` (CAS trait + S3/file impls + conformance), `core` (state
machines), `sim`, `host` (raw `rusty_v8`), `gateway`, `celld` (bin), `sdk` (TS),
`cli`. Core+sim are pure logic — ideal agent/DST territory. Estimate: core+sim
weeks; MVP single-node 1-2 months; multi-node + SDK + fork ~3 months of
agent-driven work with human review on state machines and API surface. Target
≤15k LoC Rust for everything except tests/sim.

