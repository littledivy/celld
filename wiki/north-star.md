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
| obtain a deploy token | **proven against production** with `celld token`; release pending |
| `wrangler deploy` to celld.dev | **Vite + DO chat proven end to end** via text module; native assets remain |
| scaffold a Vite chat app | one-command Vite + DO chat starter implemented locally |
| find the docs | `/docs` and `/quickstart` implemented locally; deployment pending |
| multi-node fleet | `--advertise` now takes a hostname; needs a network that permits peer traffic |

### Round 3: the first real Wrangler deployment

The unproved row was not one defect but three boundaries hidden behind one
command:

1. A current locally built `celld token` minted a token from production and
   Wrangler 4 authenticated with it. Wrangler's current account discovery also
   needed `/client/v4/accounts` to return an array, not the generic object
   fallback.
2. Worker code, Durable Object bindings, and a WebSocket app deployed through
   production CMCP to the real managed bucket. The node applied it and returned
   HTTP 101 at `/ws`.
3. A managed node then restarted the seeded `hello` script. Applying a
   differently named deployment updated the bucket but did not persist the
   local script selector. The command was therefore acknowledged before the
   next process could load it. The selector is now saved before acknowledgement
   and that behavior was proven on `quokka-purple.exe.xyz`.

The next honest blocker is narrower: ordinary Vite projects use Wrangler's
static-assets upload protocol, which Cells does not implement. The old generic
response made Wrangler crash with `Cannot read properties of undefined
(reading 'flat')`. CMCP now returns a direct unsupported-assets error and tells
the user to remove the `assets` block and serve the build from the Worker
bundle. Native asset support, not deploy authentication, is now the top of the
hill.

### Round 4: a fresh agent found success before durability

A third fresh agent, forbidden repo and wiki access, got farther using only the
public product. It provisioned exe.dev, enrolled celld, built and locally
tested a Vite + Durable Object WebSocket chat, hit the opaque asset-upload
crash, and independently invented the same text-module workaround. Wrangler
then printed a deployed URL, but `celld --script chat-coldstart-r3` failed with
`NoSuchKey`.

The outside symptom was misleading. A live node had claimed the command. The
generated text module was named `./<hash>-index.html`; using that name verbatim
in an S3 key caused R2 signature canonicalization to fail. Two classes are
fixed locally:

- upload module names are normalized before they become manifest and bucket
  paths, while the runtime still registers them under the relative import
  specifier the Worker uses;
- Wrangler's upload request now waits for the celld command to reach
  `deployed` or `failed`. A missing node produces an actionable queued error,
  and an apply failure is returned to Wrangler instead of being visible only
  later in the console.

The agent also reconfirmed two public paper cuts without hints: exe.dev's first
SSH needs host-key acceptance, and static assets are the first stop for a
literal Vite scaffold.

The workaround is now a product path rather than tribal knowledge:
`/starters/vite-chat/init.sh` creates a Vite single-file client, Durable Object
WebSocket room, SQLite-backed message history, Wrangler config, and local/deploy
scripts. The generated project builds from scratch. This moves the scaffold row
from "nothing exists" to a one-command starter while native asset uploads are
implemented.

After deploying the control-plane fixes, the exact failed fresh-agent project
was retried unchanged. Wrangler waited for the node and returned success in
about three seconds. The node persisted `chat-coldstart-r3`, restarted, loaded
its main Worker plus one text module, served the 10,764-byte Vite page with
HTTP 200, completed the WebSocket upgrade, and broadcast a message between two
independent clients. That is the first literal Vite + real-time chat
deployment through the managed path. The URL still needs exe.dev/public
listener setup rather than Wrangler's compatibility placeholder.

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
