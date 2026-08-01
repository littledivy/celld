# Roadmap to the first release

**Status: in progress, 2026-07-30.**

The first release is **Cells v0.0.1: a standalone, open-source alpha**. It does
not launch, advertise, or require CMCP. The managed product gets its own
milestone after people can install and trust the engine.

The release is gated by one proof that cuts across most of the product:

> Deploy a realistic Durable Object application to ordinary Linux machines,
> run it at 10,000 cells across multiple nodes, remove and add nodes under load,
> and account for its cost — with no control plane present.

This is not a demo added after the implementation. It is the acceptance harness
for multi-node routing, durability, hibernation, deployment, diagnostics,
operability, and the cost model published on the website.

## Progress checklist

- [x] Define the standalone-only v0.0.1 contract and release gates.
- [x] Make the public CLI and artifact standalone-first.
- [x] Authenticate and version all peer traffic.
- [x] Bound stale routing and complete cross-node WebSockets.
- [x] Add fleet-wide diagnostics, load publication, and pressure shedding.
- [x] Fill four exe.dev nodes and a spare against a dedicated R2 bucket.
- [x] Build the durable chatroom and seeded WebSocket client swarm.
- [x] Add a cached multi-architecture GHCR build and digest-pinned fleet pull.
- [x] Clear the 1,000-room intermediate step with 2,000 active clients.
- [x] Gate and publish the exact four-platform runtime for the paid proof.
- [x] Freeze the 10+1-node paid-run shape and numerical stop conditions.
- [ ] Prove A-to-A, A-to-B, and reentrant A-to-B-to-A calls, then climb actor-chain load.
- [ ] Run and publish the 10,000-room cost, capacity, and failure report.
- [ ] Reconcile the website and support claims with measured results.
- [ ] Complete release hygiene, rehearsal, immutable publication, and rollback.

## What v0.0.1 promises

| surface | v0.0.1 contract |
| --- | --- |
| engine | Public MIT `celld`, explicitly alpha, with a support matrix and known compatibility gaps. |
| topology | One node is complete; two or more mutually reachable nodes are supported for availability and capacity. |
| authority | The shared bucket is the only authority for node leases, cell ownership, fencing, deployments, and durable state. |
| deploy and run | `celld deploy --bucket ...` and `celld --bucket ...` form a complete standalone path. |
| peer network | Operator-provided private network or encrypted overlay. celld's peer HTTP is not public ingress and does not terminate TLS. |
| updates | Rerun the installer or install an exact immutable version. There is no unattended update agent. |
| pricing claim | The website uses measured fleet data from the release workload, or is corrected before publication. |

“Multi-node” means more than two processes can see the same bucket. A request
may enter any node, reach the current owner, preserve its body and response
semantics, and survive owner loss without two writers or acknowledged data
loss. Adding a node must provide useful capacity; a permanently empty new node
beside overloaded sticky owners does not satisfy the claim.

This is still an alpha contract. It does not promise public HTTP ingress,
global active/active placement, arbitrary untrusted tenant code, every
Cloudflare binding, or a hosted compute service.

## Release scope decisions

### Required before v0.0.1

1. Standalone multi-node routing is authenticated, loop-free, diagnosable, and
   complete for the supported request types.
2. A node added to a loaded fleet takes work through bounded,
   pressure-triggered shedding. This is the minimum needed to call three or
   more nodes capacity scale-out.
3. The standalone fleet experiment below passes and produces a durable report.
4. The published cost chart and support claims are reconciled with that report.
5. Install, exact-version rollback, license, security, and release metadata are
   complete enough that a stranger can install the thing we tested.
6. The public binary, `--help`, README, installer output, and launch page have a
   coherent standalone-first story and make no unsolicited network connection.

### Deliberately not part of the first release

- CMCP, including managed enrollment, presence, deployment history, and fleet
  console. Public v0.0.1 materials do not tease or explain it.
- Billing, managed-storage quotas, teams and fleet roles, account deletion, and
  support operations. These precede a later public managed launch.
- GitHub App and per-PR preview environments.
- Automatic celld updates. Signed manifests, staging, pinning, health checks,
  and rollback must exist before an unattended updater.
- A Docker-first distribution. A container image may be useful for server
  installs, but the native runtime pair remains primary because deployment,
  diagnostics, and local operation are CLI workflows.
- Global placement, a traffic relay, managed ingress, and built-in peer TLS.

