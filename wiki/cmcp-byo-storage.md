# Managed Control Plane with a BYO bucket

## Decision

The Managed Control Plane supports two storage origins without changing the
runtime authority model:

| mode | control plane | bucket owner | storage credential source |
| --- | --- | --- | --- |
| standalone | off | customer | standard AWS credential chain |
| managed + BYO | advisory CMCP | customer | standard AWS credential chain |
| managed R2 | advisory CMCP | Cells | installation credential delivered once |

`celld --bucket s3://NAME` selects managed + BYO. Adding
`--no-control-plane` selects standalone. Bare `celld` retains the lowest-friction
managed-R2 onboarding path.

CMCP is never a storage proxy. In all three modes, the runtime talks directly
to the bucket and bucket leases remain authoritative for discovery, ownership,
epochs, and fencing.

## Enrollment contract

For managed + BYO, the initial claim contains only:

- storage origin `byo`;
- normalized bucket name;
- optional S3-compatible endpoint;
- region.

It never contains an access-key ID, secret, session token, profile name, role
credential, or provider OAuth token. CMCP validates and stores the descriptor
so deployments and the dashboard identify the fleet's storage target. The
runtime resolves credentials locally from the normal AWS credential chain on
every start.

The activation response echoes the descriptor plus the CMCP installation,
fleet, and environment identity. It contains no credential handoff and does
not call the managed-R2 provisioner. The local owner-only installation record
persists the CMCP token and BYO descriptor, but no bucket secret.

An enrolled fleet has one storage origin and target. A later invocation with a
different bucket or origin fails before enrollment changes. Moving between
managed R2 and BYO is a separate, explicit data-migration workflow; `--force`,
browser retries, and a second installation cannot perform it implicitly.

## Restart and outage behavior

After the first enrollment, bare `celld` may reuse the saved BYO descriptor.
The process still obtains bucket credentials from its environment, profile,
workload role, or other standard AWS-chain source. Therefore:

- a CMCP outage cannot prevent a cached process from validating the bucket,
  loading a deployment, renewing an authoritative lease, or serving;
- a missing or rejected customer credential fails with the ordinary
  storage-credential error, not a CMCP credential error;
- revoking the CMCP installation token disables control-plane presence and
  commands but does not revoke customer-owned bucket credentials;
- rotating BYO credentials happens at the customer's provider, not through
  `celld credentials refresh`.

This preserves the production path: operators can run the same bucket and
credential chain with `--no-control-plane`, and CMCP adds management without
becoming a recovery dependency.

## Control-plane behavior

BYO fleets:

- can receive deployment commands; the enrolled node writes verified artifacts
  into the customer bucket;
- appear in the Nodes, Deployments, Storage, and Installations views;
- label storage as customer-owned and explain that credentials stay local;
- do not enter managed-R2 provisioning, metering, allowance, suspension,
  containment, credential rotation, or temporary export workflows;
- can revoke a CMCP installation without any provider call.

CMCP does not have authoritative usage for a customer bucket. The dashboard
must not show Cells-managed R2 analytics or imply that Cells can enforce a
storage allowance there.

## Verification

The release gate requires:

1. CLI unit tests proving that `--bucket` with CMCP uses the standard AWS
   credential chain while bare managed startup still uses delivered
   credentials.
2. API tests proving no provisioner call, no secret fields, no credential
   handoff, and a `NULL` managed-provider credential ID.
3. Process enrollment against a real `celld`, followed by a bare restart with
   CMCP unavailable, serving the same Worker from the BYO bucket.
4. Rejection of malformed descriptors, secret-shaped claim fields, target
   changes, and storage-origin changes.
5. Revocation, rotation, export, suspension, containment, and metering tests
   proving that managed-R2 operations cannot touch a BYO fleet.
6. The existing standalone, managed-online, managed-offline, crash, fencing,
   Litestream, and Workerd-derived gates, because the new mode must not weaken
   either established path.

The initial vertical slice proves enrollment, direct serving, cached offline
restart, dashboard separation, and credential ownership. The full
real-process semantic layer is now parameterized over managed R2 and managed +
BYO locally, including explicit SigV4 credential-source assertions; its
trusted release gate is tracked in [[cmcp-roadmap]].

## Release record

Migration `0016_byo_storage.sql` was applied before Worker version
`c23c2c12-2b1b-4b35-8b90-3e7532c9e1e7` deployed. The existing production
fleet and claims backfilled to `managed_r2`; no ambiguous storage-origin row
exists. The deployed API rejects credential-bearing endpoint URLs before
creating a claim.

Trusted run
[30154518722](https://github.com/denoland/celld.dev/actions/runs/30154518722)
passed private commit `a4b39dd` against exact public commit
`de075e8e09f06f87fafe9c219f90517df9426f15`: 58 ordinary and 32 privileged
Worker tests, installer and immutable-publication matrices, 50 public tests
with one ignore, 214 private runtime tests with two ignores, the complete
CMCP/standalone process matrix, real Litestream faults, four lazy-corpus tests,
and 300,000 ownership schedules plus 300,000 lazy snapshots and transitions
with zero violations. All four native artifacts were published and `edge`
advanced to the exact public SHA.

Rollback is a Worker rollback plus promotion of the prior immutable runtime
`c2f051f`. Migration `0016` is additive and remains readable by the prior
Worker; defaulted `managed_r2` rows preserve its behavior.

The deeper origin-parity gate later passed in trusted run
[30155889900](https://github.com/denoland/celld.dev/actions/runs/30155889900)
at private commit `1f35d91`. The same public runtime executed the complete
ownership, fencing, alarm, WebSocket, crash/bucket-restore, actor-failure, and
Workerd-derived process suites with managed-R2 credentials and with the local
BYO standard chain. The object-service double verified the expected SigV4 key
and rejected cross-origin credential fallback.
