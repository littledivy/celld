# WebSocket hibernation: the DO contract, and what celld must reproduce

**Summary.** ry, 2026-07-23: hibernation "certainly" needs to work as
Cloudflare's, "especially Hibernation WebSocket API." This is the hardest
compatibility surface in the DO API and it is **architecture, not a benchmark**
— getting the semantics subtly wrong is exactly the kind of thing that produces
heisenbugs in ported code ([[do-migration]]). The contract, read from
Cloudflare's runtime and from `partyserver` (which every `agents` chat app
depends on), is specific and reproducible — but it forces one real design
decision celld has not yet made: **a hibernatable WebSocket must outlive the
isolate, which means the connection is owned by the gateway/host, not by the
cell.**

## The contract, precisely

A Durable Object with hibernatable WebSockets survives isolate eviction _while
connections stay open_. The mechanism, from the runtime API and partyserver's
use of it (`partyserver` 0.5.8, `dist/index.js`):

1. **`state.acceptWebSocket(ws, tags)`** — hands the socket to the _runtime_,
   not the isolate. The runtime holds the TCP connection. Tags are queryable
   later.
2. **`ws.serializeAttachment(value)`** — attaches ≤ 16 KB (structured-clone) of
   state to the socket, **stored by the runtime**. This is the only
   per-connection state that survives hibernation. partyserver stashes the
   connection's id and metadata here.
3. Isolate is **evicted** while sockets stay open. No handler is running. No
   memory is retained.
4. A message arrives → runtime **re-instantiates the DO**, calls the class-level
   **`webSocketMessage(ws, msg)`** handler (not a per-socket closure — the
   closure is gone).
5. The handler calls **`ws.deserializeAttachment()`** to recover its per-socket
   state, and **`state.getWebSockets(tag?)`** to re-enumerate the live sockets
   it never saw opened.
6. **`webSocketClose` / `webSocketError`** likewise fire on a fresh isolate.

The essential inversion: **handlers are class methods keyed by the object, not
closures captured when the socket opened.** After hibernation the isolate has
never seen the socket; it rediscovers the world through `getWebSockets()` and
`deserializeAttachment()`. Code that closes over connection state in an
`onConnect` callback breaks — which is precisely why partyserver exists, to hide
this behind a `Connection` abstraction.

## Why this forces a celld design decision

Eviction destroys the isolate and leaves SQLite ([[design-a-runtime]]). Note
that eviction is the *transition*, not a state: it lands the cell in
**hibernated** if its hibernatable sockets survived and it stays on this node,
and in **inactive** once no node holds it ([[cell-state-nomenclature]]). This
page said "hibernation = eviction" until 2026-08-05, and that equation is the
source of the conflation the rest of the wiki inherited.

Eviction works for request cells and for alarm cells (alarm wake fires on
evicted and unowned cells, [[alarms]]). **A WebSocket
cell adds a constraint we have not accounted for: the TCP connection must
survive the isolate's destruction.** A destroyed V8 isolate cannot hold an
open socket.

So the socket has to live **in the celld host process (the gateway), not in the
isolate** ([[adding-nodes]] already puts a gateway there). Concretely celld
must:

- **own the WebSocket in the gateway**, keep it open across isolate eviction,
  and hold its attachment (≤ 16 KB) and tags in host memory (or the cell's
  SQLite);
- on message arrival to a hibernated cell, **wake the isolate and dispatch to a
  class-level `webSocketMessage(ws, msg)`**, presenting a socket handle whose
  `deserializeAttachment()` / `serializeAttachment()` / `send()` proxy to the
  real connection the gateway holds;
- implement **`getWebSockets(tag)`** by enumerating the gateway's sockets for
  that cell, not the isolate's;
- fire **`webSocketClose`/`webSocketError`** on a woken isolate.

This is not hard, but it is **a specific mechanism that must exist before any DO
chat app or `AIChatAgent` runs**, and it is not in the current design doc. It
also interacts with ownership: **if the cell moves nodes, the socket does not
move with it** — it is pinned to the gateway that accepted it. A takeover with
live sockets must either proxy through the old gateway or drop the connections
and rely on the client reconnecting (the DO clients already reconnect;
partysocket does this automatically).

## The reconnect-storm interaction (already half-answered)

[[cost]] noted "WS hibernation hides wakes; the reconnect storm after
node death is demand-paced." That holds **only because** the runtime, not the
isolate, owns the socket: node death drops the sockets, clients reconnect, and
reconnection re-activates cells one message at a time rather than in a takeover
herd. The design already depends on this property; this page names the mechanism
that provides it.

