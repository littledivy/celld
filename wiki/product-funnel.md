# Managed product funnel

Status: implemented and deployed through the current usage-pressure proxy on
2026-07-25; the paid producer remains deliberately absent until paid managed
storage exists.

## Purpose

CMCP needs to know where the argument-free path stops working: whether an
installed binary reaches enrollment, whether the two-terminal demo happens,
and whether a fleet reaches a real deployment and durable cell. That evidence
must not turn product analytics into runtime machinery.

The funnel is therefore:

- private to CMCP;
- advisory and absent from standalone mode;
- outside every cell request path;
- unable to grant ownership, route traffic, fence a node, enforce an allowance,
  suspend storage, or bill a customer;
- bounded to one durable row per stage and subject.

`product_funnel_events` can grow by at most two rows per installation and five
rows per fleet. `INSERT OR IGNORE` makes reconnects, cumulative counter replay,
cron replay, duplicate deployments, Worker retries, and Durable Object
eviction safe.

## Stage definitions

| stage | subject | first durable observation | current status |
| --- | --- | --- | --- |
| `managed_start` | installation | an installed `celld` creates its first activation claim | shipped |
| `enrollment` | installation | credential handoff completes and the installation row is committed | shipped |
| `second_local_node` | fleet | two concurrent presence sessions share one installation ID | shipped |
| `first_deploy` | fleet | CMCP durably queues the first deployment | shipped |
| `first_durable_cell` | fleet | presence reports the first increase in the runtime's cumulative ownership-acquisition counter | shipped |
| `allowance_pressure` | fleet | delayed metering first crosses a configured Class A, Class B, or stored-byte alert threshold | shipped as a private-beta proxy |
| `paid` | fleet | a future billing system durably activates paid managed storage | schema-reserved; no producer |

The first stage is intentionally named `managed_start`, not `install`. A public
`curl | sh` download has no stable installation identity and tracking it would
add anonymous download telemetry to the release path. The first activation
claim is the earliest honest, correlatable evidence that the installed binary
ran in managed mode. The operator UI labels it “Managed start (install
proxy).”

The first two stages count installations; the remaining stages count fleets.
The dashboard exposes the unit and does not compute a misleading percentage
across the boundary. Enrollment can still be joined to managed start by
installation ID and to later events by fleet ID.

`allowance_pressure` is not yet evidence that a published free allowance was
exhausted. It is the current configured provider-usage alert proxy.
Unclassified R2 operations are excluded because they indicate an accounting
classification gap, not customer allowance pressure. When the actual free
allowance is defined, this producer must move to that exact policy boundary.

## Failure and performance boundary

Activation and deployment schedule their D1 event writes with the Worker's
`waitUntil`; their responses do not wait for analytics. Presence uses the
Durable Object's `waitUntil`, retries after an advisory write failure, and
keeps only one pending attempt per stage in memory. Metering records pressure
after its authoritative usage-alert batch; funnel failure is caught and cannot
make a completed usage window fail.

Every insertion failure emits one structured
`product_funnel_stage_record_failed` event with stage, subject, source, and a
bounded error. A newly inserted milestone emits
`product_funnel_stage_recorded`. Neither event contains tokens, bucket
credentials, code, request bodies, IP addresses, or customer URLs.

Presence messages already carried cumulative acquisition activity for the
operator dashboard. This change does not add a runtime counter, task, channel,
allocation, bucket operation, or request-path message. The second-node signal
is derived only while accepting the existing advisory control socket.

## Backfill

Migration `0015_product_funnel.sql` backfills only durable facts:

- managed starts from historical activation claims;
- enrollments from installations;
- first deploys from deployments;
- allowance pressure from classified usage alerts.

It does not infer the two-node demo or first durable cell from static database
state. Those milestones start accumulating after deployment. `paid` remains
empty until a real billing transition exists.

## Operator surface

The exact-allowlisted operator page displays every stage, its explicit subject
unit, count, and latest observation. Zero-count stages remain visible so the
missing paid producer and other gaps cannot disappear from the interface. The
surface is read-only and explicitly labels the data advisory.

## Verification

Focused tests prove:

- migration backfill includes only durable historical facts;
- stage insertion is first-observation-preserving and replay-safe;
- activation, credential handoff, deployment, same-installation concurrency,
  ownership acquisition, and classified usage alerts use the intended source;
- duplicate deployment and cumulative activity replay do not add rows;
- D1 analytics failure leaves an accepted deployment committed and successful;
- the operator summary preserves stage units, renders zeros, and exposes no
  storage secret.

Remaining work:

- replace the private-beta pressure proxy with the exact shipped free-allowance
  policy;
- emit `paid` only from a replay-safe, durable billing activation;
- define retention/export policy before using event-level data beyond the
  bounded operator totals.

## Production evidence

Migration `0015` was applied before Worker version
`21856803-a5eb-4450-9dff-5d8af33b65f7` deployed. The migration reported no
remaining work, `https://celld.dev/healthz` remained healthy, and a post-deploy
query showed the conservative historical backfill only: three managed starts,
one enrollment, and one first deploy.

Trusted private gate
[30153535501](https://github.com/denoland/celld.dev/actions/runs/30153535501)
passed private commit `e48d39d` against exact public commit `c2f051f`: 58
ordinary and 28 privileged control-plane tests, 47 public tests with one
ignore, 211 private runtime tests with two ignores, the complete three-mode
process and real-Litestream matrix, four lazy-corpus tests, and 300,000
ownership schedules plus 300,000 lazy snapshots and transitions with zero
violations. Native release build and publication correctly skipped because
the unchanged public commit was already on `edge`.
