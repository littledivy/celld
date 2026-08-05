# Managed Control Plane

The Managed Control Plane (CMCP) is the closed-source commercial product
around the Apache-2.0 celld engine. It lives in
[`control-plane/`](../../control-plane/) and
[`provisioner/`](../../provisioner/) (Cloudflare Workers + D1 + R2) and is
not on the serving path. Customers run celld and application code on their
own machines. CMCP automates enrollment, storage setup, deployments, fleet
visibility, teams, environments, updates, and billing; it never becomes cell
ownership or serving authority.

CMCP is not the current focus. The commercial offering remains the plan; this
page preserves the architecture and contracts so the work resumes without
rediscovery. The standalone engine has shipped v0.0.1 and v0.0.2
independently of any managed launch.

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

A CMCP, OAuth, D1, presence, billing, or console outage may block a new
managed operation. It must not interrupt an already configured fleet, extend
or revoke cell ownership, trigger takeover, suppress self-fencing, or stop
the current deployment from serving.

The presence channel fails open because it is advisory. Bucket lease failure
fails closed because it is authoritative.

## Product model

The minimum durable model is:

- **account** — billing and administrative boundary;
- **user** — a human identity belonging to one or more accounts;
- **fleet** — a named compute/storage boundary;
- **environment** — an isolated application state universe such as
  production, staging, or a preview;
- **installation** — one enrolled machine with a revocable CMCP credential;
- **node session** — one running celld process; ephemeral and advisory;
- **deployment** — immutable artifact plus environment history/status; and
- **storage origin** — managed R2 or a customer-owned S3-compatible bucket.

Multiple people must be able to inspect and operate the same fleet. The first
role set is small: owner/admin, deployer/operator, read-only viewer. Every
privileged mutation needs an account/fleet/environment scope and a durable
audit event. Never infer authority from possession of an installation token
or a live presence socket.

## Environments

An environment isolates cell identity, ownership, SQLite/LTX, alarms,
credentials, and deployment selection. `Counter:room-42` in staging can never
resolve to the production object. Whether the implementation uses distinct
buckets or a hard credential-isolated namespace, staging and production
cannot share cell state accidentally; prefixing a cell ID is not a process
or credential boundary. The standalone engine deliberately runs one
application and one state universe per bucket; operators get hard isolation
today with separate buckets and processes.

Each environment has a durable identity, an isolated bucket or namespace,
one current deployment pointer with immutable history, its own node
sessions, independent retention/restore/deletion policy, and scoped roles
and audit events. A preview is untrusted code from a different commit and
needs a separate celld process, credential scope, and state root even on a
shared VM.

Deployment bundles are content-addressed and shareable; state is not. This
permits promotion without rebuilding: promoting bundle X from staging to
production changes only the production environment's pointer. "Test the
exact bytes you ship" does not mean copy the test database into production.
Wrangler named environments are accepted as the familiar project shape and
map onto this stronger boundary; unsupported environment fields fail
explicitly rather than being ignored.

Open decisions: bucket-per-environment versus credential-isolated namespace;
immediate promotion versus always-a-rollout; retention on environment
deletion; the supported Wrangler merge surface. The non-negotiable decision
is made: environment isolation includes durable state and credentials, not
only a deployment label.

## Storage modes

| mode | control plane | bucket owner | runtime credential source |
| --- | --- | --- | --- |
| standalone | off | customer | standard AWS credential chain |
| managed + BYO | advisory | customer | standard AWS credential chain |
| managed R2 | advisory | Cells | scoped credential delivered at enrollment |

Standalone is the default (commit `814cf44`). Bare `celld` prints help and
never contacts CMCP. `--control-plane` opts into managed mode; with
`--bucket s3://NAME` it selects managed + BYO, without it managed R2.
`--no-control-plane` still parses but is redundant with the default.

CMCP is never an S3 proxy. Runtime traffic goes directly to the selected
bucket. A BYO enrollment stores only the bucket descriptor; secrets remain
in the customer's AWS credential chain. Changing a fleet's storage origin or
target is a distinct migration workflow, never an implicit side effect of a
new installation. See [`managed-storage.md`](managed-storage.md) for the BYO
contract, suspension policy, and export lifecycle, and
[`economics.md`](economics.md) for why free managed storage cannot ship
until its maximum liability is bounded.

## Enrollment and offline start

The managed first run uses a browser approval code:

1. celld creates a one-time claim without beginning to serve.
2. The user signs in, chooses a fleet/environment and storage mode.
3. CMCP provisions or records the bucket and delivers a scoped installation
   enrollment.
4. celld validates and stores owner-only configuration.
5. The runtime normalizes those settings into the same bucket-backed startup
   path used by standalone mode.