## What must be tested (not yet done)

Reproducing the contract is a runtime task (Stage 2+), but the **semantics** can
and should be pinned by conformance, because they are the failure-prone part:

1. Open N hibernatable sockets, evict the isolate, assert sockets stay open and
   no isolate is resident.
2. Send a message → assert the isolate wakes and `webSocketMessage` fires with
   the correct `deserializeAttachment()` value.
3. `getWebSockets(tag)` returns exactly the live sockets after a wake.
4. Attachment survives eviction; a > 16,384-byte attachment is rejected, as DO
   rejects it. (Note: the separate `setWebSocketAutoResponse` request/response
   pair is limited to 2,048 chars each — a different limit I initially confused
   with the attachment size.)
5. `webSocketClose` fires on a woken isolate when a hibernated socket closes.
6. **The real gate**: run `partyserver`'s own tests and an `AIChatAgent` example
   against celld (PLAN.md G4.1 extended). If partyserver's `Connection`
   abstraction works, the contract is right; if it heisenbugs, it is not.

## Consequences for v2 (inference)

- **Add "WebSocket ownership lives in the gateway" to [[design-a-runtime]]** as
  an explicit mechanism, alongside hibernation. It is currently implied and
  under-specified.
- The billing echo: DO's own docs charge for a WebSocket's whole connected
  lifetime _unless_ it hibernates, which is why `accept()` vs
  `acceptWebSocket()` matters ([[cost]]). Our equivalent cost is a
  held TCP socket in the gateway (cheap: an fd + ≤ 16 KB), **not** a resident
  isolate — so a million idle-but-connected sockets cost us gateway memory, not
  compute. That is a genuine advantage worth measuring: **sockets-per-gateway is
  a spec-sheet number we do not yet have.**
- Takeover-with-live-sockets is a real edge: pin, proxy, or drop-and-reconnect.
  Drop-and-reconnect is simplest and matches DO client behaviour; make it the
  default and say so.

## Sources

Cloudflare Durable Objects WebSocket Hibernation API; `partyserver` 0.5.8
`dist/index.js` (the `serializeAttachment`/`deserializeAttachment`/
`getWebSockets`/`acceptWebSocket` usage, read 2026-07-23); cross-referenced to
[[design-a-runtime]], [[cost]], [[cost]],
[[do-migration]].

## Built + validated + measured, 2026-07-23 (`js.rs`, `main.rs`)

The core mechanism is now real (first slice, `fastwebsockets`): **the socket is
held by a host `ws_task` decoupled from the cell isolate**, exactly as the
contract demands. `/__ws/:scope` upgrades; the task registers an outbound
channel by wsId (`js::ws_register`) and loops on `read_frame`. An inbound
message calls `run_ws_message` → `ensure_cell` (re-activating a hibernated cell)
→ `dispatch_ws` → the DO's `webSocketMessage(ws, msg)`; `ws.send` routes back
out by wsId (`__ws_send` → the task). The isolate is free to hibernate between
messages; the socket lives on.

**Validated (road-crib, `wsecho` fixture):**
- echo + persistent count round-trips through `webSocketMessage`/`ws.send`.
- **hibernation while connected:** held ONE socket open, the cell hibernated
  (`hibernated (idle) idle_s=4`, isolate + thread + replication released), then
  a message on the SAME socket re-activated it (epoch 1→2) with **count
  preserved from the bucket (1→2)**. The socket outlived the isolate — the
  contract's hard requirement, proven.

**Measured density — the number this was for:**
| state | celld RSS |
| ----- | --------- |
| baseline | 32 MB |
| **1000 idle WS connections** | **51 MB** |

⇒ **~19 KB RSS per idle hibernatable WS connection** (async tokio task, not a
thread — thread count stayed at 6; ~1 fd each). That is **~150× cheaper than an
active cell** (~2.9 MB, [[replication]]). A node holds idle connections
in the **hundreds of thousands**, bound by fds / kernel socket memory (raise
`ulimit -n`), NOT celld RAM. This is the chat-room / live-update workload DOs
exist for, and celld now does it.

**Since built:** `acceptWebSocket(ws, tags)`, `serializeAttachment` /
`deserializeAttachment`, and `getWebSockets(tag)` are implemented and
exercised by the Dactyl target (hibernation/wake with serialized
attachments, [[dev-environment]]).

**Not yet built (follow-ups):** server-initiated push without an inbound
message (needs a split reader/writer — outbound is currently drained after
each inbound); cross-node WS (a WS to a non-owner is refused, not proxied).


