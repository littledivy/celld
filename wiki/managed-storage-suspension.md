# Managed-storage suspension and containment

**Status: soft suspension and read-only export deployed; hard-containment
implementation and deterministic local gates complete with trusted-main and
production rollout pending, 2026-07-24.**

This policy separates a reversible CMCP provisioning hold from provider
credential revocation. They have different reliability consequences and must
never share an automatic transition.

## Soft suspension

A soft suspension changes the fleet's CMCP storage state from `ready` to
`suspended`. It prevents new managed bucket credentials from being created.
It does **not** revoke or alter an existing installation credential, intercept
S3 traffic, stop presence, change a deployment, change a bucket lease, fence a
node, or stop serving.

This is intentionally weaker than a storage-write suspension. Direct R2
credentials remain usable and can bypass both `celld` and CMCP, so the hold is
not a request rate limit, usage allowance, or hard spend bound. See
[[managed-storage-abuse-bound]].

Only an exact-allowlisted operator can change the state. The request must be
same-origin, name one of the fixed reason codes, and repeat the fleet ID
exactly. Each successful transition increments a durable policy version and
writes a deterministic audit event. Replaying the same action does not create
another version or event.

The state transition is refused while a provider provisioning attempt or
credential rotation is active. Conversely, both provisioning and rotation
atomically require the fleet to remain `ready` before they enter their
provider-facing phase. This closes the race in both directions:

| first D1 transition | result |
| --- | --- |
| provisioning or rotation starts | soft suspension returns conflict |
| soft suspension lands | no new provider operation starts |

Resuming changes only `suspended` back to `ready`. Existing credentials remain
unchanged across both transitions. A current node can continue its advisory
CMCP connection, and a CMCP outage still has no effect on bucket-backed
serving.

## Alerts are observation, not authority

R2 Analytics is delayed and is not Cloudflare's billing authority. An anomaly
alert may prompt an operator to investigate and then apply a soft hold, but no
alert, acknowledgement, cron run, presence event, or Durable Object is allowed
to change the fleet state automatically.

The private-beta operator sequence is:

1. inspect the source provider window and account-level billing context;
2. acknowledge the alert to record review;
3. apply a typed soft hold only when preventing additional credential issuance
   is useful;
4. contact the customer or investigate credential compromise;
5. resume, or separately escalate to hard containment.

## Hard containment

Hard containment means revoking every live provider credential for a fleet.
The implementation remains undeployed while its trusted-main gate runs.
Revocation can make the bucket unavailable to every node, cause storage
operations to fail and nodes to self-fence, and strand the newest acknowledged
state on a machine until replication or recovery is completed. It is not an
acceptable automatic response to delayed usage data.

The implementation now provides:

- a separate, explicit operation with the full fleet and credential count
  shown before confirmation;
- deterministic per-credential progress and retry state so partial provider
  failure is visible and recoverable;
- a reason restricted to confirmed credential compromise, a provider/security
  incident, or a human-approved billing containment decision;
- a tested process-kill and provider-failure matrix covering partial
  revocation, ambiguous responses, CMCP outage, and operator retry;
- a tested read/export handoff, except when an immediate security incident
  explicitly overrides that availability goal;
- audit records for request, each provider result, completion, and any recovery
  credential;
- no coupling to ownership, fencing, or the serving request path.

The local failure matrix injects partial provider rejection, an ambiguous lost
response, a process death after the durable target claim, stale retry,
concurrent/replayed work, and a fleet larger than one request's bounded batch.
The provider-success/local-registration gap also blocks both suspension and
containment. See [[managed-storage-containment]] for the state machine and
rollout boundary.

Installation-level rotation and revocation remain available for ordinary
credential lifecycle management. They are not a fleet-wide abuse-control
mechanism.

## Read and export

The implemented recovery operation is an expiring, bucket-scoped,
`object-read-only` R2 session plus a destination-neutral object-copy workflow.
It:

- preserves the existing bucket and public fleet identity;
- discloses a recovery secret once and never stores it in D1 or logs;
- lists and copies the complete bucket namespace, including deployment and LTX
  state;
- explains that a consistent point-in-time export requires writers to quiesce
  or a verified snapshot boundary;
- supports copying into customer-owned R2 or another S3-compatible bucket;
- remains usable long enough to finish a bounded export without making CMCP a
  live data-path dependency;
- expires automatically and leaves a metadata-only audit trail.

The temporary session is staged only in the isolated provisioner Durable
Object. D1 and normal dashboard state contain lifecycle metadata but no
credential. Retry returns the same staged result, acknowledgement erases the
staged copy, and expiry/cancellation retain secret-free tombstones so an old
operation cannot remint. The customer then copies directly from R2, so CMCP is
not on the copy path.

Production now uses a dedicated read-only parent identity. A disposable
real-R2 probe proved list/head/get success and byte identity while put/delete
failed with `AccessDenied`; the isolated-provisioner retry,
acknowledgement-erasure, and post-ack tombstone path also passed live. See
[[managed-storage-export]] for the full lifecycle, rollout evidence, and the
remaining first-customer exercise.

Until the hard-containment deployment gate passes, the product must say
**soft-suspended provisioning**, not “write service suspended” or “storage
disabled.”
