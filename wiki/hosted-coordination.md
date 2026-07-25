# Hosted control channel and zero-config managed storage

**Status: design draft with one settled constraint, 2026-07-24.**

CMCP should use a hibernating Cloudflare Durable Object (DO) reached over
one long-lived WebSocket for deployment delivery and advisory presence. It must
**not** become the node-lease or fencing authority.

> **A DO or control-plane outage is an inconvenience, never a Cells serving
> outage.**

R2 remains authoritative for node leases, cell ownership, fencing epochs, LTX,
and deployments in hosted and standalone mode. Losing the WebSocket does not
self-fence a node; it pauses push delivery and presence, then reconnects with
backoff.

The product remains zero setup: authentication provisions a managed R2 bucket
and local credentials. The hosted service adds convenience without entering the
serving or correctness path.

## Current behavior

As of `cells` `ab938ade`:

1. `celld` loads a deployment from the configured bucket.
2. It acquires one `nodes/<node>.json` lease with a 10-second TTL.
3. It renews that lease approximately every four seconds for the lifetime of
   the process.
4. Renewal continues even when no Durable Object is instantiated or receiving
   traffic. It is one heartbeat per running node, not per cell.
5. A CMCP-connected node separately polls for deployment commands every
   two seconds.

Merely installing `celld` costs nothing. Waiting for the first deployment does
not acquire the node lease. A running node with a loaded deployment does,
whether or not any cell is active.

## Goals

1. **Zero storage setup.** First authentication provisions a managed bucket and
   credentials automatically.
2. **About $0.01/connected-node-month for the control channel.** This is not a
   total free-user COGS claim.
3. **No card at first run.** A bounded free user can reach a working deployment
   before making a billing decision.
4. **Control-plane independence.** Blocking DOs, the console, OAuth, D1, and
   deployment delivery does not interrupt serving or bucket fencing.
5. **Standalone completeness.** The open-source engine continues to serve,
   coordinate, deploy manually, and fire alarms with celld.dev blocked.
6. **Portable durable state.** Managed and standalone modes use the same
   ownership records, epochs, SQLite/LTX data, and deployment layout.

## Non-goals

- Proxying cell requests or customer code through Cloudflare.
- Using WebSocket presence as permission to take over a cell.
- Writing every presence message into DO SQLite.
- Treating `$0.01` as total free-tier COGS.
- Introducing a second lease authority.
- Solving hypothetical bucket cardinality before it is measured.

## One DO per fleet, never one global DO

The topology is:

```
Presence Worker
  ├── Fleet A DO ← nodes belonging to Fleet A
  ├── Fleet B DO ← nodes belonging to Fleet B
  └── Fleet C DO ← nodes belonging to Fleet C
```

A free fleet with one node has one mostly-hibernating DO with one WebSocket.
There is no fixed charge per DO; billing follows messages and active duration.
One global DO would be a single-threaded bottleneck and an unacceptable blast
radius.

Large fleets may later shard deterministically within the fleet. Separate fleet
DOs isolate application-level overload and bugs, although the Presence Worker
deployment and Cloudflare DO platform remain shared failure domains. That is
acceptable only because neither is authoritative.

## One WebSocket, two jobs

Each node opens one WebSocket carrying:

- deployment commands and completion acknowledgements;
- advisory node presence;
- later, bounded operational notices that genuinely require push delivery.

It is not a general telemetry stream. Cell metrics remain in the bucket or are
queried on demand.

Enrollment mints a signed presence capability. Steady-state authentication
should validate it without consulting OAuth or D1, but serving must continue
even if the entire presence service is unreachable.

## DO state and hibernation

The presence path must not write DO SQLite on every message:

- the accepted WebSocket is the live session;
- `serializeAttachment()` holds node identity and last-seen information across
  hibernation;
- application messages update advisory presence;
- protocol ping/pong may keep the transport alive without waking the DO;
- no WebSocket response extends the authoritative bucket lease.

