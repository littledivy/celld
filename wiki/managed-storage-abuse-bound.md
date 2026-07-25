# Managed storage abuse bound

## Conclusion

A public, no-card managed R2 tier cannot currently have all three properties:

1. direct bucket credentials, so CMCP is not on the storage data path;
2. a hard per-customer cost ceiling; and
3. no recoverable payment method or provider account owned by the customer.

The current architecture deliberately gives `celld` a bucket-scoped R2
credential. That preserves cold-start and serving independence when CMCP is
unavailable, but the customer controls the machine and can use the credential
without `celld`. R2 Analytics is delayed observation, not an enforcement
point. Therefore a monthly allowance enforced after Analytics ingestion is a
soft product limit, not a maximum liability bound.

Do not open automatic managed-bucket provisioning beyond the bounded operator
allowlist while this remains true. This is a product constraint, not an
unfinished `if usage > limit` statement.

## What was measured

On 2026-07-24, an empty object with a unique name was written to the production
account's preview R2 bucket. An object-specific
`r2OperationsAdaptiveGroups` query first returned its successful `PutObject`
after **66 seconds**. The object was then deleted and absence was confirmed.

This is one point measurement, not a provider maximum or an SLO. The existing
collector runs hourly at minute 7 and refreshes the last 12 closed hourly
windows. If provider lag stays below seven minutes, an operation is normally
visible to the first cron after its hour closes—roughly 7–67 minutes after the
operation. A longer provider delay moves detection to a later hourly run; the
rolling lookback and durable backfill cursor recover it, but do not bound when
it first becomes visible.

Credential revocation is also not instantaneous. R2 documents IAM changes as
eventually consistent, typically seconds to a minute. Consequently the normal
reaction envelope is:

```
hour close + cron alignment + analytics lag + decision + revocation propagation
```

The 66-second sample validates the implemented query and shows that the
ordinary path is useful for operations, dashboards, and anomaly detection. It
does not establish a worst case.

## Why the maximum is unbounded today

Current Standard R2 rates are $0.015/GB-month, $4.50 per million Class A
operations, and $0.36 per million Class B operations. Cloudflare's included
10 GB-month, one million Class A, and ten million Class B are account-wide,
not repeated for each Cells bucket.

R2 documents a one-write-per-second limit only for concurrent writes to the
same object key. It explicitly directs high-throughput object work to the S3
or Workers API and does not publish an aggregate S3 object-operation cap.
Unique keys therefore prevent us from deriving a contractual maximum request
count during the detection window. Storage per bucket and object count are
also documented as unlimited; multipart objects can be nearly 5 TiB.

Because the customer holds a direct credential, client-side counters, signed
`celld` builds, account verification, and dashboard alerts cannot turn those
facts into a hard limit. They reduce expected abuse; they do not bound
adversarial spend.

Sources:

- [R2 pricing](https://developers.cloudflare.com/r2/pricing/)
- [R2 limits](https://developers.cloudflare.com/r2/platform/limits/)
- [R2 metrics and analytics](https://developers.cloudflare.com/r2/platform/metrics-analytics/)
- [R2 consistency, including IAM propagation](https://developers.cloudflare.com/r2/reference/consistency/)

## Options

| option | hard cost bound | CMCP off data path | no card | assessment |
| --- | --- | --- | --- | --- |
| verified, allowlisted beta with direct credentials | cohort-only, not per user | yes | yes | current safe rollout; keep cohort and account exposure deliberately small |
| payment method or recoverable preauthorization | spend is recoverable, not technically capped | yes | no | viable production default, but harms first-run conversion |
| customer-owned R2 connected through provider OAuth | Cells liability is zero | yes | possibly | preserves reliability and can automate setup, but requires a provider account and separate product work |
| CMCP storage gateway with a synchronous quota service | yes | no | yes | rejects the reliability requirement; a quota-service outage becomes a storage outage |
| provider-enforced per-token/bucket spend or operation quota | yes | yes | yes | ideal; R2 does not currently expose it |

A gateway may still be useful as an optional paid feature, but it must not be
smuggled into the default architecture. A Durable Object or D1 counter on every
storage operation would make its outage a Cells outage. Failing open restores
availability by destroying the hard bound; failing closed preserves the bound
by destroying availability.

## Recommended rollout

1. Keep direct bucket credentials and the bucket as authority.
2. Keep automatic managed storage behind the operator allowlist.
3. Require a verified account and one free fleet during the bounded beta.
   This is implemented structurally: Google must return
   `email_verified=true`, `fleets.owner_user_id` is unique, and provisioning is
   still allowlisted.
4. Record a distribution of real Analytics lag, collector lag, and revocation
   propagation—not only the 66-second smoke sample.
5. Use the existing ledger for warnings, anomaly response, and a soft beta
   allowance, clearly labelled as delayed. Replay-safe hourly alerts now fire
   at conservative Class A, Class B, storage, and unknown-operation
   thresholds. The exact-allowlisted operator view exposes those alerts and
   the delayed cohort metrics. Acknowledgement is same-origin, replay-safe,
   audited, and has no credential, bucket, ownership, or serving side effect.
   Private-beta escalation remains a manual incident review against provider
   analytics/billing. An operator may apply the deployed replay-safe soft
   provisioning hold. Fleet-wide credential containment is a separate,
   human-confirmed operation with deterministic per-target retry and a
   read-only export prerequisite; delayed Analytics never triggers either
   action automatically.
6. Put an explicit global cohort/exposure ceiling around the beta. This is now
   implemented as an atomic D1 admission table, initially capped at 25 fleets
   before fleet or bucket creation. It bounds cohort size, not adversarial
   spend within one admitted bucket.
7. Before public checkpoint E, choose either recoverable billing,
   customer-owned R2, or a provider-enforced hard quota. Do not call a delayed
   dashboard threshold a maximum liability bound.

This keeps the reliability promise intact while preserving the smooth
two-terminal demo for invited users. It also means the website must not
advertise a public free managed-storage allowance yet.

## Private-beta alert runbook

The alert lifecycle is deliberately smaller than a billing or enforcement
system:

1. Every closed provider window independently creates deterministic alerts for
   configured threshold crossings. Replaying the same source window updates
   its observation without duplicating or reopening an acknowledged alert.
2. An operator compares the alert with the raw provider view and current
   account exposure. Analytics delay and the marginal estimate are shown
   explicitly; neither is treated as an invoice.
3. Acknowledgement records that review in `audit_events` and removes the alert
   from the open queue. It changes no fleet, bucket, credential, lease, or
   serving state.
4. Suspicious or repeated windows are escalated as a manual incident while the
   cohort remains allowlisted. The operator may apply the separate soft
   provisioning hold after reviewing provider evidence. Hard containment
   requires its own typed fleet and credential-count confirmation,
   deterministic retry ledger, and acknowledged read-only export unless a
   confirmed security incident explicitly overrides recovery. No alert or
   acknowledgement invokes either action automatically.