After enrollment, a process must cold-start with every celld.dev route
blocked. It resolves the current deployment, acquires authoritative leases,
serves, replicates, fires alarms, and handles fleet maintenance from the
bucket alone. Losing the local enrollment file may require re-enrollment;
losing CMCP must not.

## Presence and deployment delivery

Each running managed node opens one outbound WebSocket to a per-fleet
hibernating Durable Object
([`control-plane/presence.ts`](../../control-plane/presence.ts), client in
[`celld/crates/celld/ws_client.rs`](../../celld/crates/celld/ws_client.rs)).
This replaced the earlier two-second deployment poll. The channel carries
advisory presence, deployment commands and acknowledgements, update state,
and bounded operational notices. It is not a request relay, telemetry
stream, or lease; no WebSocket response extends the authoritative bucket
lease. Deployment push is a convenience over the same immutable bucket
format used by `celld deploy`; a control-plane outage leaves the current
committed deployment untouched.

The dashboard must distinguish: CMCP connected (advisory socket alive), peer
reachable (direct signed probe), lease/owner (read from the bucket), serving
(node-reported), and unknown (absent control connection is not proof the
fleet is down).

## Automatic updates

Automatic celld updates belong in CMCP: stage an exact attested public
release digest, show fleet skew, canary one node, roll with bounded
unavailability, stop on failed bucket/peer health, and roll back after
partial rollout or CMCP disconnect. They need explicit fleet policy,
pinning, maintenance windows, and opt-out, and must never use a private
build channel. Nothing here is started.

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
normalized:

- standalone makes zero control-plane requests;
- managed fleets cold-start and serve with CMCP blocked;
- managed R2 and BYO execute the same ownership, fencing, alarm, WebSocket,
  crash/restore, and conformance corpus;
- stale, reordered, duplicated, and unavailable presence cannot change
  bucket authority;
- deployment commands are idempotent and replay-safe;
- secrets never appear in logs, diagnostics, D1 views, or browser responses;
- billing and telemetry never add work to the ordinary request path; and
- every state-changing account action is scoped, authorized, and audited.

## Status

**Built and deployed** (live in the Worker and engine): Google sign-in,
browser activation claims, fleets, installations, and revocable credentials
([`activation.ts`](../../control-plane/activation.ts),
[`credentials.ts`](../../control-plane/credentials.ts)); managed R2
provisioning through the isolated provisioner
([`provisioning.ts`](../../control-plane/provisioning.ts)); BYO enrollment
without storage secrets (migration `0016`); immutable deployment ingestion
and delivery; the per-fleet presence WebSocket; cached managed offline
start; hourly R2 usage ingestion
([`metering.ts`](../../control-plane/metering.ts)); read-only storage export
([`storage_export.ts`](../../control-plane/storage_export.ts)); and a
customer console rebuilt around nodes/cells/deploy/system
([`html.ts`](../../control-plane/html.ts)) with a per-cell SQLite explorer
([`explorer.ts`](../../control-plane/explorer.ts)).

**Built, then deleted** (commits `602d5be` and `bd2bb0a`, migration
[`0018_drop_operator_tables.sql`](../../migrations/0018_drop_operator_tables.sql)):
the operator console, R2 usage alerting and acknowledgement, hard credential
containment, the product funnel, and lazy-lease shadow triage. All are
recoverable from git; see [`managed-storage.md`](managed-storage.md).

**Never started**: accounts with teams and roles (everything is
single-user-shaped), billing, automatic updates, the GitHub App and preview
environments ([`../designs/github-pr-previews.md`](../designs/github-pr-previews.md)),
and any support/lifecycle policy. Accounts and roles come before billing so
subscriptions attach to an account rather than being retrofitted from a user
ID.

## Release checkpoints

| checkpoint | capability | audience |
| --- | --- | --- |
| B | account/team model plus managed provisioning and offline start | internal/invited |
| C | multi-node fleet console, deploy history, rollback, BYO parity | invited alpha |
| D | billing, bounded managed storage, lifecycle/support policy | paid beta |
| E | safe automatic updates | opt-in beta fleets |
| F | GitHub App and isolated previews | broader managed launch |

Gates that apply to every checkpoint: the bucket stays the only runtime
authority; managed and standalone settings converge before startup; fleets
cold-start with celld.dev blocked; presence/telemetry/billing add no
per-request work; commands and usage ingestion are idempotent under delay,
duplication, reordering, and process death; runtime changes run the private
conformance corpus; and every managed feature names its complete
standalone/manual boundary rather than creating artificial lock-in.

## Non-goals

- hosted customer compute;
- CMCP as cell liveness, ownership, fencing, or alarm authority;
- a request relay or transparent NAT traversal;
- mandatory managed storage;
- hidden standalone limitations designed to force conversion; and
- exact Cloudflare invoice pass-through presented as a stable price.
