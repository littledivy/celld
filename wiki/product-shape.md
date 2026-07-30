# Product shape: single-tenant OSS, and what a no-compute control plane can be

**Summary.** ry, 2026-07-22: "this is clearly a single tenant thing. I just
lean open source for these things... ideally control plane of sorts, no
compute." Single-tenancy is the largest scope reduction available to this
project — it **deletes the hardest security problem in the design** (the V8
isolate boundary, a top-five risk) along with per-tenant processes, quotas,
spend caps, and the abuse surface. It also _forces_ the revenue shape: if we
are never multi-tenant, we can never host cells, so control-plane-only is not
a preference but a consequence. Nothing operationally essential is hosted:
the MIT engine is complete on its own, including alarm wake and the per-fleet
waker ([[alarms]]). The honest caveat: ry called control-plane-only "too
thin" (2026-07-16) and that objection was never answered, only sidestepped.
It stays open.

## The goal this all serves

[north-star](north-star.md): an agent handed *"create me a vite chat room
app, deploy with celld.dev and exe.dev"* should get there with at most one
human click. That sentence is the acceptance test for everything below —
if a decision here does not move a row of its scorecard, it is not moving
the launch.

## What single-tenancy deletes

The operator and the tenant are the same party. Cells run the operator's own
code against the operator's own bucket. That collapses a large amount of
[[design-a-runtime]] and DESIGN.md:

