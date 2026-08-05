# Design A — celld: the bucket-native cell runtime

> **The founding design (2026-07), kept as the record.** What shipped
> follows this page's shape with one large amendment: the litestream
> sidecar architecture drawn below was superseded by the in-process
> `celld/crates/ltx` replicator and the RPO=0 output gate
> ([rpo-zero](rpo-zero.md)) — replication is event-driven on commit, and a
> write is acked only when durable, neither of which a polling sidecar
> could do.

One sentence: a single Rust binary that turns N stateless machines and one
S3-compatible bucket into a fleet of addressable, exactly-once, durable
JS/TS actors ("cells"), self-hosted or hosted, with the bucket as the sole
source of truth for data AND ownership.

```
                 ┌──────────── bucket ────────────┐
                 │ tenants/<t>/cells/<id>/         │
                 │   own.json      (CAS, epoch)    │
                 │   ltx/...       (replication)   │
                 │ nodes/<node>.json (lease, TTL)  │
                 └────────────▲───────────────────┘
         CAS + LTX only      │      no node↔node coordination
   ┌─────────────────────────┼─────────────────────────┐
celld (node 1)          celld (node 2)            celld (node N)
├ gateway (HTTP/WS)     ...                       ...
├ lifecycle core (sans-IO state machines)
├ V8 isolates (raw rusty_v8), 1/cell, evictable
├ local NVMe: <cell>.db (SQLite)
└ replication → bucket   (shipped in-process: crates/ltx)
```

## Mechanics that survived (with their hard-won corrections)

- **Node lease**: one CAS'd object per node, TTL ~30s, heartbeat-renewed
  (~$0.43/node/mo on S3 Standard, [[ownership]]); per-cell renewal banned by
  design. **Cell ownership** (`own.json`): written once per acquisition via
  CAS; liveness derived from the node lease; takeover = CAS with epoch+1;
  the epoch is the fencing token.
- **Fencing extends to the data path, and epoch-in-prefix is the ONLY
  layer** (measured, `p0/P0C-FENCING.md`, 2026-07-23): the replica path
  embeds the epoch (`.../ltx/e<epoch>/`). The assumed second layer —
  litestream's native Leaser — turned out to be dead code in the daemon
  (constructed only from its own test, no YAML key). Two writers sharing a
  prefix silently lose one writer's committed data while passing
  `integrity_check`; with epoch prefixes the zombie is fully isolated.
- **Takeover restores by scan, never by epoch arithmetic** (measured): a
  node claims epoch N+1 *before* writing any data at it, so "restore from
  N" breaks on a crash between claim and first write. Restore from the
  highest epoch prefix that actually contains objects; a
  `last_durable_epoch` field has a write-then-crash race the scan does not.
- **Alarms: claim durably before running, at your epoch** (simulated):
  the opposite of v1's run-then-reconcile, which double-fired on takeover.
  Guarantee is DO's — at-least-once, no cross-node/cross-epoch duplication.
  Truth lives in the cell's SQLite; durable `wake/<minute>/<cell>` entries;
  O(due) waker — never the O(cells) ownership scan this page originally
  sketched (rejected on cost shape).
- **Hibernation = eviction**; SQLite stays warm on NVMe and cold in the
  bucket. In-memory-state-lost is an explicit documented contract.
- **Release: one mechanism, three triggers** — time (linger), pressure (an
  overloaded node sheds LRU cells; coarse load rides the node lease it
  already rewrites), version (wrong bundle released at next safe point).
  Re-acquisition on demand lands cells near demand — locality for free, and
  the reason consistent hashing would be a regression.
- **WebSocket ownership lives in the gateway, not the isolate**: a
  hibernatable socket must survive isolate eviction. On takeover sockets
  drop-and-reconnect; the reconnect storm is demand-paced.
- **Region homing**: the cell ID carries its region, one bucket per region,
  and acquisition is only legal for cells homed to this node's bucket — the
  naive fall-through would create a second empty cell in the wrong region
  and diverge silently.
- **Single tenant** (2026-07-22 supersession): operator and tenant are the
  same party, so the process/cgroup/seccomp tier, quotas and spend caps
  were deleted; isolates are kept for density only.
- **In-cell API frozen small**; checkpoint/fork (`cells fork` — LTX PITR +
  branch) as the agent killer feature DO lacks; DST with sans-IO core over
  CAS-KV + clock traits, seeds in bug reports.

## What it is NOT (permanent)

No stateless request tier, static hosting*, deploy pipeline, image
building, autoscaler, service mesh, npm-compat-in-cell, gossip. Local dev =
same binary, same protocol, `file://` store backend passing the same
conformance suite. (*Narrowly revised later: co-deployed immutable assets
as deployment artifacts — [static-assets](static-assets.md).)

## Risks as originally scored

The litestream dependency (restore-issue cluster; mitigated then by pinned
versions and post-restore integrity checks, resolved for good by owning the
write path in `crates/ltx`); the rusty_v8 4-week patch treadmill (staffed
by agents); the isolate host as the schedule risk (runtime work, not
distributed-systems work); and `agents`-package compatibility scope as the
highest-value open research item. Original estimate: core+sim in weeks, MVP
single-node 1-2 months, multi-node + SDK + fork ~3 months agent-driven,
≤15k LoC Rust excluding tests/sim.
