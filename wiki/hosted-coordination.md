# Hosted coordination: hibernating liveness for zero-config Cells Cloud

**Status: design draft, 2026-07-24.** Cells Cloud may deliberately use a
different node-liveness backend from standalone `celld`: a hibernating
Cloudflare Durable Object (DO) reached over one long-lived WebSocket, instead
of renewing a node lease object in R2. The durable cell state, ownership
records, fencing epochs, and LTX layout remain in the bucket. Standalone and
BYO-bucket deployments retain bucket-native node leases and require no hosted
service.

The reason to consider the divergence is unusually strong:

- a person can install, authenticate, and run without creating or configuring
  a bucket;
- hosted liveness targets **about $0.01 per continuously connected free
  user-month**, versus about **$2.92** for the current R2 renewal cadence;
- the same WebSocket replaces the current two-second deployment-command poll;
- no card is required merely to evaluate the product.

The cost is also unusually clear: in hosted mode, loss of the coordinator can
eventually self-fence healthy nodes. This weakens two existing claims — "the
bucket is the only coordinator" and "the control plane cannot stop serving" —
for the managed product only. That trade must be made explicitly, tested as a
product contract, and never leak into standalone mode.

## Current behavior

As of `cells` `ab938ade`:

1. `celld` loads a deployment from the configured bucket.
2. It acquires one `nodes/<node>.json` lease with a 10-second TTL.
3. It renews that lease approximately every four seconds for the lifetime of
   the process.
4. Renewal continues even when no Durable Object is instantiated or receiving
   traffic. It is one heartbeat per running node, not per cell.
5. A Cells Cloud-connected node separately polls for deployment commands every
   two seconds.

Merely installing `celld` costs nothing. Waiting for the first deployment does
not acquire the node lease. A running node with a loaded deployment does,
whether or not any cell is active.

## Goals

1. **Zero storage setup.** First authentication provisions a managed bucket,
   credentials, and coordinator identity automatically.
2. **Approximately $0.01/connected-node-month for liveness.** This is a
   liveness target, not a claim that all storage and workload COGS fit in one
   cent.
3. **No card at first run.** A bounded free user can reach a working deployment
   before making a billing decision.
4. **Portable durable state.** Managed and standalone modes use the same cell
   ownership records, fencing epochs, SQLite/LTX data, and deployment layout.
5. **Standalone completeness.** The open-source engine continues to serve,
   coordinate, deploy manually, and fire alarms with celld.dev blocked.
6. **Named failure semantics.** Managed users must be told that their
   coordinator is hosted even though their runtime and state are not.

## Non-goals

- Making the hosted and standalone liveness implementations identical.
- Proxying cell requests or customer code through Cloudflare.
- Writing every heartbeat into DO SQLite.
- Treating `$0.01` as total free-tier COGS.
- Automatically failing between coordinator leases and bucket leases. An
  uncoordinated failover between authorities can create split brain.

## The cost model

The comparison below uses a 30-day month and the current effective four-second
renewal interval: 648,000 renewals per continuously running node-month. These
are normalized marginal list-price calculations before shared included usage
and billing-unit rounding.

| mechanism | normalized monthly cost per connected node | limitation |
| --- | ---: | --- |
| R2 conditional `PutObject` | `648,000 × $4.50/M = $2.916` | current authoritative lease |
| ordinary Worker HTTP ping | `648,000 × $0.30/M = $0.194` | still needs shared state |
| hibernating DO WebSocket | `648,000 / 20 × $0.15/M = $0.00486` request cost | duration added below |

DO WebSocket messages are billed at a 20:1 ratio. With the hibernation API,
waiting on an open connection does not accrue duration; only event handling
does. At 128 MB, duration adds approximately:

```
$0.00104 × average handler milliseconds per node-month
```

So an average five-millisecond heartbeat handler lands at approximately
`$0.00486 + $0.00518 = $0.01004` per continuously connected node-month.
A sub-millisecond handler is about $0.006. Ten milliseconds is about $0.015.
The design target is therefore **less than five milliseconds average active
duration per heartbeat, with no durable write on the heartbeat path**.

At 1,000 continuously connected nodes, the normalized R2 lease cost is about
$2,916/month. The DO request overage is about $4.71 after the one-million
included requests; at one to ten milliseconds of handling, total DO duration
and the $5 Workers minimum put the rough account bill around $10-15/month. This
is large enough to justify evaluating a different hosted architecture rather
than merely changing pricing.

The existing two-second deployment poll is itself 1,296,000 Worker requests per
always-running node-month, or about $0.39 at marginal request pricing before
CPU. Moving deployment delivery onto the same WebSocket is valuable even if
DO liveness is ultimately rejected.

Sources:

- [Durable Objects pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/)
- [Durable Objects WebSocket hibernation](https://developers.cloudflare.com/durable-objects/best-practices/websockets/)
- [Workers pricing](https://developers.cloudflare.com/workers/platform/pricing/)
- [R2 pricing](https://developers.cloudflare.com/r2/pricing/)

## Proposed hosted architecture

### Separate coordinator from the general control plane

Do not make the console application, OAuth, D1, or deployment UI the liveness
authority. Deploy a deliberately small **Coordinator Worker** at a separate
route and release cadence:

```
celld ──wss──> Coordinator Worker ──> Fleet Coordinator DO
  │
  └──────────> managed R2 bucket (state, ownership, LTX, deploys)
```

Enrollment through celld.dev provisions the bucket and mints a signed
coordinator capability. Steady-state coordinator authentication validates that
capability without consulting the console database. A console outage may block
new enrollment and deploy creation, but it does not have to drop existing
coordinator connections.

This does not remove Cloudflare as a shared failure domain. It narrows the
load-bearing component to one small service that can be changed rarely and
tested aggressively.

### One WebSocket, two jobs

Each running node opens one WebSocket that carries:

- node-lease heartbeats and acknowledgements;
- deployment commands and completion acknowledgements;
- later, bounded operational notices that genuinely need push delivery.

It is not a general telemetry stream. Cell metrics remain in the bucket or are
queried on demand.

Use one DO per fleet initially, then deterministic shards if connection count
or message rate requires it. Never use one global DO for all customers.

### DO state

The heartbeat path must not call DO SQLite:

- the accepted WebSocket is the live session;
- `serializeAttachment()` holds node identity, session generation, and
  last-seen information across hibernation;
- application heartbeat messages update ephemeral connection state and receive
  an acknowledgement;
- protocol ping/pong frames may keep the transport alive without waking the
  DO, but they do not replace application-level lease acknowledgements.

Durable writes are permitted on rare transitions such as session establishment
or coordinator-generation changes. At the current cadence, persisting every
heartbeat would add roughly 648,000 row writes per node-month and destroy the
one-cent target.

Avoid `setInterval()` and other constructs that prevent hibernation. Expiry is
evaluated when a heartbeat, reconnect, or takeover query wakes the DO; each
node independently self-fences when acknowledgements stop.

### Safety contract

The hosted coordinator replaces **node liveness**, not durable cell ownership:

1. The DO grants a node session with a monotonically fenced generation.
2. The node must receive a renewal acknowledgement within the TTL.
3. If it cannot, it self-fences and stops serving all owned cells.
4. `cells/<cell>/own.json` remains a bucket CAS record with its own epoch.
5. A peer may advance a cell's ownership epoch only after the coordinator says
   the prior node session expired.
6. The ownership epoch continues to fence the LTX/data path.

The coordinator cannot safely declare a disconnected node dead unless that
node is contractually required to stop. Therefore, making DO liveness
authoritative necessarily makes coordinator reachability an availability
dependency in hosted mode.

### Failure behavior

| failure | hosted behavior |
| --- | --- |
| console/OAuth/D1 unavailable | existing coordinator sessions and serving continue; enrollment/UI operations may fail |
| deployment service unavailable | current deployment continues |
| Coordinator Worker or fleet DO unavailable beyond TTL | affected nodes self-fence; serving stops until safe reconnection |
| node loses only its coordinator path | node self-fences even if R2 remains reachable |
| R2 unavailable | nodes eventually fence as they do in standalone mode; state and ownership cannot safely advance |
| DO hibernates | WebSockets and attachments survive; no outage and no idle duration charge |
| coordinator deploy/restart drops connections | nodes reconnect within TTL or self-fence; generation rules prevent stale sessions |
| broad Cloudflare outage | correlated managed-fleet outage is possible; standalone/BYO fleets are unaffected |

The coordinator should fail closed for ownership safety. "Continue serving and
hope the node is still unique" is not an available fallback.

## The unavoidable trilemma

For a hard node failure, Cells cannot simultaneously have:

1. fast ownership takeover;
2. no hosted availability dependency;
3. near-zero lease-renewal cost.

Bucket leases provide (1) and (2), but currently cost about $2.92/node-month.
An authoritative DO coordinator provides (1) and (3), but gives up (2).
A long bucket TTL plus advisory DO liveness provides (2) and (3), but cannot
safely transfer ownership until the bucket lease expires unless the old node
self-fences on DO loss — which returns to the hosted dependency.

This is a safety property, not an implementation inconvenience. A "hybrid"
design must say which authority wins during a partition; it cannot simply race
both.

## Managing the hosted/standalone divergence

The divergence is acceptable only if it is narrow and mechanically checked:

- one sans-I/O node-lease state machine with two transports/backends:
  `BucketNodeLease` and `CoordinatorNodeLease`;
- identical TTL, monotonic self-fence, ownership-epoch, and stale-writer
  invariants;
- the private deterministic simulator runs the same histories against both;
- differential tests compare acquire, renew, expiry, reconnect, takeover,
  clock movement, duplication, reordering, and coordinator restart;
- the bucket record and LTX formats remain identical;
- mode is explicit in configuration and bucket metadata;
- switching authorities requires a quiesced, CAS-recorded generation change.
  Never fall back automatically when a heartbeat endpoint is unreachable.

The coordinator client necessarily ships in the open-source `celld` binary.
The hosted server may remain private. A user leaving Cells Cloud can run the
same engine and data under bucket coordination after an explicit transition.

## Free-tier shape

A plausible no-card starting contract:

- one managed fleet;
- one active node;
- automatically provisioned R2 storage;
- a small storage and operation allowance;
- no uptime SLA;
- export and BYO-bucket migration always available;
- payment required for multiple nodes, larger storage/workload quotas, or an
  SLA.

The liveness COGS of a continuously connected free node targets one cent.
Actual R2 storage, LTX writes, reads, and deployment traffic are additional and
must have separate limits.

Hard R2 operation quotas remain unresolved. Direct credentials preserve an
independent data path but cannot enforce an exact per-token operation budget.
Short-lived credentials, or an S3 proxy, improve enforcement while creating
another hosted dependency. The first beta can use per-fleet scoped credentials,
account verification, anomaly detection, and asynchronous revocation; this is
not sufficient for an unbounded public launch.

## Alternatives considered

### Keep managed R2 node leases

Strongest parity and independence. It costs about $2.92 per continuously
running free node at the current TTL, plus the existing polling cost. Viable
for a trial or paid node; unattractive for an open-ended no-card tier.

### Ordinary Worker heartbeat requests

About 15 times cheaper than R2 writes, but a stateless Worker cannot itself
decide shared liveness. Adding a DO or persistent write brings back the real
design. A WebSocket is also better for deployment delivery.

### Hybrid DO plus infrequent bucket lease

Useful as an availability experiment or an audit trail, but not automatically
a safe fallback. If the node need not self-fence on DO loss, takeover must wait
for the bucket TTL. If it must self-fence, DO remains load-bearing. Mode changes
need a fenced protocol and are not a v1 requirement.

### Start a local object store

Good for `celld --local`: no account, cloud cost, or external dependency, while
still exercising the S3 client path. It is a single-machine development mode,
not managed durable storage. MinIO is a poor new bundled dependency because its
community repository was archived in April 2026, distribution is source-only,
and it is AGPL-3.0. An Apache-2.0 gateway such as VersityGW is worth testing,
but it must first pass Cells' conditional `PutObject` conformance suite.

### Host MinIO for each free user

Rejected as the default. Per-user processes and disks cost more than R2;
multi-tenant MinIO recreates quota, isolation, backup, upgrade, and shared-fate
work; either form adds a storage service we must operate. It does not solve the
control-plane dependency better than direct managed R2.

## Validation gates

Do not switch hosted fencing authority until all are green:

1. **Economics:** average active heartbeat duration below 5 ms at representative
   connection density; no durable heartbeat writes; measured bill projection
   at 1k and 10k connected nodes.
2. **Hibernation:** prove idle duration is not billed and attachments survive
   repeated hibernation.
3. **Safety:** deterministic partition/reconnect/restart histories produce no
   dual owner or stale LTX writer.
4. **Availability:** console, OAuth, and D1 can be blocked without affecting an
   established coordinator session.
5. **Honest failure:** blocking the Coordinator Worker causes hosted nodes to
   self-fence within the documented bound.
6. **Standalone isolation:** blocking all celld.dev and Cloudflare coordinator
   routes has no effect on a bucket-mode fleet.
7. **Portability:** a managed fleet can quiesce, change coordination generation,
   and restart under bucket leases without rewriting cell state.
8. **Reconnect storm:** coordinator deploy and regional failure do not overload
   one fleet DO or cause unsafe session resurrection.

## Recommended sequence

1. Replace the two-second deployment poll with a hibernating WebSocket. Keep
   R2 node leases authoritative.
2. Add DO liveness in shadow mode and compare its observations with bucket
   lease truth under injected failures.
3. Extract and conformance-test the common node-lease state machine.
4. Measure real DO request, duration, hibernation, and reconnect behavior.
5. Enable coordinator-authoritative leases for an opt-in free beta only after
   the validation gates pass.
6. Revisit whether paid managed fleets use the coordinator, bucket leases, or
   offer both as an explicit reliability/cost choice.

## Provisional recommendation

The economics are strong enough that hosted coordinator leases should be built
and tested. The divergence is probably worth accepting for a zero-configuration
free tier, provided it remains a narrow node-liveness backend difference and
the failure model is stated plainly.

The next implementation step is the WebSocket deployment channel plus shadow
liveness. It yields an immediate polling-cost improvement without changing
fencing authority, and produces the measurements needed for the real decision.
