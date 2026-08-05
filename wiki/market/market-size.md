# Market size: DO users are the beachhead, not the market

**Summary.** ry, 2026-07-22: "how many DO users are there? I'm not sure it's
that huge." Correct instinct. Measured by npm download proxies (fetched
2026-07-22; tables dropped in compaction — ratios, not absolutes, were the
signal), the Cloudflare Agents-SDK slice was roughly **6% of wrangler's
volume**: thousands of active projects, not millions. Filter by _has a
resident/expensive workload_ (the only population where the ~9-25x cost
argument bites, [[cost]]) and _willing to run their own VMs_, and the
DO-refugee segment is plausibly **low hundreds of teams** — at a $200-500/mo
anchor, a $0.5-2M/year ceiling. A good small business, not a venture outcome.
But LangGraph alone moved ~3x the Agents SDK's package volume, and those users
are building the same long-lived stateful agents while serialising state into
Postgres by hand ([[competitors]] market snapshot). **The DO API is a
distribution standard, not a customer list** — the S3-compatibility framing
DESIGN.md already uses.

Caveats that must travel with any number: npm downloads are dominated by CI
re-fetches (one project with daily CI can produce hundreds/week); the
downloads-to-organisations divisor is ~100-1000x; and DO usage is not directly
measurable on npm at all — a Durable Object is a binding, not a package, so
the `agents` package misses DO used for rooms, counters, and locks.

## The reframe: compatibility is distribution

The agent-framework populations (LangGraph, OpenAI Agents SDK, Mastra) match
or exceed Cloudflare's own, and they are solving the same problem badly —
"serialize messages to Postgres yourself," with documented bloat, TTL and
duplicate-resume pain. They have the problem and never chose DO.

So the DO API does what S3's API does for object storage: **the lingua franca
that makes every existing tool work with you**. Migration is a conversion
mechanic ([[do-migration]]), not a market boundary — Tigris, Backblaze and
MinIO do not sell exclusively to AWS refugees. The pitch is **not** "leave
Cloudflare"; it is "durable stateful agents that hibernate, wake, and survive
restarts — with the API you already know," where DO users get a migration and
everyone else gets a better answer than Postgres-plus-cron.

## Does anyone actually want to self-host?

ry, 2026-07-22: "yes but it feels right." One data point is much stronger than
the rest: OpenClaw — 369k stars in five months and **Mac mini shortages** —
revealed preference with money and hardware attached; people bought physical
machines to run always-on agents rather than use a service. The broader
current runs the same way: the Hetzner/one-big-server turn, the 37signals
cloud exit, the SQLite and local-first revivals.

But it cuts both ways:

- A paid-hosting cottage industry appeared around OpenClaw within weeks — many
  self-hosted _for lack of an alternative_, not by preference.
- The security record (40k+ exposed instances, ~13k RCE-able) shows demand for
  the capability is not competence to operate it.
- **Sharpest tension: the population with proven self-host appetite
  (hobbyists) and the population with budget (teams) may barely overlap.**

⇒ A hypothesis with real supporting evidence, not a settled fact. The design
does not require resolving it: the cost structure makes being wrong cheap.
Early signals to watch: whether the first hundred users are individuals or
teams; whether issues come from people running their own infrastructure; and
migration-tool runs — the only signal combining self-host intent with an
existing production fleet.

## Positioning: "Workers, self-hosted" is the wider funnel (ry, 2026-07-23)

ry: "should our marketing focus so heavily on DO exclusively? This is
essentially a full Cloudflare Workers clone." Resolved by which framing does
what:

- **The DO framing is the moat.** Durable, single-writer, addressable state is
  the hard part, the thing workerd lacks ([[runtime-choice]]), and where the
  demand is (agents). Dev focus stays here.
- **The Workers framing is the funnel.** We already run the whole Worker, and
  the Workers ecosystem moves ~15x the package volume of the agents slice.

**But do not claim "full Workers clone"** — we deliberately do not do
KV/R2/D1/Queues/static-assets/service-bindings, and workerd already runs
Workers well, so "Workers platform" competes with Cloudflare at their
strongest. The honest, wide-yet-defensible line:

> **Run your Cloudflare Workers and Durable Objects on your own machines.**
> Workers-compatible on-ramp (your existing `wrangler deploy`), durable state
> as the reason to come.

Lead the funnel with Workers compatibility; lead the _value_ with durable
state + agents. Same product, two altitudes.

## The honest read on "it seems doable"

Doable and large are separate questions. Technical differentiation is real and
specific (bucket-only coordination, fencing, hibernation economics, DST); cost
structure is near zero (no compute, no custody, no data path,
[[product-shape]]); the interface standard already exists; agent-buildable by
a very small team. "I like it and it seems doable" is a coherent basis for
building — provided the goal is optimised for adoption and near-zero cost
structure, not revenue (standing decision: defer revenue until adoption data).

What would sharpen the answer, cheaply: GitHub dependents/stars on
`cloudflare/agents` and DO issue volume; job postings and case studies naming
DO; forum populations discussing DO limits; and best of all a signal we can
generate — ship the migration tool and count how many fleets it walks.

## Sources

npm registry download API (`api.npmjs.org/downloads/point/last-week/…`),
fetched 2026-07-22; absolute figures retired with the table, ratios retained
above. Conversion to project counts, segment filtering and revenue
implications are inference, explicitly rough.