Rare durable writes during enrollment or session establishment are acceptable.
Avoid `setInterval()` and other constructs that prevent hibernation.

## Failure behavior

| failure | behavior |
| --- | --- |
| console/OAuth/D1 unavailable | serving continues; enrollment and UI operations may fail |
| deployment service unavailable | current deployment continues |
| Presence Worker or fleet DO unavailable | serving and R2 leases continue; deploy push and presence pause |
| node loses only its WebSocket | serving continues; reconnect with bounded exponential backoff |
| R2 unavailable | the authoritative lease eventually fences the node |
| DO hibernates | WebSocket and attachment survive; no outage |
| presence deployment drops connections | nodes reconnect; current cells continue |
| broad Cloudflare outage | managed UI/push may fail; fleets continue if nodes and buckets remain reachable |

The presence channel fails open because it has no ownership authority. The
bucket lease continues to fail closed for ownership safety.

## Why DO cannot be authoritative

A node cannot distinguish "the DO platform is down" from "I am partitioned from
the DO." If the DO grants leases, the node has only two choices:

- self-fence on lost acknowledgements, making a DO incident a Cells outage; or
- continue serving, allowing another node to take ownership and risking split
  brain.

There is no clean third behavior. Cells chooses bucket authority and accepts
its operation cost rather than rebuilding the shared-fate failure it exists to
avoid.

The resulting trilemma is explicit. A hard failure cannot simultaneously have:

1. fast takeover;
2. no hosted availability dependency;
3. near-zero lease-renewal cost.

Bucket leases choose (1) and (2). DO remains useful because deployment push and
advisory presence do not need to decide ownership.

## Cost model

The comparison uses a 30-day month and the current effective four-second
interval: 648,000 events per continuously running node-month. These are
normalized marginal list-price calculations before shared included usage and
billing-unit rounding.

| mechanism | normalized monthly cost per connected node |
| --- | ---: |
| R2 conditional `PutObject` | `648,000 × $4.50/M = $2.916` |
| ordinary Worker HTTP request | `648,000 × $0.30/M = $0.194` |
| hibernating DO WebSocket requests | `648,000 / 20 × $0.15/M = $0.00486` |

At 128 MB, hibernating DO duration adds approximately:

```
$0.00104 × average handler milliseconds per node-month
```

A five-millisecond average handler therefore makes the control channel about
`$0.01004/connected-node-month`; sub-millisecond handling is about $0.006.
There must be no durable write on the presence-message path.

The existing two-second deployment poll is 1,296,000 Worker requests per
always-running node-month, or about $0.39 at marginal request pricing before
CPU. Replacing it with the WebSocket is independently worthwhile.

The one-cent number applies only to the control channel. R2 lease, storage,
LTX, read, and deployment costs remain additional.

## Making authoritative leases cheaper without DO

The current node lease begins too early and lives too long. A node needs an
authoritative lease while it owns cells, not merely because a deployment is
loaded.

Proposed lifecycle:

1. A running node with no owned cells has no node lease.
2. Before acquiring its first cell, it acquires the R2 node lease.
3. The lease remains while any cell is owned.
4. Short or zero free-tier ownership linger releases idle cells.
5. After the last cell is released, the node releases its node lease.

This preserves the same safety implementation in hosted and standalone mode.
It changes cost from "installed daemon × wall time" toward "active ownership ×
wall time." The free-tier economics should be based on measured active
node-hours after this change, not the current worst case.

## Managed bucket placement

The simplest and safest initial placement is **one physical R2 bucket per
fleet**:

- clean isolation;
- simple credentials;
- native per-fleet metrics;
- easy deletion and export;
- no prefix-scoping gateway or expiring credential dependency.

R2 currently documents a limit of 1,000,000 buckets per account and accepts
limit-increase requests. That is not an early design problem. One million active
managed fleets would mean the product is doing extraordinarily well and can
negotiate limits or add account placement then.

