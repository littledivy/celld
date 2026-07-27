# Hill-climbing the north star: handoff

For the agent picking this up. ry, 2026-07-27: *"this is essentially
something we can hill climb on. I want to do that hill climb, but I want
to start with a new agent."*

Read [north-star](north-star.md) first — it is the objective function.
Then [agent-setup-friction-2026-07-27](agent-setup-friction-2026-07-27.md)
for the first five runs and
[north-star-round-6-friction-log](north-star-round-6-friction-log.md) for
the default-stable proof. This page is the state of the ground and the method.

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

**Do not skip step 1 and fix what you think is broken.** Every fresh run
so far found something the inside view missed. Your intuitions about what
is rough are worse than one honest run.

## State of the ground

The hill-climb runtime
`106c590c297ebc23e2cb58e38f836734f78c88f7` is now both edge and stable.
Its private release gate and public CI are green. The production control plane
is Worker version `607d309e-9186-421f-a172-c5841218e484`; `/docs` and
`/quickstart` return 200 to GET and HEAD, and the public starter is live.

Round 6 proved the literal default path after promotion:
<https://northstar-r6-chat.exe.xyz/> returns HTTP 200, and two independent
public WSS clients received the same message ID. The fresh agent used the
default installer with no source or wiki context and needed only the expected
browser enrollment approval. The exact evidence and remaining friction are in
the [round-6 log](north-star-round-6-friction-log.md).

Implemented and pushed, all in service of the north star:

- `celld token` vends a deploy token to an enrolled node and prints all
  Wrangler exports plus `npx wrangler@4 deploy`. The control panel
  prints the same complete command for older binaries, including the
  environment's `CLOUDFLARE_ACCOUNT_ID`.
- `/starters/vite-chat/init.sh` creates the literal Vite + Durable Object
  chat path: single-file Vite build imported as a text module, SQLite
  history, WebSocket broadcast, and local/deploy scripts.
- Wrangler uploads wait for a real node acknowledgement. Module names are
  canonicalized before R2 writes, and the selected deployment persists
  before restart.
- Existing-installation reconnect uses two-phase credential rotation
  instead of replaying a disclose-once provisioner operation
  (`227690c`). A wrong-environment retry names the environment and exact
  reconnect command (`3d237a6`).
- Managed deploys re-exec celld with the same arguments on Unix rather
  than exiting 75 and relying on an unstated supervisor (`d5df87c`).
- The docs include the old-binary token fallback and exact exe.dev
  `share port` / `share set-public` steps. Multi-deployment startup lists
  valid script names and a complete `--script` example (`43c47d6`).
- The first exact-main private gate correctly blocked release on a
  rapid-request race: the next top-level request could select a resident
  cell while its prior Worker event was still draining and hit
  `reentrant worker-fetch unsupported`. Inline Worker requests now
  reserve only idle cells and carry that reservation through the queued
  event; busy cells use the stateless pool. The exact Workerd process
  matrix passed three consecutive times after the fix.
- The repaired `1e3f021` passed the entire private gate and became edge.
  Installing those exact bytes found one more agent-only gap:
  `celld token` omitted `CLOUDFLARE_ACCOUNT_ID`.
- `106c590` carries the authenticated environment ID through the agent
  token API and prints all three Wrangler exports. Its exact private
  [release gate](https://github.com/denoland/celld.dev/actions/runs/30250538227)
  passed the corpus, real Litestream, 40k-seed simulation, real MinIO
  alarm wake, and all four signed platforms, then advanced edge.
- The public edge installer selected those exact bytes on
  `chat-coldstart-r3.exe.xyz`. The signed binary minted all three
  exports, served the existing managed app, claimed deployment
  `4b606d99-2810-47bd-86a2-2639ba79d794`, and re-execed in place (PID
  776 before and after). It loaded `cc51d89c414c45bf` and returned
  `x-celld-edge-proof: 106c590` with HTTP 200.
- The public Round-5 URL remained healthy, and two new WSS clients
  received `signed-edge-1785144042887` with the same message ID
  `04ce65d9-4b49-4179-8740-dac2e9d30523`.

## Do this first

**Treat the default path as proven; work the remaining friction in product
order.**

Stable and edge are both
`106c590c297ebc23e2cb58e38f836734f78c88f7`. Promotion workflow
[30272470670](https://github.com/denoland/celld.dev/actions/runs/30272470670)
moved the already signed bytes without rebuilding them. Round 6 then installed
those default bytes on a new VM and completed public HTTP and two-client WSS.

The first `106c590` gate
[run 30249474362](https://github.com/denoland/celld.dev/actions/runs/30249474362)
had one process die before a managed-online counter read. The exact
process matrix passed three consecutive local runs, the complete
pinned-real-Litestream private suite passed locally, and the unchanged
SHA then passed the full gate. Treat that as recorded runner/process
noise unless it recurs; do not invent a token-path code change for it.

Next:

1. Decide whether celld.dev should own the opinionated Vite chat scaffold or
   instead document the compatibility boundary and host examples elsewhere.
2. Remove the Node/npm surprise from the fresh exe.dev instructions.
3. Make dashboard installation names identify their VM or expose an explicit
   naming flow.
4. Keep the one-browser-approval enrollment boundary explicit until its
   product shape is decided.

## Then, in order

1. **Headless enrolment.** The remaining human click. There is no `--token` on
   `celld connect`, so N nodes still need N browser approvals. This is
   the one item needing a **product decision** from ry rather than code:
   an enrolment token minted once and reusable, the Tailscale auth-key
   shape.
2. **Native Wrangler assets.** The public starter's text-module path is
   proven, but an arbitrary Vite project's normal `assets.directory`
   upload remains unsupported. Keep the direct error honest until the
   protocol is deliberately implemented.
3. **Process durability.** The exe.dev docs correctly say to keep celld
   running, and round 5 installed systemd itself. Decide whether the
   product should generate/install a service or keep that host-specific.

The old 404, missing scaffold, enrollment-spinner, opaque upload
acknowledgement, missing token, and exe.dev-publication gaps are fixed.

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
