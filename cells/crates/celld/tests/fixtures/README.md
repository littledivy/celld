# celld test fixtures — DO compatibility workers

Real wrangler-deployable Workers used to validate celld's DO compatibility, in
increasing capability. Each is deployed with `wrangler deploy` (pointed at the
control plane via `CF_API_BASE_URL`) and served by celld from the bucket.

| fixture    | exercises                                                                                   | status        |
| ---------- | ------------------------------------------------------------------------------------------- | ------------- |
| `hello/`   | pure Worker `fetch`, no DO — the stateless dispatch entrypoint                              | ✅ serves     |
| `webapi/`  | lifted WPT Web APIs: `URL`, `Headers` (comma-join), `TextEncoder`, `atob`/`btoa`            | ✅ correct    |
| `counter/` | a Durable Object: `env.NS.get(id).fetch()`, `ctx.storage` on SQLite, durable across SIGKILL | ✅ durable    |
| `alarm/`   | DO `alarm()` handler via `ctx.storage.setAlarm`, at-least-once + retryCount                 | 🚧 under test |

These are the seed of the conformance suite; the real gate is running
`cloudflare/agents`' own tests against celld (PLAN.md G4.1).
