# Cells Managed Control Plane (CMCP)

**Status: working product and architecture plan, 2026-07-24.**

CMCP is the optional hosted convenience layer at `celld.dev/control`. The user
runs the open-source `celld` engine on their own machine. CMCP authenticates the
operator, provisions an optional managed R2 bucket, delivers deployments, and
shows fleet presence. It does not run customer code and is not required for an
already-enrolled fleet to serve.

The intended first experience is:

```sh
curl -fsSL https://celld.dev/install.sh | sh
celld
```

After the first process opens a browser link and enrollment is approved, a
second terminal needs no new flags or approval:

```sh
# terminal 1
celld

# terminal 2
celld
```

Both processes join the same managed fleet on distinct loopback ports. Requests
through the non-owner proxy to the owner. If the owner exits, the survivor does
not steal a still-live lease: it reports the owner as unreachable, waits for
lease expiry, advances the fencing epoch, restores committed SQLite state, and
then serves.

`celld` with no arguments is the natural entrypoint. On a machine without
configuration it prints:

```text
To connect this celld instance to a managed fleet, open:

  https://celld.dev/control/auth/<one-time-code>

Or run without the Managed Control Plane:

  celld --no-control-plane --bucket s3://your-bucket --script your-worker
```

Opening the link authenticates the operator, creates or selects a managed
fleet, provisions its R2 bucket when necessary, and returns configuration to
the waiting process. The user does not need to understand S3 before seeing
Cells work.

## Terminology

- **CMCP**: Cells Managed Control Plane, the closed hosted service at
  `celld.dev/control`.
- **Managed fleet**: a fleet enrolled in CMCP. Its compute still runs on the
  user's machines.
- **Managed bucket**: an R2 bucket in the CMCP Cloudflare account, provisioned
  and billed by CMCP.
- **Standalone fleet**: `celld` using an operator-supplied S3-compatible bucket
  with CMCP disabled.
- **BYO bucket**: an operator-supplied bucket used with or without CMCP.

"Cells Cloud" is retired terminology. Internal design documents may use the
compact **CMCP** name; public website and CLI copy should say **Managed Control
Plane**, which is immediately understandable without expanding an acronym. It
is deliberately called a control plane because it does not host the user's
execution plane.

## Why default startup offers CMCP

The bucket is the largest first-run obstacle. A new user probably has neither:

- an S3-compatible bucket;
- an endpoint, access key, and secret;
- knowledge of the conditional-write requirements;
- a deployment already arranged under the Cells bucket layout.

Making them solve those before `celld` starts optimizes for an experienced
production operator at the expense of everyone evaluating the project. CMCP
can remove that setup without taking over their compute.

The default remains honest because the alternative is printed alongside the
authentication link, the installer never starts the daemon, and the
open-source mode is complete rather than a crippled trial.

## CLI contract

### Installation

The installer only selects, verifies, and atomically installs a native binary:

```sh
curl -fsSL https://celld.dev/install.sh | sh
```

It does not enroll or execute `celld`. Installation and startup remain separate
operations.

### First managed start

`celld` with no arguments:

1. reserves the first free loopback listener in a bounded range beginning at
   `127.0.0.1:8080`, before enrollment, bucket, replication, or lease work;
2. looks for the local machine/user installation enrollment;
3. if absent, coordinates through a short-lived local enrollment lock so
   concurrent processes share one device claim;
4. prints the `/control/auth/<code>` URL and standalone command;
5. waits for browser approval;
6. receives fleet, environment, bucket, endpoint, and installation-scoped
   credentials;
7. writes the managed installation record with owner-only permissions;
8. creates a fresh random node-session identity and local runtime directory;
9. validates bucket access, then waits for or loads the first deployment;
10. starts replication and the authoritative lease lifecycle;
11. starts advisory CMCP presence/deployment delivery and serves.

The browser should let an authenticated user select an existing fleet or create
one. A free account receives one fleet and one managed bucket by default.

If two terminals run `celld` before enrollment finishes, one process creates
the claim and the other displays the same URL and waits. They require one
browser approval and then continue as two nodes.

### Subsequent managed starts

Every argument-free `celld` reads the same installation enrollment, binds the
next loopback port, generates a unique random node-session ID, derives a
separate local runtime directory, and starts directly against R2. Processes
owned by the same local OS user may share the installation credential; node
leases and CMCP presence use their distinct node-session IDs.