CMCP development can continue privately, but it does not share the v0.0.1
critical path or announcement. Its existing checklist remains in
[[cmcp-roadmap]].

## Gate 0: make the public CLI match the product

Completed 2026-07-29. The public CLI, README, installer output, quickstart, and
landing page now use the direct bucket path. Bare `celld` prints standalone
help without network access, `--bucket` selects standalone operation without a
mode flag, and deploy requires an explicit bucket. Managed compatibility is
reachable only through an explicit, undocumented flag.

The process matrix runs standalone startup, two-node routing, restart,
diagnostics, and the native deployment path with the same bucket-first commands
shown to users. Its configured control endpoint records no request from
ordinary startup. Parser tests retain the old `--no-control-plane` spelling
only as a compatibility guard.

For v0.0.1:

- `celld --bucket s3://...` is the normal runtime command;
- bare `celld` prints a short standalone setup path or starts only when enough
  local configuration exists;
- the public help and installer do not lead with enrollment, tokens, or a
  celld.dev connection;
- `celld deploy --bucket ...` talks only to the named bucket;
- `--no-control-plane` may remain temporarily as a compatibility alias but is
  not the conceptual model; and
- a packet-level test proves that ordinary install, deploy, diagnose, and run
  flows make no request to celld.dev.

Whether the managed client is feature-gated out of the public artifact or kept
behind an explicit private build is an implementation choice. Hidden network
behavior in the public default is not.

## Gate 1: make standalone multi-node a product

### Discovery and reachability

The bucket protocol is the authoritative discovery path:

```text
cells/<cell>/own.json  -> owner node ID and fencing epoch
nodes/<node>.json      -> advertised address, lease expiry, peer identity
```

Nodes accept an IP address or hostname in `--advertise`. A diagnostic command
must enumerate or accept every live peer, read its lease from the bucket, dial
the advertised address directly, and distinguish:

- live and reachable;
- live but unreachable;
- expired;
- malformed or unsafe advertise address; and
- protocol-incompatible.

Completed 2026-07-29. With no `--peer` filter, `celld diagnose` enumerates all
node-lease objects, skips expired sessions, and continues after individual
live-peer failures. An explicitly named expired `--peer` remains an
operator-visible failure. It validates lease identity, advertise syntax and
public-IP safety, protocol version, authenticated direct reachability, and
signed probe identity. The report also shows each node's lease-published
resident cells, host WebSockets, RSS, CPU, file descriptors, pressure state,
cumulative sheds, and sample age. Literal public peer IPs fail at startup and
in diagnostics unless the operator passes `--unsafe-public-advertise`;
hostnames remain valid for private overlay DNS.

The release run uses hostnames on an encrypted private overlay, proving both DNS
advertise and a topology that does not rely on public peer ports.

### Peer security without built-in TLS

Completed 2026-07-29. The first current node creates
`fleet/peer-auth.json` with a conditional bucket write and every node reads the
same 256-bit fleet key. Node leases advertise peer protocol v1 and routing
caches now retain the owner node ID, address, expiry, fencing epoch, and
protocol version.

Every peer-only route, including direct probes and the reserved WebSocket
route, passes through one verifier before its handler. The HMAC binds protocol
version, method, path and query, body SHA-256, source node, target node,
timestamp, and a 128-bit nonce. Receivers enforce the target, a 30-second clock
window, constant-time signature verification, and a bounded fail-closed replay
cache. Responses advertise their protocol version. Black-box tests prove that
ordinary two-node forwarding and diagnostics succeed while unsigned,
wrong-target, body-tampered, expired, replayed, and version-incompatible
requests fail.

Peer traffic can contain application data, so confidentiality matters. In
v0.0.1 it is supplied by the operator's network — WireGuard or Tailscale in the
release gate, or an equivalently trusted private network — rather than by a TLS
server inside celld. Peer endpoints must not be exposed directly to the public
internet.

Network privacy does not replace application authentication. The fleet HMAC
supplies that second layer for ordinary forwarding as well as diagnostics.

HMAC prevents forgery and replay. It does **not** encrypt the request. The docs
and startup diagnostics must make that boundary hard to miss, and public
advertise addresses should fail unless an explicitly unsafe override is given.

### Routing correctness

