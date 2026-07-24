# Durable Objects docs — snapshot 2026-07-23

The DO API is our compatibility spec ([[do-migration]],
[[durable-execution-fibers]], [[websocket-hibernation]]). It drifts, so this is
a **dated snapshot**; re-fetch into a new `do-docs-<date>/` directory rather
than overwriting, and diff to see what Cloudflare changed.

Fetched from `developers.cloudflare.com` as Markdown (each page's `.md`
variant), curated from `durable-objects/llms.txt`. **Not a full mirror** —
compatibility surface only. Skipped: webgpu, containers, video tutorials, KV/
counter/seat-booking examples, CF-hosted observability (data-studio, metrics),
get-started. Total 532 KB across 28 pages.

## Contents

### API contract (the surface celld must implement)

- `api__base.md` — the DurableObject base class
- `api__state.md` — DurableObjectState (acceptWebSocket, blockConcurrencyWhile,
  alarms)
- `api__sqlite-storage-api.md` — SQLite storage (the 40 KB one; the real
  contract)
- `api__stub.md`, `api__id.md`, `api__namespace.md` — addressing + RPC
- `api__alarms.md` — the Alarms API
- `api__legacy-kv-storage-api.md` — KV-backed storage (legacy)

### Semantics (the heisenbug-prone part)

- `best-practices__rules-of-durable-objects.md` — the 82 KB one; input/output
  gates
- `best-practices__websockets.md` — hibernation contract
- `best-practices__access-durable-objects-storage.md` — gate semantics
- `best-practices__error-handling.md`, `best-practices__create-...requests.md`
- `concepts__durable-object-lifecycle.md`,
  `concepts__what-are-durable-objects.md`
- `reference__in-memory-state.md` — what survives eviction

### Platform facts (feed the spec sheet + cost pages)

- `platform__limits.md` — 2 MB row, 100 KB SQL, 30 s CPU, 10 GB storage, etc.
- `platform__pricing.md` — the meters ([[do-cost-crossover]])
- `platform__known-issues.md`

### Migration + reference

- `reference__durable-objects-migrations.md` — the 40 KB one; class migrations
- `reference__data-location.md`, `reference__data-security.md`
- `reference__glossary.md`, `reference__faq.md`

### Examples that ARE the contract

- `examples__websocket-hibernation-server.md`
- `examples__alarms-api.md`, `examples__durable-object-ttl.md`
- `examples__testing-with-durable-objects.md` — the Vitest patterns; conformance
  seed

## Re-fetch

```sh
# the script that produced this lives in the commit; bump DATE and re-run
curl -H "Accept: text/markdown" https://developers.cloudflare.com/durable-objects/<path>/
```


