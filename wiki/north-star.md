# The north star: one sentence, no hand-holding

ry, 2026-07-27:

> Ideally the launch tweet for this product could literally be this:
>
> Tell your agent *"create me a vite chat room app, deploy with celld.dev
> and exe.dev"*
>
> We need every step and misstep along the way to be smoooth.

This is the long-term goal, and it is worth stating as one rather than
leaving it as an aside in a test report.

## Why this sentence and not a slogan

It is **falsifiable end to end**. You cannot half-satisfy it. Either an
agent, given that sentence and no other context, arrives at a URL serving
a working chat app, or it does not — and wherever it stops is precisely
the thing to fix next. No judgement call, no roadmap negotiation. That is
the same discipline [PLAN](PLAN.md) applies to performance ("the gate is
a number, not a judgement"), pointed at product experience instead.

It is also the **honest** test, because it is how people will actually
use this. Users will not read our docs; they will paste a sentence into a
coding agent. An agent is a merciless reviewer: it cannot infer intent
from a half-written error, cannot click a link, cannot guess an
undocumented file format, and will not persevere out of goodwill. Every
place an agent stops is a place a human was going to be annoyed.

## What it demands of the design

Three properties, each of which we have violated somewhere:

1. **No human gate that cannot be delegated.** One browser click to
   establish trust is defensible. A browser click *per node*, or a second
   unrelated wall on the deploy step, is not.
2. **Output that names the next step in English.** Not "operator action
   required" — *which* action. Not "waiting for a deployment" — the
   command that makes one. An agent reads the last line of output and
   acts; if that line only states a condition, the run ends there.
3. **Nothing load-bearing that is undocumented or unreachable.** A format
   an agent must guess is a format it will get wrong, and a docs link
   that 404s is worse than no link, because it stops the search.

## Scorecard, 2026-07-27

Measured by two real runs on real VMs
([agent-setup-friction-2026-07-27](agent-setup-friction-2026-07-27.md)),
the second by an agent with no repo access given only the sentence above.

| step | state |
| ---- | ----- |
| provision a VM (`ssh exe.dev new`) | works, no friction |
| install celld | works; the best-reviewed moment in both runs |
| bring a node up standalone | works, ~1s, clear structured output |
| serve a real DO app, survive restart | **proven** on a real VM |
| enrol a node with CMCP | **one browser click, per node** |
| obtain a deploy token | fixed 2026-07-27 — `celld token` |
| `wrangler deploy` to celld.dev | unblocked, **not yet proven end to end** |
| scaffold a Vite chat app | no tooling support, anywhere |
| find the docs | `celld.dev/docs` and `denoland/cells` **404** |
| multi-node fleet | `--advertise` now takes a hostname; needs a network that permits peer traffic |

## Continuing this work

[north-star-handoff](north-star-handoff.md) has the method, the state of
the ground, and the traps already paid for. Start there.

## The rule this produces

**Before adding anything, ask where it lands in that sentence.** Work
that does not move a row of the scorecard is work that does not move the
launch.

And when something breaks, fix the *class*: the second run failed at the
deploy token, but the real defect was that a capability existed and was
reachable only through a browser. That shape — built, but only for
humans — is the one to hunt.
