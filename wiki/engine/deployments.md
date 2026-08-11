# Deployments: wrangler as the client, and why red/green doesn't apply

**Summary.** Two answers. (1) **wrangler can be pointed at our control plane** —
`CLOUDFLARE_API_BASE_URL` / `CF_API_BASE_URL` is a supported system environment
variable, so `wrangler deploy` against a compatible API subset is real, not
aspirational. Combined with [[do-migration]] it means a DO user changes an env
var and a binding, not their toolchain. (2) **Red/green does not apply to
stateful singletons and we should stop reaching for it.** You cannot run v1 and
v2 of the same cell simultaneously — single-writer forbids it. What you get
instead is _canary by cell population_, and the mechanism is already built:
release + reacquire, the same path as failover and shedding. Deployment becomes
a third trigger on machinery that must exist anyway.

## wrangler as the deploy client

`CF_API_BASE_URL=https://{proxy}/client/v4/` redirects wrangler's API calls. [1]
So the path is: implement the subset of Cloudflare's v4 API that wrangler's
deploy flow uses (script upload multipart, bindings metadata, DO class
migrations), and the customer keeps `wrangler.jsonc`, `wrangler deploy`,
`wrangler tail`, and the mental model they already have.

**The deploy path works end to end — measured 2026-07-23**
(`../history/p0/P0H-DEPLOY.md`). A ~230-line Rust receiver implementing the
9-endpoint
wrangler surface parsed a real `wrangler deploy` (multipart: a `metadata`
JSON part with DO classes + migrations, plus one module part per file) and
landed a versioned bundle + manifest + CAS'd `current.json` pointer in the
bucket. The stored module was the real DO class, byte-identical across
redeploys of unchanged code. **One fix found: version must hash module
_contents_, not the raw upload** — wrangler's multipart framing is
non-deterministic, so hashing the upload churns a new version on every
identical redeploy. Not yet tested: multi-module bundles, running the
stored module, the localhost-shim variant. A historical wrangler-legacy bug
class — _"CF_API_BASE_URL not implemented in file upload"_ [2], i.e. code
paths silently hitting real Cloudflare — remains the reason to verify the
untested paths before this appears in any README.

## One fleet, one application

Decision, 2026-07-28: a fleet is an application's operational and billing
boundary, not a container for unrelated Wrangler script names. Each
environment has exactly one current, successfully applied deployment.
`wrangler deploy` replaces that current application even when its configured
`name` changed. Script names remain immutable deployment metadata and Durable
Object namespace identity; they are never a node startup selector.

The bucket's only application commit point is `deploy/current.json`. Nodes
always load it at startup. Immutable artifacts remain under
`deploy/<script>/<version>/` so manifests remain self-describing and service
bindings can resolve named components. Pre-decision buckets may also contain
named current pointers; a new node migrates them by selecting the most recently
modified successful pointer until the next deployment writes the fleet-wide
pointer.

CMCP records `environments.current_deployment_id` separately from deployment
history. It advances only when an enrolled node reports a successful apply, so
the newest failed or merely queued upload can never become “latest.” A
different independent application belongs in a different fleet.

### `CF_API_BASE_URL` silently chooses the custody model

ry, 2026-07-22: `CF_API_BASE_URL=https://celld.dev/ wrangler deploy`. Note what
that decides: **wrangler uploads the script body to whatever endpoint it is
pointed at.** Pointing it at celld.dev means the control plane receives customer
code by definition — which contradicts the no-custody property that makes
[[product-shape]] fraud-safe and trust-simple. The fork is not "should we hold
code"; it is "what does the env var point at":

| target                                       | custody                                                        | works offline / CP down | CI-friendly                  |
| -------------------------------------------- | -------------------------------------------------------------- | ----------------------- | ---------------------------- |
| `http://localhost:8787` (local `cells` shim) | **none** — shim has the bucket creds, writes the bundle itself | yes                     | needs the shim in the runner |
| `https://celld.dev/`                        | code transits the control plane                                | no                      | yes                          |

**Recommend the local shim as the default and document celld.dev as the
convenience path** with an explicit "we stream to your bucket, we retain
nothing." Both keep `wrangler deploy` working unmodified; only the trust story
differs, and only one of them survives the question "what happens to my source
if you get breached."

### Deployment should travel as a nudge, not as a payload

ry's sketch: deployments travel celld.dev → connected VMs → bucket. **Invert
it.** The artifact goes to the bucket first; the control plane sends connected
nodes a _pointer-changed_ notification over the connection they already hold,
and nodes pull.

Reasons, in order of weight:

