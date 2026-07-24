<!--
source:
https://developers.cloudflare.com/agents/runtime/execution/durable-execution/
fetched: 2026-07-22 (curl + lynx -dump; nav chrome stripped)
page last updated: Jun 16, 2026
-->

# Durable execution with fibers (Cloudflare Agents SDK)

`runFiber()` registers a task in SQLite, keeps the agent alive during execution,
lets you checkpoint intermediate state with `stash()`, and calls
`onFiberRecovered()` on the next activation if the agent was evicted mid-task.

Use `startFiber()` when a caller needs to durably accept background work, return
quickly, safely dedupe retries, inspect status later, or cancel a running job.

## Why fibers exist

Durable Objects get evicted for three reasons:

1. **Inactivity timeout** — ~70-140 seconds with no incoming requests or open
   WebSockets
2. **Code updates / runtime restarts** — non-deterministic, 1-2x per day
3. **Alarm handler timeout** — 15 minutes

When eviction happens mid-work, the upstream HTTP connection (to an LLM
provider, an API, a database) is severed permanently. In-memory state —
streaming buffers, partial responses, loop counters — is lost. Multi-turn agent
loops lose their position entirely.

`keepAlive()` reduces the chance of eviction. `runFiber()` makes eviction
survivable.

For work that should run independently of the agent with per-step retries and
multi-step orchestration, use Workflows instead. Fibers are for work that is
part of the agent's own execution.

## keepAlive

Prevents idle eviction by creating a 30-second alarm heartbeat that resets the
inactivity timer.

```ts
class Agent {
  keepAlive(): Promise<() => void>;
  keepAliveWhile<T>(fn: () => Promise<T>): Promise<T>;
}
```

`keepAliveWhile()` is recommended — runs an async fn and cleans up the heartbeat
when it completes or throws. `keepAlive()` returns a disposer; always call it,
otherwise the heartbeat continues indefinitely.

While any keepAlive ref is held, an alarm fires every 30 seconds that resets the
inactivity timer. When all disposers are called, alarms stop and the DO can go
idle naturally. The heartbeat is invisible to `listSchedules()` — no schedule
rows are created. The alarm system multiplexes all schedules and the keepAlive
heartbeat through a single alarm slot.

Default interval 30s (inactivity timeout is ~70-140s, so this gives comfortable
margin). Override: `static options = { keepAliveIntervalMs: 2_000 }`.

### keepAlive vs runFiber

keepAlive prevents eviction but does nothing about recovery. If the agent is
evicted despite the heartbeat (code update, alarm timeout, resource limit), any
in-progress work is lost. runFiber calls keepAlive internally and persists the
work in SQLite so it can be recovered.

| Scenario                                         | Use                         |
| ------------------------------------------------ | --------------------------- |
| Waiting on a slow API call                       | `keepAlive()`               |
| Streaming an LLM response (via AIChatAgent)      | Automatic (built in)        |
| Multi-step computation with intermediate results | `runFiber()`                |
| Background research loop that takes 10+ minutes  | `runFiber()` with `stash()` |
| Webhook job that must be accepted exactly once   | `startFiber()`              |

## API surface

```ts
class Agent {
  runFiber<T>(name: string, fn: (ctx: FiberContext) => Promise<T>): Promise<T>;
  startFiber(
    name: string,
    fn: (ctx: FiberContext) => Promise<void>,
    options?: StartFiberOptions,
  ): Promise<StartFiberResult>;
  inspectFiber(fiberId: string): Promise<FiberInspection | null>;
  inspectFiberByKey(idempotencyKey: string): Promise<FiberInspection | null>;
  listFibers(options?: ListFibersOptions): Promise<FiberInspection[]>;
  cancelFiber(fiberId: string, reason?: string): Promise<boolean>;
  cancelFiberByKey(idempotencyKey: string, reason?: string): Promise<boolean>;
  deleteFibers(options?: DeleteFibersOptions): Promise<number>;
  resolveFiber(fiberId: string, result: FiberRecoveryResult): Promise<boolean>;
  stash(data: unknown): void;
  onFiberRecovered(
    ctx: FiberRecoveryContext,
  ): Promise<void | FiberRecoveryResult>;
}

type FiberContext = {
  id: string;
  signal: AbortSignal;
  stash(data: unknown): void;
  snapshot: unknown | null;
};

type FiberStatus =
  | "pending"
  | "running"
  | "completed"
  | "aborted"
  | "interrupted"
  | "error";

type FiberRecoveryContext = {
  id: string;
  name: string;
  status?: FiberStatus;
  idempotencyKey?: string;
  metadata?: Record<string, unknown> | null;
  snapshot: unknown | null;
  createdAt: number;
  recoveryReason: "interrupted";
};
```

