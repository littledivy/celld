# Setting up celld as a coding agent: what broke

An agent (Claude, in Claude Code) was told: provision two VMs on exe.dev,
run celld on each, connect them to CMCP. This is the log, written against
[north-star](north-star.md) — the goal it exists to measure:

> *"set me up a vite project with real time chat rooms and deploy it to
> celld.dev and exe.dev"* — agents should be able to do the rest, modulo
> an auth.

**Outcome: both nodes did enrol and serve — after a human clicked two
links — but every start panicked, and one node died on a credential it
had just been issued.** Two of the three bugs turned out to be
misdiagnosed from the outside: the panic was already fixed in source and
merely unreleased, and `diagnose` was telling the truth. Corrections are
inline below, and they are the most useful part of this document. A real
chat app with Durable Objects and SQLite was also deployed by hand
standalone and survived a restart. None of the blockers is exotic; all
would stop any agent, and several would stop a human too.

The single most actionable piece of feedback, from ry watching this run:
**the output should lead you to the next step in English.** Several
messages state a condition and stop — "operator action required" without
naming the action, "waiting for the first deployment" without saying how
to deploy. An agent (and a user) is left to guess or read source.

## Round 5 addendum: the first public chat URL

A later fresh agent was given the launch sentence with no repo, wiki, source,
or earlier-run context. It used only public `celld.dev` and `exe.dev` surfaces.
The complete raw transcript is preserved at
`/tmp/north-star-round-5-friction-log.md` in the hill-climb workspace; this is
the durable product summary.

**Outcome: <https://northstar-chat-r5.exe.xyz/> returned HTTP 200 and two
independent public WebSocket clients received the same persisted message ID.**
The app is an enabled systemd service and passed again after a service restart.
This was the first context-free run to complete the literal
Vite-chat/celld.dev/exe.dev sentence.

It did not get there cleanly. The first enrollment received an R2 credential
that had not propagated yet. The old stable binary rejected it immediately,
then `connect --force` tried to replay an already-acknowledged disclose-once
credential handoff. The provisioner correctly returned 409, but CMCP collapsed
that into `{"error":"internal_error"}`. The installation was stranded:
restarting retained the bad credential and reconnecting could not issue a new
one.

The recovery fix is credential rotation, not replay. Re-enrolling the same
installation now stages a new R2 credential and agent token; the existing
token remains accepted until the node saves and acknowledges the new
credential, then finalization swaps them and revokes the old token atomically.
The resumed black-box run exercised that path against production and recovered
the exact stranded installation. A reconnect to the wrong environment now
names the enrolled environment and the command to retry.

The rest of the friction was smaller but still launch-path material:

| boundary | outside symptom | class-level response |
| --- | --- | --- |
| stable release lag | docs said `celld token`; installed binary had no such command and still showed the Rustls panic | control panel provides complete exports for old binaries; release gate must move the fixed runtime to stable |
| multiple environments | plain `celld` said it could not choose a deployment | name `--script NAME`; future guidance should make the selected deployment explicit |
| Wrangler account selection | copied deploy command asked for `account_id` | put the environment's account ID in the generated config/command |
| exe.dev proxy defaults | healthy private listener was not a public URL | docs now name `share port` and `share set-public` before the public check |
| `ssh exe.dev new` flags | unquoted remote arguments were parsed incorrectly | quote the complete remote command when it has flags |
| process durability | an SSH-started process was not a service | use an enabled service for the final public runtime |

The public starter itself did what it should: it created a Vite single-file
client plus a Durable Object room, installed and built cleanly, and passed a
two-client local WebSocket test before deployment. The text-module path is now
a proven product path, while native Wrangler asset uploads remain unsupported.

Final public proof after service restart:

```text
URL: https://northstar-chat-r5.exe.xyz/
HTTP: 200
message: northstar-final-1785135467944
client A id: 3ccedc0d-e85d-475b-bc55-97a96f1b3fb0
client B id: 3ccedc0d-e85d-475b-bc55-97a96f1b3fb0
```

## What worked, with no help

- **`ssh exe.dev new`** — two VMs in about thirty seconds, no interactive
  auth, `BatchMode=yes` fine. Prints hostname, app URL and ssh line.
