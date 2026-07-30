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

Measured by six real runs on real VMs
([agent-setup-friction-2026-07-27](agent-setup-friction-2026-07-27.md),
[round 6](north-star-round-6-friction-log.md)). Rounds 2, 4, 5, and 6 used
fresh agents with no repo or wiki access and only public product surfaces.

| step | state |
| ---- | ----- |
| provision a VM (`ssh exe.dev new`) | works; quote the whole remote command when passing flags |
| install celld | works; the best-reviewed moment in both runs |
| bring a node up standalone | works, ~1s, clear structured output |
| serve a real DO app, survive restart | **proven** on a real VM |
| enrol a node with CMCP | **one browser click, per node** |
| recover a failed enrolment | **proven against production** via credential rotation; released stable |
| obtain a deploy token | **proven on the default stable channel** via `celld token` |
| `wrangler deploy` to celld.dev | **Vite + DO chat proven end to end** via text module; native assets remain |
| scaffold a Vite chat app | **public one-command starter works from an empty directory** |
| find the docs | **public `/docs` and `/quickstart` work** |
| publish on exe.dev | **public HTTP and two-client WSS proven** |
| multi-node fleet | **proven, cross-node, with failover** (round 7): a context-free agent built an SSH-tunnel overlay across two networkless VMs; cross-node WebSocket and 563 ms failover worked. The overlay was undocumented — the agent invented it |
| enrol headlessly / in CI | **blocked**: `celld connect` requires a browser Google login, so an autonomous agent can only run standalone (round 7) |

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

### Round 5: a context-free agent reached the public URL

A fourth fresh-eyes run began with only the launch sentence and public
`celld.dev` and `exe.dev` surfaces. It used the public starter, built the app
from an empty directory, and proved two-client real-time chat locally. Its
first hard stop was not the app: the newly issued R2 credential lost a provider
propagation race, and the shipped stable binary rejected it immediately.

Forced reconnect then exposed a more serious recovery defect. The installation
had already acknowledged its disclose-once credential handoff, so replaying
initial provisioning returned a provisioner conflict hidden behind a generic
500. Re-enrolling an existing installation now enters credential rotation
instead: the old token remains valid until the staged credential is delivered
and acknowledged, then the swap and old-token revocation happen atomically.
The same black-box agent resumed against the production fix and recovered its
previously stranded installation. A cross-environment retry also now names the
enrolled environment and the exact reconnect command instead of saying only
"another environment".

The run found four release and guidance gaps after recovery:

- the stable installer still selected an older binary without `celld token`
  or the R2 propagation retry;
- plain `celld` could not choose among multiple deployments and required
  `--script northstar-chat-r5`;
- the copied Wrangler command needed an `account_id` when the account had
  multiple environments;
- exe.dev's HTTPS proxy is private by default and must be assigned port 8000
  and made public.

The public docs and control panel supplied fallbacks for the old binary and
the exe.dev proxy steps. The copied command now includes the environment's
account ID, and multi-deployment startup lists valid scripts and a complete
example. The agent deployed `northstar-chat-r5`, installed an enabled systemd
service, and reached
<https://northstar-chat-r5.exe.xyz/>. HTTP returned 200 after restart, and two
independent public WSS clients received message
`northstar-final-1785135467944` with the same durable message ID. An
independent repeat from the supervising agent passed too.

This is the first full literal sentence-to-public-URL success. The fixes now
pass the private release gate and are on edge as signed `106c590` bytes. The
public edge installer, three-variable `celld token` output, real Wrangler
deploy, same-PID re-exec, HTTP reload, and another two-client public WSS
broadcast all passed. It is not yet the default smooth path: stable promotion
still needs an explicit release decision, and the next fresh run must succeed
on that default channel without recovery intervention. Native Wrangler assets
and reusable headless enrollment remain deliberate open product decisions
rather than hidden claims of completion.

### Round 6: the default stable path succeeded

After explicit promotion, a new context-free agent installed celld from the
default channel on a new exe.dev VM. It enrolled with one browser approval,
created and built a new Vite + Durable Object chat project, minted the complete
Wrangler environment with `celld token`, deployed, and reached
<https://northstar-r6-chat.exe.xyz/>.

The page returned HTTP 200. Two independent public WSS clients joined the same
room and received the same payload and server-assigned message ID. The runtime
remained listening after the proof. This closes the release-channel gap: the
literal default sentence-to-public-real-time-app path is proven.

The run also made the next layer of friction concrete. Fresh exe.dev Ubuntu
VMs have no Node/npm, dashboard installations named only `celld` are difficult
to map to VMs, shared environments require an explicit `--script`, and the
Wrangler URL remains a compatibility placeholder. The complete
credential-scrubbed evidence is in
[north-star-round-6-friction-log](north-star-round-6-friction-log.md).

### Round 7: two networkless VMs, cross-node, with failover

The sentence gained "using 2 VMs". A fresh context-free agent, on the
public v0.0.1 release, reached a live two-node fleet at
<https://coldchat-n2.exe.xyz/> — and cleared the two things that were
open going in. It solved multi-VM peering unaided (exe.dev VMs have no
private network and the HTTPS proxy can't carry celld's plain-HTTP peer
protocol, so it built a systemd SSH-tunnel overlay with per-VM keys and
`-nX-peer` aliases, and signed probes passed both ways), and cross-node
WebSockets worked — two clients in one room via different nodes exchanged
messages (`route="remote"`), and killing the owning node let a client
recover in 563 ms with full history as the cell failed over n1→n2.
Independently found today's fixes were live: the daemon fail-fast on
missing Litestream, and the in-band WebSocket routing.

The class-defect this run names — the one worth fixing — is **CMCP is
reachable only through a browser**. `celld connect` hands back a one-time
Google-login URL, so an autonomous agent (the actual first user of an
agent-deploy product) cannot enrol and is forced to standalone. This is
round 2's deploy-token shape again — *built, but only for humans* — one
layer up: an enrolment-token flag on `celld connect` would close it. The
run also re-touched three known frictions: the multi-VM overlay is
undocumented (the agent had to invent it), and the local dev-build vs
the released binary disagree on `deploy`/`--version`/control-plane
surface, which is confusing to reconcile from outside.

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
