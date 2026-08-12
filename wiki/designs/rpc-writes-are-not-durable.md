# DO RPC writes are never replicated

**Status: FIXED (2026-08-05).** A storage write made inside a Durable Object
**RPC method** was acknowledged to the client and never reached the bucket.
Not late — never. It broke RPO=0 on the path the docs recommend.

The cause was one missing measurement. `call_dispatch_rpc` never sampled
`storage::write_position` around the method, so the reply carried no write
position, the output gate had nothing to hold it behind, and nothing ever
marked the cell as having written. The fetch and WebSocket paths both sample
it; RPC did not. Fixed by sampling in both RPC dispatch implementations and
gating in both the local and peer paths.

## The reproduction

One deployment, one cell class, the same write reachable two ways:

```js
export class AB extends DurableObject {
  constructor(state, env) { super(state, env); this.state = state; }
  async bump() {                       // RPC method
    const n = ((await this.state.storage.get("n")) ?? 0) + 1;
    await this.state.storage.put("n", n);
    return n;
  }
  async fetch() {                      // fetch handler, identical write
    const n = ((await this.state.storage.get("n")) ?? 0) + 1;
    await this.state.storage.put("n", n);
    return Response.json({ n });
  }
}
```

Against celld 0.1.0 and MinIO:

| call | response | `.ltx` objects in the bucket |
| --- | --- | --- |
| `await cell.bump()` (RPC) | `{"n":1}` | **0** |
| `cell.fetch(request)` | `{"n":2}` | 1 |

Then, on a cell that only ever received RPC calls:

1. Three RPC writes, each acknowledged: `{"n":1}`, `{"n":2}`, `{"n":3}`.
2. Read back through the same cell: `{"n":3}`. The state is real in memory.
3. Bucket contents for that cell: `own.json` only. No `ltx/` prefix at all.
4. SIGKILL the node, delete `CELLD_WATCH`, restart.
5. Read: **`{"n":0}`**. Three acknowledged writes, gone.

A graceful `SIGTERM` does not flush them either — two RPC writes, then
`SIGTERM`, and the cell still has zero `.ltx` objects. So this is not a
late-flush or a shutdown-ordering problem. The RPC path never replicates.

## Why it matters more than the bug count suggests

- RPO=0 is the headline durability claim, on the landing page and in
  `celld/docs/testing.md`. It holds for `fetch`, and does not hold here.
- `celld/docs/cloudflare-compat.md` presents DO RPC as supported and
  Cloudflare's own docs recommend it over `fetch`, so this is the path a new
  application is most likely to take.
- The failure is silent in the worst way: the write succeeds, a read-back in
  the same process returns the new value, and the loss only appears after a
  node dies. A single-node development loop will never show it.
- `celld/docs/README.md` says the output gate covers "HTTP DO writes,
  co-hosted (same-isolate) DO writes, and WebSocket-message writes". RPC
  method calls on a DO stub are not in that list. The gap looks known at the
  gate, but nothing refuses the write or warns.

## What is *not* broken

The RPC surface itself works. Verified against the same build:

- DO RPC method calls, arguments and returns structured-cloned.
- `ctx.exports` reaching a named `WorkerEntrypoint` in-process.
- Returned functions as stubs, and function arguments as callbacks.
- `RpcTarget` instances crossing as live objects, with `using` disposal.
- Promise pipelining — `open(id).describe()` with no intermediate await.

So this is a durability defect on one path, not an RPC implementation gap.

## A second, smaller finding

A stub cannot cross an isolate boundary: passing a function into a DO method,
or returning an `RpcTarget` from one, throws `RPC stubs cannot cross isolate
boundaries yet` (`crates/celld/js/harness.js:2115`). That is deliberate and it
fails loudly, which is right — but it is undocumented.
`cloudflare-compat.md` describes the cross-isolate limits only for service
bindings, and a Durable Object is its own isolate. The page's own rule is that
a silent gap is a bug; this one is loud but unlisted.

## The fix

`call_dispatch_rpc` and `Worker::dispatch_rpc_data` — two parallel
implementations of the same dispatch, exactly the hazard
[[finding-parallel-implementations]] describes — now both sample the
committed-write position and return it in a new `RpcOutcome`. The local RPC
route in `dispatch_rpc_call` gates on it, and `internal_rpc` gates on the
owner side so a proxied RPC write is durable before the calling node sees the
reply, matching the peer fetch path.

Verified against MinIO with the reproduction above: three acknowledged RPC
writes now produce three `.ltx` objects, and the value survives SIGKILL with
the local state directory deleted.

## The regression test, and why the first version of it was worthless

`tests/runtime/celld.ts`, "celld cold-restores acknowledged writes made by an
RPC method", with the fixture at `tests/lab/rpc-durability/`.

The first version passed with the fix removed because it took the same-isolate
fast path, which was already gated. The final test starts celld through the
deployment path. The stateless Worker and the Durable Object use separate
isolate pools there, so the call takes the cross-isolate RPC path that was
broken. An earlier account incorrectly attributed that boundary to
`CELLD_MAX_COHOSTED=0`; that variable only limited how many service-binding
scripts celld loaded.

With the sampling removed from both dispatch implementations the test now
fails with `cold restore answered count=1: 10 acknowledged RPC write(s) never
reached the bucket`. That mutation is the only evidence the test is worth
keeping, and it is worth re-running if either implementation is touched.

## Still open

Document the stub isolate boundary in `cloudflare-compat.md`: passing a
function into a DO method, or returning an `RpcTarget` from one, throws
`RPC stubs cannot cross isolate boundaries yet`. It fails loudly, which is
right, but the page describes that limit only for service bindings.
