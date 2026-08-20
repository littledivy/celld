# Wiki index

## Current state

celld is a public but unannounced, standalone-first alpha, licensed
Apache-2.0. v0.0.1 and v0.0.2 are tagged; the workspace is at 0.1.0 and the
launch is gated on the next release. The open engine embeds V8, accepts
supported Wrangler projects through `celld deploy`, and serves stateless
Workers and Durable Objects on ordinary Linux machines. Each object owns one
SQLite database; celld replicates it in-process as LTX to an S3-compatible
bucket, and a synchronous output gate holds a write's response until it is
durable (RPO=0). Conditional bucket writes provide cell ownership and fencing
without consensus, a seed list, or a serving control plane. There is no
external replicator: the Litestream subprocess was retired, and Litestream
survives only as the differential-test oracle `celld-ltx` is verified against.

The multi-node path is real, not aspirational. The release lab has held 10,000
resident cells and 20,000 WebSocket clients across ten Vultr nodes, exercised
node loss, pressure shedding, recurring alarms, static assets, and nested actor
calls, and preserved exact workload ledgers. The lab has also found limits:

- 20,000 addressable cells over a roughly 10,000-resident cap can form a
  nested-call residency wait graph under whole-fleet takeover pressure.
- A node at its resident ceiling could shed a resident to accept a placement it
  should decline. Fixed 2026-08-05 by splitting residency from RSS pressure
  ([`designs/placement-sheds-at-the-watermark.md`](designs/placement-sheds-at-the-watermark.md)).
- A consumed alarm's wake entry can outlive its alarm, because the deletion
  proof is a probe that refuses for never-registered databases
  ([`designs/wake-entry-consume.md`](designs/wake-entry-consume.md)).
- L0 chains and superseded epoch prefixes accumulate in the bucket with no
  compaction or GC
  ([`designs/ltx-compaction.md`](designs/ltx-compaction.md)).
- `celld diagnose` does too much sequential work when a bucket contains
  hundreds of expired node sessions.
- R2 tail latency and replication upload cost are meaningful parts of the
  operating envelope; the lab treats them as measured dependencies.

Those are alpha frontiers, not reasons to obscure what already works. See
[`release/release-lab.md`](release/release-lab.md) for the evidence and
[`launch/cold-review-1.md`](launch/cold-review-1.md) for the open list a cold
outside reader produced.

## Architecture in one page

| concern | authority or mechanism |
| --- | --- |
| deployment | immutable bundle objects plus `deploy/current.json` in the bucket |
| membership | expiring node-session records in the bucket |
| ownership | conditional-write cell lease with a fencing epoch |
| durability | one SQLite database per cell, replicated in-process as LTX; an output gate holds a write's response until durable |
| routing | cached owner record, then at most one authoritative reread |
| peer security | private network plus versioned, HMAC-authenticated peer HTTP |
| idle cells | eviction to hibernated or inactive; durable wake entries written at arm time |
| expired node session | elected waker reconciles indexed cell ownership and alarm truth |
| capacity | admission forwarding plus LRU pressure shedding |
| Managed Control Plane | commercial automation and visibility; never serving authority |

Peer HTTP does not terminate TLS. Operators must use a private network or an
encrypted overlay. The bucket is also the fleet administrator boundary: its
credentials can read state, deployments, ownership, and the peer secret.

## Where things live

Each directory holds one page per subject. Start at the directory, not a
search.

### [`engine/`](engine/) — how the shipped runtime works

