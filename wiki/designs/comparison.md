# Candidate comparison

Scored against [[design-principles]] and the user-set criteria: immediately
useful, money path, agent-buildable, sprawl-resistant. The four candidates
were A (the runtime — [design-a-runtime](design-a-runtime.md)), B (a
library), C (a product), D (don't). B, C, and D's full pages are folded in
below as one why-not each.

|                           | A runtime                                               | B library                              | C product                 | D don't       |
| ------------------------- | ------------------------------------------------------- | -------------------------------------- | ------------------------- | ------------- |
| Holdable in head          | yes, if scope contract holds                            | best                                   | no (channels/support)     | n/a           |
| Immediately useful        | 2-3 mo                                                  | weeks                                  | mo + taste                | —             |
| Popularity wedge          | DO exodus + fork/PITR                                   | framework adapters                     | OpenClaw wave             | —             |
| Money path                | hosted BYO-bucket tier                                  | none                                   | prosumer subs, small      | —             |
| Moat                      | hibernation econ + DST harness + bucket-native          | none (pattern copyable)                | none (feature for others) | —             |
| Sprawl risk               | medium (runtime surface)                                | low, but unravels toward A (waker)     | HIGH                      | none          |
| Agent-buildable           | high (sans-IO core, DST loop)                           | highest                                | low (product taste)       | —             |
| Unique vs [[competitors]] | yes: only open + isolate + bucket + proven exactly-once | partially (S3 backend for others)      | no (Moltworker et al.)    | —             |
| Kills v1's failure modes  | yes (bucket-only coord, GTM decided)                    | yes technically, repeats GTM ambiguity | no (new sprawl axis)      | yes trivially |

## Why not B — litecell, the library with no runtime

"litestream for agent state": a sidecar + TS SDK giving any process durable,
exactly-once, bucket-backed cells (CAS lease + SQLite + replication + wake
scheduling) without hosting compute. Radically small — approximately A minus
`host`/`gateway` — and it meets users where they are (LangGraph
checkpointer, Claude SessionStore, pi sessions). But: no isolation means no
multi-tenant product and no hosted revenue (litestream itself never had a
business, it had an acquisition); the **waker problem** — alarms need
something running to receive the wake, and hosting the waker that spawns
customer compute is a runtime, so the library shape unravels toward A under
its own logic; and the moat is weak — once the fenced-lease pattern is
proven, anyone can add an S3 backend (Letta's memory-layer-only bet did not
convert either). B is not an alternative to A; it is A's first two crates
with a TS facade, and its adapters are A's adoption wedge. One durable
insight survived (2026-07-16, Tailscale mechanics): embedded/sidecar mode is
the adoption mechanics of the whole product — attach to compute the customer
already runs, never ask them to provision machines first; dedicated celld is
the graduation path. And the topology truth: serverless/unaddressable app
tiers (Vercel/Lambda) can never embed — they get a small dedicated celld
tier operated like the database tier it is.

## Why not C — product-led, "the agent home"

Sell a hardened, hibernating home for long-lived agents (the thing OpenClaw
users duct-tape onto Mac minis), with A hidden inside. The demand was proven
and current — OpenClaw's 369k stars, people paying €19-59/mo within weeks,
40k exposed instances as the security marketing. But the value in
personal-agent products lives in channels (WhatsApp/Slack/email/voice) and
skills — an integration treadmill and a consumer-taste company, not a small
tool held in one head. Hosting the flagship ambient agent literally requires
abandoning the tiny in-cell surface (OpenClaw needs real fs/subprocess/npm)
or bolting on a VM tier — scope explosion either way. Whoever owns the agent
framework owns the user; we'd be a feature awaiting OpenClaw-foundation
hosting or CF bundling. Verdict: C is a demo and a pricing anchor, not the
company — one flagship cells-native example agent, and let the cottage
industry adopt celld as their backend.

## Why not D — shelve it permanently

The honest case: nobody makes money selling this abstraction (Rivet ~$500k
disclosed after 3+ years; Restate no Series A; Letta pivoted; category
revenue sits with workflow engines, sandboxes, and model providers);
distribution is decided at the API layer (Cloudflare Agents SDK, 732k
downloads/week, free with the platform); the foundation was wet (litestream
0.5.x restore-issue cluster — since answered by owning the write path in
`crates/ltx`); the giants can close the gap at will (counter: CF has had
four years and workerd DO storage is still EXPERIMENTAL local-disk); and
opportunity cost is v1's deepest lesson — the project died on focus and GTM
ambiguity, not technology. D's conditions-to-proceed became A's
preconditions rather than a refutation: GTM decided before code, ~zero cost
structure (agent-built, DST-verified), a wedge with current momentum, and a
structurally enforced scope contract. If the requirement were venture-scale
revenue in 18 months, D was the correct answer; it wasn't the requirement.

## How they actually relate

These are not four parallel roads; B and C are A's phases wearing trench
coats. B = A's `store` + `core` crates with a TS facade, every line on A's
critical path. C = a flagship demo + pricing anchor on top of A. D = the
null hypothesis whose teeth became A's kill criteria.

## Decision

**A, staged through B, demoed via C, disciplined by D.** Sequence:

1. Ship B's core first (store/core/sim + facade) — weeks, immediately
   useful, and every line survives into A.
2. Grow to single-node celld, then multi-node (the already-simulated lease
   logic against real S3).
3. Adapters + one C-style flagship demo for the launch story.
4. Revenue: the position has since moved past the 2026-07-16 "no self-serve
   hosted tier" standing decision — pricing is now published, linear, and
   self-serve (see [../commercial/economics.md](../commercial/economics.md)),
   alongside invoiced enterprise support. Partners price against
   Sprites/Rivet anchors ([[competitors]]).

Kill criteria (D's teeth, pre-committed): if by end of stage 3 there is no
external adoption signal (users we didn't recruit), stop — archive with the
wiki intact.
