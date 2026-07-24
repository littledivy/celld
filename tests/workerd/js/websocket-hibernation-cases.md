# `websocket-hibernation` case ledger

Derived from Cloudflare Workerd
`src/workerd/api/tests/websocket-hibernation.{wd-test,js}` at
`191a27f941300dd8956f2afeb66c10a651108c0b` (Apache-2.0).

The executable raw-V8 translation is in `actor_sqlite_runtime.rs`, with its
Worker fixture in `actor-sqlite-runtime.js`.

- [x] A regular accepted WebSocket delivers messages to its registered
  `message` listener rather than the Durable Object hibernation callback.
- [x] A regular socket can call `close()` from its registered `close` listener.
- [x] A hibernatable WebSocket delivers messages to `webSocketMessage()`.
- [x] A hibernatable socket can call `close()` from `webSocketClose()`.
- [x] Tags and serialized attachments survive destruction and reconstruction
  of the V8 isolate.
- [x] Regular accepted sockets pin their actor against idle eviction while
  hibernatable sockets do not.

Performance constraint: message delivery must resolve socket kind by ID rather
than scan all live sockets. The eviction sweep must check a per-scope regular
socket count in O(1), not scan the socket table once per actor.
