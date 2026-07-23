# `agents` compatibility survey — thin adapter or reimplementation?

Closes the open item flagged repeatedly in
[`../wiki/design-principles.md`](../wiki/design-principles.md) (open tensions),
[`../wiki/do-migration.md`](../wiki/do-migration.md) and
[`../wiki/durable-execution-fibers.md`](../wiki/durable-execution-fibers.md).

Surveyed: `cloudflare/agents` **0.19.0** (HEAD, 2026-07-23) and its runtime
dependency `partyserver` **0.5.8**.

## Answer: thin adapter — the surface is ~25 APIs

`packages/agents` is **319 TypeScript files, 128,898 lines**. Essentially all of
it is userland TypeScript that runs _on top of_ the Durable Objects platform.
The platform surface it actually consumes is small and enumerable:

### Storage

| API                                     | uses |
| --------------------------------------- | ---- |
| `ctx.storage` (namespace)               | 130  |
| `ctx.storage.sql.exec`                  | 55   |
| `ctx.storage.transactionSync`           | 6    |
| `ctx.storage.get / put / list / delete` | ~11  |

### Alarms

| API                                     | uses       |
| --------------------------------------- | ---------- |
| `setAlarm` / `getAlarm` / `deleteAlarm` | 9 / 12 / 8 |

### Identity

| API            | uses |
| -------------- | ---- |
| `idFromName`   | 46   |
| `newUniqueId`  | 27   |
| `idFromString` | 1    |
| `ctx.id`       | 2    |

### Concurrency / lifecycle

| API                     | uses                              |
| ----------------------- | --------------------------------- |
| `blockConcurrencyWhile` | 5 (2 in agents, 3 in partyserver) |
| `ctx.waitUntil`         | 5                                 |
| `ctx.abort`             | 1                                 |

### WebSocket hibernation — all of it inside `partyserver`

| API                                                               | uses      |
| ----------------------------------------------------------------- | --------- |
| `serializeAttachment` / `deserializeAttachment`                   | 12 / 12   |
| `getWebSockets`                                                   | 7         |
| `acceptWebSocket`                                                 | 5         |
| `webSocketMessage` / `webSocketClose` / `webSocketError` handlers | 6 / 6 / 6 |

### Module `cloudflare:workers` (77 imports)

`env` (53), `exports` (17), `RpcTarget` (3), `WorkflowEntrypoint` (1), plus the
`DurableObject` base class.

## What this means

**The 129k lines are not the work — the ~25 APIs are.** Implement those and the
entire `agents` package, including the fiber/durable-execution machinery
([`../wiki/durable-execution-fibers.md`](../wiki/durable-execution-fibers.md)),
runs unmodified as userland code. That is the "thin adapter" answer, and it is
the good outcome for both [`../wiki/do-migration.md`](../wiki/do-migration.md)
and the wrangler story (whose own surface measured at just 9 endpoints, G0.7).

**But "thin" is not "easy."** The list includes exactly the semantically subtle
APIs previously flagged as the real risk:

- `blockConcurrencyWhile` — input-gate semantics
- WebSocket hibernation — attachment serialisation across eviction, and the
  contract that a hibernated socket survives the isolate
- alarm scheduling and retry behaviour
- `transactionSync` — synchronous transaction semantics over SQLite

These fail as _heisenbugs in ported code_, not as clean errors, which is why
running the package's own test suite against a real implementation remains the
gate (PLAN.md G4.1) rather than this survey.

**`RpcTarget` is on the list**, so RPC is in scope, not just `fetch`.

## Revised scope estimate

| item                   | was                                  | now                                            |
| ---------------------- | ------------------------------------ | ---------------------------------------------- |
| `agents` compatibility | unknown; possibly a reimplementation | **~25 platform APIs behind a frozen contract** |
| wrangler compatibility | unknown; the legacy leak bug         | **9 endpoints, 1 doing real work** (G0.7)      |

The DO-compatibility surface is now **fully enumerated** for the first time, on
both the runtime and tooling sides. Neither is a research project.

## Method

```sh
git clone --depth 1 https://github.com/cloudflare/agents.git
cd packages/agents && grep -rhoE '<api pattern>' src --include=*.ts | sort | uniq -c
npm pack partyserver && grep -rhoE '<api pattern>' package/dist
```

Counts are call sites, not distinct code paths, and cover `packages/agents` plus
`partyserver`'s distributed build. Other packages in the monorepo (`ai-chat`,
`codemode`, `hono-agents`, …) were not surveyed and may add surface.