## Lifecycle

Normal execution: persist recovery metadata → `keepAlive()` heartbeat starts →
execute `fn(ctx)` (each `ctx.stash(data)` persists a snapshot) → delete recovery
metadata → heartbeat stops → return result.

Eviction and recovery — on next activation, either:

- Request/connection → `onStart()` → check for orphaned fibers **[primary
  path]**, or
- Persisted alarm fires → housekeeping check **[fallback path]**

Then: load interrupted fibers from storage; for each, parse snapshot from JSON,
call `onFiberRecovered(ctx)`, delete recovery metadata after successful
recovery. If `onFiberRecovered` calls `runFiber()` again → new fiber, normal
execution.

Both recovery paths call the same hook. **The alarm path is critical for
background agents that have no incoming client connections** — the persisted
alarm wakes the agent on its own.

Error during execution: `fn(ctx)` throws → DELETE row from `cf_agents_runs` →
keepAlive dispose → error propagates to caller. **No automatic retries.**
Recovery logic belongs in `onFiberRecovered`.

## Sub-agents

Fibers work inside sub-agents; the fiber row and snapshots are stored in the
sub-agent's own SQLite database, and `onFiberRecovered()` runs with the
sub-agent as `this`. Sub-agents do not have independent alarm slots, so the
top-level parent owns the physical heartbeat and routes recovery checks back
into the owning sub-agent.

## Inline vs fire-and-forget

If the DO is evicted during an inline `await`, the caller is gone. On recovery,
`onFiberRecovered` fires — it cannot return a result to the original caller.
"This is the inherent limitation of durable execution across process
boundaries."

## startFiber

Stores a retained fiber record before the callback runs, then starts the
callback in the background using the same keep-alive and recovery machinery.

```ts
const receipt = await this.startFiber("reply-to-webhook", async (ctx) => {
  ctx.stash({ webhookId, threadId });
  await postReply(threadId);
}, {
  idempotencyKey: `webhook:${webhookId}`,
  metadata: { threadId },
});
if (!receipt.accepted) { /* already accepted by an earlier delivery */ }
```

Returns after the work is durably accepted; pass `waitForCompletion: true` to
remain open until terminal status. Duplicate calls with the same idempotency key
join an active in-memory execution when possible, then return the retained
status with `accepted: false`. It is "a durable acceptance API, not a
value-return API" — it returns managed fiber status, not the callback's result.

Cancellation is cooperative: `cancelFiber()` records an aborted terminal state
and aborts `ctx.signal` if running in the current isolate. Callbacks should
check `ctx.signal.aborted` around expensive work and before visible side
effects.

`deleteFibers()` by default deletes settled completed/error/aborted rows; it
does not delete `interrupted` rows unless explicitly passed, because those often
need inspection or manual resolution.

## Checkpoints with stash

`ctx.stash(data)` writes to SQLite **synchronously. There is no async gap
between "I decided to save" and "it is saved."** If eviction happens after
`stash()` returns, the data is guaranteed to be in SQLite.

Each call **fully replaces** the previous snapshot — it is not a merge.

`this.stash()` uses AsyncLocalStorage to find the currently executing fiber (so
it works with concurrent fibers); `ctx.stash()` closes over the fiber ID
directly. `this.stash()` throws if called outside a `runFiber` callback.

## Recovery

Override `onFiberRecovered` to handle interrupted fibers. Default implementation
logs a warning and deletes the row.

Key points:

- **The original lambda is gone.** On recovery you only have the name and
  snapshot. The lambda cannot be serialized — recovery logic must be in the
  hook.
- Unmanaged `runFiber()` rows are deleted after the hook returns successfully.
- Returning `undefined` keeps a managed fiber `interrupted`. Throwing leaves it
  interrupted and records the recovery error. Terminal managed fibers such as
  `aborted` are not recovered again.
- `resolveFiber()` only updates managed fibers currently `interrupted`; returns
  false for pending, running, or already-terminal rows.