1. **You need the bucket path anyway.** A VM that joins an hour after a deploy
   was never connected to receive the push, so it must read current state from
   the bucket regardless. Push-through-VMs therefore adds a _second_ path
   carrying the same data, which must agree with the first. Two sources of truth
   for the running version is a bug farm.
2. **N nodes writing the same artifact race.** Push-then-write means every
   connected node tries to persist the bundle; bucket-first makes it one write.
3. **Deploys keep working when celld.dev is down**, which keeps the control
   plane a soft dependency ([[product-shape]]) instead of a hard one.
4. The persistent connection is then used for what it is actually good at:
   **low-latency cache invalidation**, not bulk transfer.

Nodes must still poll the pointer at a slow interval as a backstop, so a missed
nudge degrades to "deploy lands a bit later" rather than "that node never
updates."

### Where the artifact should land

The control plane must not become custodian of customer code. Cleanest shape,
consistent with [[design-principles]] #1:

**Deployment is a write to the bucket.** wrangler (or `cells deploy`) uploads a
versioned bundle to `deploy/<version>/bundle.js` + metadata, then CASes a
pointer object. Nodes read the pointer on activation. The control plane
_orchestrates and records_ — history, rollback button, canary gating, audit —
but the artifact and the pointer live in the customer's bucket, so **deploys
work with the control plane down**, and code is just another object in the
bucket alongside LTX. That keeps [[product-shape]]'s no-custody promise intact.

## Why red/green doesn't apply

Red/green means two full environments serving simultaneously while traffic
shifts. For a cell that is **structurally impossible**: the cell is a
single-writer singleton, so there is exactly one of it, and running a v2 copy
alongside v1 would be two writers over one state. The stateless tier can do
red/green; the state tier never can.

This is not our limitation — it is why Cloudflare's answer to "we shipped new
code" is **to evict every object** ("code updates / runtime restarts —
non-deterministic, 1-2× per day", [[durable-execution-fibers]]). Their deploy
strategy is a fleet-wide restart, and fibers exist to survive it.

What replaces it: **canary by cell population.** Each cell independently
resolves which version it should run, so you roll out to 1% of cells, watch, and
expand. Traffic-splitting is replaced by population-splitting.

## The mechanism already exists

A cell adopts a new version by being released and reacquired. That is the same
release path as `linger` (time trigger) and LRU shedding (pressure trigger) from
[[cost]] and [[adding-nodes]]:

> **One mechanism — release + reacquire. Three triggers: time, pressure,
> version.**

Rollout is therefore a data change, not a new subsystem:

