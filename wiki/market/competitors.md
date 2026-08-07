# Competitive landscape (as of July 2026)

**Summary.** Four camps, but only one is the competitive set: (1) sandboxes
(full computers per agent: Sprites, E2B, Modal, Daytona, Morph, Blaxel) — a
DIFFERENT primitive, see taxonomy below; (2) durable objects/actors (DO, Rivet,
Restate, Golem, Akka) — the actual competitors; (3) durable execution engines
(Temporal, DBOS, Inngest, Trigger.dev, Hatchet) — adjacent, workflow-shaped; (4)
big-lab managed agent runtimes (Anthropic Managed Agents, Vertex Agent Engine,
AWS AgentCore; OpenAI's AgentKit is dead). The striking gap: **self-hosted +
permissively-licensed + exactly-one-instance + bucket-native** is nearly
unoccupied, and nobody documents a crisp single-writer guarantee. Deep dive:
[[do-reliability]].

## Taxonomy: sandboxes are complements, not competitors

A sandbox is a COMPUTER: real FS, subprocesses, shell — so general coding agents
(Claude Code, OpenClaw) run unmodified on arbitrary projects. That generality is
what makes it heavy: VM-weight residency, slow-ish restore, billed-for-existence
economics. A DO/cell is an IDENTITY WITH STATE: constrained surface, ~zero at
rest, ms wake, thousands per node — and structurally unable to host a typical
coding agent. Control plane vs data plane: the cell is the durable self (memory,
schedule, inbox, orchestration) that RENTS a computer when work needs one. So
sandbox providers are complements — potentially a channel ("cell drives
sandbox" as a first-class SDK pattern) — and the true competitive set is camp 2
plus DO itself.

**Sprites is firmly in the sandbox category** (with Daytona, E2B, exe.dev) —
checkpoint/auto-sleep make it a PERSISTENT sandbox, not an actor system: no
per-ID addressing, no exactly-once semantics, no entity-scale density. Its
relevance to Cells is (a) architecture validation — bucket-as-spine at both
data and control plane (deep dive below) — and (b) a rental target for
cell-drives-sandbox. One economic caveat stands (inference): if
persistent-sandbox idle costs keep falling, "a computer per agent" absorbs some
mid-scale entity workloads from above. The constrained model's ground is density
and provability: per-user/per-conversation/per-device entities in the
thousands-to-millions, sub-cent-per-month each, exactly-once — not the 50
heavyweight coding agents a team runs per-task (see the market snapshot below).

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
  **Update 2026-08-06**: closing, slowly. kentonv, in celld's launch HN
  thread, surfaced workerd PR #6780 — DO clustering for self-hosters,
  NFSv4-backed first ("could imagine a follow-up to support LiteFS"), and
  conceded "celld is definitely ahead of us here." The durable moat is
  therefore bucket-native coordination (no shared filesystem), RPO=0, and
  the private corpus — not workerd's inability. See
  [[reception-day-one]].
- Incident record: Jun 12 2025 (SQLite-DO error rate peaked 22% for 2.5h —
  dependency on a third-party cloud KV store); Nov 18 2025 (~2h10m global
  outage, worst since 2019, Rust unwrap panic in core proxy); Dec 5 2025
  (~25min, 28% of proxied apps); Jul 16 2026 (DO + downstream). All
  availability, never data loss. [4]
- PartyKit: acquired Apr 2024; hosted platform zombie-ware; code lives on as the
  Agents SDK substrate. [5]

## Stateful sandboxes (VM-weight)

- **Sprites** (deep dive below): $0.07/CPU-hr, $0.04375/GB-hr RAM,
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

### Sprites deep dive (absorbed from fly-sprites.md, fetched 2026-07-16)

Sprites (launched ~late 2025, design post Jan 2026) are instant-creation Linux
VMs with persistent storage, auto-sleep when idle, usage-based billing, aimed
at AI agents and prototyping. ~1-2s creation; 100 GB durable storage; billed
only for storage blocks actually written and active time. Three design moves:
(a) no user container images — every worker runs one standardized container,
and pre-provisioned empty Sprites make create ≈ start; (b) object storage as
root FS via a JuiceFS-style split: immutable data chunks on S3-compatible
storage, metadata in local SQLite made durable with Litestream, NVMe as a
read-through chunk cache — workloads not pinned to hardware; (c) inside-out
orchestration: user code in an inner container, orchestration in the VM root
namespace. The global orchestrator is Elixir/Phoenix; object storage is the
primary metadata store; each ACCOUNT gets its own SQLite DB durable via
Litestream (~300ms restores). Checkpoints "merely shuffle metadata" (chunks
immutable) → cheap, routine, version-control-like. Positioning:
interactive/latency-tolerant workloads; prototype on Sprites → graduate to Fly
Machines. [6]

Read (inference): Fly reached from the VM side the same conclusions Cells
reached from the isolate side — object storage is the source of truth, local
disk is a cache, per-entity SQLite, sleep-by-default economics for agents.
Convergent evolution = thesis validation. Sprites' weight class differs: a VM
per agent is general (real bash, real packages) but heavy; Cells bets the
opposite corner — 10k+ mostly-sleeping isolates per node, ms wakes, ~zero idle
cost. Sprites is rented muscle; a cell is the durable self. They compose. No
self-host/BYO-bucket story → the portability wedge remains open.

## Actors / durable objects (open-ish)

- **Rivet** (deep dive below): the direct occupant. Apache-2.0 core but
  open-core: FoundationDB (the production storage tier) is
  enterprise-paywalled; Postgres backend "experimental"; actors run in YOUR
  Node/Bun process. SQLite-per-actor since Mar 2026. agentOS (Wasm, ~6ms cold
  start claim) Apr 2026. Only ~$500k disclosed funding. Cloud: $0.05/1k
  awake-actor-hrs, $0.40/GB-mo. [12]
- **Restate**: Virtual Objects = keyed actors, pitched for stateful agents;
  single-binary self-host; **BSL 1.1, not open source**. [13]
- **Golem**: durable Wasm agents; BUSL; cloud pre-GA (data wiped). [14]
- **Akka**: rebranded enterprise agentic platform; BSL. [15]

### Rivet deep dive (absorbed from rivet.md, fetched 2026-07-16)

Rivet (rivet.dev, formerly rivet.gg) positions as "Infrastructure for the
agentic era" — by mid-2026 the exact positioning Cells would take: agents need
"state, identity, durability" plus "file system, shell, tools." It markets
explicitly against Durable Objects and emphasizes on-prem/VPC and compliance
vs Cloudflare. Product: durable stateful actors co-located with your Node/Bun
backend; workflows, queues, scheduling, WebSockets; self-host as a single Rust
binary or Docker container. [12]

Rivet validates demand and crowds the "open-source DO" tagline, so
differentiation must be architectural, not positional:

- **Bucket-as-spine vs database-as-spine.** Rivet self-host at scale means
  operating Postgres or FoundationDB — precisely the ops burden Cells avoids.
  "N stateless nodes + your S3 bucket" is a fundamentally lighter story, and
  BYO-bucket portability (hosted ↔ self-host against the same bucket) is not
  something a Postgres/FDB-backed design can offer cleanly.
- **Library-in-your-backend vs runtime.** RivetKit rides inside an existing
  Node process — easy adoption, but tenancy/isolation is whatever your backend
  is. Cells' isolate runtime is a security boundary
  ([[isolate-multitenancy]]).
- Their "full OS without sandboxing" framing conflicts with multi-tenant
  security; watch how agentOS resolves it.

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

## Agent-state market snapshot (July 2026, absorbed from agent-state-market.md)

Six research threads converged on one finding: nothing owns "the agent as a
durable, addressable entity." The unclaimed middle is exactly durable state +
hibernate + wake-on-event, self-hostable. Dated evidence, fetched 2026-07-16:

- **Durable execution engines fight LLM shape.** Temporal (380% YoY claim;
  OpenAI Codex, Replit, Lovable as customers) has strained agent fit: 2MB
  payload / 4MB txn limits non-recoverably kill workflows on large LLM
  outputs; 51k-event history caps force continue-as-new; External Payload
  Storage (2026) is the tacit admission. Restate's Virtual Objects are the
  most agent-shaped abstraction in the camp — BSL, $7M seed Jun 2024, no A, no
  named agent customers. Trigger.dev snapshots memory (CRIU) at wait points
  but the magic lives in their managed infra. Camp lesson: journal/replay
  forces LLM calls into steps (the #1 developer stumbling block); snapshotting
  avoids that but couples to a runtime. Cells' model — state in SQLite, crash
  = re-wake, workflows as a userland lib on alarms — is a third camp:
  checkpoint-by-construction. [1][2][3]
- **Memory ≠ state.** Letta (MemGPT) is THE cautionary tale: the one company
  that built "agents as persistent server-side objects" deprecated its
  server-side platform (Apr 2026) and pivoted to client-side coding-agent
  memory — it had no compute/wake story, only state. Zep killed its OSS server
  (Apr 2025, cloud-only); Mem0 ($24M A, 186M API calls Q3'25) extracts facts
  into a vector store. None own execution or identity. [4][5]
- **Framework persistence is the status quo we replace.** LangGraph's
  production default is checkpointer-to-Postgres, with documented 85% storage
  bloat / 37.8% token overhead, 56MB checkpoint tables after a week, no OSS
  TTL, `langgraph dev` silently swapping in-memory storage, and SQLi-to-RCE
  CVEs in checkpointers. Claude Agent SDK: local JSONL transcripts, S3/Redis
  mirror best-effort, "persistent containers, not serverless." Diagrid's
  critique names the gap: "checkpointing ≠ durable execution" — no failure
  detection, no auto-resume, no dedup when two processes resume one thread.
  That dedup IS the exactly-one-instance guarantee. [6][7][8]
- **OpenClaw proved ambient-agent demand at consumer scale.** Fastest-growing
  GitHub repo ever (~369k stars in 5 months; Mac mini shortages partly
  attributed; €19-59/mo hosting cottage industry in weeks). Architecture: a
  single always-on Node daemon, SQLite and flat files, cron + 30-min heartbeat
  — the schedule/wake pattern minus hibernation, so the process runs 24/7. The
  security disaster of always-on: 40k+ exposed instances, ~13k
  RCE-exploitable; prompt-injection SSH-key exfil; China restricted state use.
  A t3.medium agent box at 100 req/day is ~3.5% utilized. Hibernating cells
  replace exactly this. Counter-signal: background CODING agents converged on
  per-task ephemeral sandboxes; long-lived compute only wins where
  identity/memory/wake matter, and only if idle is ~free. [9][10]
- **Developer complaints (design inputs).** Cloudflare: no spend caps ("$34k
  in 8 days, zero users" from a runaway setAlarm loop); hibernation blocked
  silently by sockets/timers/alarms and untestable; local dev broken (alarms
  break on hot reload; `--remote` for DOs removed May 2026); lock-in;
  front-page exit story "Why we're moving off Cloudflare Durable Objects"
  (Jul 9 2026). Sandboxes: "bills for existence," 24h caps, "37 different
  sandboxes" fatigue. "Where do I run my agent" consensus is still "VPS +
  process manager." [11][12][13]
- **Market reality.** Real revenue concentrates in Temporal, Modal, Cursor
  ($4B ARR → SpaceX acquisition), Cognition, and above all model providers
  (Claude Code alone >$2.5B run-rate). Pure agent-infra: 80-100x thin ARR
  (LangChain $12-16M ARR @ $1.25B) or signup-based claims; Rivet ~$500k
  disclosed. No tier-1 agent-INFRA TAM exists. Inference: don't bet on infra
  ARR near-term; build for adoption with a credible paid tier, keep burn ~zero
  ([[design-principles]]). [14]

### Design lessons distilled

1. Hard spend caps / budgets by default — the anti-$34k story.
2. Hibernation must be observable and testable in the API.
3. Blobs out of state (pointer pattern) or SQLite grows like LangGraph's
   checkpoint tables; TTL/compaction built in.
4. Local dev MUST equal prod semantics (one binary, same bucket protocol; no
   `dev` mode that silently changes persistence).
5. Exactly-one-instance is the feature checkpointers lack — state it as "no
   duplicate resumes, ever, provable."
6. Default-private networking; capability-scoped egress — the
   anti-OpenClaw-fiasco posture.
7. Compatibility surfaces matter more than novel APIs: CF Agents SDK (732k
   dl/wk) + the DO exodus = an adapter opportunity.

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
   may matter more than novel APIs (snapshot above).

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
  https://simonwillison.net/2026/Jan/15/the-design-implementation-of-sprites/ ;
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
  ; https://rivet.dev/cloud/ ; https://news.ycombinator.com/item?id=47197003 ;
  https://www.rivet.dev/ (rivet.gg 301s here)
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

Snapshot sources (bracket numbers within the snapshot section):

- [1] https://www.businesswire.com/news/home/20260217453156/en/ ;
  https://docs.temporal.io/troubleshooting/blob-size-limit-error
- [2] https://docs.restate.dev/ai
- [3] https://www.dbos.dev/blog/why-postgres-durable-execution ;
  https://trigger.dev/docs/how-it-works
- [4] https://www.letta.com/blog/our-next-phase/
- [5]
  https://blog.getzep.com/announcing-a-new-direction-for-zeps-open-source-strategy/
  ;
  https://techcrunch.com/2025/10/28/mem0-raises-24m-from-yc-peak-xv-and-basis-set-to-build-the-memory-layer-for-ai-apps/
- [6] https://github.com/langchain-ai/langgraph/issues/7714 ;
  https://research.checkpoint.com/2026/from-sqli-to-rce-exploiting-langgraphs-checkpointer/
- [7] https://code.claude.com/docs/en/agent-sdk/session-storage
- [8]
  https://www.diagrid.io/blog/checkpoints-are-not-durable-execution-why-langgraph-crewai-google-adk-and-others-fall-short-for-production-agent-workflows
- [9] https://en.wikipedia.org/wiki/OpenClaw ;
  https://news.ycombinator.com/item?id=47121964
- [10]
  https://www.infosecurity-magazine.com/news/researchers-40000-exposed-openclaw/
  ; https://blog.cloudflare.com/moltworker-self-hosted-ai-agent/
- [11] https://news.ycombinator.com/item?id=47787042 ;
  https://news.ycombinator.com/item?id=48846757 ;
  https://developers.cloudflare.com/durable-objects/platform/known-issues/
- [12] https://www.morphllm.com/e2b-pricing ;
  https://github.com/e2b-dev/E2B/issues/884
- [13] https://duet.so/blog/where-to-host-ai-agents
- [14]
  https://fortune.com/2025/10/20/exclusive-early-ai-darling-langchain-is-now-a-unicorn-with-a-fresh-125-million-in-funding/
  ; https://www.cnbc.com/2026/06/16/spacex-spcx-cursor-acquisition-ipo.html

(All fetched 2026-07-16 via research agent.)
