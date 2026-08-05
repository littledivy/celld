*Historical, 2026-07-27. Superseded by
[north-star](../launch/north-star.md).*

# Setting up celld as a coding agent: what broke (rounds 1-5)

Fresh coding agents were repeatedly given the north-star sentence — *"set me
up a vite project with real time chat rooms and deploy it to celld.dev and
exe.dev"* — with no repo, wiki, or source access, and their first point of
friction was fixed as a class. Every blocker below has since been fixed; the
full 559-line run log was compacted 2026-08-04 to the lessons and the
scorecard. Current objective and step-state scorecard:
[north-star](../launch/north-star.md).

## The three lessons

1. **Output must name the next step in English.** The single most actionable
   feedback of the whole exercise (ry, watching round 1). "Operator action
   required" without the action, "waiting for the first deployment" without
   the command that makes one, a claim URL printed past its own
   `expires_in_seconds` with nothing distinguishing "waiting for you" from
   "this URL is now useless" — each is one sentence away from self-serving.
   An agent reads the last line of output and acts; if that line only states
   a condition, the run ends there. The counter-example the agents praised
   unprompted: the install script, which prints both ways forward in plain
   English without being asked.

2. **"Built, but only for humans" is a defect class, not a missing feature.**
   The capability exists; every path to it assumes a person. Instances:
   enrolment only via a browser approval URL (N nodes = N human clicks, no
   `--token`); the deploy step demanding a `CLOUDFLARE_API_TOKEN` that no
   command, error message, or doc could mint (`wrangler login` opens a
   hardcoded `dash.cloudflare.com` OAuth URL); the deploy mechanism
   documented only in homepage marketing prose; docs links that 404'd
   (`github.com/denoland/cells`, `/docs`, `/quickstart`) while the pricing
   page promised maintained docs. Each was "done" from the inside and
   unreachable from the outside.

3. **Outside-in reports find WHERE, not WHY.** Two of round 1's three "bugs"
   were misdiagnosed from outside: the rustls panic was already fixed in
   source and merely unreleased (stable was 52 commits behind — the top fix
   was never code, it was promoting a release), and `celld diagnose` was
   RIGHT — its `ok bucket` was a truthful authenticated HeadBucket; the real
   defect was that a freshly issued credential is not usable immediately and
   celld gave up on the first rejection instead of retrying briefly. Friction
   logs locate the stuck step precisely and explain it unreliably; both
   halves are needed.

## Scorecard of the rounds

| round | setup | outcome | class-level fix it forced |
| --- | --- | --- | --- |
| 1 | agent with repo access, two exe.dev VMs, CMCP | both nodes enrolled and served after two human clicks; every start panicked (stale stable); standalone DO chat app deployed by hand survived restart | release promotion as the first fix; retry fresh credentials; messages that name the next action; hostname support in `--advertise` (fixed 2026-07-27, `756c872`) |
| 2 | fresh agent, no context, public surfaces only | working local chat app, **could not deploy at all** — the deploy-token wall had no exit | a mintable deploy token (`celld token`); fix the 404'd docs; document the deploy path outside marketing copy |
| 3 | handoff instruction against production | `celld token` worked end to end; found the accounts-shape shim bug, the unimplemented static-assets upload, and a false-success bug where restarts reloaded `hello` instead of the applied script | Cloudflare-shaped API responses with contract tests; named error for unsupported asset uploads; persist the script selector before acknowledging a deployment |
| 4 | fresh agent, no context | independently hit the assets crash, worked around via a Vite text module; Wrangler said "Deployed" before the bucket write failed (`SignatureDoesNotMatch` on a `./`-prefixed module name) | normalize module names; upload response waits up to 20 s for durable node completion so runtime failures surface through Wrangler; the agent's workaround became the public `vite-chat` starter |
| 5 | fresh agent, no context | **first context-free completion of the literal sentence**: public HTTP 200, two independent WebSocket clients, same persisted message ID, survived service restart | credential rotation (not replay) for stranded enrolments; complete errors naming the enrolled environment and retry command |

## What worked unaided, from round 1 on

`ssh exe.dev new` (~30 s per VM); the installer; standalone startup (~1 s,
structured output); the four-object-write bucket deploy contract; and
durability itself — chat history intact across a full celld kill and restart,
on a real VM.

## Residue worth keeping for whoever automates this next

- Claim tokens contain `_`: `grep -o '...[A-Za-z0-9]*'` silently truncates
  the approval URL. Match `[A-Za-z0-9_-]`.
- `pkill -f` over ssh can kill the shell running your own command; use
  `pkill -x` or a pidfile.
- `nc -z` is meaningless behind exe.dev's edge (TCP accepted regardless);
  test with a real HTTP request.
- Background remote processes with
  `setsid nohup … > log 2>&1 < /dev/null &` or they die with the session.
