# Wiki index

Archived sources in `../raw/`; the dated `raw/do-docs-<date>/` snapshots are the
DO compatibility spec (re-fetch into a new dated dir, never overwrite).

Core docs: [DESIGN](DESIGN.md) (what and why, with 2026-07-22 amendments),
[PLAN](PLAN.md) (staged plan of action with numeric gates), and
[designs](designs/) (candidates + comparison). Stage 0 reports are in
[p0](p0/), including the [dispatch study](p0/DO-DISPATCH-RESEARCH.md) and
[full remeasurement](p0/REMEASURE-2026-07-24.md); their executable harnesses
live in `../tests/p0/`.

**Monorepo and public export:** the engine lives at `cells/` in this repo;
`denoland/cells` is frozen. The export design — snapshot releases, leak
gates, tag/version invariants, contribution policy — is recorded in
[`raw/cells-monorepo-design.md`](../raw/cells-monorepo-design.md) and is
the reference for that future work.

**Managed product plan:** [CMCP](cmcp.md) — the complete `curl | sh` →
argument-free `celld` onboarding flow, automatic per-fleet R2 provisioning,
advisory presence, outage-independent serving, standalone parity, free-tier
shape, paid managed-storage metering, and the required dual-path tests.
[CMCP roadmap](cmcp-roadmap.md) turns that design into shippable milestones
with status checklists and exit gates.

**Start here for development / handoff:** [dev-environment](dev-environment.md)
— the build box (road-crib), edit→build→test loop, and where the current
full-Dactyl compatibility example stands. Before broad changes, read this
index, the relevant topic pages, and the latest entries in [log](log.md). The
working contract in `dev-environment` records the public/private repository
boundary and the fast-path performance rule.

## Market / competitors

- [durable-objects-reliability](durable-objects-reliability.md) — DO's
  operational reputation problem; the market opening.
- [do-traps](do-traps.md) — orangecloud's four traps sorted into legibility wins
  (ours to earn) vs abstraction-inherited; designing the I/O-gate deadlock out,
  and why that hinges on the runtime choice.
- [competitors](competitors.md) — full landscape Jul 2026: sandboxes, actors,
  durable execution, big-lab runtimes; the open ground.
- [fly-sprites](fly-sprites.md) — closest commercial cousin; validates
  bucket-as-spine; hosted-only VMs; pricing.
- [rivet](rivet.md) — most direct competitor; open-core actors for agents;
  database-as-spine, not bucket.
- [agent-state-market](agent-state-market.md) — how agent state is persisted
  today; OpenClaw signal; complaint-driven design lessons.

## Technical foundations
- [dev-environment](dev-environment.md) — the road-crib build/run box,
  edit→build→test loop, deploys in MinIO, and the current full-Dactyl
  compatibility handoff state.
- [running-real-workers](running-real-workers.md) — compat sprint: v8-150+
  aligned ICU, ES module resolution (cloudflare:workers/node stubs/text
  modules), the DO SqlStorage API, real Cloudflare Agents, and the full Dactyl
  Worker running on celld.
- [http-performance](http-performance.md) — **the durable request-path perf
  reference**: where cost goes, the measured levers (in-isolate DO dispatch,
  native body crossings, per-core serve), the five-number methodology
  (RPS/p50/p99/max/RSS), current numbers, and the recurring learnings. A
  standing theme; cross-ref [[spec-sheet]] §7.

- [litestream-05](litestream-05.md) — LTX, native leases, wildcard replication,
  VFS; v0.5.14 state; adopt/avoid/risk positions.
- [object-storage-cas](object-storage-cas.md) — CAS support matrix;
  bucket-as-coordinator prior art; fencing; lease economics (per-node
  imperative).
- [cmcp](cmcp.md) — Cells Managed Control Plane product/architecture plan:
  onboarding, provisioning, credentials, presence, failure semantics, managed
  R2 billing, and production test matrix.
- [cmcp-roadmap](cmcp-roadmap.md) — implementation order from the shared local
  configuration through managed provisioning, offline-proof, presence, lazy
  leases, bounded free storage, and paid managed R2.
- [cmcp-byo-storage](cmcp-byo-storage.md) — the managed + customer-owned bucket
  mode: descriptor-only enrollment, local AWS credential chain, offline
  restart, dashboard boundaries, and explicit non-migration semantics.
- [lazy-lease-shadow-triage](lazy-lease-shadow-triage.md) — replay-safe
  lifecycle-decision intake, operator-to-corpus triage, overflow blockers, and
  the bounded shadow-soak gate required before lazy authority can be enabled.
- [product-funnel](product-funnel.md) — bounded, replay-safe managed-start
  through usage-pressure milestones, explicit mixed subject units, advisory
  failure semantics, and the intentionally absent paid producer.
- [managed-storage-abuse-bound](managed-storage-abuse-bound.md) — why direct R2
  credentials plus delayed analytics cannot provide a hard no-card free-tier
  cost ceiling, including the measured lag probe and rollout options.
- [managed-storage-suspension](managed-storage-suspension.md) — the implemented
  reversible provisioning hold, why delayed analytics never revoke live
  credentials, and the required hard-containment/read-export gates.
- [managed-storage-containment](managed-storage-containment.md) — the explicit
  fleet-wide provider-revocation state machine, per-credential retry ledger,
  injected partial/process-death failures, and recovery boundary.
