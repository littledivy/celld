# Scope beyond DOs: what's DO-shaped is in reach; different primitives are out

**Summary.** ry, 2026-07-23: "our goal isn't to replicate all of Cloudflare —
but it's probably more than DOs exactly. D1 is also probably built on DO, and
easily implementable, for example." And: "R2 is definitely out of scope." This
draws a sharper line than [[design-principles]] #10's flat "no KV/D1/Queues/R2":
**anything that is itself built on Durable Objects — or is a thin binding over
our existing DO + per-cell SQLite — is cheap to add and in plausible scope. A
fundamentally different primitive (blob storage, a global edge cache) is out.**

## The test

> **Is it DO-shaped?** If the feature is "a Durable Object with a different API
> binding," we already have the hard part (single-writer, durable, addressed,
> SQLite-backed cells) and the rest is a userland/binding layer. If it is a
> different storage or consistency primitive, it is a separate product we chose
> not to build.

## In plausible scope — DO-shaped

### D1 — a DO with a SQL binding (the clearest case)

Cloudflare's D1 is **built on Durable Objects**: each D1 database is a DO with
SQLite storage. We already have exactly that — one SQLite database per cell,
single-writer, replicated ([[design-a-runtime]], the counter fixture). So D1 is
**a thin binding**: `env.DB.prepare(sql).bind(...).all()/run()/first()` over the
cell's SQLite, where the D1 "database" _is_ a cell. The engine work is done; D1
is API surface (the D1 client shape) plus routing a `DB` binding to its backing
cell. **Genuinely "easily implementable"** — ry is right.

### Workflows — durable execution on DO

Already the plan: workflows are userland TS over alarms + the fiber contract
([[durable-execution-fibers]]), and DO is what makes them durable. DO-shaped by
construction. In.

### Queues — plausibly a DO-backed queue

A queue is enqueue/dequeue over durable ordered state — a DO with a queue API.
DO-shaped; addable if demand appears. Not a priority, but not excluded on
principle.

## Out — different primitive

### R2 — out, definitively (ry)

Blob object storage. It is a **fundamentally different primitive** from stateful
compute, it is **what cells are built _on_** (the customer's bucket), and
reselling object storage was already ruled out ([[design-principles]] #11: "not
S3-resale"). Three independent reasons; no path to in-scope.

Enforced in the runtime: declared `r2_buckets` bindings load, but every
method throws `R2 is not implemented in celld` — loud failure, not silent
node-local storage that masquerades as a bucket. History: a temporary
filesystem-backed shim was removed 2026-07-24 for exactly that reason.

### KV — out (or degenerate)

Cloudflare KV is a **globally-distributed, eventually-consistent edge cache** —
**not** built on DO. Reproducing its global read replication is a different
system with a different consistency model. A single-region KV over a cell would
be a pale imitation; the real thing is out.

### Cache API — deferred, probably out initially (ry, open question)

The Workers Cache API (`caches.default`, `cache.match/put`) is an **edge HTTP
cache** — a platform/edge feature, not DO-shaped and not a durability primitive.
ry, 2026-07-23: "open question whether the Cache is in scope. I think not
initially at least." So: **deferred, out early.** It is implementable later as a
degenerate local cache if a ported Worker needs the API surface to not throw (a
no-op or a per-node LRU), but a real edge cache is not our product. Treat a
`caches` reference as a compatibility stub before a feature.

### Platform features — out (unchanged)

Independent static hosting/CDN and custom domains/TLS remain
Workers-_platform_ surface and permanently out ([[design-principles]] #11,
[[runtime-choice]]). Cron was on that list until 2026-08-15, and the standup of
2026-08-11 narrowed it rather than reversing it: the cron trigger _API over our
own alarms_ is in, because a schedule reduced to one reserved cell's alarm is
DO-shaped by construction — see [[cron-triggers]]. Independent platform
scheduling, with its own clock and its own fanout, stays out. A script may
include immutable Wrangler `assets.directory` files in its versioned
deployment; this has no independent bucket, domain, or lifecycle
([[static-assets]], 2026-07-27). workerd owns general self-hosted Workers; we
own durable state and the complete bundles that run against it.

## The refined scope, stated once

| feature                                       | built on DO?      | scope                                    |
| --------------------------------------------- | ----------------- | ---------------------------------------- |
| **Durable Objects**                           | — (the primitive) | **core**                                 |
| **D1**                                        | yes               | **in reach** — a SQL binding over a cell |
| **Workflows**                                 | yes               | **in** — userland over alarms/fibers     |
| **Queues**                                    | DO-able           | plausible, on demand                     |
| **KV**                                        | no (edge cache)   | out (or degenerate single-region)        |
| **R2**                                        | no (blob storage) | **out, definitively**                    |
| co-deployed immutable script assets           | deployment       | **in** — same version and fleet bucket   |
| cron triggers over our alarms                 | yes               | **in** — a reserved cell's alarm         |
| independent static hosting / TLS              | no (platform)     | out                                      |

⇒ The coherent runtime scope remains **"DOs and what's built on DOs"**, plus
the immutable code-and-assets bundle required to deploy them — wider than "DOs
exactly," narrower than "all of Cloudflare." Assets reuse the existing fleet
bucket and deployment pointer rather than adding an application storage
primitive. This is the [[design-principles]] #3 discipline ("every deleted
mechanism is one you don't simulate") applied to features.

## Consequence for [[design-principles]] #10

#11's permanent-no list is split: **"no KV/R2/independent hosting/platform"**
stays permanent (different primitives / Cloudflare's roadmap), while
co-deployed immutable assets are part of the deployment bundle. **D1 (and
Workflows, Queues) remain "DO-shaped, addable when demand justifies"** — they
are not scope creep, they are the same product with another binding.

## Consequence for positioning ([[market-size]])

Strengthens the "wider funnel" line: not just "self-hosted DOs" but "self-hosted
DOs **and the things built on them** — D1, Workflows." A D1-compatible
self-hosted SQLite database is a recognisable, wanted thing on its own, and it
costs us almost nothing on top of the DO runtime. Still not a Workers-platform
clone; still moat = durable state.

## Sources

ry's scope calls 2026-07-23 (D1 in reach, R2 out). D1-on-DO is Cloudflare's
documented architecture (D1 is DO+SQLite). Cross-referenced to
[[design-principles]] #10/#11, [[design-a-runtime]],
[[durable-execution-fibers]], [[runtime-choice]], [[market-size]]. Bindings are
inference; only DO itself is built.

