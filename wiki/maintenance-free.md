# Maintenance-free as a design goal

**Summary.** ry, 2026-07-23: "I kinda want to build a system that is maintenance
free." Most of the design already points this way — and the reasons are
_structural_, not disciplines to uphold. But two obligations cannot be deleted
by any architecture, and one goal (maintenance-free) pulls against another
(revenue) in a way worth naming before it is discovered. This page separates
what is free by construction from what is permanent work, so the boundary is
explicit rather than assumed.

## What is maintenance-free by construction

These are properties of the architecture, not things a maintainer keeps working:

- **No ownership coordination to maintain.** The bucket arbitrates ownership via
  compare-and-swap; there is no membership protocol, no failure detector, no
  consensus, no relocation-on-join ([[design-principles]] #1). v1's
  `distributed_lock.rs` absorbed **89 of 197 commits** precisely because
  ownership was negotiated between nodes; when it is a record arbitrated by CAS,
  that maintenance does not exist rather than being reduced
  ([[v1-failure-modes]]).
- **The control plane holds no state of its own.** It reads the customer's
  bucket ([[product-shape]]): it cannot drift, corrupt, or be the thing you get
  paged about. CP-3 (block celld.dev, assert zero impact on serving/deploys/
  alarms — [[ci]], [[deployments]]) is the standing test that keeps it a _soft_
  dependency, so a control-plane outage is never an incident.
- **The core cannot deadlock.** The sans-IO ownership core is 147 lines with no
  async, no I/O, no clock reads — it cannot block, by type signature, not by
  care (`p0/P0F-SIMULATION.md`). v1's two deadlocks (#106, #117) are
  structurally impossible.
- **Correctness is regression-guarded cheaply.** Failures replay from a seed
  corpus; the simulator runs 10⁷ steps in ~10 s ([[ci]]). No flaky integration
  tests to babysit.
- **Near-zero COGS and no fraud surface.** Single tenant + no compute + no data
  path means no abuse desk, no chargebacks, no per-tenant quota tuning
  ([[product-shape]] #11). The operational tax that sinks most infra businesses
  is absent by design.

## The obligations no architecture deletes

Two recurring costs are permanent. They are small, but they can never lapse.

### 1. The V8 patch treadmill — real but small (revised per ry 2026-07-23)

rusty_v8 rides a **~4-week Chrome cadence** (design-a-runtime risk register). A
self-hosted fleet running unpatched V8 with network access is the OpenClaw
security failure ([[market-size]]) arriving through a different door.

**ry's correction: this is not a heavy burden.** Cutting a new rusty_v8 release
is already largely automated, so bumping the runtime is routine, not a research
task. The design response is **auto-update, built in from the start**
([[deployments]]): download, verify, restart in the operator's window. The one
permanent piece is the **update channel as a supply-chain surface** — signing
keys, transparency log, staged rollout, health-check-with-rollback — which must
never lapse but is build-once infrastructure, not recurring labour. A standing
obligation, but a light one.

### 2. Compatibility is someone else's roadmap

The DO API surface is ~25 methods and bounded _today_ (`p0/AGENTS-SURVEY.md`),
but Cloudflare keeps shipping — fibers landed in the Agents SDK recently
([[durable-execution-fibers]]). Every addition is either work we absorb or a
widening gap in the "bring your existing DOs" promise ([[do-migration]]).
"Frozen contract" is _our_ intent; it is not _theirs_. This is low-frequency but
open-ended, and it is the maintenance most easily underestimated.

## The tension: maintenance-free vs. revenue

These pull in opposite directions, and the pricing work already hit this from
the other side ([[pricing]], [[product-shape]]):

- What makes a control plane **worth paying for** is that it does something
  ongoing and slightly hard.
- What makes it **maintenance-free** is that it does something thin and
  mechanical.

The waker is the sharpest instance: simultaneously the most defensible asset
_and_ non-monetisable, because at $0.22/month to self-host you cannot charge for
it.

**ry's correction (2026-07-23): the goal is self-serve that scales, not a sales
motion.** "Ideally people just buy without a conversation and it scales
appropriately" — two people should run a system serving millions. This reopens
the [[pricing]] conclusion:

- **Anchoring on the avoided DO bill implies a conversation** — a human sizing
  the customer's savings. That is exactly the headcount the goal rules out.
- **Seats are self-serve-friendly but hackable** — a team shares one login.
- Reconciliation: a **flat, published, self-serve price** (Stripe Checkout, no
  call) on a unit that grows with usage and resists sharing. Seats are the easy
  default; a self-serve _cells-under-management_ or _connected-nodes_ tier
  scales better and cannot be shared, if made legible enough to publish. Flagged
  back to [[pricing]], whose per-seat conclusion assumed the sales motion this
  goal forbids. The constraint is now explicit: **checkout is a button, not a
  call** — and the [[product-shape]] "convenience not custody" framing (the
  Tailscale/headscale model) is the resolution: self-hostable, but most pay a
  flat published price to avoid operating it, self-serve, no conversation.

### The honest framing

Maintenance-free-artifact and revenue are reconcilable if they are kept
separate:

> **A low-maintenance OSS artifact, plus invoiced human work at the moments that
> matter — migration especially.**

"Get us off Cloudflare" is a project people pay for ([[do-migration]]), and it
is the one place operator time converts to money **without creating an ongoing
obligation**: the engagement ends, the maintenance does not begin. That is the
revenue shape most compatible with the maintenance-free goal — episodic services
around a self-maintaining core, not a service that must stay up.

## Consequence for the roadmap

- The V8 auto-update pipeline (signing, transparency log, rollback) is not a
  Stage-7 nicety; it is the one piece of _permanent_ infrastructure the goal
  requires, and should be treated as core, not GTM.
- Every DO-compatibility addition should be logged against the migration promise
  so the widening gap is visible, not silent.
- Revenue experiments should favour episodic (migration engagements) over
  standing-service commitments, to keep the always-on surface as close to zero
  as the architecture already makes possible.

## Sources

ry's framing 2026-07-23. Synthesises [[product-shape]], [[pricing]],
[[deployments]], [[reliability-vs-cf]], [[v1-failure-modes]], [[ci]],
[[do-migration]], [[market-size]] and the design-a-runtime risk register. No new
external sources; this is a consolidation of positions already argued across
those pages.