The route cache must retain the owner node ID, advertised address, lease expiry,
fencing epoch, and peer protocol version — not only an address. A receiver that
is no longer the owner returns a typed stale-route result. The caller rereads
the authoritative owner record and retries the route at most once; peers do
not recursively proxy until a loop happens.

The gate covers the complete supported surface:

- buffered and streaming HTTP requests and responses;
- request bodies and binary payloads;
- service-binding RPC and cancellation;
- hibernatable WebSocket message and close forwarding; and
- alarms that wake a cell whose previous owner is gone.

Cross-node WebSocket message, server push, close, and owner-loss forwarding are
implemented. The owner allocates the WebSocket identity and the ingress node
holds an authenticated tunnel to it; owner loss closes the client with retryable
service-restart code 1012. An ambiguous connection failure never causes celld
to replay a possibly committed mutation automatically. A live but unreachable
owner produces a typed retryable availability error; takeover is permitted only
after the authoritative lease expires.

The black-box routing fixture now proves exact binary request bodies, streamed
responses, request cancellation, structured-clone RPC, direct stale-route
rejection without recursive proxying, cross-node echo/broadcast/clean close,
and the owner-loss contract. Cached routes expire with their node lease. A typed
stale response causes one authoritative reread and at most one retry; connection
failure is never replayed.

Peer requests carry a protocol version. The test performs a one-version rolling
restart and defines which adjacent versions interoperate before stable is
promoted.

### Capacity, not just failover

Completed locally 2026-07-29. Each node publishes coarse load with its existing
node lease and may release least-recently-used inactive cells under configured
resident-cell pressure or, on Linux, RSS/CPU pressure. It does not choose a
destination. A release is an ownership CAS to an unowned record that retains
the fencing epoch; only after the replica is durable and the cell is closed may
the next request reacquire it through the bucket at epoch + 1. Active events,
regular WebSockets, and host-held hibernatable WebSockets pin their cells. A
pressured node refuses to reacquire unowned cells until its low watermark is
reached, so authority and placement remain decentralized.

The two-node black-box gate loads four durable cells onto a node configured
with high/low watermarks of four/two, observes exactly two fenced releases,
routes all four through a spare, and proves a two/two ownership split with
preserved values and epoch advancement. The fleet-wide diagnostic verifies the
same resident counts and cumulative shed count from node leases. The real 4+1
burn-in below still determines and preregisters production watermarks.

The release test starts a spare beside loaded nodes. Under pressure, the spare
must acquire a meaningful share of active cells and reduce pressure on the
loaded nodes without corruption, split brain, or manual ownership edits. The
exact high/low watermarks and time bound are preregistered after the small dry
run and before the 10,000-cell run.

### Four-node substrate burn-in before the workload

Do not wait for the chatroom and swarm before operating a real fleet. Once peer
authentication, bounded routing, remote WebSockets, diagnostics, and failure
semantics pass the two-node process tests, create an engineering cluster on
exe.dev:

- four identical loaded nodes plus a fifth spare;
- a private WireGuard/Tailscale network and hostname advertise addresses;
- a dedicated R2 release-lab bucket, accessed through direct S3 credentials,
  with every celld.dev endpoint denied;
- the exact candidate binary and Litestream SHAs recorded in an inventory; and
- a minimal existing counter/density fixture, not a new application project.

Harness completed 2026-07-29. `tests/release-lab` now creates four loaded
exe.dev nodes plus a stopped spare, authenticates them through Tailscale,
downloads the exact x86-64 Linux runtime pair from a successful private release
gate, verifies both binaries on every node, derives seven-day bucket-only R2
credentials without copying the parent token, and runs each node as an
unprivileged systemd service. The existing density fixture gained controlled
retained heap and idempotent fixed-cadence SQLite writes; its driver seeds
ownership evenly, then rotates ingress independently and reports latency and
error boundaries. A collector preserves per-node process resources,
diagnostics, journals, overlay identity, and owner-scoped celld.dev deny
counters without copying credentials.

The dedicated bucket `cells-release-lab-20260729` exists. exe.dev enforces a
2 GB minimum VM allocation, so the engineering cluster uses five 2 GB guests
while the current plan still pools only 8 GB and two vCPUs across all VMs. The
spare remains stopped during the boundary run. This is a valid aggregate
correctness and density run, not evidence for an independent node boundary or
the website's fixed-price 8 GB compute denominator. The checklist remains open
until the machines are actually filled, the first repeatable boundary is
recorded, and the spare absorbs pressure-released cells.

