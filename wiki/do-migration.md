# Migrating existing Durable Objects into cells

**Summary.** ry, 2026-07-22: "if you could take your existing DOs and use this,
I think people would find that useful." It is feasible and it is the strongest
adoption wedge available, because it converts the API-compatibility work
([[durable-execution-fibers]]) from a nice-to-have into a migration path. Two
findings: **objects in a namespace CAN be enumerated** via a documented REST
endpoint (this was the load-bearing unknown), but **`idFromName()` is one-way —
you cannot recover a cell's name from its ID.** That single fact selects the
architecture: **lazy read-through migration** is the primary mode, with bulk
enumeration as a completeness sweep.

## What Cloudflare gives us

- **Enumeration: yes.**
  `GET /accounts/{account_id}/workers/durable_objects/namespaces/{id}/objects`,
  cursor-paginated, returning per object `id` (hex) and `hasStoredData`
  (boolean). [1]
- **Name recovery: no.** `idFromName("room-42")` is a one-way derivation. The
  enumeration API returns opaque hex IDs, so a fleet built on named objects
  cannot be reconstructed from the listing alone. We cannot reimplement the
  derivation either — it is Cloudflare's hash, not a published one.
- **Bulk export: not as a first-class API** (as far as this pass established).
  The practical route is from _inside_ the object: `ctx.storage.sql` can read
  `sqlite_master` and dump every table over HTTP. That means the export tool is
  a class the customer deploys into **their own** Worker — we never need
  credentials to their Cloudflare account, and they never hand us their data.

## The consequence: lazy read-through is the primary mode

Standard origin-pull migration, applied to state:

1. Customer deploys a small `CellExport` DO class into their existing Worker
   (one file, from our npm package) and points a route at it.
2. Customer switches their app's SDK from the DO binding to cells.
3. A request arrives at celld for cell `room-42`. celld has no LTX for it, so it
   fetches `https://their-worker/__cell_export/room-42`.
4. The export endpoint does `env.NS.idFromName("room-42")` — **inside their
   Worker, where the derivation is available** — reads that object's SQLite,
   streams it back.
5. celld imports, writes LTX to the bucket, marks the cell migrated, serves. All
   subsequent requests are local.

Why this is the right shape:

- **Sidesteps the one-way-hash problem entirely.** We migrate by _name_, which
  the customer's code already has; the hash is computed on the side that can
  compute it.
- **Zero downtime, zero big-bang.** Cold cells migrate when touched; a fleet
  with a long tail never blocks on it.
- **Failure is per-cell**, not per-fleet, and retryable.
- Well-trodden pattern (CDN/storage origin pull) — nothing novel to get wrong.

**Bulk sweep** then becomes the completeness tool rather than the mechanism:
enumerate the namespace, filter `hasStoredData`, and for objects whose names the
customer can supply (from their own domain data — a users table, a rooms table),
drain them ahead of demand. Objects whose names are genuinely unrecoverable can
still be migrated by hex ID, keeping the opaque identifier as the cell ID.

## The cutover problem to be honest about

Between step 2 and step 5 the old DO is still writable. If any traffic still
reaches the Worker path, you get **two writers** — cells has the migrated copy,
DO has the original. Migration must therefore:

- Mark the source object **read-only/tombstoned at export time**, from inside
  the object (set a flag in its own storage; subsequent `fetch()` returns 410
  and the app's SDK treats that as "already migrated"), and
- Record the export in the cell's LTX so a re-export cannot silently overwrite
  newer local state.

This is a fencing problem, structurally identical to the ownership epoch
([[object-storage-cas]]), and it should be simulated
([[deterministic-sim-testing]]) rather than reasoned about once and trusted.

## What compatibility this actually requires

Migration is only useful if the code runs afterwards. That means the
API-compatibility surface is not optional:

- DO base class: `fetch()`, `alarm()`, `ctx.storage` (SQLite: `sql.exec`,
  key-value ops), WebSocket Hibernation API.
- Agents SDK: the fiber API verbatim ([[durable-execution-fibers]]),
  `setState`/state sync, `schedule()`/`listSchedules()`.
- ID semantics: `idFromName`, `idFromString`, `newUniqueId` — ours can use our
  own derivation for _new_ cells, since only migration needs Cloudflare's.

**Open, and it determines the real scope**: whether this is a thin adapter over
the `agents` package or a reimplementation of it. Flagged in
[[durable-execution-fibers]] and still not researched. It should be the next
research task, because it bounds the whole compatibility story.

## Why this is the adoption wedge

[[durable-objects-reliability]] establishes the motive (illegible failure, 1-2×
daily evictions) and [[do-cost-crossover]] establishes the arithmetic (~9× on
resident agents). Neither converts anyone if the switching cost is "rewrite your
agents." A working `cells migrate --from-worker https://...` turns the DO
complaints in [[agent-state-market]] into a command, and it is the one piece of
work that makes all the positioning material actionable.

Note it also inverts DO's lock-in ([[design-principles]] #8): the state that "is
not exportable" turns out to be exportable by the customer, from inside their
own account, into an open format in their own bucket.

## Consequences for v2 (inference)

- Ship `CellExport` as a tiny npm package for the customer's Worker; never ask
  for Cloudflare credentials.
- Lazy read-through first; bulk enumeration second as a sweep/verification tool.
- Treat export cutover as a fencing problem with a tombstone, and simulate it.
- Research the `agents` package compatibility surface before committing to the
  migration promise — the promise is only as good as what runs after it.
- Nothing here needs multi-tenancy, which is consistent with [[product-shape]]:
  migration is a single-tenant operation from the customer's account into the
  customer's bucket.

## Sources

- [1]
  https://developers.cloudflare.com/api/resources/durable_objects/subresources/namespaces/subresources/objects/methods/list/
  (fetched 2026-07-22)
- Export mechanics, one-way `idFromName`, and cutover design are inference over
  the DO API surface; **not verified against a live account this pass.**


