# Fibers: Cloudflare's durable-execution API, and what copying it costs us

**Summary.** The Agents SDK fiber API (`runFiber`/`startFiber`/`stash`/
`onFiberRecovered`) is well-designed and ry is right that we should adopt it
verbatim — it is the third existing standard our interface formulation calls for
(DO API / SQLite / bucket+LTX). Two findings beyond that. First, the doc is a
**confession**: it states that DOs are evicted by Cloudflare's own code pushes
"non-deterministically, 1-2x per day," plus a ~70-140s inactivity timeout and a
hard 15-minute alarm cap. The entire API exists to survive the vendor's
operational schedule, and `keepAlive()` — the prescribed remedy — is precisely
what triggers DO's most expensive meter ([[do-cost-crossover]]). Second, and the
real work item: **copying the API is easy; copying its durability semantics
costs a bucket round-trip.** `stash()` promises synchronous durability that our
architecture does not natively provide.

## What the doc discloses about DO (facts)

Verbatim eviction causes, from the snapshot in `raw/` (see Sources):

1. **Inactivity timeout** — ~70-140 seconds with no incoming requests or open
   WebSockets.
2. **Code updates / runtime restarts** — **non-deterministic, 1-2x per day.**
3. **Alarm handler timeout** — 15 minutes.

On eviction "the upstream HTTP connection (to an LLM provider, an API, a
database) is severed permanently," and in-memory state — "streaming buffers,
partial responses, loop counters" — is lost.

This belongs in [[durable-objects-reliability]] as a stronger exhibit than the
incident page. An outage is an event; **this is the documented steady state.** A
customer's long-running agent has its process destroyed once or twice a day by a
deploy schedule it cannot see, predict, or defer. No self-hosted system needs a
`runFiber` to survive its own operator, because the operator is the customer and
can choose when to restart.

## The pricing trap

`keepAlive()` holds the object resident, and residency is the duration meter:
128 MB × wall-clock, ~**$4.15/cell/month** for an always-alive cell
([[do-cost-crossover]]). The heartbeat also fires an alarm every 30s = ~86,400
alarm invocations/cell/month, each billed as a request (cheap at $0.15/M —
~$0.013/cell/mo — so duration is the real cost, not the alarms).

So the shape of DO's agent story is: the platform evicts aggressively because
hibernation is what makes it cheap; long agent work needs residency; the API to
get residency bills at the highest meter. **DO's pricing is optimally hostile to
exactly the workload the Agents SDK exists to serve.** That is the cleanest
statement of the wedge we have found so far, and it comes from Cloudflare's own
documentation rather than from a critic ([[durable-objects-reliability]] weights
orangecloud as sentiment; this is first-party).

## Adopt the API — and delete its reasons for existing

Every eviction cause above is a _platform_ property, not a _fiber_ property. On
a self-hosted cell:

| DO's constraint                                          | Ours                                            |
| -------------------------------------------------------- | ----------------------------------------------- |
| evicted by vendor code push, 1-2×/day, non-deterministic | operator chooses restart timing                 |
| ~70-140s inactivity eviction                             | `linger` is our knob ([[idle-economics]])       |
| 15-minute alarm handler cap                              | none — the handler is a function in our process |
| `keepAlive()` bills at $4.15/cell/mo                     | free; no duration meter                         |

⇒ The compatibility pitch writes itself: **your Agents SDK code runs unmodified,
and the failure it was written to survive largely stops happening.**
`keepAliveWhile()` becomes a no-op-ish hint rather than a billing decision;
`onFiberRecovered` fires on genuine faults (node death, operator restart, cell
handoff) instead of on Tuesday's deploy.

We must **not** claim cells never evict. Hibernation-is-eviction is our
documented contract too ([[design-a-runtime]]), and lease handoff moves a cell
between nodes. The claim is _operator-controlled, legible_ eviction — the same
distinction as [[regional-pinning]]. Fibers stay necessary; they just fire for
honest reasons.

## The real problem: `stash()` durability

> "`ctx.stash(data)` writes to SQLite **synchronously. There is no async gap
> between 'I decided to save' and 'it is saved.'** If eviction happens after
> `stash()` returns, the data is guaranteed to be in SQLite."