Do not weaken the first version with shared free-user buckets merely to avoid a
hypothetical ceiling. Still keep fleet identity separate from the bucket name
in control-plane data so placement is not needlessly hard-coded.

Source: [R2 limits](https://developers.cloudflare.com/r2/platform/limits/).

## Free-tier shape

A plausible no-card starting contract:

- one managed fleet;
- at least two active nodes, so the local cluster/failover demo is real;
- one automatically provisioned R2 bucket;
- a small storage and operation allowance;
- short or zero idle ownership linger;
- no uptime SLA;
- export and BYO-bucket migration always available;
- payment required for multiple nodes, larger quotas, or an SLA.

Hard R2 operation quotas remain unresolved. Direct credentials preserve an
independent data path but cannot enforce an exact operation budget. Short-lived
credentials or an S3 proxy improve enforcement while creating another hosted
dependency. The first beta can use per-fleet credentials, account verification,
anomaly detection, and asynchronous revocation; that is not sufficient for an
unbounded public launch.

The 2026-07-24 real-account probe measured one successful `PutObject` becoming
visible in Analytics after 66 seconds, but R2 publishes no aggregate S3
object-operation ceiling. The hard maximum is therefore not derivable while
the customer holds direct credentials. See [[managed-storage-abuse-bound]].

## Alternatives

**Authoritative DO leases — rejected.** They meet the one-cent target but make
Cloudflare availability part of Cells correctness and availability.

**Ordinary Worker heartbeats — rejected.** A stateless Worker cannot decide
shared liveness, and the WebSocket is already better for deployment push.

**Hybrid DO plus bucket lease — rejected as an authority model.** If the node
does not self-fence on DO loss, takeover must wait for bucket truth. If it does,
DO remains load-bearing. Advisory presence plus the normal bucket lease is not
a hybrid lease; it is the chosen design.

**Local object store — useful separately.** `celld --local` could provide
zero-account development while exercising the S3 client path. It is not managed
durable storage. MinIO is a poor new bundled dependency because its community
repository was archived in April 2026, is source-only, and is AGPL-3.0.

**Hosted MinIO per free user — rejected.** Per-user processes and disks cost
more than R2; a shared deployment recreates isolation, backup, quota, upgrade,
and shared-fate work.

## Validation gates

1. **Outage independence:** blocking the Presence Worker, every fleet DO, OAuth,
   D1, and the console does not stop serving, alarms, R2 renewal, or recovery.
2. **Safety separation:** presence cannot authorize acquisition, takeover,
   renewal, or fencing.
3. **Economics:** average presence handling below 5 ms with no durable
   per-message writes; measured projection at 1k and 10k connections.
4. **Hibernation:** attachments survive repeated hibernation and idle duration
   is not billed.
5. **Lazy lease safety:** no first-cell activation can occur before the R2 node
   lease succeeds; no lease is released while any cell remains owned.
6. **Reconnect storm:** presence deployment or regional failure does not affect
   the authoritative lease loop.
7. **Standalone isolation:** the same binary remains complete with every
   celld.dev route blocked.

## Recommended sequence

1. Replace two-second deployment polling with the hibernating WebSocket.
2. Add advisory presence and prove its failure has no serving effect.
3. Acquire the R2 node lease lazily on first cell ownership.
4. Release cell ownership after configurable linger, then release the node
   lease when no cells remain.
5. Measure active-node hours and real R2/DO costs.
6. Launch the no-card beta with one dedicated bucket per fleet and explicit
   quotas.

## Sources

- [Durable Objects pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/)
- [Durable Objects WebSocket hibernation](https://developers.cloudflare.com/durable-objects/best-practices/websockets/)
- [Workers pricing](https://developers.cloudflare.com/workers/platform/pricing/)
- [R2 pricing](https://developers.cloudflare.com/r2/pricing/)
- [R2 limits](https://developers.cloudflare.com/r2/platform/limits/)
