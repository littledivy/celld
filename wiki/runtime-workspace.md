# Runtime workspace snapshot — 2026-07-23

This is the 2026-07-23 workspace handoff retained as project memory. The live
code is in the sibling [`cells`](../../cells/) checkout. Current status belongs
in [`dev-environment.md`](dev-environment.md); the design and plan are
[`DESIGN.md`](DESIGN.md) and [`PLAN.md`](PLAN.md).

## Crates

- **`protocol`** — the bucket contract: `Manifest` and `DeployPointer`. These
  objects _are_ the interface between the control plane and celld.
- **`control-plane`** (`cells-cp`) — receives `wrangler deploy` (the CF v4 API
  subset), lands a versioned bundle + CAS pointer in the bucket. No auth yet.
  **Logs every unmodelled request** so we catch wrangler API changes — it has
  already caught the `/versions` and `/script-settings` endpoints.
- **`celld`** — the cell runtime. Uses **rusty_v8 directly** (not deno_core).
  Reads a deploy from the bucket, compiles the worker as an ES module,
  dispatches its default-export `fetch`, serves HTTP. One isolate per cell, on
  its own thread.

## The proven path (2026-07-23)

```
wrangler deploy  →  cells-cp  →  bucket (deploy/<script>/<version>/ + current.json)
                                    ↓
                                  celld  →  rusty_v8 ESM  →  fetch()  →  HTTP 200
```

`curl http://celld/…` → `Hello from cells!` served from a wrangler-deployed
worker, nothing Cloudflare in the loop.

## Not yet (deliberate next steps)

- Durable Object _classes_ (only the default `fetch` handler runs; DO
  addressing, storage, alarms are next).
- **Web APIs (partial lift, 2026-07-23):** `URL`/`URLSearchParams`,
  `TextEncoder`/`TextDecoder`, `atob`/`btoa`, and `Headers` are the real
  WPT-conformant implementations lifted from ry's `deno3` runtime
  (`crates/celld/prelude/`), backed by three native ops (`$$urlParse` via the
  `url` crate; base64 for atob/btoa). `Response`/`Request` are still minimal
  stubs — full streaming bodies need the async op runtime and are the next
  layer.
- Ownership/lease integration (the protocol was validated by the P0-D and P0-F
  harnesses in [`../runtime-tests/p0/`](../runtime-tests/p0/)).
- Two nodes; spec-sheet validation.

## Build

```sh
cargo build --release
S3_ENDPOINT=http://127.0.0.1:9000 cells-cp          # control plane
CELLS_SCRIPT=hello celld                             # a cell serving `hello`
```
