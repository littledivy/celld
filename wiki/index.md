# Wiki index

**The premise.** The hard distributed problems belong to somebody else:
durability and replication to litestream, ownership arbitration to the
bucket's compare-and-swap. Our job is to not re-implement either
([design-principles](design-principles.md) #4, [litestream](litestream.md)).
Where that holds, the design has converged; where it does not, it has
not — and that is measured, not asserted
([alarm-index-convergence](alarm-index-convergence.md)).

**What this system is.** Cells is a self-hosted Durable Objects runtime: a
single Rust binary (`celld`, MIT, at `celld/` in this monorepo) that embeds
raw `rusty_v8`, runs unmodified Wrangler bundles, and gives every durable
object its own SQLite database. There is no consensus layer and no
node-to-node coordination: an S3-compatible bucket is the only coordinator —
ownership is a compare-and-swap lease, state replicates as LTX via
litestream, alarms wake hibernated cells through a durable bucket index.
Around the engine sits the closed-source Managed Control Plane (CMCP, this
repo's `control-plane/`) on Cloudflare Workers: enrollment, managed buckets, deploys,
fleet console — advisory by construction, never an ownership or serving
authority. The business thesis: DO's programming model is excellent and its
operational story is not; self-hosting the same model is structurally more
reliable (single-tenant blast radius, legible failure) and ~an order of
magnitude cheaper for resident fleets. The moat is the private verification
corpus in `tests/`, not the engine code.

**Status (2026-07-30).** `denoland/celld` is **public** but unannounced —
discovery starts with the announcement, nothing before it. Distribution is
attested GitHub Releases built by the public repo's own single `Release`
workflow (candidate ref → draft → verified promote → publish → container
phase); the R2 channel pipeline is retired. Release assets are exactly the
three `celld` binaries; Litestream and esbuild are ordinary external PATH
dependencies. Peer protocol is 2 (WebSocket acceptance travels in-band, so
proxied peer links work); DO writes run ~4.6–7.4x faster after dropping
SQLite's silent per-commit fsync (see [[exe-dev-cluster-dx]]). Remaining
before the announcement: enable release immutability after the final
verified cycle, then the end-to-end anonymous checks in [[releases]].

**Reading order for a new agent:**

1. [DESIGN](DESIGN.md) — what and why: architecture, cost thesis, product.
2. [design-principles](design-principles.md) — the rules candidate designs
   are tested against; the fastest way to predict a review.
3. [dev-environment](dev-environment.md) — build/test loop, platform
   caveats, where the current compatibility example stands.
4. [alarms](alarms.md) — the alarm-wake system, and a worked example of the
   house method: contract → simulator → implementation → gates.
5. The latest entries of [log](log.md) — append-only project memory; the
   ground truth for "what just happened". Never compacted.
6. [cmcp](cmcp.md) + [cmcp-roadmap](cmcp-roadmap.md) — the managed product
   and its milestone/exit-gate state.
7. [first-release-roadmap](first-release-roadmap.md) — the standalone v0.0.1
   scope and gates, centered on a 10,000-cell multi-node proof.

**If you are the next agent, start here (2026-07-26).** Two audits and a
week of alarm work just landed; the state of play and what to do next is
in three pages, in this order:

1. [alarm-index-convergence](alarm-index-convergence.md) — is the
   distributed-systems problem converging? Two subsystems yes, one no,
   with the evidence and a concrete proposal. **Has the ranked next
   steps.** Read before adding anything to the alarm path — then read
   the two candidate designs, both scored against what v1 already tried
   and paid for: [designs/wake-index-per-node](designs/wake-index-per-node.md)
   (currently preferred) and [designs/wake-index-cell](designs/wake-index-cell.md).
2. [test-vacuity-2026-07-25](test-vacuity-2026-07-25.md) — which tests
   can actually fail. Several could not, including the simulator's own
   gate. Most findings are still open.
3. [audit-2026-07-25](audit-2026-07-25.md) — the code review that
   started it; ranked open findings, several untouched.

The one-line summary of the method that produced all of it: **a test
earns its place by failing.** Every fix this week was verified in both
directions — with the fix and without it — and three separate times a
confident hypothesis was wrong and a state dump was right.

House rules that surprise newcomers: tests for `celld/` live in `tests/`
and never move (thin public coverage is intentional); predictions carry
MEASURED/PREDICTED tags and falsified ones are recorded, not erased; no
retry makes a test green; request-path changes need the five-number
report ([http-performance](http-performance.md)); wall-clock is never a
correctness input; advisory subsystems (presence, hints, the waker lease)
must be unable to affect authority.

**Monorepo and public export:** the engine lives at `celld/`;
`denoland/celld` is frozen. The export design — snapshot releases, leak
gates, tag/version invariants, contribution policy — is recorded in
[`raw/cells-monorepo-design.md`](../raw/cells-monorepo-design.md).
Archived sources live in `../raw/`; the dated `raw/do-docs-<date>/`
snapshots are the DO compatibility spec (re-fetch into a new dated dir,
never overwrite). Stage-0 measurement reports are in [p0](p0/) — dated
historical records, never edited — with their executable harnesses in
`../tests/p0/`.

## Market / competitors

- [durable-objects-reliability](durable-objects-reliability.md) — DO's
  operational reputation problem; the market opening.
- [do-traps](do-traps.md) — orangecloud's four traps sorted into legibility
  wins (ours to earn) vs abstraction-inherited.
- [competitors](competitors.md) — full landscape Jul 2026: sandboxes,
  actors, durable execution, big-lab runtimes; the open ground.
- [fly-sprites](fly-sprites.md) — closest commercial cousin; validates
  bucket-as-spine; hosted-only VMs; pricing.
- [rivet](rivet.md) — most direct competitor; open-core actors for agents;
  database-as-spine, not bucket.
- [agent-state-market](agent-state-market.md) — how agent state is
  persisted today; OpenClaw signal; complaint-driven design lessons.
- [market-size](market-size.md) — npm proxies; DO refugees are low hundreds
  of teams; compatibility is distribution, not a market boundary.

## Engine

- [runtime-choice](runtime-choice.md) — raw `rusty_v8` (not `deno_core`,
  not workerd); run the Worker script without becoming the Workers platform.
- [running-real-workers](running-real-workers.md) — the compat sprint that
  got real Cloudflare Agents and the full Dactyl Worker running.
- [http-performance](http-performance.md) — **the durable request-path perf
  reference**: measured levers, five-number methodology, current numbers.
- [cell-memory-optimization](cell-memory-optimization.md) — what the 3.7 MB
  is made of; snapshots and V8 flags rejected, deferral proven; read the
  ceiling section before starting any of it.
- [alarms](alarms.md) — wake-on-alarm for hibernated cells: DO contract,
  the shipped three-tier design, economics, verification.
- [object-storage-cas](object-storage-cas.md) — CAS support matrix;
  bucket-as-coordinator prior art; fencing; lease economics.
- [litestream](litestream.md) — **the contract**: what we delegate to
  litestream, what we keep and why, verified v0.5.15 capabilities, and
  the known defects. Read before designing anything touching durability,
  replication, or discovery.
- [litestream-05](litestream-05.md) — version research behind that
  contract: LTX, directory watch, the pinned build; adopt/avoid/risk.
- [websocket-hibernation](websocket-hibernation.md) — the DO hibernation
  contract; socket ownership lives in the gateway, not the isolate.
- [service-bindings](service-bindings.md) — `[[services]]`: same-node
  co-hosting, resident fast path, WorkerEntrypoint RPC.
- [scope-beyond-do](scope-beyond-do.md) — DO-shaped features (D1,
  Workflows) are in reach; different primitives (R2, KV) are out, enforced.
- [isolate-multitenancy](isolate-multitenancy.md) — V8 layering, density,
  hibernation = eviction; superseded by single-tenancy but kept for record.
- [durable-execution-fibers](durable-execution-fibers.md) — CF's fiber API;
  the stash() durability problem.

## Distribution & topology

- [first-release-roadmap](first-release-roadmap.md) — what must be true before
  v0.0.1: standalone multi-node correctness, the durable chatroom workload,
  the 10,000-cell cost/failure experiment, and release hygiene.
- [release-lab](release-lab.md) — the repeatable multi-node hill-climb loop:
  fast exact-commit candidates, cache boundaries, evidence, and promotion into
  the full release gate.
- [adding-nodes](adding-nodes.md) — there is no join; bucket as routing
  table; shedding; the rebalance gap.
- [regional-pinning](regional-pinning.md) — what a cell is bound to;
  durability domain = bucket.
- [global-topology](global-topology.md) — geo-DNS pools, cross-region
  bucket latency, shard-don't-stretch.
- [replication-density](replication-density.md) — litestream-per-node
  model, measured RSS, the density ceiling.
- [do-migration](do-migration.md) — lazy read-through from existing DOs;
  the adoption wedge.
- [worker-do-dispatch](worker-do-dispatch.md) — the stateless Worker is the
  DO dispatch entrypoint.
- [environments](environments.md) — staging/prod/previews as isolated state
  universes; promotion is a pointer flip.
- [deployments](deployments.md) — wrangler as deploy client; canary by cell
  population; schema is the hard part.
- [north-star-handoff](north-star-handoff.md) — **start here to continue
  this work**: the hill-climb method, state of the ground, and traps
  already paid for.
- [north-star](north-star.md) — the goal in one sentence: an agent, given
  "create me a vite chat room app, deploy with celld.dev and exe.dev",
  gets there unaided. Falsifiable, with a scorecard.
- [agent-setup-friction-2026-07-27](agent-setup-friction-2026-07-27.md) — an
  agent provisioning two VMs and running celld: what blocked it (headless
  enrolment, hostname advertise) and what worked.
- [designs/deploy-without-cmcp](designs/deploy-without-cmcp.md) — research:
  how self-hosters deploy with no control plane, what the bucket contract
  already gives them, and why the tooling is punted.
- [designs/static-assets](designs/static-assets.md) — proposed shared design
  for Wrangler `assets.directory`: versioned content-addressed blobs, lazy
  per-node caching, CMCP upload sessions, and the same standalone bucket
  format.
- [designs/github-pr-previews](designs/github-pr-previews.md) — proposed
  GitHub App and wildcard preview ingress: one isolated Cells environment per
  PR, reached through an outbound tunnel to a self-hosted preview runner.
- [designs/sqlite-explorer](designs/sqlite-explorer.md) — read-only durable
  cell inventory, schema inspection, and bounded table previews from bucket
  replicas without waking application code.

## Verification

- [alarm-index-convergence](alarm-index-convergence.md) — scores each
  distributed subsystem; why alarm discovery is large, why that turned out
  to be its floor rather than a defect, and why the subsystem is now
  parked. Evidence in
  [designs/wake-index-per-node-p0f](designs/wake-index-per-node-p0f.md).
- [test-vacuity-2026-07-25](test-vacuity-2026-07-25.md) — mutation audit of
  the corpus: which tests can actually fail, and which invariants cannot.
  Read with the audit below.
- [audit-2026-07-25](audit-2026-07-25.md) — five-way code review: the
  simulator gated nothing, silent alarm loss, cross-fleet takeover; open
  findings ranked. Read before trusting a green suite.
- [deterministic-sim-testing](deterministic-sim-testing.md) — sans-IO state
  machines, adversarial seeded schedules; the harness as credibility.
- [workerd-tests](workerd-tests.md) — the Apache-2.0 port checklist across
  five suite families; runs through `cargo test`.
- [ci](ci.md) — simulator as the gate; guards against invisible failure; no
  flaky retries.
- [test-cluster](test-cluster.md) — falsifiable goals; one box before the
  four-region cluster.
- [measurement-plan](measurement-plan.md) — verify the cost model rather
  than demo it.
- [spec-sheet](spec-sheet.md) — min/typ/max with conditions; measured where
  measured, predicted where not; falsifications recorded.
- [v1-failure-modes](v1-failure-modes.md) — six failure classes from v1's
  history scored against v2.
- [cells-v1-lessons](cells-v1-lessons.md) — postmortem of v1; five lessons.

## Managed product (CMCP)

- [cmcp](cmcp.md) — onboarding, provisioning, credentials, presence,
  failure semantics, managed billing, test matrix.
- [cmcp-roadmap](cmcp-roadmap.md) — milestones with status checklists and
  exit gates.
- [cmcp-byo-storage](cmcp-byo-storage.md) — managed + customer-owned
  bucket; descriptor-only enrollment; non-migration semantics.
- [lazy-lease-shadow-triage](lazy-lease-shadow-triage.md) — lifecycle
  decision intake and the shadow-soak gate before lazy authority.
- [product-funnel](product-funnel.md) — managed-start through
  usage-pressure milestones.
- [managed-storage-abuse-bound](managed-storage-abuse-bound.md) — why
  delayed analytics cannot cap a no-card free tier.
- [managed-storage-suspension](managed-storage-suspension.md) — reversible
  provisioning hold; analytics never revoke live credentials.
- [managed-storage-containment](managed-storage-containment.md) —
  fleet-wide provider-revocation state machine.
- [managed-storage-export](managed-storage-export.md) — expiring read-only
  recovery handoff.
- [hosted-coordination](hosted-coordination.md) — the non-authoritative
  presence DO and its outage-independence gates.
- [releases](releases.md) — attested GitHub Releases via the candidate-ref
  flow; leak gates; verified promotion; launch sequence.
- [installation-and-updates](installation-and-updates.md) — operator-facing
  install/update; standalone path.

## Business

- [product-shape](product-shape.md) — single-tenancy deletes the isolate
  security problem; control-plane-only is forced; what is sellable.
- [pricing](pricing.md) — the shipped resident-cell metering and managed
  storage; the cheapness ceiling.
- [do-cost-crossover](do-cost-crossover.md) — DO's meters vs a self-hosted
  box; residency is the axis; the honest ratios.
- [idle-economics](idle-economics.md) — linger, the wake system's costs,
  why cheap and reliable are the same requirement.
- [maintenance-free](maintenance-free.md) — free by construction vs the two
  permanent obligations (V8 treadmill, someone else's roadmap).
- [agent-tooling-signals](agent-tooling-signals.md) — pi, just-bash, camelAI;
  the userland-computer thesis.
- [launch-amplification](launch-amplification.md) — third-party posts to
  quote or reply to when Cells goes public.

## Historical

- [designs](designs/) — the four candidate designs and their comparison;
  design A won and became DESIGN.md.
- [p0](p0/) — Stage-0 reports: measurements, fencing, simulation,
  dispatch research, the 2026-07-24 remeasurement. Dated records.
- [PLAN](PLAN.md) — the staged plan with numeric gates that drove Stage 0.
