# Versioned static assets in managed and standalone deployments

> **Status: SHIPPED.** The protocol lives in
> `celld/crates/celld/protocol.rs` (manifest `assets` ref, `assets.json`,
> `deploy-blobs/assets/sha256/…`), the runtime serving path in
> `celld/crates/celld/assets.rs`, the CMCP receiver in
> `control-plane/assets.ts`, and the private proof in
> `tests/runtime/assets_runtime.ts`. A pinned real Wrangler 4.113
> deployment passes end to end: upload session (raw and bulk transports) →
> CMCP staging → enrolled-node SHA-256 verification → fleet bucket →
> serving, covering Worker-plus-assets and asset-only deployments, zero-body
> reuse, lazy bucket reads, bounded disk cache, SPA/404 modes, arbitrary
> binding names, `run_worker_first`, `_headers`, `_redirects`, ETag/304,
> ranges, and capability rejection when any active node is too old. The
> standalone author is `celld deploy` (see
> [deploy-without-cmcp](deploy-without-cmcp.md)). The protocol itself is
> self-documenting in `protocol.rs`; this page keeps the decision, the
> invariants, the limits, and the one open decision.

## Decision in one paragraph

Files declared by Wrangler's `assets.directory` are immutable,
content-addressed **deployment artifacts** — this narrowly revised the
former permanent "no static hosting" decision
([design-principles](../design-principles.md),
[scope](../engine/scope.md)), resolved by ry 2026-07-27. One asset index
sits beside each versioned script manifest; each unique body is stored once
under a reserved blob prefix in the fleet bucket, addressed by full SHA-256
(Wrangler's truncated BLAKE3 hash is only a session alias). A celld loads
the small index at boot and fetches bodies on demand through a bounded,
disposable local cache. CMCP implements Wrangler's upload-session protocol
and temporarily stages bodies before an enrolled node verifies and writes
them; a standalone deployer writes the same objects directly. CMCP never
serves assets, and neither path copies the asset set to every node. Still
out: R2/KV-style bindings, arbitrary origins/CDN, custom domains/TLS/DNS,
build systems, CMCP proxying customer data.

## Invariants

1. **One durable format.** CMCP and standalone deployment produce the same
   protocol objects and version ID for the same input.
2. **The fleet bucket is authoritative.** A running celld needs no CMCP access
   to serve an applied deployment.
3. **Atomic activation.** A pointer selects Worker modules, asset index,
   routing config, and bodies as one version. Publication order: bodies →
   modules → `assets.json` → `manifest.json` → `current.json` (the only
   mutable commit point); readers see the previous pointer or the complete
   new version.
4. **No eager fleet-wide copies.** Bodies are uploaded once and fetched by a
   node only when requested.
5. **Bounded memory and disk.** A large asset directory is never held in
   memory, sent in one command, or fully materialized on every VM.
6. **Content integrity.** Transport and bucket reads use a full SHA-256 over
   the exact body bytes. A missing or corrupt referenced blob returns 5xx —
   it does not fall through to the Worker.
7. **Retry safety.** Upload, apply, publication, rollback, and cleanup are
   idempotent.
8. **Loud incompatibility.** Unsupported routing, old runtimes, invalid
   paths, missing bodies, and corruption fail explicitly; asset deployments
   carry `required_features: ["assets-v1"]` and activate only when every
   node eligible for the environment reports the capability.
9. **No-assets deployments retain the current fast path.**

Durable blobs are not deleted in the first release — a leak is safer than
deleting a retained rollback dependency; GC is later mark-and-sweep over
retained manifests. `CELLS_ASSETS_DIR` stays a development escape hatch
only; a versioned deployment with assets refuses to start with it set
unless explicitly overridden.

## Limits (first release)

- **20,000 files** per deployment (Cloudflare free-plan parity; their paid
  100,000 is not promised).
- **25 MiB** per file.
- **1 GiB** aggregate per deployment; per-node cache default 512 MiB,
  LRU, outside replication directories.

## Rejected alternatives (kept)

Assets as Worker modules (eagerly loaded everywhere); one archive per
version (defeats lazy reads/ranges/dedup); copy the directory to every
celld; serve from CMCP (customer data path, breaks standalone/BYO);
Wrangler's hash as the durable key (truncated, extension-sensitive, owned
by a moving client); `CELLS_ASSETS_DIR` in production; a standalone
Wrangler shim faking the Cloudflare API (duplicates a private moving API,
requires Node, risks accidental upload to real Cloudflare).

## Remaining decision

Whether standalone authoring stays in `celld` or moves to a companion
binary — `celld deploy` ships it in-engine today with a strict config
allowlist. Also open, evidence-driven: raising the 1 GiB / 512 MiB bounds,
and retention policy before mark-and-sweep GC becomes necessary. None of
these reopen the architecture: one public index, full-SHA immutable blobs,
pointer activation, lazy per-node caching, temporary CMCP staging, same
durable format standalone.