- **`curl -fsSL https://celld.dev/install.sh | sh`** — clean on both
  nodes, verified download, told me the PATH line and both start
  commands. Nothing to fix beyond the fact that `~/.local/bin` is not on
  `PATH`, so every later command needs the export.
- **Standalone startup.** `celld --no-control-plane --bucket s3://cells
  --endpoint … --script chat` came up in ~1s: loaded the deploy from the
  bucket, acquired a node lease, started litestream, brought up a
  2-isolate worker pool, logged each step in structured form. Genuinely
  good.
- **The bucket contract.** Four object writes and the app is deployed. No
  tooling needed once the shapes are known.
- **Durability, proven.** Killed celld, restarted it, and the chat history
  was intact — the whole point of the system, working on a real VM
  against real litestream.

## Blocker 1 — CMCP enrolment cannot be automated, and is per node

`celld` with no arguments prints a browser approval URL and waits. There
is **no headless path**:

```
$ celld connect --help
  celld connect [--env prod] [--control-url https://celld.dev] [--force]
```

No `--token`, no API key, no service account. So an agent provisioning N
nodes needs **N human browser clicks**, and it cannot proceed without
them. This is the single thing standing between the current state and the
aspirational one-sentence flow.

Two further wrinkles found the hard way:

- **Two machines needed two approvals.**
  [installation-and-updates](installation-and-updates.md):20-34 presents
  the two-node flow as one approval covering both processes. That is only
  true for two processes on *one* machine sharing a config directory.
  Across machines each node mints its own device claim. An agent
  following the documented quickstart waits forever for a second
  approval it does not know it needs.
- **Claim expiry is silent.** The log says
  `expires_in_seconds=600`; after ten minutes the process was still
  sitting there with no expiry notice, no retry, no re-mint, still
  printing the dead URL. Nothing distinguishes "waiting for you" from
  "this URL is now useless".

**Fix:** an enrolment token minted once in the console and reusable for N
nodes — `celld connect --token $CELLD_TOKEN`, or `CELLD_TOKEN` in the
environment. Every comparable product has this (Tailscale auth keys, Fly
deploy tokens, Kubernetes join tokens). Secondary fix: print a clear
message on claim expiry and re-mint automatically.

### Console: the enrol button needs a spinner

ry, clicking the approval links: **the "enroll installation" button gives
no feedback while it works.** Nothing distinguishes "your click
registered and the request is in flight" from "nothing happened, click it
again". On a flow whose entire purpose is a one-time human approval under
a ten-minute deadline, the failure mode is the user double-clicking or
giving up on a request that was already succeeding.

Wants a disabled state plus a spinner on click, and a clear terminal
state — enrolled, already enrolled, or expired.

## What the approved CMCP run exposed

After the two links were clicked, both nodes enrolled into the **same
fleet** (`a4652edd-…`), managed R2 was provisioned, and both loaded and
served a default `hello` deployment from the fleet bucket. That part is
genuinely good — a default deployment means a freshly enrolled node has
something to serve instead of sitting idle. Three bugs came out of it.

### Every managed start panics on rustls

Both nodes, every start:

```
thread 'tokio-rt-worker' panicked at rustls-0.23.42/src/crypto/mod.rs:249:14:
Could not automatically determine the process-level CryptoProvider from
Rustls crate features. Call CryptoProvider::install_default() before this
point, or make sure exactly one of the 'aws-lc-rs' and 'ring' features is
enabled.
```

This is a **build defect in the shipped release binary**, on the managed
path only — the standalone run against MinIO never hit it, because it
never makes an outbound TLS connection. HTTP serving survives (the node
still answers 200), so it is not fatal, but a background task dies every
single start and the user is shown a raw Rust panic with a `RUST_BACKTRACE`
hint. Fix is one line of `CryptoProvider::install_default()`, or resolving
the duplicated rustls backend features.

### First run died on a credential it had just been issued

Node 1, immediately after a successful enrolment:

```
WARN managed credential rejected or revoked; operator action required
     managed_state="credential_revoked"
Error: managed storage credential was rejected or revoked for
       s3://cells-a4652edd37574a00982ae6b6e02836ac
```

