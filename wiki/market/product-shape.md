# Product shape

celld is open-source, single-tenant compute. The Managed Control Plane is the
closed-source commercial product around it. Customers run their own code on
their own machines and networks; CMCP sells automation, visibility, managed
storage, collaboration, and support without hosting customer execution or
entering the request path.

This division is not “engine now, maybe a control plane later.” Both are the
product. It is an architectural boundary that lets the engine remain useful
and reliable without the commercial service.

## Single-tenant compute

The operator and tenant are the same party. V8 isolates provide density and
per-cell lifecycle, not a security boundary between mutually hostile customers.
That removes the need for hosted-compute abuse controls, per-tenant OS
sandboxes, egress policy between strangers, and a shared multi-tenant data
plane.

The distributed-system obligations remain: one writer, fencing, SQLite/LTX
durability, hibernation, alarms, routing, capacity, and deterministic fault
testing. Single tenancy deletes an isolation problem; it does not relax data
correctness.

## Open engine

The Apache-2.0 engine is operationally complete on its own:

- standalone deployment and startup against an S3-compatible bucket;
- bucket-backed membership, ownership, fencing, and durable state;
- multi-node routing and private peer authentication;
- hibernation, WebSockets, alarms, and capacity shedding;
- diagnostics and documented manual operation; and
- native and container distribution.

The escape hatch is a stable bucket format and documented CLI, not a second
self-hosted control-plane binary. An operator can leave CMCP and continue
running the same celld fleet against a customer-owned bucket.

The public engine has intentionally thin tests. The private conformance, DST,
process, and release-lab corpus in this monorepo is part of the commercial and
engineering advantage.

## Commercial product

CMCP should earn money by making self-hosted compute substantially easier and
safer:

1. **Deployments:** history, promotion, staged rollout, version skew, health
   stops, and rollback.
2. **Fleet operations:** users and roles, environments, installations, node
   reachability, pressure, alarms, reconciliation, and audit history.
3. **Managed storage:** provisioning, credential rotation, usage, restore,
   export, containment, and a BYO alternative.
4. **Automatic updates:** exact attested release, canary, bounded rollout, and
   rollback.
5. **GitHub integration:** commit status and isolated PR previews.
6. **Support:** a coherent lifecycle for incidents, credentials, versions,
   retention, and data exit.

This is a real commercial surface, not a read-only dashboard. The current
private implementation already contains significant provisioning, deployment,
presence, BYO, usage, containment, and export foundations. The unbuilt pieces
that keep it from being a product are chiefly account/team semantics, billing,
complete multi-node fleet operations, and support policy. See
[`cmcp.md`](../commercial/cmcp.md).

## Authority and telemetry

CMCP reads runtime truth from the bucket and may receive bounded advisory
presence. It never grants a cell lease, extends ownership, suppresses fencing,
or wakes an alarm. A control-plane outage may block a new managed operation;
it cannot stop an existing fleet from serving.

Node telemetry should be coarse, cumulative, and out of the request path. The
console must distinguish presence from direct reachability and bucket leases.
Billing failure can delay an invoice or suspend a managed convenience; it must
not revoke a customer-owned bucket or corrupt serving.

## Pricing state

The website currently explores resident-cell pricing for CMCP, but the billing
system is unbuilt. No rate is a shipped contract until the account subject,
meter, invoice, replay behavior, allowance, managed-storage liability, and
customer-visible reconciliation all implement the same formula.

The durable constraints are more important than today's candidate number:

- engine and standalone/BYO operation remain free;
- pricing is published, linear, and self-serve;
- inactive cells should not be charged as resident compute (a *hibernated*
  cell still pins a node through its socket, so it is not free — see
  [economics](../commercial/economics.md));
- an allowance applies per billing account, not once per fragmented fleet;
- managed storage is priced and exited separately from CMCP convenience; and
- telemetry or billing is never runtime authority.

See [`economics.md`](../commercial/economics.md) for the current hypothesis
and [`cost.md`](cost.md) for the infrastructure basis.

## Maintenance-free as a design goal (absorbed from maintenance-free.md)

ry, 2026-07-23: "I kinda want to build a system that is maintenance free."
Much of that is structural: ownership is a CAS-arbitrated bucket record, not a
negotiated protocol (v1's `distributed_lock.rs` absorbed 89 of 197 commits);
the control plane holds no state of its own and reads the customer's bucket;
the sans-IO decision core cannot deadlock by construction; single tenancy
means no abuse desk or per-tenant quota tuning.

Two obligations no architecture deletes:

1. **The V8 patch treadmill.** rusty_v8 rides a ~4-week Chrome cadence; an
   unpatched self-hosted fleet with network access is the OpenClaw security
   failure through a different door. ry's correction: cutting a rusty_v8
   release is largely automated, so the bump is routine. The permanent piece
   is the **update channel as a supply-chain surface** — signing keys,
   transparency log, staged rollout, health-check-with-rollback — build-once
   infrastructure that must never lapse, and core rather than GTM.
2. **Compatibility is someone else's roadmap.** The DO surface is bounded
   _today_, but Cloudflare keeps shipping (fibers landed in the Agents SDK).
   Every addition is either work we absorb or a widening gap in the "bring
   your existing DOs" promise. Low-frequency, open-ended, and the maintenance
   most easily underestimated; log each gap against the migration promise.

**The self-serve correction (ry, 2026-07-23): the goal is self-serve that
scales, not a sales motion.** "Ideally people just buy without a conversation
and it scales appropriately" — two people should run a system serving
millions. Anchoring price on an avoided DO bill implies a human conversation;
seats are self-serve but shareable. The resolution is a **flat, published,
self-serve price on a unit that grows with usage and resists sharing** —
checkout is a button, not a call — which is the "convenience not custody"
Tailscale/headscale model above. The compatible revenue shape is episodic:
invoiced migration work ("get us off Cloudflare") ends without creating a
standing obligation, versus a service that must stay up.

## Go-to-market sequence

The open-source release can be announced without mentioning CMCP. That gives
the engine a clean credibility test and avoids explaining an unfinished
commercial system. CMCP development continues in parallel and can launch to an
invited cohort when accounts/teams, billing boundaries, fleet operations, and
support are coherent.

The long-term story is still one product: a complete open runtime and a paid
operating layer that saves work without becoming a reliability dependency.
