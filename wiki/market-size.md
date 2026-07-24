# Market size: DO users are the beachhead, not the market

**Summary.** ry, 2026-07-22: "how many DO users are there? I'm not sure it's
that huge." Correct instinct — measured by npm proxies the Cloudflare-agents
slice is **thousands of active projects, not millions**, and the subset with
workloads expensive enough to care _and_ willingness to self-host is plausibly
low hundreds. If the market is defined as DO refugees, it is a small business.
But the comparison numbers show the reframe: LangGraph, Mastra and the OpenAI
Agents SDK each move as much or more package volume than Cloudflare's, and those
users are building the same long-lived stateful agents while serialising state
into Postgres by hand ([[agent-state-market]]). **The DO API is a distribution
standard, not a customer list** — which is exactly the S3-compatibility framing
DESIGN.md already uses.

## Measured proxies (npm, weekly downloads, 2026-07-22)

| package                      | dl/week  | what it indicates                       |
| ---------------------------- | -------- | --------------------------------------- |
| `wrangler`                   | 15.5M    | whole Workers ecosystem (mostly not DO) |
| `miniflare`                  | 16.1M    | wrangler dependency; same population    |
| `@cloudflare/workers-types`  | 6.6M     | Workers TS users                        |
| `partyserver`                | 1.04M    | dependency of `agents`                  |
| **`agents`** (CF Agents SDK) | **974k** | the DO-agent slice                      |
| `@langchain/langgraph`       | 2.95M    | leading agent framework                 |
| `@openai/agents`             | 1.48M    | OpenAI's agent SDK                      |
| `@mastra/core`               | 1.2M     | TS agent framework                      |

**These are not user counts and must never be quoted as such.** npm downloads
are dominated by CI re-fetches; one active project with daily CI can produce
hundreds of downloads a week. Ratios between packages are meaningful; absolute
numbers are not. Also note DO usage is **not directly measurable on npm at all**
— a Durable Object is a binding, not a package — so `agents` measures the
agent-framework slice, missing DO used for rooms, counters and locks.

## What that implies

- The Agents-SDK slice is roughly **6% of wrangler's volume** — a real but
  minority corner of the Workers ecosystem.
- Converting downloads to organisations with a conservative CI divisor
  (~100-1000×) puts `agents` at **order 10³ active projects**. Treat as an order
  of magnitude, not a number.
- Filter that by _has a resident/expensive workload_ (the only population where
  our ~9-25× cost argument bites, [[do-cost-crossover]]) and _willing to run
  their own VMs_, and the DO-refugee segment is plausibly **low hundreds of
  teams**. At the $200-500/month anchor from [[pricing]], that is a $0.5-2M/year
  ceiling if we won a large share of it — a good small business, not a venture
  outcome.

⇒ **ry's suspicion is correct on the narrow definition.** DO refugees alone do
not make this big.

## The reframe: compatibility is distribution

The last three rows of the table are the point. LangGraph alone moves 3× the
volume of Cloudflare's agents SDK, and per [[agent-state-market]] those users
are solving the same problem badly — "serialize messages to Postgres yourself,"
with documented bloat, TTL and duplicate-resume pain. They have the problem and
never chose DO.

So the DO API is doing what S3's API does for object storage: **it is the lingua
franca that makes every existing tool work with you**, and the migration path is
a conversion mechanic ([[do-migration]]), not a market boundary. Tigris,
Backblaze and MinIO do not sell exclusively to AWS refugees. DESIGN.md already
states this ("the S3-compatibility playbook applied to stateful compute"); the
market-sizing question is where it earns its keep.

Consequence for positioning: the pitch is **not** "leave Cloudflare." It is
"durable stateful agents that hibernate, wake, and survive restarts — with the
API you already know" — where DO users get a migration and everyone else gets a
better answer than Postgres-plus-cron.

## Does anyone actually want to self-host?

ry, 2026-07-22, on this being thin evidence: "yes but it feels right."

**On review, "thin" undersold it — one data point is much stronger than the rest
and it was listed dismissively.** OpenClaw ([[agent-state-market]]): 369k stars
in five months and **Mac mini shortages**. That is revealed preference with
money and hardware attached — people bought physical machines to run always-on
agents rather than use a service. Survey-grade evidence about self-hosting is
worthless; that is not survey-grade. The broader current runs the same way: the
Hetzner/one-big-server turn, the 37signals cloud exit, the SQLite and
local-first revivals, and agent people already running models on their own
hardware.

