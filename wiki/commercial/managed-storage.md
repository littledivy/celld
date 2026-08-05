# Managed storage

Policy and mechanisms for fleets whose R2 bucket Cells owns, plus the BYO
alternative where the customer owns the bucket. The economic constraint that
shapes all of it — direct credentials, hard cost ceiling, no card: pick
two — is in [`economics.md`](economics.md).

## Soft versus hard policy

The policy separates a reversible CMCP provisioning hold from provider
credential revocation. They have different reliability consequences and must
never share an automatic transition.

**Soft suspension** sets the fleet's `storage_status` from `ready` to
`suspended`. It prevents new managed bucket credentials from being created
and nothing else: it does not revoke an existing credential, intercept S3
traffic, stop presence, change a deployment or lease, fence a node, or stop
serving. Direct R2 credentials can bypass both celld and CMCP, so the hold
is not a rate limit, allowance, or spend bound. Suspension and
provisioning/rotation exclude each other atomically: whichever D1
transition lands first, the other returns a conflict, so no provider
operation starts against a suspended fleet.

Current state: the guards survive in
[`provisioning.ts`](../../control-plane/provisioning.ts) and
[`credentials.ts`](../../control-plane/credentials.ts), and
[`storage_export.ts`](../../control-plane/storage_export.ts) still permits
export from a suspended fleet — but nothing can set `suspended` anymore.
The operator route that applied the hold was deleted with the operator
console. The state machine is dormant, not removed.

**Hard containment** means revoking every live provider credential for a
fleet. It can make the bucket unavailable to every node, cause nodes to
self-fence, and strand the newest acknowledged state on a machine. It is a
human-confirmed incident operation — confirmed credential compromise, a
provider/security incident, or an approved billing containment — and never
an automatic response to delayed usage data. An acknowledged read-only
export is a prerequisite unless a security incident explicitly overrides
recovery. Installation-level rotation and revocation remain available for
ordinary credential lifecycle; they are not a fleet-wide abuse control.

Delayed R2 analytics is observation, not authority: no alert, cron run,
presence event, or Durable Object may change fleet state automatically.

**What was built, deployed, then deleted.** Hard containment (deterministic
per-credential retry ledger, typed confirmation, process-kill and
provider-failure matrix), R2 usage alerting with replay-safe
acknowledgement, the product funnel, lazy-lease shadow triage, and the
operator console that drove them all shipped to production and were then
removed in commits `602d5be` and `bd2bb0a`; migration
[`0018_drop_operator_tables.sql`](../../migrations/0018_drop_operator_tables.sql)
dropped their tables. None of it ever participated in a lease, ownership,
fencing, or serving decision, so no authority was lost. The code and tests
(`containment.ts`, `operator.ts`, `funnel.ts`, and their test files) are
recoverable from git history if containment is needed again.

## Read-only export

The recovery path that must exist before containment can ever be
considered: a fleet owner gets direct, temporary read access to the managed
bucket without CMCP on the copy path and without redisclosing any
long-lived write credential. This is live code:
[`control-plane/storage_export.ts`](../../control-plane/storage_export.ts),
deployed with migration `0012` and validated against real R2.

The primitive is Cloudflare's R2 Temporary Credentials API: an expiring S3
session derived from a parent token, bound to one bucket, capped at seven
days, `object-read-only`. The isolated provisioner authenticates the mint
API with its provisioning credential but supplies the access-key ID of a
separate dedicated read-only parent, so the session cannot exceed read-only
even though the caller could request more. Revoking the parent invalidates
every derived session.

```text
owner types fleet ID on Storage page
  → D1 claims/reuses one live export operation for the fleet
  → isolated provisioner DO serializes that operation ID
  → R2 returns one bucket-scoped read-only session
  → DO stages the session and arms its expiry alarm
  → console records metadata only and displays the session
  → customer copies directly from R2 with aws s3 sync
  → customer acknowledges
  → DO overwrites the session with a secret-free terminal tombstone
```

Retries before acknowledgement return the same staged session; the
provisioner never calls the provider twice for one operation. Expiry and
cancellation retain secret-free tombstones, so an old operation ID cannot
mint a fresh session. D1, audit events, and logs hold lifecycle metadata
only — never the key, secret, or token. The secret-bearing response is
`no-store` with a restrictive CSP, shown once to the authenticated owner. A
partial unique index permits one live export operation per fleet. The
mint API has no idempotency key, so an ambiguous provider response can
leave an unseen credential; the bounded consequence is a read-only session
that expires within seven days.

The workflow changes no runtime credential, deployment, lease, ownership
record, or serving decision, and it works while a fleet is `ready` or
soft-suspended, because suspension blocks new write credentials, not
recovery. Once delivered, `aws s3 sync` talks directly to R2; a CMCP outage
cannot interrupt the copy. The export is the complete object namespace —
deployments, SQLite snapshots, LTX history, coordinator records — but it is
an object copy, not a point-in-time snapshot: the customer must stop
writers or use a verified snapshot boundary first. A live BYO migration
would additionally need an explicit quiesce and cutover/fencing protocol;
that workflow does not exist.

Production validation (2026-07-24): a disposable-bucket probe proved
list/head/get success and byte-identical reads while `PutObject` and
`DeleteObject` failed with `AccessDenied`; the deployed provisioner path
proved retry-returns-same-session, acknowledgement erasure, and post-ack
tombstone conflict.

## BYO storage

The decision: CMCP supports a customer-owned S3-compatible bucket without
changing the authority model. `celld --control-plane --bucket s3://NAME`
selects managed + BYO; standalone (the default, no flags) uses the same
customer bucket with CMCP off entirely.

The enrollment claim contains only: origin `byo`, normalized bucket name,
optional endpoint, and region. It never contains an access-key ID, secret,
session token, profile name, role credential, or provider OAuth token, and
the deployed API rejects credential-bearing endpoint URLs before creating a
claim. The runtime resolves bucket credentials locally from the standard
AWS credential chain on every start. The activation response echoes the
descriptor plus CMCP identity — no credential handoff, no provisioner call,
a `NULL` managed-provider credential ID.

Consequences:

- a CMCP outage cannot prevent a cached process from validating the bucket,
  loading a deployment, renewing an authoritative lease, or serving;
- a missing customer credential fails with the ordinary storage-credential
  error, not a CMCP error;
- revoking the CMCP installation token disables presence and commands but
  does not touch customer bucket credentials;
- credential rotation happens at the customer's provider, not through
  `celld credentials refresh`;
- BYO fleets never enter managed-R2 provisioning, metering, allowance,
  suspension, containment, rotation, or export workflows, and the dashboard
  must not imply Cells can observe or enforce anything on a customer
  bucket.

An enrolled fleet has one storage origin and target; an invocation naming a
different bucket or origin fails before enrollment changes. Moving between
managed R2 and BYO is a separate explicit data-migration workflow that
`--force`, browser retries, or a second installation cannot perform
implicitly.

Shipped: migration `0016_byo_storage.sql` (additive; the existing fleet
backfilled to `managed_r2`). The origin-parity gate ran the complete
ownership, fencing, alarm, WebSocket, crash/bucket-restore, and
Workerd-derived process suites under both managed-R2 credentials and the
local BYO chain, with an object-service double asserting the expected SigV4
key and rejecting cross-origin credential fallback.