The process exited. The documented recovery does not apply —
`celld credentials refresh` answers *"No managed credential rotation is
pending."* Simply **restarting celld fixed it**, and the node then joined
and served normally.

So the condition is transient but fatal on first run, the message names
no action, and the one command that sounds like the remedy declines to
help. Any of three things would fix the experience: retry internally
before giving up, name the actual remedy in the error, or make
`credentials refresh` handle the revoked state rather than only a pending
rotation.

### `celld diagnose` was RIGHT — I was wrong about this one

**Corrected 2026-07-27, after reading the source.** I originally filed
this as diagnose contradicting reality, because it printed

```
ok bucket s3://cells-a4652edd37574a00982ae6b6e02836ac
```

on the node that had just exited with a rejected credential for that
exact bucket. That conclusion was wrong, and the correction matters more
than the original claim.

`validate_bucket` (`main.rs:1303`) performs a real authenticated
`HeadBucket` and specifically detects 401/403. It does not check
configuration or reachability — it checks the credential. So `ok bucket`
was truthful: **by the time diagnose ran, the credential had become valid
on its own**, with no action from me.

Which identifies the actual defect, and it is a better one: **a credential
the control plane has just issued is not usable immediately**, and celld
gave up on the first rejection. The provider needs a moment to propagate a
newly created token. That is why a plain restart "fixed" it — the restart
was just a second attempt after enough delay.

Fixed by retrying a rejection briefly (five attempts with increasing
backoff) before believing it, and by not reporting `credential_revoked`
to the control plane on the intermediate attempts.

Credit where due: the `advertise` line is honest about not inferring
reachability, which is exactly the caveat Blocker 2 is about.

**Lesson for this log:** two of my three "bugs" here were misdiagnosed
from the outside — this one, and the rustls panic, which was already
fixed in source and merely unreleased. An outside-in friction report is
excellent at finding *where users get stuck* and unreliable at saying
*why*. Both halves are needed.

### Messages that stop short of the next step

Concretely, from this run:

| message | what is missing |
| ------- | --------------- |
| `operator action required` | which action |
| `Waiting for the first Managed Control Plane deployment...` | how to deploy — no command, no URL |
| `Connected to the Managed Control Plane (prod)` | what now; nothing says the fleet is ready or where the console is |
| claim pending, then silence past `expires_in_seconds` | whether the link is still valid |

Each of these is one sentence away from being self-serving. For the
agent-driven flow it is the difference between continuing and stopping to
ask a human.

## Blocker 2 — `--advertise` demands a literal IP, so multi-node is impossible here

```
$ celld --advertise awl-queenside.exe.xyz:443
Error: --advertise must be an IP socket address such as 127.0.0.1:8080
```

That is fatal on exe.dev, because there is no usable IP to give it:

- **Both VMs report the same private address**, `10.42.0.42`. Advertising
  it would have each node advertise an address that resolves to itself.
- **Public DNS points at a shared edge** (`161.210.92.16`), not the VM.
  A listener on :9000 was reachable on loopback but returned **HTTP 400**
  through the public hostname — the edge intercepts rather than passing
  through.
- **The one proxied port (:8000) is authenticated.** From the second VM,
  `https://awl-queenside.exe.xyz/` returned **307** to
  `/__exe.dev/login`. Fine for humans, useless for peer traffic.
- **The VMs are NAT'd** — egress IP `69.67.149.179`, DNS answer
  `161.210.92.16` — so there is no inbound path for a hand-rolled
  WireGuard either.

So a two-node fleet on exe.dev requires an overlay that does NAT
traversal (Tailscale via DERP). That needs an auth key, which is *another*
human step, so it does not rescue the agent story.

This is not exe.dev being unusual. Containers, Kubernetes, Fly, and most
PaaS give you a stable **name** and an unstable or ambiguous IP.

**Fix:** accept a hostname in `--advertise` and resolve it. That one
change unblocks most environments. It also makes
[cmcp](cmcp.md):320-334's honest caveat — the bucket gives discovery and
authority, not reachability — something a user can actually act on.

## Blocker 3 — a hand-written manifest needs wrangler's undocumented shape

