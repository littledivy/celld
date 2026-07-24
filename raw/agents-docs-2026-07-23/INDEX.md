# Cloudflare Agents SDK docs — snapshot 2026-07-23

The Agents SDK runtime contract that celld must reproduce for the migration
wedge ([[do-migration]], [[durable-execution-fibers]]). The prior survey
inferred the ~25-API surface by grepping source ([[../p0/AGENTS-SURVEY.md]]);
these are the authoritative _semantics_.

Curated to the `runtime/*` contract + semantic concepts + limits + testing.
**Not a mirror** — skipped MCP, payments (x402/mpp), harnesses/think, channels
(slack/email/voice/browser), codemode, and userland tools, all of which run on
top of the runtime rather than being part of it. Dated dir; re-fetch, don't
overwrite.

## Runtime contract (what celld implements)

- `runtime__agents-api.md` — the Agent class API reference
- `runtime__lifecycle__agent-class.md` — the base class
- `runtime__lifecycle__state.md` — setState / state sync (the DO storage under
  it)
- `runtime__lifecycle__sessions.md`, `__callable-methods.md`,
  `__get-current-agent.md`
- `runtime__execution__durable-execution.md` — fibers (fuller than the earlier
  single-page pull)
- `runtime__execution__schedule-tasks.md` — the scheduling/alarm contract
- `runtime__execution__retries.md` — **retry semantics** (cross-check the alarm
  at-least-once finding)
- `runtime__execution__queue-tasks.md`, `__run-workflows.md`, `__sub-agents.md`
- `runtime__communication__websockets.md` — WS + hibernation
  ([[websocket-hibernation]])
- `runtime__communication__routing.md`, `__protocol-messages.md`,
  `__readonly-connections.md`
- `runtime__operations__configuration.md`

## Semantic model

- `concepts__what-are-agents.md`, `concepts__conversation-state-and-memory.md`
- `concepts__agentic-patterns__long-running-agents.md` — the
  hibernate/wake/fiber story
- `concepts__workflows.md`

## Facts

- `platform__limits.md`
- `getting-started__testing-your-agent.md` — conformance patterns (feeds G4.1)