That guarantee is free for DO because storage is co-located with the object on
one machine — the SQLite write _is_ the durable write. **For us it is not.**
Local SQLite is a cache; the bucket is truth ([[regional-pinning]]); LTX
replication is asynchronous and batched (DO's own backend batches at 16MB/10s,
per [[durable-objects-reliability]]). So a node that dies in the window between
`stash()` returning and the next LTX flush loses the snapshot — and the fiber
recovers on another node from a _stale_ checkpoint.

This is the single most important semantic mismatch in copying the API, and it
generalises: **any DO API that promises synchronous durability costs us a bucket
round-trip (~20-30ms) to honour.** Options, none free:

1. **Flush-on-stash.** `stash()` forces an LTX sync before returning. Honest,
   matches DO's contract exactly, ~20-30ms per checkpoint. Fine for the
   documented use (checkpointing between expensive steps — an LLM call dwarfs
   30ms); ruinous if someone stashes in a tight loop.
2. **Bounded-staleness stash, documented.** Return immediately; durability =
   last flush; publish the RPO window. Cheap, fast, and a _different guarantee
   than the API says_ — which is exactly the kind of quiet divergence that
   destroys trust in a compatibility claim.
3. **Both, explicitly**: default flush-on-stash (correct by default), with
   `stash(data, { sync: false })` for callers who want speed and accept a
   window.

**Recommend 3, defaulting to correct.** Whatever we choose must be _stated_, not
discovered — and it is precisely what the M0 exactly-once simulation should
assert ([[deterministic-sim-testing]]): kill the node between `stash()` return
and flush, then verify what `onFiberRecovered` sees.

Note the cost model works in our favour here even so: flush-on-stash is a couple
of bucket PUTs, on the order of $0.005/1k ([[idle-economics]]) — we pay
milliseconds and fractions of a cent where DO pays nothing, but DO pays
$4.15/mo/cell for the residency that makes the fiber possible at all.

## Other API details worth keeping

- **The lambda is gone on recovery** — only name + snapshot survive; recovery
  logic must live in `onFiberRecovered`. This is a _deliberate_ rejection of
  Temporal-style deterministic replay, and it is the right call for agent work
  (LLM calls are not replayable anyway). It also means we do not need a replay
  engine — a large scope saving, and it aligns with
  workflows-as-userland-library ([[design-a-runtime]]).
- **No automatic retries.** Policy belongs to the app.
- **Two recovery paths**: request→`onStart()` (primary) and persisted alarm
  (fallback). The doc calls the alarm path "critical for background agents that
  have no incoming client connections" — i.e. the ambient-agent case, which is
  our target ([[agent-state-market]]). Our wake system serves this path —
  durable wake entries plus the per-fleet advisory in-engine waker, shipped
  and on by default ([[alarms]]) — and it is load-bearing for fiber
  recovery, not just for user alarms.
- **`startFiber` idempotency keys** give exactly-once _acceptance_ (dedupe on
  webhook redelivery) as distinct from exactly-once execution. Our CAS lease
  gives the second; this API is the ergonomic surface for the first.
- **Sub-agents share the parent's single alarm slot** — a workaround for the
  one-alarm-per-object contract. Cells keep that contract for conformance
  ([[alarms]]), so the SDK's slot-sharing pattern ports unchanged.
- Table name `cf_agents_runs` — if we are schema-compatible as well as
  API-compatible, a DO SQLite export could be imported into a cell. Worth
  checking as a migration story; not yet investigated.

## Consequences for v2 (inference)

- **Adopt the fiber API verbatim** as the third standard surface. It is good
  design, it is the thing agent developers will already know, and compatibility
  is the migration path off DO.
- **Decide and document `stash()` durability before implementing it.** Default
  to flush-on-stash; expose an opt-out; simulate the crash window in M0.
- The waker is on the fiber-recovery critical path; it shipped with alarm
  wake ([[alarms]]), so alarm-path recovery works for hibernated cells.
- Add the 1-2×/day eviction disclosure to the DO positioning material. It is
  first-party, checkable, and more damaging than any third-party review.
- **Open**: does the Agents SDK's `Agent` class have a documented storage/DO
  interface we can implement against, or would we be reimplementing the whole
  `agents` package? That determines whether "exactly use their API" is a thin
  adapter or a large surface. Not yet researched.

## Sources

`raw/2026-06-16-cf-agents-durable-execution-fibers.md` (Cloudflare Agents SDK,
"Durable execution with fibers", page updated 2026-06-16, fetched 2026-07-22).
Cost figures from [[do-cost-crossover]]. All positioning conclusions are
inference.