Deploying by hand means writing `manifest.json`. The obvious reading of
`cells/crates/protocol/src/lib.rs` is that `do_classes` and
`sqlite_classes` describe your Durable Objects. **They do not wire the
bindings.** `env.ROOM` comes from `raw_metadata.bindings[]` entries with
`type: "durable_object_namespace"` (`main.rs:596-606`), and the protocol
crate describes `raw_metadata` only as *"wrangler's raw metadata,
retained verbatim for anything we don't yet model"* — which badly
understates it. It is load-bearing.

An agent that fills in the documented fields and leaves `raw_metadata`
empty gets a worker whose `env.ROOM` is `undefined`, and it fails at
**request time**, not deploy time. I only avoided this by reading the
runtime source.

**Fix:** either document the required `raw_metadata` subset in the
protocol crate, or fall back to synthesising bindings from the top-level
`do_classes` when `raw_metadata` has none.

## What was actually deployed

A real chat app — Durable Object per room, messages in the cell's SQLite,
an HTML client that polls. Deployed with four writes:

```sh
V=$(sha256sum index.js | cut -c1-12)
mc cp index.js      local/cells/deploy/chat/$V/index.js
mc cp manifest.json local/cells/deploy/chat/$V/manifest.json
mc cp current.json  local/cells/deploy/chat/current.json   # the pointer
```

`current.json` is `{"version":…,"prefix":"deploy/chat/$V","rollout":{"percent":100}}`.
MinIO on the same VM stood in for the bucket. Verified: page loads,
messages post and persist across requests, and **survive a full celld
restart**.

## Second run: a fresh agent, no context, given only the launch-tweet prompt

A second agent was given *"Create me a Vite chat room app and deploy it
with celld.dev and exe.dev"*, no repo access and no prior findings, and
told not to read source. It got a working chat app running locally and
**could not deploy it at all**. It found things the first run missed.

### The deploy path has its own auth wall, and there is no way through it

This is the most important finding of either run. Node enrolment is not
the only human gate — **`wrangler deploy` against celld.dev needs a
`CLOUDFLARE_API_TOKEN`, and there is no documented or discoverable way to
mint one.** Three dead ends, all reached honestly:

| attempt | result |
| ------- | ------ |
| `CLOUDFLARE_API_BASE_URL=https://celld.dev/client/v4 wrangler deploy` | *"it's necessary to set a CLOUDFLARE_API_TOKEN"* — but not **whose** token, which is ambiguous once the API base is no longer Cloudflare |
| `wrangler deploy --temporary` | `Failed to request a proof-of-work challenge (401)` — a Cloudflare-only feature our shim does not implement, and nothing says so |
| `wrangler login` | opens a **hardcoded** `dash.cloudflare.com` OAuth URL, ignoring `CLOUDFLARE_API_BASE_URL` entirely |

So even after a human clicks the enrolment link, the agent still cannot
ship. **The launch-tweet flow has two independent auth walls, and the
second one has no exit at all.** Whatever the answer is — a token in the
console, a `celld token` subcommand — it does not exist or is not
discoverable, and no error message hints at it.

### The docs the pricing page promises are a 404

Verified 2026-07-27:

| URL | status |
| --- | ------ |
| `https://github.com/denoland/cells` | **404** (also via the API) |
| `https://celld.dev/docs` | **404** |
| `https://celld.dev/quickstart` | **404** |

The homepage pricing table promises *"Manual deploy & operate via
maintained docs"* for the self-hosted tier, and the only link offered is
"Download from GitHub" → `denoland/cells`, which does not resolve. That
repo is intentionally archived and private until a public release
([cells-monorepo-design](../raw/cells-monorepo-design.md)), so the site is
advertising a door that is not open yet. For a self-hoster this is the
whole story: the promised manual path is unreachable, and the agent
correctly **stopped rather than guess at the bundle format** — which is
exactly the gap [designs/deploy-without-cmcp](designs/deploy-without-cmcp.md)
describes.

### The one place the deploy mechanism is documented is marketing copy

The only public statement of how deployment works is a line of homepage
prose:

```
$ CLOUDFLARE_API_BASE_URL=https://celld.dev/client/v4 wrangler deploy
```

Nothing in `--help` mentions it. The agent found it by reading marketing
text word for word, which most users skim.

