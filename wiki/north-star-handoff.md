# Hill-climbing the north star: handoff

For the agent picking this up. ry, 2026-07-27: *"this is essentially
something we can hill climb on. I want to do that hill climb, but I want
to start with a new agent."*

Read [north-star](north-star.md) first — it is the objective function.
Then [agent-setup-friction-2026-07-27](agent-setup-friction-2026-07-27.md)
for what two real runs found. This page is the state of the ground and
the method.

## The loop you are running

1. Give a **fresh agent with no repo access** the sentence: *"create me a
   vite chat room app, deploy with celld.dev and exe.dev"*. Forbid it
   from reading source or the wiki — that is what makes the result mean
   something.
2. Watch where it stops.
3. Fix that, preferring the **class** of defect over the instance.
4. Repeat.

Update the scorecard in [north-star](north-star.md) each round. That table
is the hill; everything else is commentary.

**Do not skip step 1 and fix what you think is broken.** Both runs so far
found things nobody predicted, and the second — with no context at all —
found the blocker that mattered most. Your intuitions about what is rough
are worse than one honest run.

## State of the ground

Ten commits on `worktree-alarms-redesign`, **not pushed**. Engine builds
clean, 57 tests pass, clippy clean at the repo's strict settings. Check
with ry before pushing; `main` requires linear history, so rebase.

Shipped this session, all in service of the north star:

- `celld token` (`8397d60`) — the big one. Vends a deploy token to an
  already-enrolled node via `POST /api/agent/deploy-token`, and prints
  the two exports plus the `wrangler deploy` line. Before this the token
  existed **only** on the `/control` page behind a Google sign-in, so an
  agent could bring up a whole fleet and still not ship to it.
- `--advertise` accepts `HOST:PORT` (`756c872`) — required IPs before,
  which made multi-node impossible on any host with a stable name and no
  stable IP. That is most container and PaaS environments.
- Managed-path errors name their remedy (`731a2cd`), and a freshly issued
  storage credential is retried before being believed (`48df212`).

## Do this first

**Prove `wrangler deploy` actually works against celld.dev with a token
from `celld token`.** It is unblocked but unverified — the one row of the
scorecard I moved without proving. Everything downstream of it is guesswork
until someone runs it.

Two nodes are already enrolled in fleet `a4652edd-3757-4a00-982a-e6b6e02836ac`
and serving, so this needs no new setup:

- `awl-queenside.exe.xyz` — enrolled, stable channel
- `quokka-purple.exe.xyz` — enrolled, **edge** channel (clean, no panic)
- `manatee-slalom.exe.xyz` — has a working Vite + Durable Object chat app
  at `/home/exedev/chat-app` from the second run, never deployed

Note `celld token` is **not in either released binary** — it is in this
branch only. To test it you must build and copy a binary up, or get a
release cut.

## Then, in order

1. **Headless enrolment.** The last human click. There is no `--token` on
   `celld connect`, so N nodes still need N browser approvals. This is
   the one item needing a **product decision** from ry rather than code:
   an enrolment token minted once and reusable, the Tailscale auth-key
   shape.
2. **The 404s.** `celld.dev/docs`, `celld.dev/quickstart` and
   `github.com/denoland/cells` all 404 while the pricing page promises
   "manual deploy & operate via maintained docs". Cheapest item here and
   the most publicly visible. The repo is archived-until-public by
   design, so this is a decision about what to link, not a bug.
3. **Scaffolding.** Nothing produces "a Vite chat room app" —
   `create-cloudflare` gives a static-`public/` + Worker skeleton with no
   Vite. The literal user request has zero tooling support from anyone.
4. **The console enrol button has no spinner**, so under a ten-minute
   deadline a user cannot tell a registered click from a dead one.

## Traps, paid for already

- **Promote a release before writing code.** The rustls startup panic and
  the poor startup output were *already fixed* on 2026-07-25 by `9d7e6cf`
  and merely unreleased: `edge` was clean while `stable` — what
  `install.sh` gives every new user — was 52 commits behind and still
  panicked. The top item on my priority list turned out not to be code at
  all. **Check `stable` against `main` before believing a bug.**
- **Read the source before filing.** I reported "`celld diagnose` says ok
  on a broken credential" as a bug. It is not — `validate_bucket` does a
  real authenticated `HeadBucket`. Two of my three headline bugs were
  misdiagnosed from the outside. An outside-in run is excellent at
  finding *where* users stop and unreliable at saying *why*; you need
  both halves, and only the first can come from the fresh agent.
- **Hunt "built, but only for humans."** The deploy token existed and
  worked — it was reachable only through a browser. That shape is the
  most likely place the next blocker hides, and it will not look like a
  bug in any log.
- **exe.dev VM budget.** Three exist already; reuse them. `nc -z` reports
  ports open there when nothing is listening (the edge accepts TCP
  regardless), so probe with a real HTTP request. First `ssh` to a new VM
  needs `-o StrictHostKeyChecking=accept-new`. Background remote
  processes with `setsid nohup … > log 2>&1 < /dev/null &`, and never
  `pkill -f` a pattern that appears in your own command line.

## What not to do

Do not reopen alarms. ry, this session: *"no i dont want to work on
alarms again."* The discovery subsystem is settled and parked —
[alarm-index-convergence](alarm-index-convergence.md) explains why, and
the rival design was built and measured before it was declined.

Do not build `celld deploy` yet. It is researched and deliberately punted
in [designs/deploy-without-cmcp](designs/deploy-without-cmcp.md); the
constraints are recorded there if it is ever picked up.
