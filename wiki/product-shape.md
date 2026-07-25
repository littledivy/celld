# Product shape: single-tenant OSS, and what a no-compute control plane can be

**Summary.** ry, 2026-07-22: "this is clearly a single tenant thing. I just lean
open source for these things... ideally control plane of sorts, no compute."
Single-tenancy is the largest scope reduction available to this project — it
**deletes the hardest security problem in the design** (the V8 isolate boundary,
a top-five risk) along with per-tenant processes, quotas, spend caps, and the
abuse surface. It also _forces_ the revenue shape: if we are never multi-tenant,
we can never host cells, so control-plane-only is not a preference but a
consequence. The honest caveat: ry called control-plane-only "too thin"
(2026-07-16) and that objection was never answered, only sidestepped. It stays
open. **(Corrected 2026-07-25: the "hosted waker" is gone as an asset — the
waker shipped inside the MIT engine as a per-fleet advisory role,
[[alarms]]. Nothing operationally essential is hosted.)**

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

> **Implementation note — 2026-07-23.** CMCP is a separate,
> closed-source `celld.dev` sibling project rather than a crate in the MIT engine
> repository. It runs on Cloudflare Workers + D1, uses Google OAuth, and is
> intended for `console.celld.dev`. The existing Rust `crates/control-plane`
> component is the open, Wrangler-compatible local deploy shim.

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

## What a no-compute control plane could actually sell

Ranked by how defensible each is:

1. **Deploy orchestration + console** (the primary product). Deploy history,
   fleet-wide rollback, canary-by-population, version-skew visibility, and the
   fleet view over the customer's bucket ([[deployments]]). This is the
   convenience worth paying for; the manual alternative is docs. **(Corrected
   2026-07-23, re-corrected 2026-07-25: the waker is neither a hosted
   keystone nor unnecessary — it is an in-engine per-fleet advisory role
   every fleet runs, required for orphaned alarms after node death or
   deploy. It ships MIT, so it is not a product asset at all, [[alarms]].)**
2. **Fleet console, read-only over the customer's bucket.** Which cells exist,
   which are hot, cost attribution, alarms due, fibers stuck in `interrupted`,
   nodes with expired leases, restore-integrity results. Near-zero COGS, no
   custody of data, cannot take the fleet down. The natural home for the
   legible-failure promise ([[durable-objects-reliability]]).
3. **Bucket-side maintenance**: compaction, attested restore drills, PITR/fork
   management, tiering. Permitted by principle #11 explicitly. It is _our_
   compute over the customer's bucket, never arbitrary customer code — so it
   carries no fraud resale value.
4. **Deployment orchestration.** wrangler can be pointed at us
   ([[deployments]]): deploy history, fleet-wide rollback, canary gating,
   version-skew visibility. This is what turns a console into an operations
   product — it _does_ something rather than displaying something.
5. **Invoiced enterprise support.** Already the standing plan.

**The metering problem, and its answer (revised 2026-07-23).** An earlier
version proposed the waker as the natural billing meter. Retracted — and
doubly dead 2026-07-25: the waker is in-engine and MIT, so there is nothing
of ours to meter. The billing answer is the closed
convenience layer priced flat and self-serve, Tailscale-style ([[pricing]]): not
metered on infrastructure (so not gameable, no density/idle penalty), grows with
the org, checkout is a button.

## The control plane should read the bucket, not receive telemetry

> **Revisited and retained, 2026-07-24.** [[hosted-coordination]] considered
> making a hibernating per-fleet DO the hosted node-liveness authority because
> its control-channel cost is roughly `$0.01/connected-node-month`, versus
> `$2.92` for the current R2 cadence. Rejected: authoritative DO liveness would
> turn a Cloudflare incident into correlated node self-fencing. The WebSocket
> may carry deployment commands and advisory presence only. R2 remains
> authoritative and the claims below remain product requirements.