The five tagged VMs were provisioned on 2026-07-29 and their base packages and
stopped Tailscale agents were installed. The provider rejected 1 GB memory,
8 GB disk, an explicit spelling of its internal default image, and split
option/value SSH arguments before accepting the recorded 2 GB/10 GB/default
image shape. No rejected request created a VM. These constraints are now
encoded in the harness rather than left as operator lore. Runtime installation
and the burn-in wait on the scoped R2 token and overlay device approvals.

`ssh exe.dev new` makes this cluster cheap to recreate, so provisioning and
teardown should be scripted and the machines treated as disposable. Do not
expose the currently unauthenticated peer endpoints while building toward this
gate.

Fill each of the four nodes progressively rather than declaring 1,000 cells to
be capacity because the website says so. Keep every cell resident, give it
controlled retained heap, rotate requests across the whole population, and
perform a small SQLite write on a fixed cadence. Step upward until the first
real boundary appears in memory, CPU, threads, file descriptors, lease
renewals, replication lag, or request latency. On disposable machines it is
acceptable for the final sacrificial step to reach process failure; the last
healthy step and recovery are the useful result.

Report both the observed failure boundary and an operational capacity with
headroom. The release experiment uses no more than 80% of the first repeatable
resource boundary. Then start the fifth node and prove that pressure shedding
moves live cells onto it without manual ownership edits.

This burn-in is evidence for the fleet substrate and the machine-capacity
denominator. It is not the realistic workload or the final cost experiment.
Its purpose is to find the engine limits before a chat application, browser UI,
and sophisticated driver can obscure them.

## Gate 2: the durable chatroom workload

Completed locally 2026-07-29. `tests/release-lab/chatroom` is a directly
deployable, one-Durable-Object-per-room application with a SQLite sequence
ledger, stable message-ID deduplication, cursor history, independent rolling
checksums, hibernatable WebSockets, a human browser page, and scheduled system
messages through alarms. Reusing an ID with different content is a conflict;
an exact retry returns the original committed row without rebroadcasting it.

`tests/release-lab/swarm.ts` writes its complete seeded trace before load
starts and dispatches it against absolute open-loop offsets. It covers
independent ingress selection, clean and transport-level abrupt disconnects,
different-ingress reconnects, ambiguous duplicate sends, whole-room idle
windows, paused slow readers, and an alarm cohort. Room names include the seed,
and multiple external generators can execute deterministic disjoint shards of
the same manifest. One coordinator pages through every durable ledger and
checks sequence continuity, message uniqueness, the checksum chain, and the
summary endpoint.

The focused contract tests pass. A local Workerd smoke run exercised six
clients across three rooms with churn, duplicate sends, slow readers, and an
alarm, verifying all 17 durable messages. A second run split eight clients and
one alarm across two simultaneous generator processes; both produced the same
trace checksum and the coordinator verified all 34 messages. Neither run had a
sequence, checksum, duplicate, shard, or trace-integrity error. The checklist
below remains an experiment gate: the workload is implemented, but its
100-room and fleet-scale runs have not yet been performed.

The workload is a straightforward chat application plus a repeatable client
swarm. One Durable Object is one chatroom. It has only two independently
deployable parts:

1. **Chatroom Worker.** The application under test, deployed to celld.
2. **Client swarm.** Load generators outside the celld nodes that attach many
   WebSocket clients through independently selected ingress nodes.

The room keeps its durable contract small:

- SQLite stores `(sequence, message_id, client_id, body, checksum)` for every
  accepted message.
- A WebSocket client connects with its last observed sequence, receives any
  missed messages, and then joins the live broadcast.
- A client message carries a stable ID. The room commits it once, assigns the
  next room sequence, and broadcasts the committed message.
- Repeated message IDs are idempotent and never create a second sequence.
- `GET /rooms/:id/messages?after=N` returns bounded history for reconnect and
  independent verification.
- `GET /rooms/:id/verify` returns the durable message count, final sequence,
  and rolling checksum.
- A small optional cohort uses an alarm to append a scheduled system message,
  keeping alarm wake in the workload without complicating the normal path.

The WebSockets are hibernatable. Clients may enter through any node while the
room has exactly one owner, making peer WebSocket message/close forwarding the
ordinary case. A reconnect may choose a different ingress node and must recover
from its durable cursor without duplicate or missing messages.

