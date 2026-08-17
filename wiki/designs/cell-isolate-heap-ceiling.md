# A cell above its isolate heap serves nothing

celld#41, found during the WebSocket load tests for #26.

## What was measured

A cell holds 50,000 hibernatable WebSocket clients and works. At 100,000 it
stops serving, and every request comes back 500 with

```
{"error":"internal_error","phase":"append_tail",
 "detail":"result set is too large to fit in memory"}
```

The failing query was
`SELECT sequence, checksum FROM messages ORDER BY sequence DESC LIMIT 1` over a
40 KB database. It returns one row. No result set was large.

`ops/aws-dev/results/ws50k`, `ws100k-clean` and `ws100k-heap512` hold the
summaries. The same workload passes at 100,000 clients with
`CELLD_V8_HEAP_LIMIT_MB=512`, with no errors and unchanged connect latency, so
the heap limit is the cause and not a correlate.

The `phase` in that body is the load app's own wrapper
(`tests/lab/chatroom/index.js`). celld contributed the `detail` only.

## Why the message was wrong

The guard in `harness.js toArray()` asks `__heap_limit_excessively_exceeded()`,
which reads a flag on the isolate. It never measures the result. It fires for a
one-row query whenever the isolate is already over its limit, so the message
accused SQL and storage, and the investigation went there for an hour.

celld now names the heap and points at `CELLD_V8_HEAP_LIMIT_MB`. **This
diverges from workerd**, which throws `result set is too large to fit in
memory`. The divergence is recorded in
`tests/workerd/cpp-ports/sql-toarray-oom-cases.md`, and the corpus asserts the
new text. Workerd can afford its message because it discards the isolate; a
cell that keeps serving has to explain itself.

Both divergences — this message and the refused accept below — also reach
`celld/docs/cloudflare-compat.md`. The ports ledger and this file do not ship,
and an app author who calls `acceptWebSocket()` needs to read somewhere that it
can now throw.

## Why the state outlived the load

`near_heap_limit` latched `excessively_exceeded` and nothing ever cleared it.
The cell still answered 500 with no clients connected and twelve minutes of
idle time, and only a restart of the process fixed it. The durable data was
never involved — the fault was isolate-scoped.

`WorkerIsolate::recover_heap` now re-reads the flag against the heap at the
start of each turn, before any JS runs, and lifts condemnation under 75% of the
limit. It also restores the limit that the near-limit callback raised, by
removing and re-adding the callback with the original figure. The flag is not
re-read inside a turn, because a handler must not see the isolate recover
halfway through; another cell's turn on the same isolate can lift it in
between, which only ever widens what a handler may do.

## Why the reading needed a collection

The first cut of `recover_heap` read `used_heap_size()` and stopped there, and
that would not have fixed the reported cell. V8 collects as it approaches the
limit and then stops. The 100,000 sockets that condemned the isolate become
garbage the moment the peers leave, but an idle cell allocates nothing, so
nothing triggers a collection and the heap keeps reading full. The measurement
would have described the dead heap for as long as the cell stayed quiet — the
twelve idle minutes, exactly.

So a reading still over the share buys one `low_memory_notification()`, a full
collection, and a second reading. `HEAP_GC_NUDGE_INTERVAL` (one second) bounds
that cost, because a condemned cell under load begins many turns each second
and a full collection of a 128 MB heap is tens of milliseconds. The rate limit
is a rate limit and not a one-shot on purpose: the load can still be live at
the first reading and gone by the second, so a single attempt for each
condemnation would leave the cell wedged in exactly the case that matters.

`heap_limit_condemnation_lifts_through_a_dead_heap` covers this. It fills the
heap over the recovery share, drops the reference, condemns the isolate, and
asserts the next turn serves. Without the forced collection that test fails,
which is the point of it.

## Why the cell now refuses a socket

A cell that accepts 100,000 sockets and answers none of them is worse than a
cell that carries what it can. `acceptWebSocket` asks
`__heap_over_admission_share()` and throws at 90% of the limit, because a
hibernatable socket is state the cell holds until the peer leaves. The
refusal reaches the caller as a failed handler, which is a signal the app and
the load balancer can act on; accepting and dying silently is not.

The share sits under the near-limit callback on purpose: the callback fires
when the isolate no longer works, and this refuses one socket while it still
does.

## What is still open

The near-limit callback extends the current limit by 16 MB each time it fires,
and repeated firing extends it repeatedly. That is what keeps V8 off its
process-fatal OOM path, so it was left alone here — capping the extension
risks aborting the process, which is worse than one wedged cell. It needs a
measurement of its own.

Neither the node nor the fleet knows about isolate heap pressure. celld sheds
on the memory the cells hold, and an isolate at 90% of a 128 MB heap can sit
inside a node that reports no pressure at all. Refusing the socket is a
per-isolate answer to what may deserve a placement answer.
