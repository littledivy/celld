# Managed Control Plane

The Managed Control Plane (CMCP) is the closed-source commercial product around
the open celld engine. Customers still run celld and application code on their
own machines and networks. CMCP automates enrollment, storage setup,
deployments, fleet visibility, teams, environments, updates, and billing; it
never becomes cell ownership or serving authority.

CMCP is a first-class product track, even while current engineering attention
is on the standalone v0.0.1 release. Keeping it out of that particular launch
story separates release dependencies; it does not demote or cancel the managed
product. This page defines the boundary so commercial convenience never
weakens the engine's standalone reliability.

## Authority boundary

The bucket remains authoritative in standalone, managed + customer-owned
storage, and managed R2 modes:

| concern | authority |
| --- | --- |
| deployment currently served | committed bucket pointer |
| node liveness | expiring bucket node-session lease |
| cell owner and fencing epoch | conditional bucket record |
| SQLite state and alarm truth | per-cell database/LTX in the bucket |
| peer reachability | operator network plus direct signed probe |
| CMCP presence | advisory observation only |
| account, teams, history, billing | CMCP database |

A CMCP, OAuth, D1, presence, billing, or console outage may block a new managed
operation. It must not interrupt an already configured fleet, extend or revoke
cell ownership, trigger takeover, suppress self-fencing, or stop the current
deployment from serving.

The presence channel fails open because it is advisory. Bucket lease failure
continues to fail closed because it is authoritative.

## Product model

The minimum durable model is:

- **account** — billing and administrative boundary;
- **user** — a human identity belonging to one or more accounts;
- **fleet** — a named compute/storage boundary;
- **environment** — an isolated application state universe such as production,
  staging, or a preview;
- **installation** — one enrolled machine or service installation with a
  revocable CMCP credential;
- **node session** — one running celld process; ephemeral and advisory in CMCP;
- **deployment** — immutable artifact plus environment history/status; and
- **storage origin** — managed R2 or a customer-owned S3-compatible bucket.

Multiple people must be able to inspect and operate the same fleet. The first
role set should be small: owner/admin, deployer/operator, and read-only viewer.
Every privileged mutation needs an account/fleet/environment scope and a
durable audit event. Do not infer authority from possession of an installation
token or a live presence socket.

Every environment isolates cell identity, ownership, SQLite/LTX, alarms, and
deployment selection. Whether the implementation uses distinct buckets or a
hard credential-isolated namespace, staging and production cannot share cell
state accidentally. Preview environments should reuse the same model instead
of inventing a weaker prefix-only exception.

## Storage modes

| mode | control plane | bucket owner | runtime credential source |
| --- | --- | --- | --- |
| standalone | off | customer | standard AWS credential chain |
| managed + BYO | advisory | customer | standard AWS credential chain |
| managed R2 | advisory | Cells | scoped credential delivered during enrollment |

CMCP is never an S3 proxy. Runtime traffic goes directly to the selected
bucket. A BYO enrollment stores only the bucket descriptor; secrets remain in
the customer's normal AWS credential chain. Changing a fleet's storage origin
or target is a distinct migration workflow, never an implicit side effect of a
new installation.

Managed R2 uses one customer/fleet storage boundary with narrowly scoped
credentials. Access to the bucket is fleet-administrator authority, so secret
delivery is one-time, redacted, rotatable, and auditable. Free public storage
cannot ship until its maximum liability is bounded by billing or a provider
enforcement mechanism; delayed analytics alone cannot enforce a hard quota.

See [`cmcp-byo-storage.md`](cmcp-byo-storage.md),
[`managed-storage-abuse-bound.md`](managed-storage-abuse-bound.md), and the
storage suspension/containment/export pages for the detailed contracts.

## Enrollment and offline start

The target managed first run uses a browser approval code:

1. celld creates a one-time claim without beginning to serve.
2. The user signs in, chooses an account/fleet/environment and storage mode.
3. CMCP provisions or records the bucket and delivers a scoped installation
   enrollment.
4. celld validates and stores owner-only configuration.
5. The runtime normalizes those settings into the same bucket-backed startup
   path used by standalone mode.

