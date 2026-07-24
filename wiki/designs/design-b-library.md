# Design B — litecell: the library, no runtime

One sentence: "litestream for agent state" — a small Rust binary/sidecar + TS
SDK that gives ANY existing process durable, exactly-once, bucket-backed cells
(lease + SQLite + replication + wake scheduling), without hosting anyone's
compute.

## Shape

Your process (Node app, pi agent, worker, OpenClaw daemon) asks the sidecar to
activate cell X:

```ts
import { open } from "@litecell/sdk";
// Acquires the S3 CAS lease (fenced, epoch'd), restores LTX if
// needed, starts replication, returns an exclusive handle.
const cell = await open("agent:ry/inbox");
cell.db.exec("..."); // plain better-sqlite3 handle
await cell.schedule("+30m"); // sidecar wakes you: POST /wake
await cell.close(); // final sync, release lease
```

The sidecar (`litecelld`) is one binary: lease manager + litestream
supervision + a wake scheduler that calls a URL (or spawns a command) when an
alarm fires and the cell isn't open.

## What this buys

- **Radically small.** No V8, no tenancy, no gateway, no proxy. The entire hard
  core is the same lease/fencing/replication machinery as Design A's `store` +
  `core` crates — this design is approximately Design A minus `host`/`gateway`.
  Shippable in weeks.
- **Meets users where they are.** Becomes the storage/wake backend for things
  that already have runtimes: a LangGraph checkpointer that doesn't bloat
  Postgres, a Claude-Agent-SDK SessionStore that is primary (not best-effort
  mirror), an OpenClaw state backend, a pi session store ([[agent-state-market]]
  pain points map 1:1).
- **Exactly-once as a library** is the missing piece Diagrid named: two
  processes can't resume the same thread — the CAS lease enforces it for any
  framework that adopts the handle.

## What it doesn't buy

- **No isolation ⇒ no multi-tenant product ⇒ no hosted revenue.** You cannot
  charge for a library; litestream itself never had a business, it had an
  acquisition ([[competitors]] funding reality).
- **The waker problem.** Alarms need something running to receive the wake.
  Either the customer keeps a daemon up (recreating the always-on problem
  OpenClaw proved toxic) or we host the waker — and hosting the waker that
  spawns customer compute is… a runtime. The library shape unravels toward
  Design A under its own logic.
- **Weak moat.** The valuable IP is the fenced-lease pattern; once proven,
  Rivet/Restate/anyone can add an S3 backend. A runtime with a hibernation
  economics story is harder to copy than a crate.
- **Letta analogy**: owning one layer (state) without compute/wake didn't
  convert for Letta at the memory layer. This risks the same.

## Verdict-shaping note

B is not really an alternative to A; it is A's first two crates shipped early
with a TS facade. The real decision is whether to STOP there. Evidence says
don't stop (waker problem, no revenue path), but DO ship it as a milestone: the
adapters (LangGraph checkpointer, SessionStore, pi) are the immediately-useful
wedge and cost little once the core exists.

UPGRADED 2026-07-16 (Tailscale-mechanics insight, DESIGN.md money §2): B is not
merely A's first milestone — embedded/sidecar mode IS the adoption mechanics of
the whole product. Tailscale never asks you to provision machines for Tailscale;
likewise the wedge must attach to compute the customer already runs. The
`@cells` package and sidecar live in their existing backend, with Cells Cloud as
the default state plane: nothing new provisioned, full "it just works"
experience, zero compute sold. The waker problem dissolves for this segment
(their backend is already running); dedicated celld (A) is the graduation path
for isolation/density/third-party code.

## Topologies (the "10 Next.js instances" question, ry 2026-07-16)

Single-writer actors force one invariant: callers must be able to reach the
owner. DO has the same property; CF hides the hop in their edge. Three honest
topologies:

1. **Client/server (the default for web apps).** App instances are pure SDK
   clients; cells run on a small dedicated celld tier (2-3 nodes), operated like
   the database tier it is. No app-to-app traffic. REQUIRED when the app tier is
   serverless/unaddressable (Vercel/Lambda Next.js — ephemeral instances cannot
   hold leases or receive forwarded requests; embedded mode is impossible there,
   full stop).
2. **Embedded flat-network.** For long-lived, mutually addressable backends
   (VMs, k8s, Fly; monoliths, agent daemons): SDK reads ownership from the
   bucket (bucket = discovery service, no gossip), caches the owner, forwards
   via one intra-VPC RPC to the peer's sidecar. Sub-ms hop, Redis-call shape —
   the "server" for a key is one of your own peers. Prerequisites are real:
   stable addresses + peer connectivity.
3. **Managed/partner tier** for endpoint-only customers.

Scoping consequence for the Tailscale-mechanics claim: "attach, don't provision"
holds fully for topology 2's segment; the web-app persona gets topology 1, where
the pitch weakens to "one small stateless- cattle tier, like your database" —
still lighter than run-your-own Postgres/FDB (Rivet), since state lives in the
bucket/Cells Cloud.