### Stimulus: a seeded WebSocket swarm

Human chat is a canary, not the load source. Before a run, the swarm generates a
seeded event trace for every client:

1. select a room and ingress node;
2. connect with a durable sequence cursor;
3. send messages at scheduled times;
4. verify every received room sequence and checksum;
5. sometimes disconnect cleanly, disappear abruptly, or reconnect elsewhere;
6. sometimes repeat a message ID after an ambiguous send result; and
7. leave selected rooms empty long enough to hibernate, then return.

The complete trace is stored in the run manifest. A failure can therefore be
replayed against the same room, ingress node, client, payload, connection
churn, and timing. Connection attempts and message sends use open-loop
schedules during capacity measurements; a saturated celld must not hide load
by slowing a closed-loop client.

Room count and clients per room are separate axes:

| shape | what it measures |
| --- | --- |
| many rooms, few clients | cell density, ownership distribution, routing, hibernation, and restore |
| few hot rooms, many clients | per-room serialization, broadcast fanout, socket memory, slow consumers, and backpressure |
| many rooms, many clients | fleet-wide socket capacity and cross-node forwarding |
| reconnect storm | cursor replay, idempotency, owner failover, and ingress redistribution |

The dry run fixes room/client counts, connection and message rates, payload
sizes, churn, slow-client fraction, and reconnect timing. The larger run then
steps toward 10,000 rooms and 100,000 attached clients rather than assuming
either limit. It records the first resource or correctness boundary if the
target is not reached.

A thin browser UI makes the same room usable by humans for qualitative
dogfood. Human traffic supplements the swarm and is never counted as scale
evidence.

This application becomes the common fixture for:

- cross-node HTTP and WebSocket forwarding;
- ordered execution, idempotency, and durable replay;
- hibernation, alarm, reconnect, and close lifecycle;
- deployment and rolling-restart rehearsal;
- durability and failover through its sequence/checksum ledger;
- resident-cell and attached-socket memory; and
- operation-attributed infrastructure cost.

The workload, swarm, integrity checker, and collector live under `tests/`, not
`celld/`. Load generators run on separate machines so their CPU, memory, and
socket tables do not contaminate celld measurements. The public engine keeps
intentionally thin test coverage.

## Gate 3: the standalone fleet experiment

### No control plane

The cluster starts only from explicit bucket credentials and network settings:

```sh
celld deploy ./chatroom \
  --bucket s3://release-lab --endpoint "$S3_ENDPOINT"

celld --bucket s3://release-lab --endpoint "$S3_ENDPOINT" \
  --listen 0.0.0.0:8080 --advertise node-01.cells.test:8080
```

There is no enrollment, token, installation record, presence socket, or
deployment receiver. Egress to celld.dev is denied for every node before it
starts, and an egress trace must show zero attempted connections. The fleet
continues to deploy, cold-start, route, fail over, and diagnose while that deny
rule is active.

A later managed-product test may observe a separate repeat of this experiment,
but it is not evidence for v0.0.1.

### Topology and duration

- at least four loaded Linux nodes of the same published machine class, plus
  one spare;
- one dedicated R2 bucket reached through its S3-compatible endpoint, with
  direct credentials and no managed provisioning;
- 10,000 rooms, seeded with a controlled SQLite history;
- 100 KB of controlled retained application heap per resident room;
- 72 hours after steady state, so replication compaction has time to appear;
- ingress distributed independently of ownership, making cross-node forwarding
  ordinary rather than exceptional; and
- reconciliation of celld's attributed counters with R2 provider usage and the
  bill.

The exact loaded-node count is an output of the four-node brim test: use enough
nodes to keep 10,000 rooms at or below 80% of the measured per-node boundary.
If that remains roughly 1,000 cells per node, the run uses ten loaded nodes and
a spare; it is not assumed in advance.

exe.dev is the default engineering environment because a fleet can be created
quickly with `ssh exe.dev new`. The final compute-cost reconciliation uses a
fixed-price Vultr, DigitalOcean, or equivalent SKU matching the published
machine class. An exe.dev run still proves correctness and capacity, but it
does not by itself validate a monthly compute-price claim unless its price and
hardware allocation are stable and recorded.

R2 remains the storage backend in both environments so changing compute
providers does not change two variables at once. The run manifest records its
endpoint, bucket location setting, credential scope (never the secret), and a
dated price snapshot. Operation counts are also priced under any alternative
S3 rates used by the website; the same measured GET/PUT/byte counts support
both calculations. Use a dedicated bucket so retention and eventual cleanup
cannot touch another fleet.

