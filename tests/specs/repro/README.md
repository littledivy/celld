# External-consistency reproduction

The empirical counterpart to `EscapedSurvives` in `../CelldPersistence.tla`, run against a real
`celld` binary and a mock S3.

```sh
cargo build -p celld
npm i -g esbuild          # celld deploy needs it for Worker code
./repro.sh
```

## What it does

`extconsist/index.js` commits a durable write and then performs an outbound side effect — the shape
of "charge the card after recording that we charged it":

```js
await this.state.storage.put("charged", "yes");
await fetch(sink + "/charge", { method: "POST", body: "charge-1" });
return new Response("charged");
```

`mocks3.py` is a small S3 test double with real conditional-write semantics (`If-None-Match: *` and
`If-Match: "<etag>"`, the two celld's compare-and-swap depends on), plus a fault knob:
`POST /__control/stall_match` hangs every PUT whose key contains a given substring. The run stalls
`/ltx/`, so replication — and therefore durability — can never complete.

`sink.py` is the third party. It records every side effect it observes.

## Observed result

```
5. one request: storage.put('charged') then fetch(sink)
   http_code=500 time=10.45s

6. did the third party observe the side effect?
   YES -- 1786014237.611 /charge charge-1

7. is the write durable?
   (none -- nothing replicated)

8. kill the node, wipe its disk, lift the stall, restart, read the cell
   cell state after recovery: {"charged":null}
```

celld's log for the same request:

```
celld output-gate durability proof failed for Ledger:084f27a6... epoch 1:
ltx durability timed out
```

So celld _knew_ the write was not durable and correctly refused to acknowledge it — the caller got
a 500. The outbound `fetch` had already left the process. The third party was told to charge a
customer for an operation that celld reported as failed and whose state does not exist.

The response gate worked exactly as designed. It is a response gate, not an output gate: `op_fetch`
(`crates/celld/js.rs`) consults no write position and enqueues immediately. Frames from WebSockets
the isolate opened itself are excluded for the same reason, which that code documents.

Cloudflare's output gate holds _any_ new outgoing network message, not just the response, so this is
a compatibility divergence as well as a durability one.

## A second divergence: no reset on a failed write

`readback.sh` asks what happens to the cell _after_ the gate reports the write as failed, on the
same live node with no restart:

```
write (durability impossible):
  http_code=500
read back from the SAME live node, no restart:
  {"charged":"yes"}
```

The caller was told the write failed. The cell serves it anyway. Cloudflare discards the held
messages _and resets the Durable Object_ on a failed write, so its in-memory state cannot diverge
from durable state. celld returns the cell to `Resident` with the unreplicated write still in memory
and in local SQLite.

The outcome is then indeterminate rather than merely failed: if the store recovers, the "failed"
write replicates and silently becomes durable; if the node dies, it is lost.

## Note on the fix

Nothing here changes behaviour; both fixes are design decisions.

The deadlock hazard `ws_gate_may_hold` documents is real but **specific to the WebSocket capture
model**, where frames are collected during a handler and released only after it returns — so holding
a frame whose reply the handler awaits can never resolve. It does not generalise to outbound
`fetch`.

celld already has the right primitive. The co-hosted Durable Object gate (`js.rs`, `GateReq`)
samples the committed-write position, sends a durability ticket over a channel, and awaits a oneshot
inside `asyncrt::enqueue`; `dispatch_gate` in `main.rs` services it on the main loop, and
`sync_loop` is an independent `tokio::spawn` that replicates without the isolate. So a durability
ticket resolves off the isolate thread — which is exactly what gating `op_fetch` needs, and is the
same decoupling Cloudflare relies on.

# Split brain from clock skew (`splitbrain.sh`)

`CelldLease.tla` assumes clocks are **perfect and shared**, and says so. That was chosen to be
generous — a violation found under perfect clocks needs no skew to occur — but it brackets away the
assumption the lease protocol actually rests on. This harness tests it.

Two nodes, one bucket. Node B's **wall** clock runs ahead by `SKEW_MS`; its monotonic clock is left
real (`FAKETIME_DONT_FAKE_MONOTONIC=1`), so this is pure inter-node disagreement about wall time,
not a broken timer.

The liveness test crosses two clocks:

```
A publishes   expires_ms = A_wall + TTL     (nodes/A.json)
A self-fences at           A_mono + TTL     (monotonic, accurate)
B judges A dead when       B_wall >= expires_ms
```

With `B_wall = A_wall + skew`, B declares A dead `skew` early while A keeps serving its full TTL.

## Result (TTL = 10s default, renew every ~3.3s)

| skew | outcome                              |
| ---- | ------------------------------------ |
| 3s   | one writer                           |
| 8s   | **intermittent** — 1 of 3 runs split |
| 11s  | split brain, both runs               |
| 15s  | split brain                          |

At 15s:

```
A serves the cell: {"instance":"3c3fe2d2","n":1}
B serves the cell: {"instance":"71cd020d","n":2}
ask A again:       {"instance":"3c3fe2d2","n":2}
ask B again:       {"instance":"71cd020d","n":3}
own.json -> {"node":"node_bf88...","epoch":2}
```

Two live instances of one cell, forked state, with every BUG-1/2/3 fix applied.

## The shape

A renews every `TTL/3`, so its record only _looks_ expired to B once
`time_since_renew >= TTL - skew`:

- `skew < 2·TTL/3` (~6.7s) — renewals refresh the record before it can look expired. Safe, **while
  renewals are timely**; a slow bucket delays a renewal and shrinks this margin.
- `2·TTL/3 < skew < TTL` — a window opens between renewals. Intermittent, which is the worst regime:
  it works almost always and fails occasionally.
- `skew >= TTL` — every lease is born expired in B's eyes. Deterministic.

## Why this matters more than the model suggested

Nothing in celld measures, bounds, or warns about skew. Meanwhile `peer_auth.rs` sets
`CLOCK_WINDOW_MS = 30_000` — the _authentication_ layer explicitly tolerates 30s of skew, three
times the default lease TTL. Skew was considered in one place and not the other.

And per `../CelldPersistence.tla`, durability depends on mutual exclusion: in split brain a script
can receive a confirmed commit that is later lost. So RPO=0 is, today, conditional on clock
synchronisation that nothing enforces.

## A skew-free formulation

The cross-clock comparison is avoidable. Instead of "your timestamp versus my clock", a taker can
require: _I have observed this exact record (same ETag or generation) continuously for at least TTL,
measured on my own monotonic clock._ No clock is ever compared to another, so skew cannot shorten a
lease. The cost is failover latency — the wait starts at first observation rather than at the
record's timestamp — and a takeover needs two reads a TTL apart.

A smaller change is to keep the timestamp test but require the lease to be expired by an explicit
margin `M` (`expires_ms + M <= now_ms`). That does not remove the assumption, but it makes it a
stated, tunable bound instead of an unstated one.

# Other harnesses

- `happypath.sh` — a healthy bucket: write plus outbound effect must still return 200, reach the
  third party, replicate, and read back. A gate that breaks ordinary operation is not a fix.
- `wssmoke.sh` — the `wsecho` example over a real WebSocket. That handler writes and then echoes, so
  it exercises the deferred-frame path and shows frames still arrive in order.
- `wsgate.sh` — stream integrity. A held frame whose write cannot be proved must not simply vanish:
  a WebSocket is an ordered stream and a peer cannot see a hole in one, so the connection closes
  (1011) instead. A truncated stream is recoverable; a silently incomplete one is not.
- `splitbrain.sh` — two nodes, one bucket, one wall clock skewed.

All working state goes under `.run/`, which is ignored.
