# Competitive landscape (as of July 2026)

**Summary.** Four camps, but only one is the competitive set: (1) sandboxes
(full computers per agent: Sprites, E2B, Modal, Daytona, Morph, Blaxel) — a
DIFFERENT primitive, see taxonomy below; (2) durable objects/actors (DO, Rivet,
Restate, Golem, Akka) — the actual competitors; (3) durable execution engines
(Temporal, DBOS, Inngest, Trigger.dev, Hatchet) — adjacent, workflow-shaped; (4)
big-lab managed agent runtimes (Anthropic Managed Agents, Vertex Agent Engine,
AWS AgentCore; OpenAI's AgentKit is dead). The striking gap: **self-hosted +
permissively-licensed + exactly-one-instance + bucket-native** is nearly
unoccupied, and nobody documents a crisp single-writer guarantee. Deep dives:
[[fly-sprites]], [[rivet]], [[durable-objects-reliability]].

## Taxonomy: sandboxes are complements, not competitors

A sandbox is a COMPUTER: real FS, subprocesses, shell — so general coding agents
(Claude Code, OpenClaw) run unmodified on arbitrary projects. That generality is
what makes it heavy: VM-weight residency, slow-ish restore, billed-for-existence
economics. A DO/cell is an IDENTITY WITH STATE: constrained surface, ~zero at
rest, ms wake, thousands per node — and structurally unable to host a typical
coding agent. Control plane vs data plane: the cell is the durable self (memory,
schedule, inbox, orchestration) that RENTS a computer when work needs one
([[agent-tooling-signals]]). So sandbox providers are complements — potentially
a channel ("cell drives sandbox" as a first-class SDK pattern) — and the true
competitive set is camp 2 plus DO itself.

**Sprites is firmly in the sandbox category** (with Daytona, E2B, exe.dev) —
checkpoint/auto-sleep make it a PERSISTENT sandbox, not an actor system: no
per-ID addressing, no exactly-once semantics, no entity-scale density. Its
relevance to Cells is (a) architecture validation — litestream + bucket-as-
spine at both data and control plane ([[fly-sprites]]) — and (b) a rental target
for cell-drives-sandbox. One economic caveat stands (inference): if
persistent-sandbox idle costs keep falling, "a computer per agent" absorbs some
mid-scale entity workloads from above. The constrained model's ground is density
and provability: per-user/per-conversation/per-device entities in the
thousands-to-millions, sub-cent-per-month each, exactly-once — not the 50
heavyweight coding agents a team runs per-task ([[agent-state-market]]
counter-signal).

## Cloudflare (the incumbent)

- DO pricing (Workers Paid $5/mo): $0.15/M requests after 1M; $12.50/M GB-s
  duration; SQLite writes $1.00/M after 50M; storage $0.20/GB-mo (billing began
  Jan 2026). 10 GB cap per DO. SQLite DO GA Apr 2025; "Facets" (per-DO
  sub-databases) Apr 2026. [1]
- Agents SDK (`agents` npm): Agent IS a Durable Object (partyserver lineage).
  **~732k downloads/week** (Jul 2026) — the distribution king. No separate SKU;
  rides Workers+DO pricing. Project Think (next-gen SDK) landing through
  June 2026. [2]
- Self-host story not credible: workerd's DO storage is `none` / `inMemory` /
  `localDisk` marked EXPERIMENTAL, single-machine, no
  replication/routing/uniqueness. This is the gap. [3]
- Incident record: Jun 12 2025 (SQLite-DO error rate peaked 22% for 2.5h —
  dependency on a third-party cloud KV store); Nov 18 2025 (~2h10m global
  outage, worst since 2019, Rust unwrap panic in core proxy); Dec 5 2025
  (~25min, 28% of proxied apps); Jul 16 2026 (DO + downstream). All
  availability, never data loss. [4]
- PartyKit: acquired Apr 2024; hosted platform zombie-ware; code lives on as the
  Agents SDK substrate. [5]

## Stateful sandboxes (VM-weight)

- **Sprites** ([[fly-sprites]]): $0.07/CPU-hr, $0.04375/GB-hr RAM,
  idle = storage only ($0.02/GB-mo Tigris + $0.50/GB-mo NVMe cache for active).
  4h Claude Code session ≈ $0.45. Tiers $0/$20/$200/$2k gating concurrent
  actives. No self-host (open-source version promised at launch, unshipped as of
  Jul 2026). Fork shipped Apr 2026. Exactly-once semantics undocumented. [6]
- **E2B**: Firecracker sandboxes, ~150-200ms spin-up; $0.0504/vCPU-hr; Pro
  $150/mo; pause/resume GA (fs + memory, ~1s resume), paused kept indefinitely.
  Genuinely Apache-2.0 self-hostable (Terraform/GCP). $21M Series A Jul 2025.
  [7]
- **Modal**: $87M B @ $1.1B Sep 2025 (rumored ~$4.65B 2026); sandboxes capped
  24h; memory snapshots alpha; proprietary. [8]
- **Daytona**: pivoted to agent sandboxes Apr 2025; $24M A Feb 2026; **AGPL repo
  declared unmaintained ~Jun 2026, development moved private** — open-source
  credibility is fragile and checkable. [9]
- **Morph Cloud**: Infinibranch — VM fork incl. memory <250ms; best fork
  mechanics on paper, thin traction ($5.75M seed 2024, founder now doing Math
  Inc). Tech ≠ GTM. [10]
- **Blaxel** ($7.3M seed): "perpetual sandboxes," free indefinite standby, ~25ms
  resume. [11]

## Actors / durable objects (open-ish)

- **Rivet** ([[rivet]]): the direct occupant. Apache-2.0 core but open-core:
  FoundationDB (the production storage tier) is enterprise-paywalled; Postgres
  backend "experimental"; actors run in YOUR Node/Bun process. SQLite-per-actor
  since Mar 2026. agentOS (Wasm, ~6ms cold start claim) Apr 2026. Only ~$500k
  disclosed funding. Cloud: $0.05/1k awake-actor-hrs, $0.40/GB-mo. [12]
- **Restate**: Virtual Objects = keyed actors, pitched for stateful agents;
  single-binary self-host; **BSL 1.1, not open source**. [13]
- **Golem**: durable Wasm agents; BUSL; cloud pre-GA (data wiped). [14]
- **Akka**: rebranded enterprise agentic platform; BSL. [15]

## Durable execution (workflow-centric, adjacent)

- **Temporal**: $300M Series D @ $5B, Feb 2026, a16z, "making agentic AI real."
  Workflow-centric, not actor-keyed; competes for the same budget and proves the
  budget exists. [16]
- **DBOS**: MIT, durable execution as a library on Postgres/SQLite; lightest
  self-host in the space; OpenAI/Pydantic AI integrations.
- **Inngest** ($21M A), **Trigger.dev** (Apache, 15.7k stars), **Hatchet**
  (MIT), **Resonate** (small).

## Big-lab managed runtimes

- **OpenAI**: AgentKit/Agent Builder launched Oct 2025, **deprecated Jun 2026,
  dead Nov 2026**. No stateful hosting; conversation state only. Cautionary
  tale: workflow builders ≠ hosting. [17]
- **Anthropic Managed Agents** (beta ~Apr 2026): hosted /v1/agents,
  /v1/sessions, /v1/environments; sandboxed container per session; workspace
  memory stores; cron sessions. Closest big-lab cousin, but the loop harness is
  Anthropic's — you can't run arbitrary server code. Pricing unposted. [18]
- **Vertex Agent Engine** $0.0864/vCPU-hr; **AWS AgentCore** GA Oct 2025,
  $0.0895/vCPU-hr, sessions ≤8h. Managed compute + external state services, not
  durable identity. [19]

## Synthesis (inference)

1. **Open ground**: self-hosted + permissive license + true isolate tenancy +
   SQLite-to-bucket + documented exactly-once. Every near-neighbor fails at
   least two of these: CF (no self-host), Sprites (proprietary, no fencing
   story), Rivet (open-core FDB, in-process actors), Restate/Golem/Akka (BSL),
   E2B/Daytona/Modal (sandboxes, no identity/actor model), DBOS (library, no
   runtime).
2. **Consensus architecture arrived**: SQLite-per-entity durable on object
   storage is now the pattern (DO, Sprites, Rivet). We are not selling a weird
   architecture; we're selling the missing OPEN implementation of the consensus
   one.
3. **Exactly-once as marquee claim**: nobody states it crisply, few can prove
   it. A documented, simulator-verified single-writer guarantee
   ([[deterministic-sim-testing]]) is the headline differentiator.
4. **Pricing anchors** for a hosted tier: idle must be ~$0.02/GB-mo storage-only
   (Sprites anchor); active around $0.05-0.09/vCPU-hr; DO-style per-request
   pricing is hated but familiar. Rivet's $0.05/1k awake-actor-hrs is the direct
   comp.
5. **Funding reality**: sandboxes and workflow engines raise big; pure "open DO"
   (Rivet, ~$500k) hasn't. Either the category is early (opportunity) or capital
   doubts it (warning). Both readings argue for capital-light build
   ([[design-principles]] #3, agents).
6. **Distribution reality**: Cloudflare's 732k/wk Agents SDK means the
   abstraction war is being won by them at the API layer. Compatibility/adapters
   may matter more than novel APIs ([[agent-state-market]]).

## Sources

- [1] https://developers.cloudflare.com/durable-objects/platform/pricing/
- [2] https://github.com/cloudflare/agents ;
  https://blog.cloudflare.com/agents-week-in-review/
- [3]
  https://raw.githubusercontent.com/cloudflare/workerd/main/src/workerd/server/workerd.capnp
- [4] https://blog.cloudflare.com/cloudflare-service-outage-june-12-2025/ ;
  https://blog.cloudflare.com/18-november-2025-outage/ ;
  https://blog.cloudflare.com/fail-small-resilience-plan/
- [5] https://docs.partykit.io/guides/deploy-to-cloudflare/
- [6] https://fly.io/blog/design-and-implementation/ ;
  https://community.fly.io/t/cheaper-sprites-storage/26889 ;
  https://community.fly.io/t/self-hosting-sprites-infrastructure/27901
- [7] https://e2b.dev/pricing ; https://e2b.dev/docs/sandbox/persistence ;
  https://github.com/e2b-dev/infra
- [8] https://modal.com/pricing ; https://modal.com/docs/guide/sandbox-snapshots
- [9] https://github.com/daytonaio/daytona ; https://www.daytona.io/pricing
- [10] https://cloud.morph.so/docs/developers ;
  https://www.morph.so/blog/infinibranch/
- [11] https://blaxel.ai/
- [12] https://github.com/rivet-dev/rivet ; https://rivet.dev/docs/self-hosting
  ; https://rivet.dev/cloud/ ; https://news.ycombinator.com/item?id=47197003
- [13] https://www.restate.dev/ ;
  https://raw.githubusercontent.com/restatedev/restate/main/LICENSE
- [14] https://golem.cloud/
- [15] https://akka.io/blog/lightbend-is-now-akka
- [16]
  https://temporal.io/news/temporal-raises-300M-to-make-agentic-ai-real-for-companies
- [17] https://openai.com/index/introducing-agentkit/ ;
  https://developers.openai.com/api/docs/deprecations
- [18] https://hatchworks.com/blog/claude/claude-agent-sdk-and-managed-agents/
- [19] https://cloud.google.com/vertex-ai/pricing ;
  https://aws.amazon.com/bedrock/agentcore/pricing/

(All fetched 2026-07-16 via research agent.)


