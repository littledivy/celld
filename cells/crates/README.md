# Cells v2 — Rust workspace

The real v2 codebase. v1 is archived in `../old-v1/`; the falsification harness
that de-risked this design is in `../p0/`; the design and its rationale are in
`../wiki/`, `../DESIGN.md`, `../PLAN.md`.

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
- Web API surface: `Response`/`Request` are minimal stubs. The plan is to lift
  the WPT-conformant implementations (fetch, streams, URL, headers) from ry's
  `deno3` runtime — same author, no attribution overhead — rather than reinvent.
- Ownership/lease integration (the protocol is validated in `../p0/p0d`,`p0f`).
- Two nodes; spec-sheet validation.

## Build

```sh
cargo build --release
S3_ENDPOINT=http://127.0.0.1:9000 cells-cp          # control plane
CELLS_SCRIPT=hello celld                             # a cell serving `hello`
```