It must not require CMCP to answer before loading the current deployment or
acquiring its authoritative bucket lease. The presence and deployment-push
connection starts in parallel and reconnects with bounded exponential backoff.

This automatic port behavior is limited to zero-argument, loopback-only local
mode. An explicit `--listen` is the production contract: it requests one stable
address and fails on conflict rather than silently selecting another port. If
the bounded local range is exhausted, zero-argument mode also fails clearly.

### Managed Control Plane with a BYO bucket

An operator who wants CMCP management without Cells-owned storage starts with:

```sh
celld --bucket s3://your-bucket \
  --endpoint https://objects.example.com \
  --region us-west-2
```

`--endpoint` is omitted for AWS S3. This remains a managed fleet: enrollment,
presence, deployment delivery, and the dashboard use CMCP. The bucket itself
is customer-owned, and `celld` uses the standard AWS credential chain exactly
as standalone mode does. The enrollment request contains only the bucket
descriptor; access keys, secrets, session tokens, profiles, and workload-role
credentials never go to CMCP.

The owner-only installation record saves the CMCP token and normalized bucket
descriptor so later bare `celld` starts can reuse the fleet. It does not save a
BYO bucket secret. Cached starts validate and serve directly from the bucket
when CMCP is unavailable. A different bucket or storage origin is rejected;
moving data is an explicit migration rather than a side effect of enrollment
or `--force`. See [[cmcp-byo-storage]].

### Standalone start

The minimum intended surface is:

```sh
celld --no-control-plane \
  --bucket s3://your-bucket \
  --script your-worker
```

For AWS S3, region and credentials should come from the standard AWS credential
chain. Other S3-compatible stores additionally need an endpoint, expressed by
the explicit `--endpoint` option:

```sh
celld --no-control-plane \
  --bucket s3://your-bucket \
  --endpoint https://objects.example.com \
  --script your-worker
```

Standalone flags are not automatically saved into a general celld
configuration file. `--script NAME` selects the bucket deployment. Environment
variables remain compatibility inputs, not the intended first-run interface.
Missing bucket, credentials, or deploy
configuration must produce one specific startup error rather than a retry
loop.

## Enrollment and bucket provisioning

The browser approval transaction should:

1. consume the one-time device claim;
2. identify or create the user's fleet and environment;
3. create an opaque R2 bucket for a new managed fleet;
4. create a long-lived R2 API token scoped to object read/write for that bucket
   and this enrolled installation;
5. derive the S3 access-key ID and secret from the token response;
6. durably stage the one-time credential inside the isolated operation object
   and return the same handoff on every ambiguous-response retry;
7. have `celld` atomically save the owner-only installation record, then
   acknowledge the handoff;
8. erase the staged secret after acknowledgement, while retaining only token
   identity for rotation and revocation;
9. revoke a staged credential after a bounded delay only when D1 proves that
   `celld` never began delivery;
10. mark the installation enrolled.

Provisioning is restricted to an operator allowlist until usage accounting and
abuse limits are implemented. The isolated provisioner serializes each
installation operation through a Durable Object so simultaneous claim polls
cannot both create credentials. It also provides the short-lived durable
handoff required because the provider discloses a new token secret only once.
The secret is never written to D1 or logs. This object is only a
control-plane enrollment mechanism. Bucket state, runtime leases, ownership,
fencing, and serving never consult it.

Credential delivery has an unavoidable ambiguous-response boundary. D1
atomically races the first agent delivery attempt against abandoned-provision
cleanup. If cleanup wins, the provisioner revokes the staged credential and
the claim can no longer be consumed. If delivery wins, CMCP must assume the
response may have reached `celld` and been saved even when its acknowledgement
was lost. No timer may revoke that credential after delivery starts. Repeated
polls return the same handoff, and explicit rotation, installation revocation,
or disconnect performs any later cleanup. This conservative leak boundary is
preferable to turning an acknowledgement-path failure into a fleet outage.

The bucket belongs to the fleet; storage credentials belong to enrolled
installations. Processes owned by one local OS user share that installation
credential but use independent random node IDs and leases. A different physical
machine enrolls as another installation and receives a distinct credential, so
CMCP never needs to retain or redisclose the first machine's secret.