Before the full run, a 100-room dry run fixes request distribution, object
sizes, timeouts, watermarks, and the failure schedule. Those values and the
cost prediction are committed to the run manifest; they are not adjusted after
results arrive.

### Workload phases

**Natural lifecycle phase.** Rooms follow the prerecorded client trace with
bursty messages, long idle periods, staggered reconnects, and a bounded alarm
cohort. Normal idle eviction remains enabled. This measures activations,
hibernated cost, socket lifecycle, wake behavior, and the product's intended
operating shape.

**Resident capacity phase.** All 10,000 rooms are intentionally kept resident
on the ten loaded nodes while messages continue. This is a boundary condition,
not a claim about the average agent application. It directly tests the
website's “resident cells per node” curve, per-cell RSS, file descriptors,
threads, replication overhead, and the cost of the exact state named in the
comparison.

**Connection/fanout staircase.** With the room population and payload fixed,
the swarm raises attached clients and open-loop message arrivals in steps. Each
level holds long enough to observe connection success, broadcast lag, slow
consumers, queues, p99 latency, socket memory, CPU, replication lag, and
errors. It stops at the first preregistered saturation condition instead of
converting overload into unbounded queues. This determines the useful
per-node socket and message envelope; 10,000 addressable rooms alone says
nothing about how many clients the fleet can serve.

Run a connection-density variant separately from the message-throughput
staircase: keep room count and message rate fixed, pack progressively more
mostly-idle hibernatable WebSockets into each room, and hold each level long
enough to distinguish a sustainable ceiling from a transient successful open.
Record host and process file descriptors, celld and whole-container RSS, CPU,
open/reconnect latency, close causes, delivery integrity, and the first
resource that saturates. Report both the observed failure boundary and a
headroom-adjusted operating point.

**Alarm staircase.** The small alarm cohort in the ordinary chat trace is a
canary, not the alarm durability proof. Arm all 10,000 rooms on a deterministic
jittered cadence; each handler appends an idempotent durable sequence marker
and reschedules itself. The independent oracle requires no early fires, no
missing committed generations, no duplicate durable effects, and bounded
lateness. Repeat it across idle eviction, process kill, node halt, two-node
loss, ownership transfer, cold R2 restore, and rejoin. Scale alarm frequency
separately from room count so the first waker, LIST, activation, restore, CPU,
or replication boundary is attributable.

**Static-asset throughput and deploy consistency.** Deploy one fixture with
small HTML, hashed JS/CSS, and a larger binary. Measure warm and cold serving
from a separate driver at fixed concurrency: requests/second, bytes/second,
p50/p95/p99 latency, CPU, RSS, and connection reuse. Increase driver shards
before attributing a ceiling to celld. Exercise supported conditional and range
requests separately from the primary full-body throughput number.

While continuously fetching all asset classes, deploy version A to B and roll
the fleet through the new deployment. Every response must match the complete
hash and metadata of A or B. Any 404, truncated body, mixed manifest/blob
version, incorrect content type/cache header, or response outside the two
declared versions fails the run. Record per-node cutover time and the period in
which both valid versions coexist; do not hide that rolling window behind an
aggregate success rate.

Completed 2026-07-31. Native standalone `celld deploy` now authors asset-only
and Worker-plus-assets projects. The corrected ten-node A-to-B run returned
49,963 exact A-or-B responses with zero status, integrity, truncation, or
cross-version errors. Directly restarting addressed nodes interrupted 204 of
50,167 attempts; this explicitly scopes rolling process availability to an
external health-checked ingress. The first throughput ceiling was the n11 Deno
driver: four processes reached roughly 4.5–5.1k small responses/s while celld
remained lightly loaded. Do not publish a server maximum from that
driver-limited result. Exact evidence and latency isolation are recorded in
[[release-lab]].

**Actor-call waterfalls, rings, and WebSocket ping-pong.** Before treating an
actor ring as a performance result, require exact standalone correctness for
A-to-A, A-to-B, and A-to-B-to-A `fetch()` calls. The last case is the critical
reentrancy shape: A remains suspended on B while B calls A back. A timeout,
wrong final actor, or wrong hop count fails the deployment.