[`ownership.md`](engine/ownership.md) is the compare-and-swap authority.
[`alarms.md`](engine/alarms.md) and
[`alarm-index-convergence.md`](engine/alarm-index-convergence.md) cover alarm
scheduling, eviction, and dead-node reconciliation.
[`replication.md`](engine/replication.md) holds the epoch invariant and the
density numbers. [`adding-nodes.md`](engine/adding-nodes.md) and
[`global-topology.md`](engine/global-topology.md) cover discovery, capacity,
and reach. [`deployments.md`](engine/deployments.md) is the standalone deploy
protocol. [`dst-s0-boundary.md`](engine/dst-s0-boundary.md) records the
execution-domain boundary and its zero-unclassified audit.
[`dst-s1-single-node.md`](engine/dst-s1-single-node.md) records the real
single-node durability World, its restore oracle, and its acceptance limits.
[`dst-s2-logical-crash.md`](engine/dst-s2-logical-crash.md) records the local
whole-node mechanisms and the deliberately narrow logical-crash contract.
[`dst-s3-fleet-world.md`](engine/dst-s3-fleet-world.md) records the shipping
fleet World, frozen log transport, proof fallback, and recovery limits.
[`dst-s5a-sqlite.md`](engine/dst-s5a-sqlite.md) records the SQLite-only
persistence-order model, its independent legal-image checker, and the remaining
whole-filesystem boundary.
[`dst-s5b-filesystem.md`](engine/dst-s5b-filesystem.md) records the whole-node
filesystem model, its kill and power legal-image rules, and the real-kill
validation that remains for S5c.
[`dispatch.md`](engine/dispatch.md),
[`async-ops.md`](engine/async-ops.md) and
[`workers-compat.md`](engine/workers-compat.md) are the request path and the
JavaScript surface. [`scope.md`](engine/scope.md) is the deliberate
compatibility boundary. [`decision-core.md`](engine/decision-core.md) states
the sans-IO core's contract, and
[`v1-failure-modes.md`](engine/v1-failure-modes.md) is the recurrence audit
against the previous generation.

### [`designs/`](designs/) — design records and live proposals

