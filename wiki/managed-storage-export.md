# Managed-storage read-only export

**Status: deployed; deterministic local gates, isolated-provisioner handoff,
and real-R2 permission validation complete, 2026-07-24.**

This is the recovery path that must exist before CMCP can even consider
fleet-wide credential containment. It gives a fleet owner direct, temporary
read access to the managed R2 bucket without putting CMCP on the copy path and
without redisclosing any installation's long-lived write credential.

It is an object export, not yet a live bring-your-own-bucket cutover. The
customer must stop writers or select a separately verified snapshot boundary
before treating the copy as point-in-time consistent.

## Provider primitive

Cloudflare's [R2 Temporary Credentials
API](https://developers.cloudflare.com/r2/api/s3/temporary-credentials/)
derives an expiring S3 access key, secret, and session token from a parent R2
token. Each temporary credential is bound to exactly one bucket, cannot exceed
the parent token's permissions, and works directly with ordinary
session-token-aware S3 clients. The API's maximum `ttlSeconds` is 604800
(seven days), and `object-read-only` permits list/read rather than object
writes or deletes. See the [API
reference](https://developers.cloudflare.com/api/resources/r2/subresources/temporary_credentials/methods/create/)
and [Cloudflare's end-to-end
example](https://developers.cloudflare.com/r2/examples/authenticate-r2-temp-credentials/).

CMCP uses:

```json
{
  "bucket": "<one fleet bucket>",
  "parentAccessKeyId": "<dedicated read-only parent>",
  "permission": "object-read-only",
  "ttlSeconds": 604800
}
```

The isolated provisioner authenticates the mint API with its existing
provisioning credential, but supplies the access-key ID of a separate,
dedicated R2 read-only parent. The API caller and delegated authority are
therefore distinct: the resulting session cannot exceed the read-only parent
even though the caller is allowed to request it. The provisioner never needs
the parent token value or S3 secret. Revoking the parent by ID invalidates
every temporary export derived from it.

## Handoff lifecycle

```text
owner types fleet ID on Storage page
  → D1 claims/reuses one live export operation for the fleet
  → isolated provisioner DO serializes that operation ID
  → R2 returns one bucket-scoped, read-only session
  → DO stages the session and arms its expiry alarm
  → console records metadata only and displays the session
  → customer copies directly from R2 with aws s3 sync
  → customer acknowledges
  → DO overwrites the session with a secret-free terminal tombstone
```

Retries before acknowledgement return the same staged session. The provisioner
does not call the provider again after it has durably staged the first result.
Expiry and cancellation also retain secret-free tombstones, so reusing an old
operation ID cannot mint a fresh session.

D1 stores only:

- operation, fleet, and requesting-user IDs;
- `pending`, `failed`, `delivered`, `acknowledged`, or `expired`;
- request, delivery, acknowledgement, and expiry timestamps;
- a bounded redacted provider error.

D1, audit events, console logs, and the ordinary fleet view never receive the
access key, secret, or session token. The secret-bearing HTML response is
`no-store`, has a no-referrer policy and restrictive CSP, and is available only
to the authenticated fleet owner. A same-origin acknowledgement makes the
staged copy irretrievable. Acknowledgement does not invalidate the copy the
customer saved; the provider session remains read-only until its automatic
expiry or parent revocation.

One partial unique index permits only one live `pending`, `failed`, or
`delivered` export operation per fleet. A provider failure retains that
operation ID for retry instead of creating an unbounded series of sessions. An
ambiguous provider response can still leave an unseen temporary credential:
Cloudflare's mint API has no idempotency key. The bounded consequence is a
bucket-scoped read-only credential that expires within seven days; it cannot
change fleet data or increase write spend.

## Availability and authority

The workflow changes no runtime credential, deployment, lease, ownership
record, fencing epoch, bucket object, or serving decision. It is available
while a fleet is `ready` or soft-suspended because soft suspension blocks new
write credentials, not recovery.

CMCP is needed to authenticate the owner and mint/deliver the temporary
session. Once delivered, `aws s3 sync` talks directly to R2. A subsequent CMCP
or provisioner outage cannot interrupt the copy. Conversely, the export path
cannot make a bucket outage disappear.

The shown command exports the current complete object namespace:

```sh
export AWS_ACCESS_KEY_ID='...'
export AWS_SECRET_ACCESS_KEY='...'
export AWS_SESSION_TOKEN='...'
export AWS_DEFAULT_REGION='auto'
aws s3 sync 's3://<fleet-bucket>' ./cells-export \
  --endpoint-url 'https://<account>.r2.cloudflarestorage.com'
```

This preserves deploy objects, SQLite snapshots, LTX history, and coordinator
records as objects. It does not prove they were all captured at one logical
instant while writers remained active. A future BYO migration workflow needs
an explicit quiesce/snapshot and cutover/fencing protocol.

## Failure matrix

| failure | required result |
| --- | --- |
| cross-origin, wrong owner, or mistyped fleet | no D1 operation and no provider call |
| concurrent/repeated start | one D1 operation; same provisioner operation ID and staged session |
| provider rejection | redacted `failed` metadata; same operation retried |
| malformed provider response | no session staged or shown |
| response lost after staging | POST retry returns the same staged session |
| acknowledgement response lost | retry is idempotent; D1 catches up to the DO tombstone |
| acknowledgement provider failure | D1 remains `delivered`, so the owner can retry |
| expiry before acknowledgement | alarm erases all staged material; operation remains expired |
| cancellation | staged material erased; read-only parent is never deleted |
| CMCP outage after delivery | direct R2 copy continues |

The local gate covers the above state transitions, exact API request, seven-day
TTL, API-caller/read-only-parent separation, operation-kind separation, full
migration chain, metadata-only D1 persistence, and normal-page secret absence.
The production provider gate used a disposable bucket and object. The derived
session successfully listed the bucket, read object metadata, and returned the
byte-identical object. `PutObject` and `DeleteObject` both failed with
`AccessDenied`, and a second listing proved that no extra object was created.
The object and bucket were then deleted with the provisioning identity and
confirmed absent.

## Production rollout

Completed on 2026-07-24:

- [x] Created a dedicated account-owned R2 read-only parent.
- [x] Retained only its access-key ID as
  `R2_EXPORT_PARENT_ACCESS_KEY_ID` on the isolated `celld-provisioner`
  Worker. The parent token value and S3 secret are not retained.
- [x] Ran the disposable real-provider probe described above.
- [x] Exercised the deployed isolated-provisioner path. Retry returned the
  exact staged session, acknowledgement erased it, and a post-ack request
  returned a secret-free conflict rather than reminting.
- [x] Applied `0012_managed_storage_exports.sql` and deployed the console
  Worker as version `d2e93d60-5028-438f-abad-0192004ba9d0`.
- [x] Verified the public boundary: a signed-out export POST redirects to
  authentication, the Storage page still renders safely, D1 contains no
  export rows before customer use, and the table has metadata columns only.
- [ ] Exercise the complete owner-facing production flow with the first real
  managed fleet. No managed fleet existed at rollout, so production evidence
  currently composes the local owner-route integration test with the live
  provisioner/provider proof rather than inventing a customer operation.

Rollback removes the customer route/UI and leaves existing temporary sessions
to expire automatically. It does not revoke runtime credentials or change
serving. Hard containment is deployed only as a separate, explicitly confirmed
operator incident workflow; its partial-revocation and
process/provider-failure matrix is documented in
[[managed-storage-containment]].
