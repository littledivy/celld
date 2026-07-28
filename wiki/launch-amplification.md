# Launch amplification candidates

**Summary.** A short standing list of third-party posts worth quoting,
retweeting, or replying to when Cells goes public. Not a marketing plan —
just the "don't lose this link" file. Check it at release checkpoint E
(public, [[cmcp-roadmap]]), and prune anything stale before launch.

## Candidates

- **camelAI moves its coding agent into a Durable Object** —
  <https://x.com/Vercantez/status/2082138839888589200> (Miguel, CTO, 2026-07-28;
  archived verbatim at `raw/2026-07-28-camelai-agent-in-durable-object.md`,
  code at <https://github.com/qaml-ai/camelAI>).
  A production team ran the exact experiment [[agent-tooling-signals]]
  predicted: pi's lower layers as the harness, agent state and filesystem in
  DO SQLite with R2 spillover, bash replaced by a JavaScript sandbox, Linux
  rented only for builds and notebooks. Their stated wins — cost, edge
  latency, no container fleet to operate — are the pitch for a durable agent
  home, and their stated losses are ours to answer: the 10 GB SQLite cap, no
  self-hosting, and Cloudflare as the only landlord.
  Angle at launch: agree with the architecture, offer the version that runs on
  your own machines.
