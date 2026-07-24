# Design C — product-led: "the agent home"

One sentence: skip selling infrastructure; sell a hardened, hibernating HOME for
long-lived agents (the thing OpenClaw users are duct-taping onto Mac minis and
Hetzner VPSes), with Design A hidden inside as an implementation detail.

## Shape

- `cells run my-agent.ts` locally; `cells deploy` to the hosted product. The
  agent gets: identity (stable address), private memory (SQLite), cron +
  heartbeat, an inbox (webhook/email), egress allowlists, spend caps, a
  dashboard, one-click fork/rollback.
- Marketed against the folk stack: "your agent, always reachable, asleep when
  idle, ~$2/mo instead of a $30 VPS you have to secure." Direct competitors:
  clawhosters cottage industry, Hostinger 1-click, Cloudflare Moltworker
  ([[agent-state-market]]).
- BYO-bucket is the trust story: the agent's whole self is LTX in the customer's
  bucket; leaving = `docker run celld` at home.

## Why it's tempting

- **The demand is proven and CURRENT**: OpenClaw's 369k stars, Mac mini
  shortages, people paying €19-59/mo within weeks. Nothing in [[competitors]]
  serves this properly: Sprites is developer-priced VMs (an idle-but-warm sprite
  still costs NVMe cache), Moltworker is CF-locked, hosters are unhardened
  VPSes.
- **Money from day one** at prosumer price points; no enterprise sales motion.
- **Security is the differentiator we can actually deliver**: default-private,
  capability-scoped egress, hibernated 97% of the time = 97% less attack surface
  than an always-on daemon. The 40k exposed OpenClaw instances are the
  marketing.

## Why it sprawls (the case against)

- The value in personal-agent products lives in CHANNELS
  (WhatsApp/Slack/email/voice) and skills — integration treadmill, support
  burden, consumer product taste. That's a different company, not a "small tool
  you hold in your head."
- OpenClaw itself needs real fs/subprocess/npm — a full Node runtime, not a
  tiny-surface isolate. Hosting today's flagship ambient agent literally
  requires abandoning principle #5 (tiny in-cell surface) or bolting a
  Sprites-like VM tier onto v2 — scope explosion either way. (Cells hosts agents
  BUILT for cells; it cannot host OpenClaw unmodified.)
- Whoever owns the agent framework owns the user; we'd be a feature await either
  OpenClaw-foundation hosting or CF bundling. Fast copyable by anyone with a
  sandbox product.
- Consumer-adjacent revenue is real but small and churny; it buys distribution,
  not a moat.

## Verdict-shaping note

C is a DEMO and a pricing anchor, not the company. Build "moltbox" as a flagship
example on top of A (a cells-native ambient agent showing hibernation
economics + security posture), let the cottage industry adopt celld as their
backend, and decline to become a consumer hosting business ourselves.


