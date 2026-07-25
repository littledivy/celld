# Managed-storage hard containment

**Status: implementation and deterministic local failure gates complete;
trusted-main and production rollout pending, 2026-07-24.**

Hard containment is the explicit last-resort operation that revokes every
provider credential CMCP has durably registered for one managed fleet. It can
make every node lose bucket access and self-fence. It is therefore neither an
allowance mechanism nor an automatic consequence of delayed R2 Analytics.

This operation does not delete the bucket or any object. It does not update a
cell owner, node lease, fencing epoch, deployment, presence record, or runtime
request path. The provider enforces the credential revocations directly. CMCP
only coordinates the exceptional operator workflow.

## Preconditions and confirmation

Only an exact-allowlisted operator can start or retry containment. The POST
must be same-origin and the operator must type:

- the complete fleet ID; and
- the displayed count of live provider credentials.

The fleet must already be soft-suspended. No provider provisioning,
provider-to-D1 delivery handoff, or credential rotation may be in flight.
Those checks close the interval after provider creation but before an
installation credential is registered locally. Once containment starts,
managed provisioning cannot be resumed by the ordinary soft-suspension action.

The operator selects one fixed reason:

- confirmed credential compromise;
- provider/security incident; or
- human-approved billing containment.

An acknowledged read-only export must exist first. Confirmed compromise and
provider/security incidents may explicitly choose an immediate security
override; billing containment may not. This makes the availability tradeoff a
recorded human decision rather than a hidden side effect.

## Durable operation

Migration `0013_managed_storage_containment.sql` adds one fleet operation and
one row per snapshotted provider credential. D1 stores provider credential IDs,
which were already part of installation lifecycle state, but never an access
key secret or bearer token.

The start transaction:

1. verifies the displayed count against the distinct live credential set;
2. rejects duplicate provider IDs as an integrity error;
3. moves the fleet's separate containment state from `none` to `in_progress`;
4. snapshots current and staged rotation credentials;
5. records the fixed reason and export disposition; and
6. writes one replay-safe request audit event.

Each target receives a random provider-operation ID exactly once, before the
provider call. That ID is retained across every retry. A target progresses:

```text
pending → revoking → revoked
                 ↘ failed → revoking
```

At most ten targets advance in one operator request. Successful targets are
never called again. Failed targets remain visible with a bounded redacted
error. A `revoking` target older than 60 seconds is retryable: provider token
deletion treats not-found as success, so a process death or lost response after
the provider committed is reconciled safely with the same operation ID.

An installation's CMCP control token is disabled only after every provider
credential snapshotted for that installation is confirmed revoked. The fleet
becomes `contained` only after every target is confirmed. Partial containment
stays `in_progress` and cannot masquerade as complete.

## Operator evidence

The operator page shows:

- original provider-credential count;
- revoked and failed counts;
- each target's installation, active/pending kind, state, attempts, and
  redacted error; and
- a typed retry action for unfinished work.

Audit records cover the request, every provider success or failure attempt,
and one completion. There is no automatic recovery credential. Any future
recovery issuance must be a separate operation with its own audit record and
must not silently reuse “resume provisioning.”

## Failure matrix

| failure | durable result |
| --- | --- |
| delayed Analytics alert | no containment operation |
| cross-origin, non-operator, wrong fleet, or wrong count | no operation and no provider call |
| provisioning/delivery/rotation in flight | no operation and no provider call |
| duplicate credential ID in D1 | integrity conflict; no provider call |
| one provider rejection | other targets may complete; operation is visibly partial |
| provider committed, response lost | target is failed or left revoking; same-ID retry sees delete/not-found success |
| Worker dies after the D1 claim | stale `revoking` target becomes retryable after 60 seconds |
| two operator retries race | conditional D1 claim permits one provider call per attempt |
| CMCP outage during partial progress | D1 progress survives; serving was already affected only by credentials the provider revoked |
| CMCP outage after completion | no effect on already revoked provider credentials or bucket objects |
| completion response lost | replay sees `complete`; no successful target repeats |

The deterministic gate covers all of these state transitions except a real
CMCP outage itself, which is represented by destroying the request-local
executor and resuming from D1. It also covers a bounded 12-credential operation
across two requests and proves that a soft suspension cannot land in the
provider-success/local-registration gap.

## Rollout and recovery boundary

Before production deployment:

- trusted-main must pass against the exact public Cells commit;
- migration `0013` must apply before the Worker route;
- production must have no unexpected live managed fleet operation;
- the operator route must remain exact-allowlisted; and
- a signed-out request must reach authentication rather than the action.

No production probe should revoke a customer credential. The provider
primitive already has an idempotent not-found test; the containment coordinator
is tested against injected partial, ambiguous, and process-death failures.
The first real containment, if ever needed, is an incident operation and must
follow the runbook above with its actual evidence preserved.

There is deliberately no ordinary “undo.” Recovery may use the independent
read-only export path without restoring writes. Restoring managed writes
requires a separately designed credential re-enrollment operation; it must
never modify ownership or fencing state merely to recover CMCP access.