- `deploy/current.json` (CAS'd): `{version, rollout: {percent | cellList}}`.
- On activation a node resolves the cell's target version — percent rollouts
  keyed on a stable hash of the cell ID, so a given cell's assignment does not
  flap between activations.
- A resident cell running the wrong version is released at its next safe point;
  demand reacquires it on the new version.
- Rollback = CAS the pointer back and force-release affected cells.

Three rollout speeds fall out, and they should be explicit options:

| mode          | behaviour                                   | disruption                                |
| ------------- | ------------------------------------------- | ----------------------------------------- |
| `--now`       | force-release every cell immediately        | DO's model: fleet restart, fibers recover |
| `--drain`     | release at next natural hibernation/handoff | none, but unbounded version skew          |
| `--canary N%` | population subset first, then expand        | proportional                              |

`--drain` needs a max-age forcing function, otherwise a cell resident for weeks
runs stale code indefinitely.

## Two version axes: app code and the runtime itself

[[zero-downtime-upgrades]] separates their forward transition protocols. In
particular, application deployment must become an in-process runtime-generation
change rather than reusing the complete celld process restart described below.

ry, 2026-07-22: fail-safe defaults, an installer that refuses dangerous
configurations, **and auto-updates**.

Auto-update is right, and the forcing reason is already in the risk register:
**rusty_v8/deno_core ride a ~4-week Chrome cadence** ([[design-a-runtime]]), so
a self-hosted fleet that does not update is an accumulating pile of V8 CVEs. The
90% who would never patch manually are exactly the ones running agents with
network access.

### The trap

**Updating celld means restarting it, and restarting evicts cells — which is
precisely what we criticise Cloudflare for doing 1-2× per day**
([[reliability-vs-cf]]). An aggressive auto-updater would surrender the single
strongest reliability claim we have.

The resolution is the distinction that made the criticism valid in the first
place: **their problem is not that they update, it is that the customer cannot
choose when.** So:

> **Update automatically; restart on the operator's terms.**

Download, verify and stage the new binary immediately; apply it at a configured
window (default: weekly, low-traffic hour) or at the next natural drain. A
security-critical release can request an immediate restart, and that tier should
be rare and loudly labelled.

### It reuses the same mechanism, again

A node adopting a new _runtime_ drains its cells the same way it does for a new
_app version_ — release + reacquire:

> **One mechanism — release + reacquire. Four triggers: time (`linger`),
> pressure (shedding), app version (deploy), runtime version (update).**

And with two or more nodes this yields something Cloudflare structurally cannot
offer: **rolling runtime updates with no fleet-wide downtime.** Drain A to B,
update A, drain B to A, update B. Cells move; the fleet never stops. Cloudflare
cannot do this for you because they do not know your fleet — they must evict
globally.

### What makes runtime auto-update safe

- **The frozen tiny in-cell API surface** ([[design-principles]] #5) is not just
  scope discipline — it is what bounds the blast radius of a runtime upgrade. A
  small, stable surface is a small chance of breaking customer code.
- **Signature verification is non-negotiable.** An auto-updater is a
  supply-chain weapon: whoever controls the update channel controls every celld
  in the world. Releases must be signed and verified against a **pinned public
  key in the binary**, not merely fetched over TLS, with a transparency log and
  mirrorable artifacts.
- **Staged rollout across the fleet**, reusing the canary machinery above —
  never update all nodes at once.
- **Health check after restart with automatic rollback** to the previous binary
  if the node fails to come up. Auto-update that bricks a fleet is far worse
  than no auto-update.
- **Pinning must be supported** for operators who want it, and the update
  channel must be disableable — otherwise "no hard dependency on us"
  ([[product-shape]]) is untrue.

### The number this produces

Unplanned restarts per node per month: **typ 1** (monthly window), max ~4.
Against Cloudflare's documented 30-60 evictions per object per month, that is
the 10-60× disruption claim in [[reliability-vs-cf]] made concrete — and it is a
number the operator sets, not us.

## The actual hard part is schema, not code

Code rollback is a pointer flip. **State migration is not.** If v2 migrates a
cell's SQLite schema and you roll back to v1, v1 meets a schema it does not
understand — and unlike a shared database, you have this problem N times across
a fleet at different versions.

Nothing about our architecture makes that easy, and it should be said plainly.
What we _do_ have that DO does not:

- **Expand/contract discipline** is the standard answer and should be documented
  as the supported path (add columns, dual-write, backfill, only then remove).
- **`cells fork` + PITR** ([[design-a-runtime]]) is a genuine advantage: fork a
  cell, run v2 against the fork, diff the result, then promote. Rolling forward
  a bad migration on DO means restoring from PITR and hoping; here the rehearsal
  is a first-class operation. **This is the strongest argument that stateful
  deploys are _safer_ here than on DO**, and it is worth building the ergonomics
  for (`cells fork --from <cell> --run <version>`).

## The deploy URL wrangler prints is not ours to fix

**Explored and closed 2026-07-28.** `wrangler deploy` against CMCP ends with

```text
Deployed counter triggers (0.21 sec)
  https://counter.celld.workers.dev
```

That hostname does not exist and is not ours. It is worth knowing exactly how
little control we have over it, because the obvious fixes are all worse.

Wrangler builds the line itself, from one field we supply:

```js
// getWorkersDevSubdomain — wrangler 4.113.0
return `${subdomain}${complianceRegionSubdomain}.workers.dev`;
const workersDevURL = `${scriptName}.${userSubdomain}`;
```

Only `subdomain` comes from us, via `GET /accounts/:id/workers/subdomain`, which
returns a hardcoded `"celld"`. The `.workers.dev` suffix is a string literal in
the binary; the sole variation is `.fed` under the `fedramp_high` compliance
region. **No value we can return produces anything but a `*.workers.dev` URL.**

Whether the line is printed at all is decided entirely client-side:

```js
wantWorkersDev = config.workers_dev ?? (routes.length === 0)
```

Both inputs come from the user's `wrangler.jsonc`. With `workers_dev: false`
(or any `routes` entry) wrangler never calls our endpoint and prints
`No targets deployed for counter` instead — verified against real wrangler.

### Why we do not return an error

The truthful response is Cloudflare's "no workers.dev subdomain registered"
(code 10007). It was implemented and tested end to end against real wrangler
driving the real `handleWranglerRequest`, and then reverted, because wrangler
asks for the subdomain **after** the upload:

```text
Uploaded counter (0.28 sec)
? Would you like to register a workers.dev subdomain now?
🤖 Using fallback value in non-interactive context: no
✘ [ERROR] You can either deploy your worker to one or more routes ...
  https://dash.cloudflare.com/environment-wrangler/workers/onboarding
```

Exit 1 — with the deployment live and current in D1. A red CI run on a green
deploy, plus a dash.cloudflare.com link containing our environment UUID as an
account ID. Wrangler discards our error message and prints its own, so we
cannot even explain ourselves. This hits every hand-written config, which is
the migration funnel: an existing Worker or anything from
`npm create cloudflare` sets no `workers_dev`, because on real Cloudflare the
default is what you want. **Supporting those configs is the constraint that
decides this** — they must deploy green, so we keep returning a subdomain.

### Everything else that was checked and does not work

- **No env override.** All 60 `WRANGLER_*` variables; none touches
  `workers_dev` or `preview_urls`. Wrangler does ship overrides of this exact
  shape (`WRANGLER_CI_OVERRIDE_NAME` overrides the worker name), so the absence
  is a decision, not a gap.
- **No config layering.** No `extends` in the schema. `wrangler.config.ts`
  exists only behind `--experimental-new-config` and is a different format.
- **No message channel.** Wrangler surfaces API `messages` on success in two
  D1 polling helpers and nowhere else, so we cannot annotate a green deploy.
- **No earlier hook.** Nothing we serve runs before the upload, so the failure
  cannot be moved in front of it.
- **Returning routes is not an option.** We do not route; ingress is the
  user's. Fabricating route records to decorate wrangler's output would claim
  DNS and TLS we never set up. Note that [[github-pr-previews]] does
  route, but in our own zone, for hostnames CMCP mints per generation and
  delivers through a GitHub check — never through a `routes` entry in a user's
  config.

### What is actually available

Only the config, which means only the configs we ship or document:

- Starters (`landing/public/starters/*/wrangler.jsonc`) can set
  `workers_dev: false` and `preview_urls: false` and get the clean output.
- Migration docs and `celld token` output can tell everyone else to do the
  same. Auto-injection would require a `celld deploy` wrapper that merges a
  config beside the user's and shells out to `wrangler deploy --config`;
  possible, but a new CLI surface for one printed line.

Residual risk worth one cheap action: `celld.workers.dev` does not resolve
today (NXDOMAIN, checked), but the label is unclaimed in Cloudflare's
namespace. If anyone registers it, every URL we have ever printed starts
pointing at a stranger's live Worker. Registering `celld` on our own account
costs nothing and permanently forecloses that.

## Control-plane implications

This materially strengthens the [[product-shape]] case, because deployment gives
the control plane something to _do_ rather than merely display:

- Deploy history, diffs, and one-click rollback across a fleet.
- Canary gating with automatic rollback on error-rate/fiber-interruption signals
  — the console reads those from the bucket already.
- Version-skew visibility: which cells are on which version, and which have been
  resident so long they are stale.
- Deployment machinery makes the control plane an actual operations product
  rather than a dashboard.

**Metering note.** A console alone has no meter — part of why
"control-plane only" felt thin. ry's "as long as the pricing scales at
load" points at cells under management, not seats. History: an earlier
draft made a hosted waker the natural meter (wake events flowing through
us by construction); dead — the waker ships in the Apache-2.0 engine, per-fleet
and advisory ([[alarms]]), so no wake flows through the control plane.

## Consequences for v2 (inference)

- Verify `CF_API_BASE_URL` coverage across current wrangler's full deploy path
  before promising wrangler compatibility.
- Implement deploy as bucket write + CAS pointer; control plane never holds the
  artifact, and `cells deploy` works without it.
- Do not use the words "red/green" in docs. Say **canary by cell population**,
  and explain why singletons cannot do otherwise — it is a credibility moment,
  not an apology.
- Build `--now` / `--drain` / `--canary` on the existing release path; add a
  max-age forcing function for `--drain`.
- Document expand/contract as the supported migration discipline, and invest in
  fork-based rehearsal as the differentiator.

## Sources

- [1]
  https://developers.cloudflare.com/workers/wrangler/system-environment-variables/
  (via search, 2026-07-22; `CF_API_BASE_URL` / `CLOUDFLARE_API_BASE_URL`)
- [2] https://github.com/cloudflare/wrangler-legacy/issues/2090 —
  "CF_API_BASE_URL not implemented in file upload" (wrangler-legacy; modern
  wrangler unverified)
- Rollout model, bucket-artifact design and schema discussion are inference over
  [[design-a-runtime]], [[cost]], [[durable-execution-fibers]].
