# Agent state market: how agents persist today, and the gap

**Summary.** Six research threads converge: nothing owns "the agent as a
durable, addressable entity." Workflow engines fight LLM nondeterminism and
payload limits; memory startups are retrieval layers (and the one true
stateful-agents platform, Letta, pivoted AWAY); frameworks all reduce to
"serialize messages to Postgres yourself" with documented bloat/TTL/resume pain;
Cloudflare has the right primitive with billing footguns, lock-in fear, and a
0.x SDK. Meanwhile OpenClaw proved prosumer demand for months-lived agents at
unprecedented scale — implemented as an always-on daemon that mostly idles, with
a security fiasco to match. The unclaimed middle is exactly: durable state +
hibernate + wake-on-event, self-hostable.

## Durable execution engines (workflow-centric camp)

- **Temporal**: the money winner — $300M Series D @ $5B (Feb 2026, a16z, "Make
  Agentic AI Real"), 380% YoY claim; OpenAI Codex, Replit, Lovable as customers;
  MIT server. But agent fit is strained: 2MB payload / 4MB txn limits
  non-recoverably kill workflows on large LLM outputs; 51k-event history caps
  force continue-as-new; External Payload Storage (2026) is the tacit admission;
  defensive "of course you can build agents" blog. [1]
- **Restate**: Virtual Objects = keyed single-writer actors — the most
  agent-shaped abstraction in the camp; BSL runtime; $7M seed Jun 2024, no
  Series A, no named agent customers. Right shape, no business yet. [2]
- **DBOS** (MIT library over your Postgres, checkpoint-not-replay so dynamic
  agent plans work), **Inngest** (AgentKit, $21M A), **Trigger.dev** (CRIU
  memory snapshots at wait points — no determinism rules, but the magic lives in
  their managed infra; Apache-2.0; $16M A; self-reported "hundreds of millions
  of agent runs/mo"). [3]
- Camp-level lesson: journal/replay forces LLM calls into steps (the #1
  developer stumbling block); snapshotting avoids that but couples to a runtime.
  Cells' model (state in SQLite, crash = re-wake, workflows as userland lib on
  alarms) is a third camp: checkpoint-by-construction.

## Memory products: memory ≠ state

- **Letta (MemGPT)**: THE cautionary tale — the one company that built "agents
  as persistent server-side objects" deprecated its server-side platform
  (Apr 2026) and pivoted to a client-side git-backed coding-agent memory (Letta
  Code). $10M seed, no A. Read: stateful-agents-as-a-platform didn't convert AT
  THE MEMORY LAYER — they had no compute/wake story, only state. [4]
- **Zep** (temporal knowledge graph; killed its OSS server Apr 2025, cloud-only;
  real enterprise logos, tiny funding), **Mem0** (fact extraction into vector
  store; $24M A; 186M API calls Q3'25; AWS Agent SDK exclusive). Benchmark
  credibility war between them; practitioners grumble memory maintenance is a
  burden and context poisoning is real. None own execution or identity. [5]

## Framework persistence patterns (the status quo we replace)

- LangGraph: checkpointer-to-Postgres is the production default; documented 85%
  storage bloat / 37.8% token overhead complaint, 56MB checkpoint tables after a
  week, no OSS TTL, `langgraph dev` silently swaps in-memory storage,
  SQLi-to-RCE CVEs in checkpointers; self-hosted platform is
  enterprise-sales-only. [6]
- Claude Agent SDK: local JSONL transcripts; SessionStore mirror to S3/Redis is
  best-effort dual-write, local disk stays primary; hosting guide says
  "persistent containers, not serverless." OpenAI Agents SDK: pluggable Session
  (SQLite default) or platform-side Conversations; Agent Builder killed in 8
  months. Vercel Workflow: event-sourced replay, 100M+ runs, but state retention
  1-30 days — not a store. Mastra/Pydantic AI: BYO storage adapters. [7]
- Diagrid's critique names the gap: "checkpointing ≠ durable execution" — no
  failure detection, no auto-resume, no dedup when two processes resume one
  thread. That dedup IS the exactly-one-instance guarantee. [8]

## The OpenClaw signal (ambient agents demand, proven)

- Fastest-growing GitHub repo ever: ~369k stars in 5 months; Mac mini shortages
  partly attributed; paid hosting cottage industry in weeks (€19-59/mo hosters,
  Hostinger 1-click, Hetzner VPS as folk-standard). Architecture: single
  always-on Node daemon, SQLite and flat files, cron subsystem + 30-min
  heartbeat — the schedule/wake pattern, minus hibernation: the process must run
  24/7. [9]
- Security disaster of always-on: 40k+ exposed instances, ~13k RCE-exploitable;
  prompt-injection SSH-key exfil; Microsoft isolation guidance; China restricted
  state use. Cloudflare shipped "Moltworker" (OpenClaw in a sandbox + R2) days
  later. [10]
- Read: demand for months-lived personal agents is proven at consumer scale; the
  incumbent implementation (always-on daemon on a box you secure yourself) is
  exactly what hibernating cells replace. Nobody wants to pay for or secure a
  machine that idles 97% of the time (a t3.medium agent box at 100 req/day is
  ~3.5% utilized).
- Counter-signal: background CODING agents converged on per-task ephemeral
  sandboxes (Codex, Claude Code web, Cursor); only Devin fakes continuity via
  snapshots. Long-lived compute only wins where identity/memory/wake matter, and
  only if idle is ~free.

## What developers complain about (design inputs)

- Cloudflare: no spend caps ("$34k in 8 days, zero users" from a runaway
  setAlarm loop; 307-pt HN thread); hibernation blocked silently by
  sockets/timers/alarms and untestable; local dev broken (alarms break on hot
  reload; --remote for DOs removed May 2026); lock-in ("no drop-in equivalent on
  AWS or GCP"); front-page exit story "Why we're moving off Cloudflare Durable
  Objects" (Jul 9 2026!). Agents SDK 0.x, external PRs not accepted. [11]
- Sandboxes: E2B "bills for existence"; 24h caps lose memory state; pause/resume
  beta bugs; "37 different sandboxes" fatigue. [12]
- "Where do I run my agent" is a recurring genre; consensus answer is still
  "VPS + process manager"; serverless timeouts kill agent loops. [13]

## Market reality check

- Real revenue concentrates in Temporal, Modal, Cursor ($4B ARR →
  SpaceX acquisition!?), Cognition, and above all model providers
  (Claude Code alone >$2.5B run-rate). Pure agent-infra: valuations at 80-100x
  thin ARR (LangChain $12-16M ARR @ $1.25B) or
  signup-based claims (E2B "88% of Fortune 100" = signups). Rivet
  ~$500k disclosed. No tier-1 agent-INFRA TAM exists. [14]
- Inference: don't bet on infra ARR near-term. Popularity path ≠ revenue path;
  build for adoption with a credible paid tier, keep burn ~zero (agent-built,
  [[design-principles]]).

## Design lessons distilled (for the design doc)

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
   dl/wk, [[competitors]]) + the DO exodus = an adapter opportunity.

## Sources

- [1] https://www.businesswire.com/news/home/20260217453156/en/ ;
  https://docs.temporal.io/troubleshooting/blob-size-limit-error ;
  https://temporal.io/blog/replay-2026-product-announcements
- [2] https://docs.restate.dev/ai ;
  https://www.crunchbase.com/organization/restate-5a05
- [3] https://www.dbos.dev/blog/why-postgres-durable-execution ;
  https://trigger.dev/docs/how-it-works ; https://trigger.dev/blog/series-a
- [4] https://www.letta.com/blog/our-next-phase/ ;
  https://docs.letta.com/letta-code/pricing
- [5]
  https://blog.getzep.com/announcing-a-new-direction-for-zeps-open-source-strategy/
  ;
  https://techcrunch.com/2025/10/28/mem0-raises-24m-from-yc-peak-xv-and-basis-set-to-build-the-memory-layer-for-ai-apps/
  ; https://news.ycombinator.com/item?id=46294274
- [6] https://github.com/langchain-ai/langgraph/issues/7714 ;
  https://tadeodonegana.com/posts/scaling-langgraph-postgres-checkpointer/ ;
  https://github.com/langchain-ai/langgraph/issues/5790 ;
  https://research.checkpoint.com/2026/from-sqli-to-rce-exploiting-langgraphs-checkpointer/
- [7] https://code.claude.com/docs/en/agent-sdk/session-storage ;
  https://openai.github.io/openai-agents-python/sessions/ ;
  https://vercel.com/docs/workflows/pricing
- [8]
  https://www.diagrid.io/blog/checkpoints-are-not-durable-execution-why-langgraph-crewai-google-adk-and-others-fall-short-for-production-agent-workflows
- [9] https://en.wikipedia.org/wiki/OpenClaw ;
  https://docs.openclaw.ai/automation/cron-jobs ;
  https://news.ycombinator.com/item?id=47121964
- [10]
  https://www.infosecurity-magazine.com/news/researchers-40000-exposed-openclaw/
  ; https://blog.cloudflare.com/moltworker-self-hosted-ai-agent/ ;
  https://www.microsoft.com/en-us/security/blog/2026/02/19/running-openclaw-safely-identity-isolation-runtime-risk/
- [11] https://news.ycombinator.com/item?id=47787042 ;
  https://news.ycombinator.com/item?id=47792538 ;
  https://news.ycombinator.com/item?id=48846757 ;
  https://developers.cloudflare.com/durable-objects/platform/known-issues/
- [12] https://www.morphllm.com/e2b-pricing ;
  https://github.com/e2b-dev/E2B/issues/884 ;
  https://news.ycombinator.com/item?id=47444917
- [13] https://duet.so/blog/where-to-host-ai-agents ;
  https://maritime.sh/blog/the-real-cost-of-running-ai-agents
- [14]
  https://fortune.com/2025/10/20/exclusive-early-ai-darling-langchain-is-now-a-unicorn-with-a-fresh-125-million-in-funding/
  ; https://www.cnbc.com/2026/06/16/spacex-spcx-cursor-acquisition-ipo.html ;
  https://www.saastr.com/anthropic-just-hit-14-billion-in-arr-up-from-1-billion-just-14-months-ago/

(All fetched 2026-07-16 via research agent.)


