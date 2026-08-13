# Operational scope: celld is NGINX-shaped — the fleet's front door is not ours

**Summary.** ry, CLI standup 2026-08-11: the hard problems in this system are
load shedding, consistency, and operating a distributed system at all. Every
constraint we took — single tenant, the Workers API instead of a new one, the
sans-IO core, backed-out consistency guarantees — exists to make those
tractable, and it is *still* hard. Therefore, until we have a confident grip on
the system, **celld adds no operational surface it can borrow from the
infrastructure it runs inside.** No TLS termination, no built-in load balancer,
no built-in rollout mechanism. [[scope]] draws the line for *runtime features*;
this page draws it for *operations*.

This is a positioning argument, not only a discipline one. The reader we want
already has a load balancer, a Kubernetes cluster, and an operations team. They
want to think about celld the way they think about NGINX: a daemon with a
config, inside machinery they already own.

## The test

> **Would NGINX ship this?** If a competent operations team already has the
> mechanism — front-door routing, health-checked failover, certificate
> management, binary rollout — celld consumes it and does not reimplement it.
> If a smart engineer could compose the behaviour from what celld already
> exposes, lean on them to compose it.

## The decisions

### No load balancer inside celld

The daemon does contain a mini-router: nodes know where cells live and proxy a
request for cell 52 to the owner ([[ownership]], [[dispatch]]). That is cell
routing, not load balancing. It covers stateful cells only, does nothing for
stateless workers, and gives the fleet no single entry point — so it does not
answer the problem a load balancer answers.

The deployment story is an external balancer with a health check against the
node's health endpoint. During a rollout the balancer removes the draining node
instead of round-robining errors into it. HAProxy or a Kubernetes Service both
work. Note that a health check alone does not make a rollout clean — see
[[graceful-shutdown-rollout]] for the errors that survive it.

### No TLS termination

Unchanged from [[index]]: peer HTTP does not terminate TLS and operators must
provide a private network or an encrypted overlay. Public ingress TLS belongs
to the front door the operator already runs.

### No `celld rollout` subcommand

celld is a long-running daemon with a bucket, so it *could* accept a new binary,
distribute it to every node, and orchestrate a graceful rollout. Out of scope.
Kubernetes already has rollout strategies; so does Borg, and inside Google no
one is permitted to roll out a binary by hand anyway. Shipping an ad-hoc
strategy competes with the operations team's own and loses. The engine's job is
to make *their* rollout safe — bounded handoff, local adoption, drain
correctness ([[graceful-shutdown-rollout]], [[zero-downtime-upgrades]]) — not
to drive it.

### Control endpoints get a port, not a path prefix

The security report showed unauthenticated administrative endpoints reachable
from public ingress (celld.dev #3, #4, #5). Two candidate fixes: reserve a path
prefix (`/_*`, `/admin`) and tell operators never to route it, or split control
onto a second listener. **The second listener wins** — it is the more secure and
more conventional answer, a routing instruction in prose is an exploit waiting
for a misconfiguration, and the control/data plane split is what Kubernetes
deployments expect anyway. Implemented 2026-08-12 in `a59dd3c6`, "isolate
internal routes from public ingress".

### Outbound egress policy stays outside the daemon

Cells run trusted, single-tenant code, but a fetch from inside a cell should
still not be able to reach the node's own control plane or arbitrary internal
addresses. A CIDR allow/deny policy engine — `allow-net` in Wrangler, a
`dangerously-allow-internal` flag — was proposed and **declined for now**: it is
a new mechanism, and the same result is available by pointing outbound traffic
at a proxy the operator already controls. If you care about egress, set an
outbound proxy and filter there. Open question, still owned: whether celld
should block internal ranges by default. Some operators will legitimately want
cells to talk to internal services.

### The runtime API does not grow past Cloudflare

No celld-only runtime APIs at this point. If adoption justifies it later, the
shape is Wrangler's existing compatibility mechanism — a compatibility flag that
unlocks Deno-flavoured extras — not a silently wider global surface.

### Documentation assumes a reader who already knows

Every reader is a CTO, ten years an engineer, knows what a Durable Object is and
knows they want one. We do not explain Durable Objects; Cloudflare's docs do
that. We skip to the numbers they need to decide. The compatibility ledger stays
current (`celld/docs/cloudflare-compat.md`); a general operating manual for the
API surface is not our document to write.

## What this pushes onto us instead

The complexity does not vanish, it relocates — into the lab. `fleet.sh` and the
release-lab harness have absorbed everything celld declines to do, including
locking, and are now large enough to be their own subsystem
([[release-lab]], [[dev-environment]]). That is the accepted trade: complexity
in a private harness we can rewrite is cheaper than complexity in a public
daemon we must support. It is worth watching — a lab that becomes a product is
the failure mode of this decision — and it argues for more than one independent
attempt at fleet operation (different clouds, Kubernetes vs. plain VMs) rather
than one blessed script.

The second obligation is evidence. Charts that show a *single* celld instance
under-sell the thing; the artifact that makes the argument is a fleet chart. The
north star is a ramp to 1,000,000 RPS across a fleet in one image — explicitly
not a v0.2.0 deliverable, and a five-figure cloud bill — because no single
machine can serve it and the implication is the whole pitch
([[lab-charts]], [[v0.2.0-plan]]).

## Consequence

[[design-principles]] #3 ("every deleted mechanism is one you don't simulate")
and #5 ("the stateless tier is not our problem") extend to operations: **front
door, certificates, and rollout are deleted mechanisms.** The vibe is Unix-y and
stays in its lane. Creative expansion, if it comes, comes after the operational
core is boring.

## Sources

CLI standup 2026-08-11 (ry, Bartek, Nathan). Cross-referenced to [[scope]],
[[design-principles]], [[graceful-shutdown-rollout]], [[ownership]],
[[release-lab]]. celld.dev issues #3/#4/#5 (security report) and commit
`a59dd3c6`.