- [managed-storage-export](managed-storage-export.md) — the expiring,
  bucket-scoped read-only recovery handoff, metadata-only D1 lifecycle,
  consistency boundary, failure matrix, and completed production provider
  validation.
- [hosted-coordination](hosted-coordination.md) — design draft for a
  non-authoritative hibernating DO control channel, authoritative lazy R2
  leases, one dedicated managed bucket per fleet, free-tier economics, and
  outage-independence gates.
- [isolate-multitenancy](isolate-multitenancy.md) — V8 security layering,
  density numbers, hibernation = eviction; tenant = process.
- [scope-beyond-do](scope-beyond-do.md) — DO-shaped features (D1, Workflows) are
  in reach; different primitives (R2, KV) are out.
- [runtime-choice](runtime-choice.md) — historical workerd vs runtime-control
  tradeoff; the settled implementation embeds raw `rusty_v8` (not
  `deno_core`) and runs the Worker script without becoming the Workers
  platform.
- [ci](ci.md) — v2 CI shape: simulator as the gate, guards against invisible
  failure, no flaky retries.
- [releases](releases.md) — private trusted-main gate, four-platform native
  builds, immutable R2 release layout, `edge`/`stable` promotion, installer,
  credentials, and first-release bootstrap.
- [installation-and-updates](installation-and-updates.md) — operator-facing
  install/update commands, default control-plane authentication, the
  `--no-control-plane` standalone path, required bucket configuration, and the
  private release/promotion runbook.
- [service-bindings](service-bindings.md) — complete design for
  `[[services]]`; same-node co-hosting is implemented (one level, `fetch()`
  only). Covers the resident fast path, WorkerEntrypoint RPC, cross-node
  discovery, and the density tradeoff.
- [workerd-tests](workerd-tests.md) — suite-level Apache-2.0 port checklist
  across five families: Durable Objects, Web-platform APIs, WPT, `node:`
  compatibility, and server/config behavior. Runs through `cargo test` from a
  provenance-siloed `tests/workerd/` tree.
- [deterministic-sim-testing](deterministic-sim-testing.md) — DST ecosystem Jul
  2026; sans-IO requirements; harness as product credibility.
- [websocket-hibernation](websocket-hibernation.md) — the DO hibernation
  contract; socket ownership must live in the gateway, not the isolate.
- [durable-execution-fibers](durable-execution-fibers.md) — CF's fiber API;
  1-2x/day eviction disclosure; the stash() durability problem.
- [adding-nodes](adding-nodes.md) — there is no join; bucket as routing table;
  the rebalance gap.
- [do-cost-crossover](do-cost-crossover.md) — DO's meters vs a self-hosted box;
  residency not scale is the axis; ~$4.15/mo per resident cell.
- [idle-economics](idle-economics.md) — ownership linger, the waker, cost
  arithmetic; cheap and reliable are the same requirement.
- [alarms](alarms.md) — wake-on-alarm for hibernated cells: DO contract,
  three-tier design, economics, roadmap, corrections ledger.
- [global-topology](global-topology.md) — geo-DNS pools, cross-region bucket
  latency, shard-don't-stretch, 4-region worked pricing.
- [reliability-vs-cf](reliability-vs-cf.md) — reliability decomposed; four axes
  are structural wins, two are theirs.
- [regional-pinning](regional-pinning.md) — what a cell is bound to; machine vs
  bucket vs quorum; durability domain = bucket; region-survival options.

## Agent ecosystem

- [agent-tooling-signals](agent-tooling-signals.md) — pi, just-bash; the
  userland-computer thesis.

## Ours

- [spec-sheet](spec-sheet.md) — predicted min/typ/max with conditions; density
  sensitivity; written before measurement.
- [measurement-plan](measurement-plan.md) — instrumentation, the write-cadence
  sweep, how to verify the cost model rather than demo it.
- [test-cluster](test-cluster.md) — falsifiable goals, Phase 0 (one box) before
  the four-region cluster.

- [market-size](market-size.md) — npm proxies; DO refugees are low hundreds of
  teams; compatibility is distribution, not a market boundary.
- [pricing](pricing.md) — percentages of customer spend; the cheapness ceiling;
  price the workflow (seats), not the infrastructure.
- [product-shape](product-shape.md) — single-tenant deletes the isolate security
  problem; why control-plane-only is forced; the hosted-waker candidate.
- [maintenance-free](maintenance-free.md) — what is free by construction vs the
  two permanent obligations (V8 treadmill, someone else's roadmap); the revenue
  tension.
- [environments](environments.md) — staging/prod/previews as isolated state
  universes; promotion is a pointer flip.
- [deployments](deployments.md) — wrangler as deploy client; canary by cell
  population, not red/green; schema is the hard part.
- [worker-do-dispatch](worker-do-dispatch.md) — the stateless Worker is the DO
  dispatch entrypoint; env.DO.get(id) is the routing seam.
- [do-migration](do-migration.md) — lazy read-through from existing DOs;
  enumeration works, idFromName is one-way; the adoption wedge.

- [v1-failure-modes](v1-failure-modes.md) — the 89-commit lock file; six failure
  classes from v1's history scored against v2.
- [cells-v1-lessons](cells-v1-lessons.md) — postmortem of v1; five lessons.
- [design-principles](design-principles.md) — working principles to test
  candidate designs against.