| deleted                                                           | why it existed                     |
| ----------------------------------------------------------------- | ---------------------------------- |
| tenant = OS process + cgroup + seccomp ([[design-principles]] #7) | inter-tenant isolation             |
| per-tenant bucket prefix as quota/billing unit                    | metering strangers                 |
| spend caps default-on (the anti-$34k feature)                     | strangers spending your money      |
| egress-scoped `fetch`                                             | stopping tenant A calling tenant B |
| cordons for free-tier multi-tenancy                               | hosted abuse                       |
| most of DESIGN.md § Abuse                                         | ditto                              |
| **"V8 isolate ≠ hard boundary" as a top risk**                    | isolate escape crossing tenants    |

That last row matters most. Isolate escape was a listed top-five risk
([[isolate-multitenancy]]); under single-tenancy it degrades to "your own code
can reach your own data," which is what every Node process already permits. **A
security research problem becomes a non-problem by changing who the user is.**

What survives untouched: density and hibernation (still the cost story,
[[do-cost-crossover]]), lease/fencing correctness, LTX durability, DST, the
fiber API ([[durable-execution-fibers]]). The distributed-systems core is
unaffected; only the sandboxing tier evaporates.

> **Implementation note.** CMCP is closed source and lives in this repo
> (celld.dev — since the 2026-07-25 monorepo merge also home of the MIT
> engine at `celld/`; denoland/celld is frozen). It runs on Cloudflare
> Workers + D1, uses Google OAuth, and serves `console.celld.dev`. The
> existing Rust `crates/control-plane` component is the open,
> Wrangler-compatible local deploy shim.

⇒ Isolates are retained for **density, not security**. That is a materially
different engineering brief: no seccomp policy work, no per-tenant process
supervision, and the option (not taken) of far simpler hosting models.

## Why the revenue shape is forced, not chosen

Single-tenant means we cannot run cells for customers — running many customers'
cells on shared infrastructure _is_ multi-tenancy, and it is compute, which is
ruled out on fraud grounds ([[design-principles]] #11). So the hosted product
can only touch things that are not the data path and not the execution path.

This is consistent with where the design already landed (money §2: the
agent-state database, credential-vending, never a data-path proxy) but it is now
**structural rather than a policy choice**, which is a stronger place to argue
from.

## What the control plane sells

Ranked by defensibility ([[design-principles]] #11):

1. **Deployment orchestration** (the primary product). Deploy history,
   fleet-wide rollback, canary-by-population, version-skew visibility
   ([[deployments]]). This is the convenience worth paying for — the manual
   alternative is docs — and it turns a console into an operations product:
   it _does_ something rather than displaying something.
2. **Fleet console, read-only over the customer's bucket.** Which cells
   exist, which are hot, cost attribution, alarms due (read straight from the
   wake index), fibers stuck in `interrupted`, nodes with expired leases,
   restore-integrity results. Near-zero COGS, no custody of data, cannot take
   the fleet down. The natural home for the legible-failure promise
   ([[durable-objects-reliability]]).
3. **Bucket-side maintenance**: compaction, attested restore drills,
   PITR/fork management, tiering. Permitted by principle #11 explicitly — it
   is _our_ compute over the customer's bucket, never arbitrary customer
   code, so it carries no fraud resale value.
4. **Invoiced enterprise support.**

The waker is deliberately absent from this list: it is a per-fleet advisory
role inside the MIT engine — an O(due) bucket LIST per tick plus a lease GET
per node per tick, on by default ([[alarms]]). Nothing hosted, nothing to
sell.

History: the hosted waker died twice. Proposed 2026-07-22 as the control
plane's keystone asset and natural billing meter; retracted 2026-07-23 (a
service documented as a ~$0.22/mo bucket LIST is neither a moat nor a meter);
a residual "serverless waker" framing lingered until 2026-07-25, when the
waker shipped in-engine.

**Metering.** The billing answer is the closed convenience layer, published
and self-serve ([[pricing]]): **Managed Control Plane $10 per 1,000 30-day
resident cell-months, prorated**; the recommended contract applies a
two-cell-month allowance once per billing account. The engine and BYO/manual
path remain $0. BYO bucket escapes managed-storage custody while keeping the
rest of the control plane; managed-storage pricing remains a separate release
decision. Residency is integrated from authenticated, cumulative runtime
telemetry and persisted in a replay-safe CMCP ledger. Metering stays out of the
serving and ownership paths: telemetry or billing failure may suspend managed
conveniences, never the MIT engine or customer-owned bucket.

## The control plane should read authority from the bucket, not telemetry

Added 2026-07-22 (ry: "make sure it's not being pinged endlessly"). The
chattiness question has an architectural answer that largely dissolves it:
**everything the console needs is already in the customer's bucket** —
ownership records, node leases and their freshness, the wake index
(`wake/<minute>/<cell>`, [[alarms]]), LTX metadata, the deploy pointer. All
of it is written there by design ([[design-principles]] #1).

A hibernating per-fleet DO was evaluated 2026-07-24 as a hosted node-liveness
authority (control-channel cost ~`$0.01/connected-node-month` vs `$2.92` for
the current R2 cadence) and rejected: authoritative DO liveness would turn a
Cloudflare incident into correlated node self-fencing. The WebSocket may
carry deployment commands and advisory presence only; the bucket remains
authoritative ([[hosted-coordination]]).

⇒ **Nodes should push almost nothing.** The control plane is another reader of
the bucket for authority, using vended credentials. The existing bounded
presence heartbeat may carry cumulative advisory and billing counters, but no
per-cell or per-request stream. Four properties follow:

1. **Off the reliability path entirely.** If the control plane is down, you
   cannot _deploy_ — that is the whole blast radius. Every running cell keeps
   serving, coordinating through the bucket, and firing its alarms — orphan
   recovery included, since the waker is in-engine. A managed platform's
   control plane going down _is_ the customer's outage; ours structurally
   cannot be (CP-3, [[ci]]). This is a headline reliability claim, not a
   footnote.
2. **Chattiness is bounded by design, not by discipline.** Node→control-plane
   traffic is one fixed-size keepalive carrying cumulative counters plus
   occasional deploy nudges, not a telemetry stream that grows with cell
   count.
3. **Console cost scales with page views, not fleet size.** A customer with a
   million cells generates no more traffic to us than one with ten.
4. **Scoped credentials make a privacy claim verifiable**: vend read access
   to the _metadata_ prefixes only, never the LTX data. Then "the console
   shows you your fleet without being able to read your agents' memory" is a
   testable property rather than a promise ([[test-cluster]] CP-4).

The corollary is uncomfortable and worth stating: if the console needs no
authoritative telemetry, and alarm delivery ships in the engine, then **the
control plane is architecturally thin by construction** — the same conclusion
the metering analysis reached from the other direction, and part of why
[[pricing]] meters
resident cells rather than any capability of ours.

## The control plane is CLOSED; manual operation is the escape hatch

ry decided 2026-07-23: **keep the control plane closed source, and document
how to deploy and operate by hand instead.** Two layers, drawn deliberately:

- **The engine (`celld/`) is open, MIT, and complete on its own** — serving,
  ownership, fencing, hibernation, and alarms including wake-from-hibernation
  and the per-fleet waker ([[alarms]]). State is LTX + SQLite in the
  customer's bucket. A DO user can run a full production fleet with the
  engine alone.
- **The control plane (console, deployment orchestration, managed storage) is
  closed and hosted.** It holds no data-path state and is not on the serving
  path.

**The escape hatch is documentation, not a second binary.** Deploying by hand
is `aws s3 cp bundle` + one conditional PUT on the version pointer
([[deployments]]); operating by hand is reading the bucket. With the waker
in-engine there is no coordination component left to self-host at all. We
ship that as a maintained guide. The customer is never locked in — the engine
and data are open and the manual path is documented — but the _convenience_
of a console and one-click operations is a paid, proprietary layer.

Why this beats a self-hostable OSS control plane:

1. **Less to maintain** — no control-plane binary to build, sign, release and
   support. Squarely the [[maintenance-free]] goal.
2. **Actually chargeable** — "do it by hand with our docs" is genuinely more
   work than a hosted console, so there is no trivial-self-host undercut.
3. **Still honest on lock-in** — the lock-in that matters (engine, data)
   stays open; the closed part holds nothing on the data path.

**The line that keeps it honest, not a dark pattern:** the manual path must
be cumbersome only because operating a fleet by hand is genuinely work —
never because friction was inserted to force the upgrade. The moment "closed
convenience layer" becomes "you must pay to operate at all," the open-core
trust is gone (the Docker Desktop / Redis / Terraform pattern). Two
commitments enforce the line: **CP-3 stays green in CI** ([[ci]]) — serving,
deploys and alarms work with celld.dev blocked, tested every night — and a
**maintained manual-operations guide**, kept as easy as each primitive
allows.

⇒ The moat is not a capability the engine lacks. It is that assembling and
running the operations layer by hand is enough work that most teams pay a
small, published linear price and move on — the Tailscale _sales_ shape
(self-serve, no call).

History: first framed the same day as Tailscale/headscale — a self-hostable
coordinator binary — and revised within hours (2026-07-23) to closed control
plane + manual docs. The pricing half of the Tailscale analogy survived; the
self-hostable half did not.

## The objection that is still open

On 2026-07-16 ry judged that "control-plane only is too thin; you need to own
routing, and that means running compute." Routing was then rejected the same
day on its own merits — but _the thinness objection was never answered_. It
is worth holding honestly:

- A console over an open format, sitting on data the customer already owns,
  is **cloneable** and has low switching cost. The moat is the OSS project
  being the standard, not the console.
- The buyers of consoles are teams with on-call and compliance needs. The
  likely early adopter here — one person, four boxes, single tenant — is
  precisely the profile that does not buy one.
- The cautionary precedent is already in the wiki: **Litestream never had a
  business, it had an acquisition** ([[design-b-library]]). Same shape, same
  author lineage, same category.
- The encouraging precedents (Grafana, Sentry, Temporal) all pair OSS with a
  cloud holding something operationally essential. We deliberately hold
  nothing operationally essential — the one candidate, the waker, shipped
  inside the MIT engine — so the objection stands in its sharpest form.
  Managed storage is the one piece with real custody and switching cost, and
  most users will decline it.

**Self-selection sharpens it**: the shape sells a hosted add-on to a
population defined by having chosen self-hosting, on a runtime whose central
promise is that self-hosting is trivial ([[adding-nodes]]: `curl | sh`, no
join). Grafana and Sentry monetise OSS users partly because operating those
systems at scale is genuinely hard; we are deliberately making it not hard.
**We compete against our own core pitch.** The counterweights are the complete
$0 engine, a small crossover allowance on the optional service, and the fact
that the fee follows resident time — the workload axis on which customers
avoid real DO money ([[pricing]]).

### Pricing candidates tried here and killed (resolved in [[pricing]])

- **Waker-as-meter**: dead — first documented as costing cents to replicate,
  then shipped in the MIT engine outright.
- **$1/node, 5 free** (ry, 2026-07-22): stable as a percentage of customer
  spend, but anti-aligned with our own engineering (every density win cuts
  our revenue), blind to customer success (10 cells and 10,000 cells on three
  nodes pay the same), gameable by box size, and the flagship 4-node
  [[global-topology]] fleet would pay $0.
- **Per-seat workflow pricing**: nobody buys dashboard seats, seats are
  shareable, and anchoring the number on the avoided DO bill implies a sales
  conversation, violating [[maintenance-free]].

History: this section once concluded "metering is not solved" and bet on
deployment orchestration as the meter; the shipped answer made cells — the
resident ones — the unit after all, with the constraint that survived every
iteration intact: linear, published, self-serve.

## The runtime is single-tenant; the control plane is not

Worth naming so it is not discovered later: single-tenancy removes
multi-tenant security from the **runtime**, but the control plane holds many
customers' fleet metadata, live connections, deploy history and (on the
celld.dev deploy path) code in transit. **The multi-tenant security burden
moved; it did not disappear.** It is a far smaller and more conventional
surface than running untrusted JS — a normal SaaS, not a sandbox-escape
problem — but it should be budgeted rather than assumed away.

Corollary: hosting the bucket is permitted by #11 and is the one option that
creates both real custody and provider-correlated consumption. The capability
is shipped, but paid managed-storage pricing and a recoverable billing source
are not. The old `$0.15/GB-month, $45/M writes` proposal is historical
([[pricing]]). Managed storage also creates the one thing this shape otherwise
lacks: switching cost. BYO bucket remains the documented escape, which is what
keeps it honest.

## Consequences for v2 (inference)

- [[design-principles]] #7 is rewritten for single-tenancy: isolates for
  density, not security. Deleted mechanisms are flagged in DESIGN.md rather
  than silently dropped — the abuse section in particular is largely moot.
- The "biggest schedule risk" in [[design-a-runtime]] was the isolate host
  (eviction, WS proxying, egress scoping). Egress scoping and tenant-process
  supervision leave the critical path entirely.
- Keep the multi-tenant door _closed but unlocked_: nothing in the bucket
  layout should assume single-tenancy, since per-tenant prefixes cost nothing
  to retain and re-adding isolation later is far cheaper than re-adding a
  layout.

## Sources

Inference over [[design-principles]] (#7, #11), [[design-a-runtime]],
[[isolate-multitenancy]], [[idle-economics]], [[alarms]] (waker, wake index),
[[pricing]] (shipped price), [[design-b-library]] (Litestream precedent), and
the 2026-07-16 routing/money decisions in `wiki/log.md`. ry's framing
2026-07-22; closed-control-plane decision 2026-07-23.
