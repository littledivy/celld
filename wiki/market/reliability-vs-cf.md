# Can we be more reliable than Cloudflare?

**Summary.** Not as a single number — and anyone claiming a new distributed
system beats a five-year-old one at scale is lying. But "reliability"
decomposes, and on **four of six axes the advantage is structural rather than a
matter of effort**: disruption rate (they evict customer agents 1-2× per day by
their own documentation), blast radius (no shared fate between customers), MTTR
(legible failure), and state durability (the customer's own bucket). They win
decisively on software maturity and on being awake at 3am. The honest, and
strong, claim is therefore **not** "more reliable than Cloudflare" but _"fewer
disruptions you didn't choose, a blast radius that stops at your account, and
failures you can diagnose."_

> **Hosted review, 2026-07-24.** [[economics]] considered and rejected
> authoritative DO liveness: it would reintroduce a shared Cloudflare failure
> domain and correlated self-fencing. A hibernating per-fleet DO may carry
> deployment commands and advisory presence, but R2 remains the lease
> authority. A DO outage must remain an inconvenience, so the blast-radius and
> control-plane-independence claims on this page remain CMCP
> requirements too.

## The decomposition

| axis                          | who wins                     | why                                                                                                                                                                                                                                                          |
| ----------------------------- | ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Unplanned disruption rate** | **us, by their own docs**    | DO objects are evicted by Cloudflare's code pushes "non-deterministically, 1-2× per day," plus a ~70-140 s inactivity timeout and a 15-min alarm cap ([[durable-execution-fibers]]). A self-hosted operator restarts when they choose                        |
| **Blast radius**              | **us, structurally**         | one DO incident hit 7 products across two continents ([[do-reliability]]). A cells fleet's failure domain is one customer's bucket and nodes; there is no shared component in the data path, so correlated cross-customer failure is impossible |
| **MTTR**                      | **us, structurally**         | availability is MTBF/(MTBF+MTTR). Their failures are opaque — the 2026-07-16 incident never published a root cause. Ours are `own.json`, node leases, LTX files and logs on the customer's disk                                                              |
| **State durability**          | tie, but ours is inspectable | both sit on object storage at ~11 nines; ours is in the customer's bucket in an open format they can version, back up and read with their own tools                                                                                                          |
| **Software maturity**         | **Cloudflare, decisively**   | five years of production hours burn off a tail of bugs no design review finds. We would have zero                                                                                                                                                            |
| **Operational coverage**      | **Cloudflare**               | someone is awake. Our automatic failover is lease-TTL-bounded, which covers node death — but not a novel failure at 3am                                                                                                                                      |

## The one claim that is already provable

**Cloudflare's own documentation says customer agents are destroyed one to two
times a day by vendor deploys.** If a self-hosted operator restarts weekly at a
chosen time, that is a **10-60× reduction in unplanned disruption**, and it
needs no benchmark — it is arithmetic against a first-party source.

This is the strongest reliability statement available and it costs nothing to
make. It is also the one Cloudflare structurally cannot match: a multi-tenant
platform must ship code to shared infrastructure, and shipping means evicting.

## Where a small team can genuinely beat a large one

**Deterministic simulation, not more testing.** FoundationDB is the existence
proof: a small team achieved exceptional reliability because simulation explored
adversarial schedules that production traffic never generates
([[deterministic-sim-testing]]). Our state space is small and unusually
simulable — a CAS-KV trait, a clock, and a fault-injecting bucket. Lease races,
fencing, torn restores, clock skew and partition healing are all reachable in
simulation.

Cloudflare cannot do this for DO retroactively; the system is too large and too
entangled with their platform. **This is the one axis where being new and small
is an advantage**, and it is already the design's plan ([[design-principles]]
#3: every deleted mechanism is a mechanism you don't simulate).

Fewer moving parts compounds it: no membership protocol, no failure detector, no
consensus, no gossip ([[design-principles]] #1). The set of things that can fail
is small enough to enumerate — which is itself a reliability property.

## What we would have to actually do

1. **Own the replication path.** Done: the litestream dependency is retired
   and the LTX-reader-in-Rust hedge became the product — replication and
   restore are the in-process `celld/crates/ltx` crate. The risk moved from
   "not our code" to "our code," which is where the rest of this list can
   actually reach it: post-restore integrity checks and the deterministic
   suite now cover the storage path directly. No architecture argument
   survives a storage engine that loses data; that sentence is unchanged.
2. **Ship the simulation harness publicly**, with seeds in bug reports. It is
   both the engineering method and the credibility artifact.
3. **Publish the spec sheet with measured tolerances** ([[spec-sheet]]),
   including failures. A vendor that publishes its own failure modes is making a
   claim a status page cannot.
4. **Attested restore drills** (already principle #11) — prove the bucket
   restores, continuously, rather than asserting it.
5. **Bound and document every failure mode**, so "what happens if X" always has
   an answer. Legibility is the product ([[design-principles]] #9).
6. **Auto-update, but restart on the operator's schedule** ([[deployments]]).
   Unpatched V8 in a self-hosted fleet is a bigger reliability and security
   threat than anything in the design — but an eager auto-updater would
   surrender the disruption-rate advantage above by re-creating Cloudflare's
   eviction problem under our own name. Update automatically, restart in a
   window the operator chooses; roll across nodes so the fleet never stops.

**A caution on the disruption claim**: it is only true if we hold to it. The
moment celld restarts itself whenever it likes, the 10-60x argument is gone and
we have reinvented the thing we are criticising.

## The honest caveat

For most customers, **switching to self-hosted moves reliability risk from
Cloudflare's operations team to their own.** Better software operated worse can
easily be a net regression, and the OpenClaw security record — 40k+ exposed
instances ([[market-size]]) — is what that looks like at the low end. The
software can be more reliable while the customer's _outcome_ is not.

That is an argument for defaults that fail safe, an installer that refuses
dangerous configurations ([[adding-nodes]]), and honesty in the pitch — not an
argument against the position. But it should be said out loud rather than
discovered by a user.

## Sources

Inference over [[do-reliability]] (incident, opacity),
[[durable-execution-fibers]] (first-party eviction rates),
[[deterministic-sim-testing]] (DST method), [[design-principles]] #1/#3/#9.
The litestream dependency-risk citation is retired with the dependency; the
replication path is `celld/crates/ltx`. No measured availability data exists
for either system in this wiki.
