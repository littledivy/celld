# Examples

These small Wrangler projects demonstrate progressively more of the Worker and
Durable Object surface supported by `celld`:

- `hello/` — a stateless Worker `fetch` handler
- `webapi/` — common Web Platform APIs
- `counter/` — a SQLite-backed Durable Object
- `async/` — asynchronous storage and `waitUntil`
- `body/` — request and response bodies
- `router/` — Worker-to-Durable-Object routing
- `wsecho/` — WebSocket echo with hibernation
- `alarm/` — a Durable Object alarm handler

After connecting the optional managed control plane, deploy an example from its
directory:

```sh
eval "$(celld token --format shell)"
npx wrangler deploy
```

They are examples, not the complete compatibility test suite.