After enrollment, a process must cold-start with every celld.dev route blocked.
It resolves the current deployment, acquires authoritative leases, serves,
replicates, fires alarms, and handles fleet maintenance from the bucket alone.
Losing the local enrollment file may require re-enrollment; losing CMCP must
not.

The first open-source release should not change its default CLI to advertise
this flow. Product integration comes after the managed path, multi-user model,
billing, and support policy are coherent.

## Presence and deployment delivery

Each running node may open one outbound WebSocket to a per-fleet presence
service. It carries:

- advisory session presence and coarse cumulative counters;
- deployment commands and acknowledgements;
- update availability/rollout state; and
- bounded operational notices.

It is not a request relay, cell telemetry stream, or lease. The dashboard must
distinguish:

- **CMCP connected** — advisory socket alive;
- **peer reachable** — direct signed probe succeeded;
- **lease/owner** — read from the bucket;
- **serving** — node-reported observation; and
- **unknown** — control connection is absent, not proof that the fleet is down.

Deployment push is a convenience over the same immutable bucket format used by
`celld deploy`. The runtime verifies an artifact and commits it to the bucket;
CMCP records history, rollout progress, and rollback. A control-plane outage
leaves the current committed deployment untouched.

## Dashboard

The first useful navigation is Fleet overview, Nodes, Deployments,
Environments, Storage, Installations, and Team. It should emphasize operational
truth rather than one ambiguous green dot:

- current live and expired node sessions;
- direct peer reachability and protocol compatibility;
- residency, WebSockets, pressure, shedding, alarms, and expired-node work;
- deployment version/skew, rollout, rollback, and class-migration warnings;
- storage origin, delayed usage observations, restore/export status;
- installation credential age/rotation/revocation; and
- account-scoped audit history.

Authoritative values should be read from the bucket on demand or from clearly
labeled snapshots. Presence improves freshness and responsiveness; it does not
rewrite truth.

## Automatic updates

Automatic celld updates belong in CMCP because the product can stage an exact
artifact, show fleet skew, roll one node at a time, stop on failed health, and
offer rollback. It must use the public attested release and immutable digest,
never a private build channel.

An updater is not a v0.0.1 requirement. Before it can be enabled, CMCP needs:

- explicit fleet policy, maintenance window, pin, and opt-out;
- download/attestation verification before process mutation;
- one-node canary and bounded unavailability;
- health based on direct peer/bucket evidence, not presence alone;
- protocol-version and database/deployment migration compatibility; and
- tested rollback after partial rollout and CMCP disconnect.

## GitHub App and previews

The GitHub App is a high-value managed feature, but it can follow the core
managed product. It should create an isolated preview environment, deploy the
exact commit, report status, and delete the environment/state on PR close under
an explicit retention policy. See
[`designs/github-pr-previews.md`](designs/github-pr-previews.md).

It must not be the only deployment path, and preview ingress must not turn CMCP
into the production request data path.

## Failure contract

| failure | required behavior |
| --- | --- |
| OAuth, console, or D1 unavailable | current fleets serve; new account operations may fail |
| presence service unavailable | serving continues; presence/push pauses and reconnects |
| deployment service unavailable | current committed deployment continues |
| billing collector unavailable | usage can be replayed; serving is unaffected |
| installation revoked | future CMCP operations stop; bucket behavior depends on storage ownership and explicit credential action |
| R2/bucket unavailable | authoritative lease eventually self-fences celld |
| CMCP sends stale or duplicate command | idempotent state machine converges; no serving authority changes |

## Verification contract

Every managed milestone must preserve the same runtime after settings are
normalized. Required gates include:

- standalone makes zero control-plane request;
- managed fleets cold-start and serve with CMCP blocked;
- managed R2 and BYO execute the same ownership, fencing, alarm, WebSocket,
  crash/restore, and conformance corpus;
- stale, reordered, duplicated, and unavailable presence cannot change bucket
  authority;
- deployment commands are idempotent and replay-safe;
- secrets never appear in logs, diagnostics, D1 views, or browser responses;
- billing and telemetry never add work to the ordinary request path; and
- every state-changing account action is scoped, authorized, and audited.

The current implementation status and build order are in
[`cmcp-roadmap.md`](cmcp-roadmap.md).
