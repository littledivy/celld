# Environments: staging, production, previews — and how to use them

**Summary.** ry, 2026-07-23: update the wiki on environments. Wrangler's
environment model (`[env.staging]`, `[env.production]` blocks in one config) is
the standard way teams run staging vs production of the same Worker, and cells
should support it — but for a _stateful_ runtime it means one thing above all:
**each environment is a separate state universe.** Staging's `Counter:room-42`
must be a different cell, with different ownership, storage, and LTX prefix,
from production's. Get that isolation right and environments give cells three
capabilities almost for free — safe staging, ephemeral preview deployments, and
**promotion as a pointer flip** (test the exact bytes you ship).

## The wrangler model (what we must accept)

One `wrangler.jsonc`/`wrangler.toml` describes **one Worker**, with optional
named environment blocks:

```jsonc
{
  "name": "agent",
  "main": "index.js",
  "durable_objects": {
    "bindings": [{ "name": "AGENT", "class_name": "Agent" }]
  },
  "env": {
    "staging": { "vars": { "TIER": "staging" } },
    "production": {
      "vars": { "TIER": "prod" },
      "routes": ["agent.example.com/*"]
    }
  }
}
```

- `wrangler deploy` → the top-level (default) environment.
- `wrangler deploy -e staging` → deploys as a **separately-named script**
  (`agent-staging` by default, or the env's own `name`), with the env's merged
  bindings/vars/routes.
- **Each named environment is its own deployed script**, so its Durable Objects
  are a **distinct namespace** — staging DOs and production DOs are different
  objects with different state. (Not "one config, many independent Workers" —
  see [[worker-do-dispatch]]: still one Worker, N named variants.)

## The one rule for a stateful runtime: environments isolate state

In Cloudflare, `agent-staging` and `agent-production` are different scripts, so
their DO ids live in different namespaces and never share storage. **cells must
reproduce that isolation or staging traffic will corrupt production agent
state** — the worst possible surprise.

⇒ **The environment is part of the cell's identity.** Everything the design keys
on `<cell>` becomes keyed on `<env>/<cell>`:

| object         | today                          | with environments                    |
| -------------- | ------------------------------ | ------------------------------------ |
| deploy pointer | `deploy/<script>/current.json` | `deploy/<script>/<env>/current.json` |
| ownership      | `cells/<cell>/own.json`        | `cells/<env>/<cell>/own.json`        |
| storage / LTX  | `cells/<cell>/ltx/…`           | `cells/<env>/<cell>/ltx/…`           |
| node lease     | `nodes/<node>.json`            | unchanged (nodes span envs)          |

The node lease stays per-node (a node can host cells from several environments);
only the _cell_ identity gains the env prefix. This is the deviation flagged in
`p0/P0H-DEPLOY.md` ("key on (script, environment)") made concrete.

## Three uses this unlocks

### 1. Safe staging

A separate state universe: deploy to `staging`, exercise it against staging
cells, and production is untouched because it is a different bucket prefix with
different ownership. No shared fate.

### 2. Ephemeral preview / PR environments

**2026-07-28 update:** the concrete managed ingress and GitHub lifecycle is
now specified in
[[designs/github-pr-previews]]. That design preserves the newer
one-current-application-per-fleet rule by supervising one isolated `celld`
child per preview; the prefix-only sketch below is historical and is not a
sufficient credential or process isolation boundary.

An environment is cheap — it is a prefix, not infrastructure. A per-branch
environment (`agent-pr-1234`) gets its own cell namespace on demand and is torn
down by **deleting the prefix** (`cells/pr-1234/**`, `deploy/agent/pr-1234/**`).
Cloudflare's preview-deployments feature, self-hosted and free, because "spin up
an environment" is "start writing under a new prefix."

### 3. Promotion as a pointer flip (the elegant one)

Deploys are **content-addressed** by module content (`p0/P0H-DEPLOY.md`): the
same code produces the same version hash in every environment. So **promoting
staging → production is repointing production's `current.json` at the version
already tested in staging** — no re-upload, and a guarantee the _exact bytes_
validated in staging are what run in production:

```
deploy/agent/staging/current.json     → { version: X }   # tested here
deploy/agent/production/current.json  → { version: X }   # promote = point here
```

Test-what-you-ship by construction, and it composes with canary-by-population
([[deployments]]): promote to production, roll the version to 1% of production
cells first, expand. State stays isolated per env; only the _code pointer_
moves.

## Design consequences for v2 (inference)

- **Add `environment` to the deploy contract.** The control plane's upload
  handler keys on `(script, environment)`; the manifest and `current.json` live
  under `deploy/<script>/<env>/`. wrangler passes the environment; the CF API
  path or a query param carries it (verify how — the reference doc was not in
  the archived set; **fetch `durable-objects/reference/environments` and the
  wrangler environments doc** before implementing).
- **Cell identity gains the env prefix** everywhere ownership/storage/LTX is
  keyed. A one-time change while the runtime is small; a painful retrofit later.
- **Promotion is a first-class control-plane verb**
  (`cells promote <script>
  <version> --to production`), a CAS on the target
  env's pointer. Cheap, safe, the natural home for an approval gate.
- **Teardown is prefix deletion**, making preview environments trivially
  disposable — but the LTX/storage under a torn-down env must actually be
  deleted (a background sweep), or abandoned previews accrue storage cost.
- Environments are **orthogonal to single-tenancy** ([[product-shape]]): they
  partition one operator's _own_ workloads (staging/prod/previews), not
  different customers. No new isolation burden.

## Open

- Exactly how wrangler transmits `-e <env>` over the CF API (path segment vs
  field) — needs the environments reference doc, not yet archived.
- Whether environments share deployed _code_ storage (same
  `deploy/<script>/<version>/` bundle, referenced by each env's pointer) —
  almost certainly yes, since content-addressing already dedupes identical bytes
  across envs, which is what makes promotion a pointer flip.

## Sources

The wrangler environment model (well-established; the specific CF-API
transmission unverified — reference doc not archived). Cross-referenced to
[[worker-do-dispatch]], [[deployments]], `p0/P0H-DEPLOY.md`, [[product-shape]],
[[scope-beyond-do]]. Design is inference; not yet built.