After that gate, climb four axes independently: sequential waterfall length,
wrapped ring length, distinct actor population, and request concurrency. A
separate WebSocket run increases sockets and echo rate independently, recording
connection-open, actor-ready, and steady-state RTT distributions. Run the
drivers from n11 over the private overlay and address every loaded node as an
ingress. Small actor populations measure hot routing; populations above the
resident ceiling deliberately combine routing with activation and LRU
turnover. The release-lab commands and result schema live in
`tests/release-lab/README.md`.

A separate 1,000-room write-cadence sweep runs at no writes, hourly, minutely,
every ten seconds, and ten writes per second. The expected shape matters more
than one point: object PUTs per cell rise and then flatten at the replication
sync cap. If they remain linear with application writes, the website's
structural write-cost argument is wrong and must be removed.

### Events injected during the run

1. Send requests for every cohort through non-owner nodes.
2. Kill one node holding a representative set of rooms.
3. Continue requests before lease expiry; observe errors but no steal.
4. After lease expiry, recover on the spare and verify every room ledger.
5. Restart a node with its local cell directory removed, forcing bucket restore.
6. Add the spare to a pressure-loaded fleet and observe ownership shedding.
7. Hibernate and wake a large cohort with live hibernatable WebSockets.
8. Fire a staggered alarm wave.
9. Deploy a compatible application version and restart nodes one at a time,
   then perform an exact-version rollback.
10. Partition an owner from the bucket and verify self-fencing.
11. Inject stale owner records, stale cached addresses, DNS change, replayed
    peer signatures, and forged peer requests.

### Instrumentation

Every bucket operation emits or increments a bounded event carrying:

```text
operation, purpose, cell, bytes, duration, result
```

`purpose` distinguishes node lease, ownership, LTX write/read, compaction,
restore, wake index, and deploy. Per-request events decompose queue, route
lookup, acquire, restore, isolate start, handler, and peer time. Collect:

- p50/p95/p99/max client and phase latency;
- availability by event and cohort;
- acknowledged sequence/checksum integrity;
- owner/fencing transitions and stale-route retries;
- resident and hibernated RSS slope, CPU, threads, and file descriptors;
- bucket operations and bytes by purpose;
- offered versus accepted messages, attached sockets, fanout deliveries,
  broadcast lag, queue depth, disconnects, and reconnects;
- restore and failover duration distributions; and
- predicted versus measured dollars per resident cell-hour, hibernated
  cell-hour, activation, 1,000 writes, and node-hour.

The primary cost result is computed from attributed operation counts and the
provider's published rates. Provider usage and an invoice reconcile the
counter. A total bill alone is not actionable because it cannot identify
whether ownership, LTX, compaction, restore, or alarms broke the model.

### Pass/fail

The experiment passes only if:

- there are zero simultaneous valid writers and zero lost acknowledged
  sequence numbers;
- every post-takeover ledger has the expected row count and checksum;
- no node attempts to contact celld.dev;
- forged, expired, and replayed peer requests execute no application code;
- every supported request type works when ingress and owner differ;
- stale routes terminate in a bounded reread/result and never a proxy loop;
- the dead owner is not stolen from before expiry and is recoverable after it;
- a newly added node takes load through the documented shedding mechanism;
- warm requests add zero bucket operations;
- the 10,000-room resident phase stays within the published resource envelope;
- the measured write-cadence curve has the published bounded shape; and
- attributed cost reconciles with provider usage closely enough to explain any
  difference.

Numeric performance, recovery, and cost bounds are preregistered in the run
manifest after the dry run. A missed bound does not necessarily prevent
shipping an alpha binary, but it prevents shipping the corresponding website
claim. Safety, integrity, peer authentication, standalone isolation, routing
completeness, and bounded failure semantics are hard release blockers.

The deliverable is a dated report under `wiki/p0/`, the immutable run manifest,
raw result artifacts, and a generated predicted-versus-measured table linked
from [[measurement-plan]] and [[spec-sheet]].

## Gate 4: distribution and public boundary

The native distribution remains the primary path:

- immutable `celld` and pinned Litestream artifacts for supported Linux and
  macOS targets;
- channel pointers updated only after private tests and artifact verification;
- the release commit, checksums, byte lengths, and package version;
- atomic install of the runtime pair and exact-SHA rollback;
- a third-party license/notice audit covering the binary, pinned Litestream,
  V8/ICU, and installer payloads;