### Smaller things, all real

- **First `ssh` to a new exe.dev VM fails** with `Host key verification
  failed` and no remediation hint; you need
  `-o StrictHostKeyChecking=accept-new`. Worth one line in exe.dev's
  output.
- **`npm create cloudflare` cannot be driven non-interactively** without
  knowing that `--type` requires `--category` alongside it, plus
  `--no-agents`. Undocumented; took the agent several tries.
- **No template produces "a Vite chat room app."** `create-cloudflare`
  gives a static-`public/` + Worker skeleton with no Vite. The literal
  user request has zero tooling support from either Cloudflare or us.
- **No `celld deploy` subcommand**, confirmed from `--help` alone.

### What it praised, unprompted

The install script — *"the single best moment in the whole session"* —
because it prints both ways forward in plain English without being asked.
`--help` output was unambiguous throughout, and
`celld credentials refresh --help` produced a genuinely self-correcting
error. The Node-version error from `create-cloudflare` was called out as
a model of an actionable message. That is the bar the rest of the flow
should meet.

## The gap to the one-sentence flow

For *"set me up a vite project with real time chat rooms and deploy it to
celld.dev and exe.dev"* to work, in priority order:

0. **Promote a release.** The rustls panic and the unhelpful startup
   output were both fixed on 2026-07-25 by `9d7e6cf` ("install a TLS
   provider; make startup output humane"). `edge` has them and is clean;
   `stable` — what `install.sh` gives every new user — was 52 commits
   behind and still panicked. The top fix here was never code.
1. **A way to mint a deploy token.** The hardest blocker, found by the
   second run: `wrangler deploy` against celld.dev demands a
   `CLOUDFLARE_API_TOKEN` that nothing can produce. Enrolment being
   solved does not help — this is a second, independent wall on the
   actual shipping step, and it currently has no exit.
2. **Fix the 404s.** `github.com/denoland/cells` and `celld.dev/docs`
   both 404 while the pricing page promises maintained docs. Cheapest
   item on this list and the most visible.
3. **Enrolment token.** N nodes still need N browser clicks. Needs a
   product decision rather than a code change.
4. ~~**Hostname in `--advertise`.**~~ **Fixed 2026-07-27** (`756c872`).
5. **Bindings from a hand-written manifest**, or a `celld deploy` that
   writes it — see
   [designs/deploy-without-cmcp](designs/deploy-without-cmcp.md). The
   second run stopped exactly here, which is the evidence that doc asked
   for: with the docs 404ing, the manual path is undiscoverable.
4. **Nothing scaffolds a project.** No template, no `celld init`. Every
   agent will write its own worker and its own manifest, and get the
   metadata shape wrong in the way described above.
5. **Make the output self-serving.** Name the remedy in errors, print the
   deploy command when waiting for a deployment, and have `diagnose`
   perform a real authenticated round trip and say what to do next.

Items 2 and 3 are small. Item 1 is the one worth deciding on soon,
because it is the difference between "an agent can set this up" and "an
agent can set this up if a human is sitting next to it clicking links".

## Notes for whoever automates this next

- **Claim tokens contain `_`** (e.g. `KVzrFRLo4_eK8EMqL_APCcKr`), so the
  obvious `grep -o 'https://celld.dev/control/auth/[A-Za-z0-9]*'` silently
  truncates the URL and hands the user a dead link. Match `[A-Za-z0-9_-]`.
- `pkill -f "<pattern>"` over ssh will match and kill the shell running
  your own command if the pattern appears in it. Cost me one silent
  no-op round trip. Use `pkill -x` or a pidfile.
- `nc -z host 9000` reported the port **open** on exe.dev when nothing was
  listening — the edge accepts TCP regardless. Port probes there are
  meaningless; test with a real HTTP request.
- Background a long-lived process over ssh with
  `setsid nohup … > log 2>&1 < /dev/null &`, or it dies with the session.

## Third run: the token worked, and exposed the real deploy boundary

The handoff's first instruction was completed against production rather than
in a mock. A current locally built `celld token` on the already-enrolled
`awl-queenside` node successfully minted a fleet deploy token. Wrangler 4.114
used it against `https://celld.dev/client/v4`.

The first attempt found a compatibility-shim defect before upload: current
Wrangler queries both `/memberships` and `/accounts`, and the generic unknown
response returned an object where Wrangler spreads an array. An explicit
Cloudflare-shaped accounts response fixed the class and has a contract test.

The second attempt reached
`/workers/scripts/chat-app/assets-upload-session`. Static asset upload is not
implemented. The generic response again had the wrong shape and Wrangler
crashed with `Cannot read properties of undefined (reading 'flat')`. That path
now returns a named, actionable error:

> Static asset uploads are not supported by celld.dev yet. Remove the `assets`
> block from wrangler.jsonc and serve files from your Worker.

Removing only the assets block proved the rest of the real path:

- Wrangler uploaded the Worker and Durable Object binding to production CMCP.
- The enrolled edge node claimed the command and wrote the deployment into the
  fleet bucket.
- The node reported the command complete and exited 75 to reload.

That last step uncovered a more serious false-success bug. New managed fleets
start with `script_name: "hello"` in their installation record. Applying a
different script updated the bucket pointer but not that selector, so every
restart loaded `hello` again. The command was being acknowledged before the
next process could select the deployment it supposedly applied.

`poll_and_apply` now persists the deployment's script name before reporting
success. A second production deployment (`chat-app-v2`) proved the transaction:
the config changed from `hello` to `chat-app-v2`, the process exited 75, the
next process loaded `chat-app-v2@b5f0b72031e83d00`, and `/ws` returned a valid
HTTP 101 WebSocket upgrade.

Two public-friction fixes accompany the finding: `/docs` and `/quickstart` now
have an honest preview page instead of a 404, and the landing page no longer
links to the intentionally unavailable GitHub repository or claims that one
enrollment covers separate machines. The enrollment submit button also exposes
a disabled, busy spinner state.

## Fourth run: Wrangler said deployed before the bucket write

A third fresh agent with no source or wiki access repeated the launch sentence.
It provisioned `chat-coldstart-r3.exe.xyz`, enrolled the public stable binary,
built a Vite + Durable Object WebSocket chat, and verified both HTTP and
two-client broadcast locally. It independently hit the same Wrangler static
assets crash and worked around it by importing a single-file Vite build as a
Worker text module.

Wrangler then reported:

```text
Uploaded chat-coldstart-r3
Deployed chat-coldstart-r3 triggers
Current Version ID: 74d855ac-c5e9-4bbf-a5db-ffb2b97a8b4f
```

but starting that exact script returned `NoSuchKey`. Production D1 and the live
node log showed the actual cause. The command was claimed, but the generated
text module was named `./d013…-index.html`. celld used that name directly in
the bucket key; R2 rejected the signed request with
`SignatureDoesNotMatch`. The command became `failed`, after Wrangler had
already returned success.

The fix normalizes leading `./` and rejects dot/empty path segments before
module names enter the manifest. This also corrects the runtime's previous
`././name` text-module registration. More importantly, the upload response now
waits up to twenty seconds for the node's durable completion. Runtime failures
come back through Wrangler, and an offline fleet gets:

> Deployment is queued, but no celld node applied it within 20 seconds. Keep an
> enrolled `celld` process running, then rerun `wrangler deploy`.

Failed identical uploads are safely re-queued, so that remedy can actually
work. This fixes the class: an accepted control-plane command is no longer
presented as a completed deployment.

The agent's successful workaround was generalized into the first public
scaffold instead of being left in its temporary directory:

```sh
curl -fsSL https://celld.dev/starters/vite-chat/init.sh | sh -s -- team-chat
```

It generates a Vite client, a Durable Object WebSocket room with persisted
history, and a Wrangler text-module configuration that avoids the unsupported
assets protocol. The initializer and a clean `npm install && npm run build`
were tested from an empty directory.

The production retry used the fresh agent's exact previously failed project,
not a reduced fixture. Wrangler waited for the managed node and completed in
about three seconds. After restart, celld loaded
`chat-coldstart-r3@a3254d3c14cb5fc6` with one text module. The Vite document
returned HTTP 200 with 10,764 bytes, the room endpoint returned HTTP 101, and
two independent WebSocket clients completed a broadcast round trip.