**But it cuts both ways, and the cut matters for [[pricing]]:**

- A paid-hosting cottage industry appeared around OpenClaw within weeks — many
  of those self-hosters were self-hosting _for lack of an alternative_, not by
  preference.
- The security record (40k+ exposed instances, ~13k RCE-able) shows what happens
  when non-experts self-host always-on agents. Demand for the capability is not
  the same as competence to operate it.
- **The sharpest tension: the population with proven self-host appetite
  (hobbyists) and the population with budget (teams) may barely overlap.** The
  evidence is strongest exactly where willingness to pay is weakest, which is
  the same shape as the objection in [[product-shape]].

⇒ Treat the intuition as a **hypothesis with real supporting evidence**, not as
a settled fact and not as a hunch. The design does not require resolving it,
because the cost structure makes being wrong cheap — which is the actual reason
it is safe to proceed on instinct here.

**Early signals to watch, all arriving before much is spent**: whether the first
hundred users are individuals or teams; whether GitHub issues come from people
clearly running their own infrastructure; and migration-tool runs, which are the
only signal that combines self-host intent with an existing production fleet.

## Positioning: "Workers, self-hosted" is the wider funnel (ry, 2026-07-23)

ry, watching the runtime take shape: "should our marketing focus so heavily on
DO exclusively? This is essentially a full Cloudflare Workers clone. People
might find that capability more interesting." Correct observation, and it names
a real tension — resolved, not by picking one, but by which does what:

- **The DO framing is the moat and the differentiator.** Durable, single-writer,
  addressable state is the hard part, the thing workerd lacks
  ([[runtime-choice]]), and where the demand is (agents). It is what makes us
  _not a workerd clone_. Dev focus stays here (ry: "critical to get DO right").
- **The Workers framing is the wider funnel.** We already run the whole Worker
  (the stateless `fetch` is ours — [[worker-do-dispatch]]), and the Workers
  ecosystem is ~15M wrangler dl/week vs ~1M for `agents`. "Your Cloudflare
  Workers, self-hosted" reaches far more people than "DO refugees" (low hundreds
  of teams, above).

**But do not claim "full Workers clone" — it overclaims and picks the wrong
fight.** We deliberately do _not_ do KV/R2/D1/Queues/static-assets/service-
bindings ([[design-principles]] #10), and workerd already runs Workers well, so
"Workers platform" competes with Cloudflare at their strongest on feature
completeness we chose not to have. The honest, wide-yet-defensible line:

> **Run your Cloudflare Workers and Durable Objects on your own machines.**
> Workers-compatible on-ramp (your existing `wrangler deploy`), durable state as
> the reason to come.

Lead the funnel with Workers compatibility (the on-ramp everyone already knows);
lead the _value_ with durable state + agents (the moat). Same product, two
altitudes. Recorded so the landing-page work ([[product-shape]]) uses the wider
hook without overclaiming the platform.

## The honest read on "it seems doable"

Doable and large are separate questions, and this project can be a clear yes on
the first while remaining unproven on the second:

- Technical differentiation is real and specific (bucket-only coordination,
  fencing, hibernation economics, DST) — the body of this wiki.
- Cost structure is near zero: no compute, no custody, no data path
  ([[product-shape]]).
- The interface standard already exists and is not ours to invent.
- Agent-buildable by a very small team ([[design-a-runtime]] estimate).

Given that, "I like it and it seems doable" is a coherent basis for building —
**provided the goal is optimised accordingly**: adoption and near-zero cost
structure, not revenue. That is already the standing decision (defer revenue
until adoption data; kill criteria pre-committed in `designs/comparison.md`).
The market analysis above does not change that decision; it just says what the
upside looks like if the narrow framing were the whole story, and where to look
for the larger one.

## What would actually answer the question

Cheap, concrete, and not yet done:

1. GitHub dependents / stars on `cloudflare/agents`, and DO-related issue volume
   — better signal than npm for real projects.
2. Job postings and public case studies mentioning Durable Objects.
3. The Cloudflare Discord/forum population discussing DO limits — the
   complaint-driven method already used in [[agent-state-market]].
4. **The best signal is one we can generate**: ship the migration tool and count
   how many fleets it walks. Adoption data beats market estimation.

## Sources

npm registry download API (`api.npmjs.org/downloads/point/last-week/…`), fetched
2026-07-22. Conversion to project counts, segment filtering and all revenue
implications are inference, explicitly rough. Comparison-framework packages
chosen for scale reference only; no claim that their users are directly
addressable.


