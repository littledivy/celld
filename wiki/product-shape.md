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

The MIT engine is operationally complete on its own:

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
[`cmcp-roadmap.md`](cmcp-roadmap.md).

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
- hibernated cells should not be charged as resident compute;
- an allowance applies per billing account, not once per fragmented fleet;
- managed storage is priced and exited separately from CMCP convenience; and
- telemetry or billing is never runtime authority.

See [`pricing.md`](pricing.md) for the current hypothesis and
[`do-cost-crossover.md`](do-cost-crossover.md) for the infrastructure basis.

## Go-to-market sequence

The open-source release can be announced without mentioning CMCP. That gives
the engine a clean credibility test and avoids explaining an unfinished
commercial system. CMCP development continues in parallel and can launch to an
invited cohort when accounts/teams, billing boundaries, fleet operations, and
support are coherent.

The long-term story is still one product: a complete open runtime and a paid
operating layer that saves work without becoming a reliability dependency.