Added 2026-07-22 (ry: "make sure it's not being pinged endlessly"). The
chattiness question has an architectural answer that largely dissolves it:
**everything the console needs is already in the customer's bucket** — ownership
records, node leases and their freshness, the wake index (real since
2026-07-25: `wake/<minute>/<cell>`, [[alarms]]), LTX metadata, the deploy
pointer. All of it is written there by design ([[design-principles]] #1).

⇒ **Nodes should push almost nothing.** The control plane is just another reader
of the bucket, using vended credentials. Three properties worth having follow:

1. **Off the reliability path entirely.** If the control plane is down, you
   cannot _deploy_ — that is the whole blast radius. Every running cell keeps
   serving, coordinating through the bucket, and firing its own alarms. A
   managed platform's control plane going down _is_ the customer's outage; ours
   structurally cannot be (CP-3, [[ci]]). This is a headline reliability claim,
   not a footnote.
2. **Chattiness is bounded by design, not by discipline.** Node→control-plane
   traffic is a keepalive plus occasional deploy nudges, not a telemetry stream
   that grows with cell count.
3. **Console cost scales with page views, not fleet size.** A customer with a
   million cells generates no more traffic to us than one with ten.
4. **Scoped credentials make a privacy claim verifiable**: vend read access to
   the _metadata_ prefixes only, never the LTX data. Then "the console shows you
   your fleet without being able to read your agents' memory" is a testable
   property rather than a promise ([[test-cluster]] CP-4).

The corollary is uncomfortable and worth stating: if the console needs no
telemetry, and the waker is a bucket LIST anyone can run for $0.22/month, then
**the control plane is architecturally thin by construction** — the same
conclusion the metering analysis reached from the other direction, and another
reason [[pricing]] lands on workflow features rather than infrastructure.

## The control plane is CLOSED; manual operation is the escape hatch (2026-07-23)

> **Supersedes the "self-hostable control plane / headscale" framing added
> earlier the same day.** ry decided: **keep the control plane closed source,
> and document how to deploy and operate by hand instead.** This is cleaner than
> a self-hostable OSS control plane — see below. The _pricing_ half of the
> Tailscale analogy survives (flat, self-serve, no call); the _self-hostable_
> half is dropped.

Two layers, drawn deliberately:

- **The engine (`celld`) is open, MIT, and complete on its own** — serving,
  ownership, fencing, hibernation, and **alarms including wake-from-
  hibernation and the per-fleet waker, all in-engine ([[alarms]])**. State
  is LTX + SQLite in the customer's bucket. A DO user can run a full production fleet
  with the engine alone.
- **The control plane (console, deploy orchestration, serverless waker) is
  closed and hosted.** It holds no data and is not on the serving path.

**The escape hatch is documentation, not a second binary.** Deploying by hand is
`aws s3 cp bundle` + one conditional PUT on the version pointer
([[deployments]]); operating by hand is reading the bucket. We ship that as a
maintained guide. So the customer is never locked in — the engine and data are
open and a manual path is documented — but the _convenience_ of a console and
one-click operations is a paid, proprietary layer.

Why this beats a self-hostable OSS control plane:

1. **Less to maintain** — no control-plane binary to build, sign, release and
   support. Squarely the [[maintenance-free]] goal.
2. **Actually chargeable** — "do it by hand with our docs" is genuinely more
   work than a hosted console, so there is no "$0.22/mo to self-host" undercut.
3. **Still honest on lock-in** — the lock-in that matters (engine, data) stays
   open; the closed part holds nothing and touches nothing on the data path.

**The line that keeps it honest, not a dark pattern:** the manual path must
genuinely work and stay documented. The moment "closed convenience layer"
becomes "you must pay to operate it at all," the open-core trust is gone (the
Docker Desktop / Redis / Terraform pattern). Two commitments enforce it: **CP-3
stays green in CI** ([[ci]]) — serving, deploys and alarms work with celld.dev
blocked — and a **maintained manual-operations guide**.

⇒ The moat is not a capability the engine lacks. It is that assembling and
running the operations layer by hand is enough work that most teams pay a flat,
published price and move on — the Tailscale _pricing_ shape (self-serve, no
call), without the self-hostable coordinator.

## Superseded: the headscale framing

ry: "ideally you could run your cells without the control plane but it's really
cumbersome and annoying." Originally read as the **Tailscale / headscale** model
(self-hostable control plane). Revised the same day to closed control plane +
manual docs (above) — headscale-style self-hosting is dropped; the resolution to
the "too thin to charge for" problem is now the closed convenience layer, not a
self-hostable one.

You _can_ self-host the entire control plane, exactly as you can run headscale
instead of Tailscale's coordinator. Each piece is reproducible from the bucket:
the waker is a per-minute `LIST` (~$0.22/mo, [[idle-economics]]), the console
reads the bucket, deploys work through the bucket pointer ([[deployments]]).
Nothing is withheld — which is what keeps the no-lock-in promise honest.

**But operating the whole coordination surface yourself is real, ongoing work:**
the waker cron, watching bucket state for stuck fibers and expired leases,
wiring the deploy pipeline, assembling the fleet view. The hosted plane does
that work for you. That is what the customer pays for — **convenience
aggregation, not access and not custody.** It is exactly what Tailscale sells,
and it prices per-user, self-serve, no conversation — the shape
[[maintenance-free]] requires (checkout is a button, not a call).

### The line that keeps this honest, not a dark pattern

**The self-hosted path must be cumbersome because operating a distributed
coordinator is genuinely cumbersome — never because friction was inserted to
force the upgrade.** Tailscale does not sabotage headscale; headscale is simply
more to run. The moment the OSS is crippled to sell the hosted version, the
community that provided the distribution turns on it (the Docker Desktop / Redis
/ Terraform pattern). Two commitments enforce the line:

1. **CP-3 stays green in CI** ([[ci]]): block celld.dev, and serving, deploys
   and alarms are unaffected — a tested property, run every night.
2. **A maintained "run it yourself" guide.** Self-hosting is a supported,
   documented path, kept as easy as each primitive allows. The friction is the
   _aggregate operational burden_, which we do not paper over and do not
   manufacture.

⇒ The control plane's moat is not a capability the OSS lacks. It is the same
moat Tailscale has: assembling and babysitting the pieces yourself is enough
work that most teams would rather pay a flat, published price and move on.

## The objection that is still open

On 2026-07-16 ry judged that "control-plane only is too thin; you need to own
routing, and that means running compute." Routing was then rejected the same day
on its own merits — but _the thinness objection was never answered_. It is worth
holding honestly:

- A console over an open format, sitting on data the customer already owns, is
  **cloneable** and has low switching cost. The moat is the OSS project being
  the standard, not the console.
- The buyers of consoles are teams with on-call and compliance needs. The likely
  early adopter here — one person, four boxes, single tenant — is precisely the
  profile that does not buy one.
- The cautionary precedent is already in the wiki: **Litestream never had a
  business, it had an acquisition** ([[design-b-library]]). Same shape, same
  author lineage, same category.
- The encouraging precedents (Grafana, Sentry, Temporal) all pair OSS with a
  cloud that holds something operationally essential. Of our four candidates,
  only the waker qualifies.

### The waker meter contradicts our own arithmetic (2026-07-22)

Flagged on review of this page against [[idle-economics]]. The waker was
promoted here as both the most defensible asset and the only natural billing
meter. Both claims are weaker than they read:

- [[idle-economics]] computes the waker's cost as **$0.22/month, flat,
  independent of fleet size**, using one bucket LIST per minute. **You cannot
  charge meaningfully for something you have documented as costing 22 cents to
  self-host**, and the OSS artifact must ship a self-hosted waker (no
  hostage-taking), so the substitute is always one command away.
- Everything that makes the waker attractive as a product — cheap, simple,
  benign failure, no custody — is exactly what makes it non-monetisable. Its
  essentialness is _systemic_ (nothing wakes without it) but not _economic_ (a
  cron loop over a bucket listing).
- Wake events are countable, but they are not where customer value sits: value
  is in the state and the code, not in the timer that pokes them.

⇒ **Metering is not solved.** The meter must attach to something the customer
cannot trivially reproduce. Of the candidates, **deployment orchestration**
([[deployments]]) is the better bet — fleet rollback, canary gating and
version-skew visibility are operational pain that scales with team size and is
genuinely annoying to rebuild — though it is exposed to "we'll just use CI."

### Self-selection: the buyers are the people who chose not to buy

The shape sells a hosted add-on to a population defined by having chosen
self-hosting, on a runtime whose central promise is that self-hosting is trivial
([[adding-nodes]]: `curl | sh`, no join). Grafana and Sentry monetise OSS users
partly because operating those systems well at scale is genuinely hard; we are
deliberately making that not hard. **We compete against our own core pitch.**

### Per-node pricing at $1 (ry, 2026-07-22): the objection that survives

ry's concrete proposal: **first 5 nodes free, then ~$1/node/month.** This
retracts the magnitude of the objection below — at $1 against a $4-48 box the
markup is 2-25%, not the doubling that section implies, and $1 sits comfortably
below the threshold where anyone bothers engineering around it. As a _simple,
legible, low-friction_ price it is good, and the 5-node free tier protects the
`curl | sh` story exactly where it lives.

Two objections survive, and they are about the unit, not the number:

**1. It is anti-aligned with our own engineering.** The entire cost story is
density — more cells per box ([[do-cost-crossover]]). Per-node pricing means
**shipping the density improvement we are proudest of directly cuts our
revenue.** At ry's worst-case 30 MB/cell a 1,000-cell fleet needs ~5 nodes; if
the plausible 10x engineering lands (~3 MB/cell) the same fleet needs 1. Same
customer, same value delivered, **80% less revenue** — earned by doing our job
well. Any meter with that property is the wrong meter.

**2. It does not grow with customer success.** Three nodes running 10 cells and
three nodes running 10,000 cells pay identically. Tailscale escapes this by
pricing per _user_, which tracks org size and budget; node count for a
deliberately-dense runtime tracks nothing except how well we optimised.

**Concrete check**: the four-region worked example in [[global-topology]] — 800
resident agents, ~$127/mo of real infrastructure, an unambiguously serious
production fleet — is **4 nodes, so it pays $0** under 5-free. That is precisely
the customer worth charging.

**RETRACTED 2026-07-22 — see [[pricing]].** Computing this as a percentage of
customer spend kills it: $10/10k cells is ~3% of a resident-heavy fleet but
**~100% of an idle-heavy one**, and idle-heavy is the target workload. Per-node
is the stable option (0-5% across shapes). The superseded proposal follows.
~~**Better unit: meter cells, gate the free tier on nodes.**~~ Cells under
management is the actual noun of value (customers say "I have 10,000 agents"),
it is countable from the bucket, it grows with success, and it _rewards_ density
instead of punishing it. Something like: free to ~1,000 cells, then ~$10 per
10,000 cells/month; keep a node count as the intuitive hobbyist boundary.

**Revenue reality, stated plainly**: 5-free + $1/node means almost every fleet
pays $0-5/mo. Reaching $50k MRR needs ~50,000 billable nodes — Tailscale-scale
adoption of a self-hosted infrastructure tool. That is fine _if the price exists
to prove willingness-to-pay and keep the option alive_, which matches the
standing "defer revenue until adoption data" decision. It is not fine if it is
meant to be the business. Know which one it is before shipping it.

### Tailscale-style pricing: the original objection (magnitude retracted above)

ry, 2026-07-22: "our pricing model is similar to tailscale," with each VM
connecting to the control plane on startup.

The instinct is a clear improvement on the waker meter, because it prices **the
connection to the control plane itself** rather than a substitutable service. If
you want deploys, console and waking, your node connects; connected nodes are
countable and scale with fleet size, satisfying "pricing scales at load." It is
also honest — you pay for what you use us for.

**But do not meter per node.** Tailscale prices per _user_ with generous device
allowances, and the reason applies exactly here: **per-node pricing taxes the
one thing we advertise as free and trivial.** `curl | sh`, no join command, just
add a VM ([[adding-nodes]]) — and then every added VM raises the bill on a ~$5
box, potentially doubling it. The meter would fight the product's own headline.
Price per user/team with node allowances, or per fleet.

Residual honesty: the OSS must work fully without the control plane, so a
cost-sensitive user simply does not connect. That is fine and unavoidable; it
just means the question is clean rather than solved — **is the control plane
worth its price per team per month?** Tailscale's answer is yes because NAT
traversal is genuinely hard. Ours needs an equivalent genuinely-hard thing;
deployment orchestration is the plausible candidate, the waker is not.

### The runtime is single-tenant; the control plane is not

Worth naming so it is not discovered later: single-tenancy removes multi-tenant
security from the **runtime**, but the control plane holds many customers' fleet
metadata, live connections, deploy history and (on the celld.dev deploy path)
code in transit. **The multi-tenant security burden moved; it did not
disappear.** It is a far smaller and more conventional surface than running
untrusted JS — a normal SaaS, not a sandbox-escape problem — but it should be
budgeted rather than assumed away.

Corollary: offering to host the bucket ("perhaps we have a way of providing the
bucket for you too") is permitted by #11 and is the one option that creates both
real custody and a real meter (GB-months). It also creates the one thing this
shape otherwise lacks: switching cost. Worth keeping on the table precisely
because most users will decline it.

**Recommendation: do not solve this now.** The standing decision — defer revenue
commitment until adoption data exists — remains correct, and single-tenancy does
not change it. But design the waker from the start so that a hosted variant is a
drop-in for the self-hosted one, because that is the only door worth keeping
open. The OSS artifact must always ship a self-hosted waker, so the hosted one
is convenience and fleet-wide view, never hostage-taking.

## Consequences for v2 (inference)

- Rewrite [[design-principles]] #7 for single-tenancy: isolates for density, not
  security. Flag every deleted mechanism in DESIGN.md rather than silently
  dropping it — the abuse section in particular is now largely moot.
- Re-examine the schedule: the "biggest schedule risk" in [[design-a-runtime]]
  was the isolate host (eviction, WS proxying, egress scoping). Egress scoping
  and tenant-process supervision leave the critical path entirely.
- Keep the multi-tenant door _closed but unlocked_: nothing in the bucket layout
  should assume single-tenancy, since per-tenant prefixes cost nothing to retain
  and re-adding isolation later is far cheaper than re-adding a layout.
- Evaluate the hosted waker as the one revenue asset worth prototyping, on the
  soft-pager argument above.

## Sources

Inference over [[design-principles]] (#7, #11), [[design-a-runtime]],
[[isolate-multitenancy]], [[idle-economics]] (waker), [[design-b-library]]
(Litestream precedent), and the 2026-07-16 routing/money decisions in
`wiki/log.md`. ry's framing 2026-07-22.
