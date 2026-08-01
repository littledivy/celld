# Environments

An environment is an isolated application state universe: production,
staging, or a preview must have separate cell identity, ownership, SQLite/LTX,
alarms, deployments, credentials, and lifecycle. `Counter:room-42` in staging
cannot ever resolve to the production object.

Environment support belongs primarily to CMCP's commercial fleet model. The
standalone v0.0.1 fleet deliberately runs one current application and one state
universe per bucket; operators can obtain hard isolation today with separate
buckets and processes.

## Product model

An account contains fleets, and a fleet contains one or more named
environments. Each environment has:

- a unique durable identity;
- an isolated bucket or credential-isolated namespace;
- one current deployment pointer and immutable deployment history;
- its own node sessions/process set;
- independent usage, retention, restore, and deletion policy; and
- environment-scoped roles and audit events.

Nodes should not casually span environments. A preview is untrusted code from a
different commit and needs a separate celld process, credential scope, and
state root even when it shares a physical VM. Prefixing a cell ID is not a
sufficient process or credential boundary.

## Wrangler semantics

Wrangler named environments merge environment-specific configuration and
produce independently deployed scripts. celld/CMCP should accept that familiar
project shape while mapping it onto the stronger fleet environment boundary.
Unsupported environment fields must fail explicitly rather than being ignored.

The deployment bundle itself is content-addressed and can be shared safely.
State cannot. This permits promotion without rebuilding:

```text
staging current   -> bundle X
production current -> bundle W

promote X to production

staging current   -> bundle X
production current -> bundle X
```

Promotion changes only the target environment's pointer after authorization
and health policy. Production cells retain production state; staging cells
retain staging state. “Test the exact bytes you ship” does not mean copy the
test database into production.

## Preview environments

The GitHub App can create an environment for a pull request, deploy the exact
commit, expose bounded ingress, and destroy it on close. Required properties:

- separate credential, process, state root, and routing identity;
- account/repository authorization and exact-commit status;
- explicit retention and cleanup of state, replicas, assets, and secrets;
- no path from preview code to production credentials or peer network; and
- no requirement that production traffic traverse CMCP.

See [`designs/github-pr-previews.md`](designs/github-pr-previews.md) for the
full lifecycle design.

## Open decisions

- bucket-per-environment versus a provider-enforced credential-isolated
  namespace;
- whether staging/production promotion is immediate or always a rollout;
- environment-specific installation membership and node update policy;
- retention/export semantics when an environment is deleted; and
- the exact supported Wrangler environment merge surface.

The non-negotiable decision is already made: environment isolation includes
durable state and credentials, not only a deployment label.