Shipped and recorded: [`celld.md`](designs/celld.md) (the deterministic core),
[`rpo-zero.md`](designs/rpo-zero.md) (the durability contract),
[`retire-fake-litestream.md`](designs/retire-fake-litestream.md),
[`static-assets.md`](designs/static-assets.md),
[`worker-loader.md`](designs/worker-loader.md),
[`binary-size.md`](designs/binary-size.md),
[`s3-client-dedup.md`](designs/s3-client-dedup.md),
[`gcs-support.md`](designs/gcs-support.md),
[`arm-time-wake.md`](designs/arm-time-wake.md),
[`deploy-without-cmcp.md`](designs/deploy-without-cmcp.md),
[`operational-minimalism.md`](designs/operational-minimalism.md) (the front
door, certificates, and rollout are deleted mechanisms),
[`placement-sheds-at-the-watermark.md`](designs/placement-sheds-at-the-watermark.md),
[`pressure-reads-memory-in-use.md`](designs/pressure-reads-memory-in-use.md)
(why the shedding latch reads the memory cells hold and not RSS),
[`storage-conformance.md`](designs/storage-conformance.md) (proving the bucket
can fence, and what the probe deliberately skips),
[`cron-triggers.md`](designs/cron-triggers.md) (the `scheduled` handler on a
reserved cell's alarm, and why single firing needed nothing new).

Implemented but not yet validated live:
[`azure-support.md`](designs/azure-support.md) (the `az://` backend — the
conditional-write contract awaits a run against a real Azure account, and its
live checklist is in the record).

Open: [`coordination-hardening.md`](designs/coordination-hardening.md) (the
tracker for the Cellarium and TLA+ review findings),
[`ltx-compaction.md`](designs/ltx-compaction.md) (the Litestream-aligned
compactor, retention, and epoch-GC plan),
[`zero-downtime-upgrades.md`](designs/zero-downtime-upgrades.md) (portable
binary replacement and live application-version transition),
[`wake-entry-consume.md`](designs/wake-entry-consume.md),
[`d1.md`](designs/d1.md) (a SQL binding onto a reserved cell, and the five
parts of it that are not thin),
[`github-pr-previews.md`](designs/github-pr-previews.md).

Rejected, with the reasons worth not re-litigating:
[`comparison.md`](designs/comparison.md),
[`wake-index-cell.md`](designs/wake-index-cell.md),
[`wake-index-per-node-p0f.md`](designs/wake-index-per-node-p0f.md),
[`do-fast-path.md`](designs/do-fast-path.md).
[`dst.md`](designs/dst.md) is the deterministic-simulation coverage record.

### [`release/`](release/) — build, ship, and measure

[`dev-environment.md`](release/dev-environment.md) is the build and test loop
and the repository boundaries. [`ci.md`](release/ci.md) is the CI tiers and the
nightly watch. [`dst-operations.md`](release/dst-operations.md) is the World
replay, shrinker, artifact, and T0–T2 operating contract.
[`releases.md`](release/releases.md) is the release machinery
and [`installation-and-updates.md`](release/installation-and-updates.md) is
distribution. [`release-lab.md`](release/release-lab.md) is the lab method and
the known-green envelope; [`spec-sheet.md`](release/spec-sheet.md) is the
predicted-versus-measured ledger;
[`measurement-plan.md`](release/measurement-plan.md) and
[`http-performance.md`](release/http-performance.md) are the measurement method
and the curated request-path numbers.

### [`launch/`](launch/) — the announcement and what gates it

[`north-star.md`](launch/north-star.md) is the one-sentence product test, now
literally the homepage hero.
[`round-7-friction-log.md`](launch/round-7-friction-log.md) is the run behind
that public promise. [`launch-tweet.md`](launch/launch-tweet.md) is the draft
and its gate; [`reception-day-one.md`](launch/reception-day-one.md) is what HN
and X actually said on 2026-08-05 and the work it implies;
[`cold-review-1.md`](launch/cold-review-1.md) is an outside
reader's pass over celld.dev and the open items it left;
[`amplification.md`](launch/amplification.md) is the post-launch list.

### [`commercial/`](commercial/) — the Managed Control Plane

Deferred, not abandoned. [`cmcp.md`](commercial/cmcp.md) is the architecture
and the authority boundary, with an honest built / built-then-deleted /
never-started status. [`economics.md`](commercial/economics.md) is the value
metric and the abuse-bound trilemma.
[`managed-storage.md`](commercial/managed-storage.md) is storage policy,
export, and BYO. [`console.md`](commercial/console.md) is the product shape.

### [`market/`](market/) — why anyone would use this

[`competitors.md`](market/competitors.md) is the landscape.
[`cost.md`](market/cost.md) is the cost thesis and the idle-cost lesson.
[`do-reliability.md`](market/do-reliability.md) and
[`reliability-vs-cf.md`](market/reliability-vs-cf.md) are the honest-claims
decomposition. [`product-shape.md`](market/product-shape.md) is what is open,
managed, and sellable. [`market-size.md`](market/market-size.md) is the
beachhead. [`do-migration.md`](market/do-migration.md) is the unbuilt import
path.

### [`history/`](history/) — dated evidence

[`p0/`](history/p0/) holds the falsification reports that set the invariants:
fencing, protocol, simulation, deploy, and the remeasure chain. Alongside them
are the dated audits ([`audit-2026-07-25.md`](history/audit-2026-07-25.md),
[`test-vacuity-2026-07-25.md`](history/test-vacuity-2026-07-25.md),
[`dst-production-audit-2026-08-02.md`](history/dst-production-audit-2026-08-02.md),
[`cellarium-review-2026-08-06.md`](history/cellarium-review-2026-08-06.md)),
the setup-friction logs, and superseded records. These pages are preserved as
of their date. Do not modernize them: correct the current page and record the
correction in that commit's message.

The house test rule is simple: **a test earns its place by failing when the
mechanism is removed or broken**. Runtime bugs should receive the cheapest
deterministic ratchet that can express the invariant, including a `tests/dst/`
case when the failure can be modeled sans I/O.
