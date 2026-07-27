# Setting up celld as a coding agent: what broke

An agent (Claude, in Claude Code) was told: provision two VMs on exe.dev,
run celld on each, connect them to CMCP. This is the log, written for the
target UX ry stated:

> *"set me up a vite project with real time chat rooms and deploy it to
> celld.dev and exe.dev"* — agents should be able to do the rest, modulo
> an auth.

**Outcome: a single node works beautifully; two nodes are impossible on
exe.dev, and CMCP enrolment cannot be automated at all.** One real chat
app with Durable Objects and SQLite was deployed by hand and survived a
restart. Neither blocker is exotic — both would stop any agent, and one
would stop a human too.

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

## The gap to the one-sentence flow

For *"set me up a vite project with real time chat rooms and deploy it to
celld.dev and exe.dev"* to work, in priority order:

1. **Enrolment token.** Hard blocker, and the only one that needs a
   product decision rather than a small code change.
2. **Hostname in `--advertise`.** Hard blocker for any multi-node fleet
   not on a flat network with stable IPs.
3. **Bindings from a hand-written manifest**, or a `celld deploy` that
   writes it — see
   [designs/deploy-without-cmcp](designs/deploy-without-cmcp.md).
4. **Nothing scaffolds a project.** No template, no `celld init`. Every
   agent will write its own worker and its own manifest, and get the
   metadata shape wrong in the way described above.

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
