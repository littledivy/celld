# Wiki index

## Current state

celld is a public but unannounced, standalone-first alpha. The open engine
embeds V8 directly, accepts supported Wrangler projects through `celld deploy`,
and serves stateless Workers and Durable Objects on ordinary Linux machines.
Each object owns one SQLite database; celld replicates it in-process to an
S3-compatible bucket, and a synchronous output gate holds a write's response
until it is durable (RPO=0). Conditional bucket writes provide cell ownership and
fencing without consensus, a seed list, or a serving control plane.

The multi-node path is real, not aspirational. The release lab has held 10,000
resident cells and 20,000 WebSocket clients across ten Vultr nodes, exercised
node loss, pressure shedding, recurring alarms, static assets, and nested actor
calls, and preserved exact workload ledgers. The lab has also found important
limits:

- 20,000 addressable cells over a roughly 10,000-resident cap can form a
  nested-call residency wait graph under whole-fleet takeover pressure.
- Large historical buckets are processed incrementally and without replaying
  every obsolete generation, but incompatible historical Durable Object
  classes still need an explicit migration or quarantine policy.
- `celld diagnose` does too much sequential work when a bucket contains
  hundreds of expired node sessions.
- R2 tail latency and replication upload cost are meaningful parts of the
  operating envelope; the lab treats them as measured dependencies, not
  implementation trivia.

Those are alpha frontiers, not reasons to obscure what already works. See
[`release-lab.md`](release-lab.md) for the evidence and
[`first-release-roadmap.md`](first-release-roadmap.md) for the release line.

## Architecture in one page

| concern | authority or mechanism |
| --- | --- |
| deployment | immutable bundle objects plus `deploy/current.json` in the bucket |
| membership | expiring node-session records in the bucket |
| ownership | conditional-write cell lease with a fencing epoch |
| durability | one SQLite database per cell, replicated as LTX in-process; RPO=0 output gate holds writes until durable |
| routing | cached owner record, then at most one authoritative reread |
| peer security | private network plus versioned, HMAC-authenticated peer HTTP |
| idle cells | hibernation; durable wake hints for armed alarms |
| expired node session | elected waker reconciles indexed cell ownership and alarm truth |
| capacity | admission forwarding plus LRU pressure shedding |
| Managed Control Plane | commercial automation and visibility; never serving authority |

Peer HTTP does not terminate TLS. Operators must use a private network or an
encrypted overlay such as WireGuard or Tailscale. The bucket is also the fleet
administrator boundary: credentials can read state, deployments, ownership,
and the peer secret.

## Canonical reading paths

### Build and change celld

- [`DESIGN.md`](DESIGN.md) — architecture and rationale.
- [`design-principles.md`](design-principles.md) — review rules and invariants.
- [`dev-environment.md`](dev-environment.md) — build/test loop and repository
  boundaries.
- [`designs/dst.md`](designs/dst.md) — deterministic-test coverage and
  wishlist.
- [`designs/rpo-zero.md`](designs/rpo-zero.md) — the RPO=0 durability contract
  (shipped): the output gate and the in-process `celld-ltx` replicator.
- [`designs/wake-entry-consume.md`](designs/wake-entry-consume.md) — deleting a
  wake entry once its alarm is consumed, and why the durability proof has to
  come from the output gate rather than a second probe.
- [`finding-parallel-implementations.md`](finding-parallel-implementations.md) —
  how to detect a decision the shell reimplements instead of running.
- [`http-performance.md`](http-performance.md) — request-path measurement
  method.
- [`log.md`](log.md) — latest changes and exact evidence.

### Understand the engine

- [`runtime-choice.md`](runtime-choice.md) and
  [`running-real-workers.md`](running-real-workers.md) — V8 integration and
  compatibility evidence.
- [`litestream.md`](litestream.md) — the optional Litestream backend and its
  limits (the default replicator is in-process `celld-ltx`).
- [`object-storage-cas.md`](object-storage-cas.md) — ownership authority.
- [`alarms.md`](alarms.md) — alarm scheduling, hibernation, and dead-node
  reconciliation.
- [`websocket-hibernation.md`](websocket-hibernation.md) — socket lifetime and
  ownership.
- [`adding-nodes.md`](adding-nodes.md) — discovery, reachability, and capacity.
- [`deployments.md`](deployments.md) — standalone deploy protocol and schema
  boundary.

### Prepare and operate a release

- [`first-release-roadmap.md`](first-release-roadmap.md) — v0.0.1 contract and
  open gates.
- [`release-lab.md`](release-lab.md) — lab method, known-green envelope, and
  red frontiers.
- [`releases.md`](releases.md) — release workflow and immutable publication.
- [`installation-and-updates.md`](installation-and-updates.md) — native and
  container distribution.
- [`spec-sheet.md`](spec-sheet.md) — predictions and measured operating values.

### Build the managed product

- [`cmcp.md`](cmcp.md) — Managed Control Plane architecture and authority
  boundary.
- [`cmcp-roadmap.md`](cmcp-roadmap.md) — current milestones and blockers.
- [`pricing.md`](pricing.md) — metering and product economics.
- [`hosted-coordination.md`](hosted-coordination.md) — advisory presence.
- [`cmcp-byo-storage.md`](cmcp-byo-storage.md) — managed experience with a
  customer-owned bucket.

### Product and market

- [`product-shape.md`](product-shape.md) — what is open, managed, and sellable.
- [`do-cost-crossover.md`](do-cost-crossover.md) and
  [`idle-economics.md`](idle-economics.md) — cost thesis.
- [`competitors.md`](competitors.md) — adjacent actor and state platforms.
- [`scope-beyond-do.md`](scope-beyond-do.md) — deliberate compatibility
  boundary.

## Evidence and history

The pages above describe the current system. Dated audits, `p0/`, old candidate
designs, setup-friction reports, and [`PLAN.md`](PLAN.md) are historical
evidence. They may use superseded terminology or describe mechanisms that were
later replaced. Do not silently modernize them; link the current conclusion
from the relevant canonical page and append corrections to `log.md`.

The house test rule is simple: **a test earns its place by failing when the
mechanism is removed or broken**. Runtime bugs should receive the cheapest
deterministic ratchet that can express the invariant, including a `tests/dst/`
case when the failure can be modeled sans I/O.