- `docs/security.md`, vulnerability contact, supported versions/platforms, and a
  concise limitations page; and
- a public `denoland/celld` snapshot and tag whose version matches the tested
  private release.

GitHub Releases may mirror artifacts for discoverability later. R2 can remain
the release authority for v0.0.1. esbuild stays an explicit deploy-time
dependency resolved from `PATH`; it is not silently downloaded or bundled.

Docker remains secondary to the native release authority. The public source
snapshot now carries a release-tag workflow on native x86-64/ARM64 runners that
rebuilds the exact gated source and dependency pins, runs the Dockerfile's
release tests, publishes `latest`, Cargo-version, and public-commit tags, and
verifies anonymous access to the resulting manifest. Fleet evidence resolves
that manifest to a digest before pulling it. Live GHCR publication is still
part of the final rehearsal.

Release hygiene completed locally 2026-07-29 and simplified 2026-07-30. The
public tree has a security policy and private vulnerability contact; lowercase
support, limitations, and audited third-party notices live under `docs/`.
Runtime JavaScript lives under `src/js/`, while the Litestream pin lives under
`release/`. Cargo.toml declares the minimum Rust version; no repository
toolchain override, build script, or Clippy threshold override is present.
`celld --version` reports the package version only. The immutable release
manifest and checksums identify the exact tested commit and runtime pair.
`celld/docs/README.md` is the GitHub-browsable documentation entry point and
table of contents. The landing build renders every Markdown file in
`celld/docs/` to a static page under `celld.dev/docs`; the control-plane Worker
contains no second copy. `celld -h` links that documentation and enumerates the
standalone runtime's supported and experimental environment variables.

The installer retains complete SHA-addressed runtime pairs and switches a
single atomic pointer, so an exact previous SHA rolls back celld and
Litestream together; a guarded uninstaller refuses unrelated entrypoints.
Schema-3 release manifests and `SHA256SUMS` cover the licenses, lowercase
documentation, and all eight binaries. The dependency audit is recorded in
[[release-license-audit]]. (2026-07-30: this R2 machinery is retired —
distribution is attested GitHub Releases, see [[releases]]; the paragraphs
above are historical.)

## Gate 5: release rehearsal

On clean machines, repeat the public instructions exactly:

1. install from the stable candidate;
2. install esbuild and deploy the chatroom app to a fresh bucket;
3. start two standalone nodes on the private overlay;
4. diagnose both directions;
5. send requests through the non-owner;
6. kill the owner and observe the documented failure/recovery sequence;
7. update one node, verify adjacent-version behavior, then complete the roll;
8. roll back to the exact previous release; and
9. uninstall using the documented procedure.

Run the private conformance corpus, deterministic simulator, engine tests,
installer tests, and standalone fleet smoke test against the exact artifacts
that will be promoted. Stable promotion reuses those bytes and never rebuilds.

## Order of work

1. **Freeze the contract.** Accept this scope, remove the managed-default
   mismatch, mark contradictory public claims, and preregister which numerical
   claims the experiment must test.
2. **Close correctness and security blockers locally.** Peer authentication,
   typed stale routing, cross-node WebSockets, protocol versioning, peer
   diagnostics, and failure semantics. Use thin fixtures and mutate every test
   to prove it can fail.
3. **Operate the substrate.** Provision four loaded exe.dev nodes plus a
   spare, fill them progressively with the minimal density fixture, find the
   real resource boundary, and validate pressure-triggered shedding.
4. **Build the realistic workload and observability.** Chatroom app, seeded
   WebSocket client swarm, integrity checker, bucket-purpose counters,
   collector, and report.
5. **Dry-run the workload.** Two nodes/100 rooms, then the existing engineering
   fleet/1,000 rooms. Fix the trace and numerical gates.
6. **Run the standalone 10,000-room experiment.** Publish the complete result
   and correct cost/capacity claims rather than tuning the story around it.
7. **Finish distribution hygiene and rehearse.** Promote the exact tested
   artifact pair as v0.0.1.
8. **Return to CMCP as a separate product milestone.** Billing, teams, storage
   bounds, policies, and support precede any public managed launch.

## The release criterion in one sentence

Ship v0.0.1 when a stranger can install the tested artifacts, deploy a real
stateful app, and operate an authenticated standalone multi-node fleet whose
failure and cost claims are backed by the 10,000-room report — without a
celld.dev account or connection.