R2 supports API-created, bucket-scoped tokens that remain valid until revoked.
That is preferable to temporary credentials, whose maximum lifetime is seven
days: periodic credential refresh would turn CMCP availability into a storage
dependency. Temporary credentials are appropriate for the separate
destination-neutral export workflow: they are bucket-scoped,
`object-read-only`, include a standard S3 session token, and expire
automatically after the bounded copy window. See [[managed-storage-export]].

The provisioning service necessarily has a highly privileged Cloudflare token
capable of creating buckets and scoped tokens. Isolate it from the console
Worker, give it no public route, audit every call, and keep the token out of D1.
Compromise of this provisioner is a fleet-wide security event even though CMCP
is absent from normal storage traffic.

The waiting process must treat returned storage credentials like a password:
owner-only file permissions, no log output, atomic replacement during
rotation, and an explicit disconnect/revoke operation. A local lock serializes
enrollment and credential rotation only; it is not held for the runtime
lifetime and does not prevent multiple local nodes.

Credential rotation is two-phase. The dashboard stages one replacement while
the existing storage and CMCP credentials remain valid. After all processes
sharing the installation are stopped, `celld credentials refresh` fetches the
replacement, atomically saves both the replacement and a rollback copy, then
acknowledges it. Only that acknowledgement revokes the old provider
credential. A lost acknowledgement is retryable from the saved marker; CMCP
accepts both control tokens until finalization. `celld disconnect --yes`
revokes the current and any staged provider credential before recoverably
archiving the local installation record. Revoking one installation does not
affect other installations in the fleet.

For BYO fleets, provider credential creation, rotation, revocation, metering,
suspension, containment, and temporary export remain customer operations.
Revoking a CMCP installation revokes only its control credential. It neither
contacts the bucket provider nor changes the standard AWS credential chain.

A fleet soft suspension is a separate, reversible CMCP provisioning hold. It
blocks creation of new managed credentials but leaves every current bucket
credential and the bucket-backed runtime unchanged. It cannot race an active
provisioning operation or rotation, and delayed usage alerts never apply it
automatically. Fleet-wide provider revocation is a hard containment event with
serving and recovery consequences. Its separate coordinator snapshots every
registered provider credential, persists per-credential retry progress, and
cannot be entered automatically from delayed Analytics. See
[[managed-storage-containment]] and [[managed-storage-suspension]].

Sources:

- [R2 authentication and API-created bucket-scoped tokens](https://developers.cloudflare.com/r2/api/tokens/)
- [R2 bucket creation API](https://developers.cloudflare.com/api/resources/r2/subresources/buckets/methods/create/)

## Steady-state architecture

```text
                         optional management
celld node A ──wss─────> celld.dev/control ──> one presence DO per fleet
celld node B ──wss─────>         │
  │                              │
  │                      authoritative state and coordination
  └────────────────────> fleet R2 bucket <────┘
                           ├── deploy pointers/modules
                           ├── node safety leases
                           ├── cell ownership + epochs
                           └── SQLite/LTX data
```

The CMCP connection carries:

- deployment commands and completion acknowledgements;
- advisory membership/presence for the console and fast peer discovery;
- bounded operational notices that genuinely require push delivery.

It is not a general telemetry stream and cannot authorize ownership changes.

There is one presence DO per fleet, never one DO for all customers. A global DO
would be a single-threaded bottleneck and a catastrophic blast radius. DO
hibernation makes many mostly-idle fleet objects economical because open
connections do not accrue idle duration.

## Network reachability and home nodes

The bucket provides discovery and authority, not network connectivity. When a
request reaches a node that does not own the target cell, that node must proxy
to the owner address recorded in the bucket. Multi-node fleets therefore
require nodes to reach one another.

This does not prevent running `celld` at home:

- one home node works for callers on the same machine or LAN;
- a remote caller needs an operator-provided ingress path;
- multiple nodes behind NAT need a shared routable network such as Tailscale,
  WireGuard, or a VPC;
- the node advertises its address on that network, not its unroutable LAN
  address.

Two nodes on one home machine are the simplest multi-node demo. The target CLI
is intentionally:

```sh
celld # terminal 1
celld # terminal 2
```

Node A binds `127.0.0.1:8080`; node B atomically discovers that port is occupied
and binds `127.0.0.1:8081`. They share the installation enrollment and fleet
bucket while receiving distinct node-session IDs, leases, CMCP presence
sessions, and local runtime directories. Loopback is reachable between the two
processes, so NAT is irrelevant.

The demo should prove three things:

1. request a new cell through port 8080; node A becomes the owner;
2. request the same cell through port 8081; node B proxies to node A;
3. stop node A, wait for its authoritative lease to expire, and request
   through port 8081; node B restores the cell and preserves committed state.

For two physical machines on the same home LAN, use their LAN addresses instead
of loopback and allow the celld port through the host firewall. For machines on
different NATed networks, use their Tailscale/WireGuard addresses.

Use the node-session ID shown on the Managed Control Plane Nodes page to verify
the entire path without joining or changing ownership:

```sh
# Existing managed enrollment.
celld diagnose --peer node_0123456789abcdef

# Standalone/BYO bucket. AWS credentials use the normal credential chain.
celld diagnose --no-control-plane --bucket s3://your-bucket \
  --listen 127.0.0.1:0 --peer node_0123456789abcdef
```

The command temporarily binds the requested listener, validates the advertised
address and bucket, reads the peer's live node lease, then sends a fresh direct
challenge to the lease address. Each running node publishes an ephemeral
Ed25519 public key in its authoritative lease and signs a domain-separated
response. A valid signature proves that the process reached directly is the
node authorized by that lease; CMCP presence alone never produces a successful
peer result. The diagnostic performs no lease or ownership write. An idle node
with lazy leases has no authoritative lease to probe until it activates a cell.

Lazy mode acquires the node lease before it attempts cell ownership. A failed
lease acquisition therefore cannot create or serve a cell. The lease remains
live while a request is in flight, an alarm is due within the stay-resident
threshold, restore/replication is active, or the host holds a WebSocket; an
alarm-bearing cell past that threshold hibernates behind a durable wake
entry, and its wake reacquires the lease ([[alarms]]). After the final cell
is durably hibernated and the configured linger ends, renewal stops. A later
activation reacquires the node lease and restores the cell under a fresh
fencing epoch.
Loss of lease storage while idle does not stop stateless serving; loss while
owning a cell triggers the normal monotonic self-fence.

`CELLS_LAZY_NODE_LEASE=shadow` runs the same lifecycle observation without
changing authority. The continuous node lease keeps renewing while the
process is idle; shadow mode emits at most one proposed release for that idle
lifecycle, resets after a new activation, and never executes the proposal.
`CELLS_LAZY_NODE_LEASE=on` remains experimental until the shadow corpus and
soak gates pass.

When lazy mode is explicitly enabled, managed operation defaults to zero
ownership linger: the final durable hibernation releases the lifecycle
immediately and an idle released process performs no periodic node-lease read
or write. Standalone mode defaults linger to one lease TTL to avoid surprising
operators with extra reacquisition churn. `CELLS_LEASE_LINGER_MS` overrides
either policy. This default does not enable lazy mode; continuous leasing
remains the rollout baseline.

The private release gate replays a versioned lazy-lease decision corpus and
then runs seeded fuzzing over both arbitrary decision snapshots and stateful
lifecycle transitions. The lifecycle model covers activation, commit/abort,
hibernation, renewal success/error/takeover, release, restart, and fencing; it
asserts that shadow mode cannot change authority and that no serving lifecycle
can exist without a lease. This is deliberately complementary evidence. The
real-process matrix proves the wiring and replicated-state path, while the
model explores deterministic interleavings cheaply. Neither is a substitute
for a bounded canary soak, and lazy mode remains off by default until every
observed disagreement is triaged into the committed corpus.

The outbound CMCP WebSocket works through ordinary NAT, but **CMCP presence is
not NAT traversal**. Seeing a node in the console does not prove another node
can dial it. CMCP must label those states separately.

CMCP should not silently relay cell traffic or provide a default tunnel. That
would put it on the data path, couple fleet availability to celld.dev, create
bandwidth and abuse exposure, and contradict the standalone architecture. A
future opt-in tunnel could be a separately named convenience with an explicit
availability boundary; it is not part of this plan.

For the first release:

- standalone and managed docs state the private-network requirement;
- zero-argument mode selects and prints a safe loopback port;
- `--listen` and `--advertise` remain explicit, stable production controls;
- a diagnostic command checks advertised-address and peer reachability;
- an unreachable owner yields a typed routing failure and never an ownership
  steal.

See [[adding-nodes]] for the complete routing and Tailscale/WireGuard topology.

## Membership, discovery, and authoritative leases

Three concepts must not be collapsed:

1. **Presence/discovery:** which nodes recently reached CMCP and what addresses
   they advertise.
2. **Node safety lease:** the bucket record whose expiry permits takeover and
   whose loss self-fences a node.
3. **Cell ownership:** the bucket CAS record and fencing epoch for one cell.

CMCP can cheaply handle high-frequency presence. It cannot become the safety
lease. A node cannot distinguish "the DO service is down" from "I am partitioned
from the DO"; self-fencing on lost DO acknowledgements would turn a Cloudflare
incident into a fleet outage, while failing open would permit split brain.

Therefore:

- loss of CMCP never self-fences a node;
- CMCP absence never authorizes takeover;
- the console labels presence as advisory, distinct from bucket-lease health;
- cached peer addresses remain usable during an outage;
- new discovery can fall back to the bucket;
- ownership and data fencing continue to use the bucket in every mode.

The fleet socket also carries cumulative advisory activity counters for cell
acquisition, cross-node proxying, expired-owner takeover, restore, and fencing
epoch advancement. These are fixed atomics sampled by the existing heartbeat,
not per-event messages or tasks. The per-fleet presence DO emits only monotonic
deltas into a bounded current-window activity stream and adds disconnect
observations when a socket closes. Duplicate, reordered, delayed, or missing
reports are harmless. The dashboard labels every entry advisory, and there is
no activity-stream action that can acquire ownership, advance an epoch, or
trigger failover.

Presence can be canaried against bucket truth without granting it authority.
With `CELLS_PRESENCE_SHADOW=on`, each connected node's existing presence
heartbeat independently reads `nodes/<node-session>.json` and reports whether
the record is live, expired, missing, or unavailable. The per-fleet presence DO
compares that record's node identity and advertised address with the presence
hint. Nodes shows **agree**, **disagree**, or **comparison unavailable**, and a
transition into disagreement adds one bounded advisory activity event.

Nothing consumes the comparison as an instruction. Agreement cannot renew a
lease or authorize service; disagreement cannot fence a node, redirect a
request, or permit takeover. A bucket-read failure leaves the comparison
indeterminate and cannot fail the presence socket. The switch is off by
default and adds one R2 Class B read per connected heartbeat while enabled, so
it is a bounded rollout diagnostic rather than the steady-state free-tier
design.

This means the presence endpoint does not by itself remove authoritative R2
lease cost. The safe cost optimizations are:

1. acquire the node lease only before owning the first cell;
2. release it after the last owned cell is released;
3. use short or zero ownership linger for the free tier;
4. consider a longer bucket TTL only with an explicitly accepted failover
   bound;
5. measure active ownership hours rather than charging every installed daemon.

The current ten-second TTL renews about every four seconds: roughly 648,000 R2
Class A operations or `$2.92` per continuously active node-month at marginal
list price. That is expensive for an open-ended free node, though modest for a
paid production node. The hibernating WebSocket control channel is roughly
`$0.01/connected-node-month`, but it is an additional advisory channel rather
than a substitute lease.

See [[hosted-coordination]] and [[object-storage-cas]] for the detailed cost and
fencing analysis.

## CMCP outage contract

An outage after enrollment has this behavior:

- existing HTTP/WebSocket cell traffic continues;
- R2 node leases continue renewing;
- SQLite/LTX storage and alarms continue;
- current deployments remain loaded;
- cached topology remains available;
- deployment push, new enrollment, and live console presence pause;
- nodes reconnect to CMCP without restarting when it returns.

A cold process restart during a CMCP outage must also work from cached bucket
credentials and the deployment pointer in R2. This is stronger than merely
keeping an already-running process alive.

Each node's local runtime directory is exclusively locked while its process is
alive. After a process dies and its authoritative lease expires, a different
node-session may acquire the next cell epoch and recover the newest prior local
SQLite epoch from an unlocked sibling directory. Recovery uses SQLite's backup
API, so committed WAL state is included, and never reads a directory whose
lock says another local process may still write it. This same-host path closes
the remote-replication window for process death; host loss still depends on
the latest completed Litestream replication.

Remote restore discovery fails closed. An R2 listing or pagination error
aborts activation; it is never interpreted as “no prior database,” because
opening a fresh cell on an ambiguous listing would silently discard state.

If CMCP presence is unavailable, failover correctness still follows bucket
lease expiry. Discovery may be slower and the console stale, but serving is not
coupled to celld.dev.

The only unavoidable exceptions are first enrollment and management actions:
CMCP cannot provision a new managed bucket or create a new deployment while it
is unavailable. The CLI should say so clearly and print the standalone command.

## One bucket per managed fleet

R2 has no per-bucket price. Charges are storage and operations. Cloudflare
currently allows 1,000,000 buckets per account and accepts requests to raise
limits.

Provision one physical bucket per managed fleet:

- strongest isolation;
- one bucket-scoped credential;
- clean deletion and export;
- native per-fleet storage and operation analytics;
- simpler billing and incident containment.

Do not pool free users into prefix-based virtual buckets merely to avoid a
hypothetical million-fleet limit. If CMCP reaches one million active managed
fleets, provider negotiation or multiple account placements is ordinary scale
engineering and a very good problem to have.

Keep `fleet_id`, bucket name, and Cloudflare account ID separate in the CMCP
schema so later placement is possible without changing the public fleet
identity.

Sources:

- [R2 limits](https://developers.cloudflare.com/r2/platform/limits/)
- [R2 pricing](https://developers.cloudflare.com/r2/pricing/)

## Free managed R2

The free tier is an onboarding product, not an unlimited storage subsidy:

- one managed fleet;
- at least two active nodes so the zero-argument cluster/failover demo works;
- one managed Standard-class R2 bucket;
- a small storage allowance;
- bounded Class A and Class B operation allowances;
- short or zero default ownership linger;
- no uptime SLA;
- export and BYO-bucket migration available.

R2's free allowance is account-wide, not repeated per bucket. The CMCP product
must impose its own per-fleet allowance regardless of whether Cloudflare
happens to invoice the underlying usage.

Direct bucket credentials preserve outage independence but prevent perfect
real-time spend enforcement. R2 analytics arrive after the requests occur.
Initial abuse controls are account verification, one free fleet, anomaly
detection, delayed suspension/revocation, and conservative allowances. An
unbounded public free tier needs a quantified maximum abuse window before
launch.

The first real-account lag probe observed a uniquely named `PutObject` in R2
Analytics after 66 seconds. That proves the ingestion path is useful, not that
66 seconds is a bound. More importantly, R2 publishes no aggregate
high-throughput S3 object-operation limit, and a customer holding direct
credentials can bypass `celld`. Delayed Analytics therefore cannot produce a
hard per-user liability ceiling. [[managed-storage-abuse-bound]] records the
constraint and options. Automatic managed storage must remain allowlisted
until checkpoint E chooses recoverable billing, customer-owned R2, or a
provider-enforced hard quota. A synchronous DO/D1 quota gateway is rejected as
the default because its outage would become a Cells storage outage.

The private beta has a separate cohort exposure bound. Google login accepts
only verified email, the schema permits one fleet per user, and an atomic D1
admission record is required before fleet or bucket creation. The initial
operator cap is 25 fleets and existing admitted fleets survive a later lower
cap. This prevents a configuration mistake such as a wildcard allowlist from
silently provisioning an unlimited cohort; it does not pretend to limit what a
single direct R2 credential can spend.

The hourly ledger also creates deterministic, replay-safe beta alerts for
Class A above 10,000/hour, Class B above 100,000/hour, observed storage above
1 GB, and any operation type the classifier does not recognize. Re-fetching a
provider window updates the same alert ID and preserves acknowledgement state.
These thresholds are deliberately early operational signals, not a published
allowance and not an automatic suspension rule.

## Paid CMCP with managed R2

Paid users should have two choices:

1. **CMCP + BYO bucket:** pay only for the managed control-plane product.
2. **CMCP + managed R2:** CMCP provisions, meters, supports, and bills the
   bucket.

Managed R2 is valuable even for sophisticated users because it deletes setup,
credential, compatibility, and billing work. It also creates operational
responsibility that should not be hidden.

Cloudflare exposes per-bucket operation and storage analytics through its
GraphQL API:

- `r2OperationsAdaptiveGroups` for operation counts by bucket and action;
- `r2StorageAdaptiveGroups` for stored data by bucket.

CMCP should ingest these into an idempotent usage ledger:

1. query closed time windows account-wide, grouped by bucket, so fleet count
   does not multiply provider requests;
2. persist the source window, dimensions, values, and query watermark;
3. make re-fetching a window idempotent;
4. expose the same ledger to the customer;
5. use it for delayed free-allowance enforcement and anomaly detection;
6. reconcile it against a provider billing source before using it to charge
   customers.

Cloudflare explicitly says GraphQL Analytics measures overall observed
consumption and is not the provider's billing-usage source. It can include
traffic that the invoice excludes. CMCP therefore must not silently turn these
groups into customer charges. Paid managed R2 needs either a supported billing
usage source or a separately defined, customer-visible Cells usage metric with
an accuracy envelope and invoice reconciliation. Until that gate exists, this
ledger is operational metering, not billing authority.

The first collector implementation runs hourly, queries the last 12 closed
hourly windows, preserves raw action/status groups, and replaces each
fleet/window transactionally. Unknown action types remain unclassified rather
than becoming free. It rejects malformed or possibly truncated 10,000-group
responses and records partial runs visibly. A durable cursor backfills old
closed windows in bounded batches while the rolling lookback refreshes delayed
recent data; only contiguous success advances it. The two R2 datasets retain
31 days of history. Real-account schema/lag measurement and invoice comparison
remain open gates.

The customer Storage screen reads this ledger directly. It shows the fleet
bucket status and endpoint, the latest provider-observed bytes and object
count, and trailing-30-day Class A, Class B, free, and unclassified operation
totals with the sample timestamp. The page labels Analytics as delayed
operational estimation rather than billing authority. Until the product has
enforced limits and a tested live migration path, the allowance and BYO-cutover
sections remain visibly planned; they do not imply a limit, price, or safe
migration guarantee. The Storage page now starts a separate one-time read-only
export handoff. Its ordinary view model still contains no bucket credential;
the secret-bearing response is owner-only, no-store, and staged outside D1.
See [[managed-storage-export]].

Exact pass-through billing is not clean. Cloudflare's free tier and million-unit
rounding apply at account scope, while customers are isolated by bucket. CMCP
should publish its own simple rates and included allowance, then absorb
account-level free-tier and rounding variance. Trying to allocate each dollar
of the provider invoice exactly will make the product confusing and brittle.

Recommended billable dimensions:

- average GB-month of Standard storage;
- Class A operations;
- Class B operations;
- an explicit CMCP managed-storage base price or margin.

Deletes and Internet egress are currently free in R2 Standard, but pricing code
must version its rate card instead of assuming provider rates never change.
Usage collection should continue catching up after a CMCP outage; it is not on
the storage path.

Per-bucket analytics make one bucket per fleet especially useful. The remaining
hard parts are:

- analytics delay and the maximum spend before suspension;
- storage measurement and month-boundary reconciliation;
- token rotation and account migration;
- delinquent-account read/export policy;
- clearly separating R2 charges from the CMCP subscription.

Sources:
[R2 metrics and analytics](https://developers.cloudflare.com/r2/platform/metrics-analytics/)
and the
[GraphQL Analytics API billing limitation](https://developers.cloudflare.com/analytics/graphql-api/).

## Failure matrix

| failure | required result |
| --- | --- |
| installer download fails | no partial binary replaces the previous version |
| browser claim expires | process prints a fresh-start instruction; no daemon starts accidentally |
| CMCP unavailable before first enrollment | no bucket is provisioned; standalone command remains available |
| CMCP unavailable after enrollment | serving, alarms, leases, storage, and restart from cached config continue |
| fleet presence DO unavailable | presence/deploy push stale; bucket operation unaffected |
| D1/OAuth/console unavailable | established fleets continue; new management operations fail |
| managed R2 unavailable | same self-fencing and degraded behavior as standalone bucket loss |
| local credential file missing | fail once with a credential/configuration error |
| two processes start before enrollment finishes | share one browser claim, then continue as distinct nodes |
| second zero-argument process starts after enrollment | bind the next loopback port and use a distinct node-session identity |
| explicit production listen address is occupied | fail before bucket, lease, or CMCP side effects |
| bucket credential revoked | storage fails visibly; CMCP outage fallback must not mask it |
| usage collector unavailable | serving continues; closed windows are backfilled later |
| standalone with celld.dev blocked | complete production behavior remains available |
| owner node is behind unreachable NAT | caller gets a typed routing failure; ownership is unchanged |

## Test contract

Both paths must run continuously, not rely on manual validation.

### Shared runtime contract

Run the same ownership, fencing, alarm, replication, crash-recovery, and
Workerd-derived behavior tests against:

- a CMCP-provisioned R2 configuration;
- a standalone/BYO bucket configuration.

The presence connection may change discovery latency and console state, never
the ownership outcome.

### Required integration scenarios

1. **Fresh CMCP enrollment:** claim, browser approval, bucket creation,
   bucket-scoped token creation, credential delivery, first deploy, serve.
2. **Warm CMCP start:** cached credentials start serving without an auth
   request.
3. **CMCP outage while running:** block every celld.dev route; existing cells,
   new cell activation, storage, alarms, and bucket leases continue.
4. **Cold restart during CMCP outage:** restart `celld` with celld.dev blocked;
   load deployment from R2 and serve.
5. **Presence inconsistency:** DO reports absent/stale/wrong peers; it cannot
   cause takeover or self-fencing.
6. **Reconnect storm:** drop all presence sockets; R2 lease timing and request
   service remain stable while sockets reconnect with jitter.
7. **Standalone isolation:** packet-level assertion that `--no-control-plane`
   sends no request to celld.dev.
8. **Standalone first start:** `--bucket` plus standard credentials reaches the
   same serving state.
9. **Bucket outage:** both modes fence identically.
10. **Credential longevity:** an enrolled fleet works beyond a simulated CMCP
    credential-service outage without refresh.
11. **Usage ledger:** overlapping GraphQL windows are idempotent; delayed
    collection backfills without double billing.
12. **Free allowance:** over-limit action is deterministic and preserves an
    export path.
13. **Concurrent managed starts:** start two processes before and after initial
    enrollment; prove one browser claim, one installation credential, distinct
    random node IDs, distinct local state, distinct leases/presence, and no
    listen-port race.
14. **NAT/reachability:** keep both nodes connected to CMCP but make the owner
    unreachable from its peer; prove presence does not imply connectivity,
    routing fails explicitly, and the peer never steals the live ownership
    record.
15. **Two-process home demo:** run bare `celld` in two terminals; prove
    automatic loopback ports, remote-owner proxying, owner kill, lease-bounded
    takeover, restore, and committed-state preservation.

The two-process home-demo test now exercises that sequence as a black-box
process test with the real `celld` binary. Its counter returns `1` through the
owner and `2` through the proxy; after `SIGKILL`, the survivor must return
`owner_unreachable` until the lease expires and then restore and return `3`
under the next ownership epoch.

The private deterministic simulator should model CMCP presence as an arbitrary,
lossy hint source and assert that no hint can affect the safety state machine.

## Implementation sequence

The milestone-level plan, status checklist, and exit gates live in
[[cmcp-roadmap]]. The roadmap deliberately builds the standalone configuration
path first, then makes managed enrollment produce that same configuration.

1. Rename internal product references to Cells Managed Control Plane (CMCP)
   and public website/CLI strings to Managed Control Plane; keep `/control` and
   `--no-control-plane`.
2. Add the intended standalone CLI surface: `--bucket`, `--endpoint`, and a
   documented credential chain.
3. Extend enrollment responses with fleet bucket configuration and S3
   credentials; save atomically with restricted permissions.
4. Add isolated R2 bucket and bucket-scoped token provisioning.
5. Prove warm start and cold restart with every CMCP route blocked.
6. Replace two-second deployment polling with one hibernating per-fleet
   WebSocket carrying deployment commands and advisory presence.
7. Make node leases lazy: first owned cell acquires; last released cell permits
   release.
8. Add the dual-path integration matrix and presence-as-hostile-hint simulator
   cases.
9. Launch the bounded free managed bucket.
10. Add per-bucket usage ingestion and a versioned CMCP managed-storage rate
    card before selling paid managed R2.

## Assessment

The reasoning is sound:

- `curl | sh`, followed by argument-free `celld`, is the right entrypoint.
- Automatic R2 provisioning removes the largest onboarding obstacle.
- One bucket per managed fleet is simpler and safer than pooling.
- CMCP presence is a worthwhile cost and UX optimization.
- Existing fleets must survive CMCP failure and cold-restart without it.
- Standalone/BYO operation must be tested as a first-class production mode.
- Paid managed R2 is useful and per-bucket analytics make it feasible.

The qualification is important: **CMCP presence cannot replace the
authoritative bucket lease merely because its messages are cheaper.** It can
remove expensive high-frequency discovery traffic and allow the bucket lease
lifecycle to become lazy, but takeover and self-fencing remain bucket
decisions. Any future proposal that saves the full R2 lease cost must supply a
partition-safe fallback protocol and pass the same outage-independence tests.
