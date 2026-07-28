# Agent tooling signals: pi, just-bash, userland computers

**Update 2026-07-28.** camelAI shipped this thesis in production: pi's lower
layers as the harness, agent state and filesystem inside a Durable Object
(SQLite rows, R2 past ~1.5 MB), bash deleted in favor of a JavaScript sandbox,
Linux rented from short-lived containers only for builds and notebooks. See
[3] and [[launch-amplification]]. It confirms the division of labor below and
sharpens the gap: their computer is 10 GB, unforkable, and only Cloudflare's.

**Summary.** Two 2025-2026 tools indicate where agent infrastructure is heading
and what gap Cells v2 fills. pi (earendil-works) shows the standard agent
harness shape — a tool-calling loop in Node with the caller's permissions,
isolation punted to "use a container", persistence an afterthought. just-bash
(vercel-labs) shows the industry solving the "agent needs a computer" problem in
USERLAND: bash reimplemented in TypeScript over a virtual filesystem, zero
kernel surface. Together: agents need durable, isolated homes, and the
"computer" part can be pure JS — which is exactly what a tiny-surface isolate
runtime can host safely.

## Facts

- pi: monorepo — pi-ai (multi-provider LLM API), pi-agent-core (tool-calling
  runtime, in-memory state across iterations), pi-coding-agent (CLI), pi-tui.
  Runs with launching process's permissions; docs recommend VM/Docker/policy
  sandboxing for restriction. No built-in session persistence; sessions
  shareable to Hugging Face datasets. TypeScript/Node. [1]
- just-bash: "Bash for Agents" — emulated bash interpreter + virtual filesystem
  in TypeScript (~90%) + some WASM; no real processes or syscalls; built
  explicitly so agents can run shell-like workflows safely. Active development.
  [2]

## Inferences

- **The userland-computer thesis**: if bash/fs/tools are emulated in JS
  (just-bash proves appetite), then backing that virtual filesystem with a
  cell's SQLite makes the agent's whole computer durable, replicated,
  checkpointable, and forkable (LTX fork — [[litestream-05]]). An agent `~` that
  survives forever is a new primitive. And it needs zero kernel attack surface —
  compatible with strict multi-tenancy ([[isolate-multitenancy]]).
- **Division of labor**: cells are the brain (identity, memory, orchestration,
  wake-on-alarm/webhook/message); heavyweight execution (compile, browsers) is
  rented from disposable sandboxes (E2B/Sprites — [[fly-sprites]]). Don't
  compete with sandboxes; orchestrate them. This is the runtime scope firewall.
- **Immediate-utility demo**: a pi/Claude-Agent-SDK session whose state lives in
  a cell — laptop dies, session survives; resume anywhere; fork to try two
  approaches. Weekend-sized adapter, real utility.
- Frameworks like pi don't need to run IN the cell; they need the cell as
  state + wake-ups via SDK. Resist npm-compat-in-cell ([[design-principles]]).

## Sources

- [1] https://github.com/earendil-works/pi (fetched 2026-07-16)
- [2] https://github.com/vercel-labs/just-bash (fetched 2026-07-16)
- [3] https://x.com/Vercantez/status/2082138839888589200 (2026-07-28);
  https://github.com/qaml-ai/camelAI; archived at
  `raw/2026-07-28-camelai-agent-in-durable-object.md`


