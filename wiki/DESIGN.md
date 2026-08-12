# celld design

celld is a self-hosted Durable Objects runtime. It runs supported Cloudflare
Workers/Wrangler projects on customer machines, gives every durable object one
private SQLite database, and uses an S3-compatible bucket as the durable spine
of a multi-node fleet.

The open engine is complete without a control plane. The closed-source Managed
Control Plane is the commercial product around it: enrollment, deployments,
fleet operations, teams, environments, managed storage, updates, billing, and
support. It automates the same bucket-backed system and never becomes serving
authority.

## Design principles

1. **One authority.** The bucket decides deployment, node-session liveness,
   cell ownership, fencing epochs, and durable state.
2. **One database per cell.** Application state, alarm truth, and transaction
   semantics stay in the cell's SQLite domain.
3. **Nodes are replaceable.** A node owns cache, live isolates, sockets, and
   local replicas; none is the only durable copy.
4. **No consensus or join protocol.** Conditional object writes arbitrate
   ownership; node leases provide discovery.
5. **Fail closed for correctness.** An unrenewable lease, unverified replica,
   or ambiguous authority stops writes rather than guessing.
6. **Hints stay advisory.** Presence, load, wake indexes, routing caches, and
   the fleet waker may be stale without creating a second writer.
7. **Idle means evicted.** Durable state lives outside the V8 heap, so idle
   cells can leave memory and reconstruct.
8. **Compatibility is behavioral.** Workers/DO APIs need their scheduling,
   storage, retry, cancellation, and WebSocket semantics, not only matching
   method names.
9. **Exceptional paths pay their own cost.** Streaming/cancellation machinery
   does not tax buffered, unsignaled requests.
10. **Tests must have teeth.** Private conformance, process faults, DST, and
    release-lab oracles should fail when the protected mechanism is removed.

The fuller review checklist is in
[`design-principles.md`](design-principles.md).

## Runtime shape

One celld process runs one application deployment and may host many stateless
Worker isolates and Durable Object isolates. The runtime embeds `rusty_v8`
directly rather than workerd or `deno_core`; celld owns module loading, the
event loop, host operations, scheduling, and the supported Web-platform
surface.

Each durable object, or **cell**, has:

- a stable scope derived from its binding/class and object ID;
- a V8 isolate while resident;
- one SQLite database with Workers storage/alarm metadata;
- a fencing epoch;
- a replica prefix in the fleet bucket; and
- at most one authoritative owner node session.

Isolates provide density and lifecycle isolation, not a hard security boundary
between hostile tenants. celld is single-tenant compute: operators run their
own code on their own machines against their own state.

## Bucket protocol

A fleet bucket contains a small number of object families:

```text
deploy/           immutable bundles and fleet current pointer
nodes/            expiring process-session leases and load samples
cells/            ownership records and per-epoch LTX replicas
node-cells/       process-generation ownership index hints
wake/             time-bucketed alarm wake hints
fleet/            protocol metadata and peer-auth secret
```

The exact public schema lives in `celld/src/protocol.rs`; this diagram describes
roles, not an alternate protocol specification.

Node startup generates a process-session ID and publishes its advertised peer
address, protocol version, lease expiry, and coarse load. A cell ownership
record points to that session and carries a monotonically advancing fencing
epoch. Acquisition reads current authority and uses a conditional create/write.
Replication writes under the epoch lineage so a stale process cannot overwrite
the new owner's replica even if it continues executing locally.

There is no seed list. Starting another node against the same bucket is the
membership operation. The bucket discovers addresses; it does not make them
reachable.

## Request path

Every node can receive ingress:

1. A stateless Worker handles the request and obtains a Durable Object stub.
2. celld checks the bounded owner cache.
3. If the cell is local and resident, the request enters its serialized event
   queue with no bucket operation.
4. If a live remote node owns it, the request crosses one authenticated peer
   hop.
5. If ownership is stale or absent, celld rereads authority, selects admission
   capacity when needed, conditionally acquires, restores SQLite, starts the
   isolate, and publishes the resident route only after startup succeeds.

A typed stale-route response causes one authoritative reread and at most one
retry. Peers do not recursively forward. Ambiguous transport failure does not
replay a possibly committed mutation automatically.

Nested cell calls use the same route. Broad cross-cell traffic is exercised by
the ring benchmark; explicit self-call and reentrant cycle semantics remain a
focused v0.0.1 test item.

## Durability and fencing

The in-process replicator (`celld-ltx`) replicates each cell's SQLite WAL/LTX to
the bucket. It is the only replicator: the external Litestream subprocess was
removed on 2026-08-04 ([`designs/retire-fake-litestream.md`](designs/retire-fake-litestream.md)),
and Litestream now survives only as the differential-test oracle `celld-ltx` is
verified against. Activation restores the highest valid fenced lineage. Local
copies accelerate restart and wake but are never the only durable authority.

celld reproduces Cloudflare's output-gate durability guarantee: a synchronous
gate holds a write's response until it is replicated, so an acknowledged write is
durable (RPO=0). It covers HTTP DO writes, co-hosted (same-isolate) DO writes,
and WebSocket-message writes. `CELLD_OUTPUT_GATE=0` removes the replication
wait from the response path, which reduces write latency but permits the loss
of an acknowledged write. If a node loses bucket access it must self-fence
before another node may safely take over.

Graceful shutdown drains alarm hints and replication. SIGKILL and node loss are
normal fault inputs, not special recovery procedures. The release corpus checks
fencing epochs, exact SQLite ledgers, restore integrity, and absence of a second
writer.

## Hibernation and capacity

An inactive cell can close its isolate and SQLite handle while retaining
durable state in the bucket. A later request or alarm reconstructs it. Cells
with running work or live host-held WebSockets remain pinned.

Each node publishes coarse load. Cold unowned cells may be admitted to a peer
with more capacity. Optional high/low resident watermarks trigger bounded LRU
shedding: celld verifies replication, closes an inactive cell, conditionally
releases ownership without resetting its epoch, and avoids reacquiring while
above the low watermark.

A hard resident ceiling is not a safe operating target. Availability requires
headroom or spares for cells displaced by failed nodes. The ten-node lab's N-2
result is green with explicit reserve and red without it.

The current architectural frontier is a much larger addressable corpus than
resident capacity. Nested calls can hold scarce residency/activation resources
while waiting for other cold cells, creating a wait graph. This needs scheduler
work rather than larger Worker pools.

## Alarms

Alarm truth lives transactionally in the cell database. A resident scheduler
fires it; cells leaving memory publish durable time-bucketed wake hints and remain
resident if that hint or replica cannot be verified. The owning-node heap,
startup scan, and one advisory fleet waker cover normal due work.

A process can die between committing an alarm and publishing a hint. After its
session expires, the waker reconciles the indexed cells from that process
generation so alarm truth becomes scheduled again. Generation markers are
deduplicated by cell and retired incrementally; incomplete work retains durable
signals and backs off.

See [`alarms.md`](engine/alarms.md) for the contract, measurements, and remaining
class-migration problem.

## WebSockets and streaming

Hibernatable WebSockets outlive an isolate. The ingress node owns the client
transport while the current cell owner handles messages. Same-node paths stay
direct; cross-node sockets use an authenticated tunnel. If the owner is lost,
the client receives retryable close code 1012 rather than an invisible replay.

Buffered requests/responses keep a direct path. Streaming and cancellation use
bounded channels, task ownership, and request IDs only when the handler asks
for those semantics.

## Deployment and assets

`celld deploy` reads the supported Wrangler configuration, invokes esbuild for
Worker code, uploads immutable modules/assets, then conditionally commits the
fleet's current pointer. Unknown configuration fails explicitly. Asset-only
projects do not require esbuild.

Every node observes the same fleet-wide current deployment. Compatible rolling
cutover and static content consistency are tested. Automatic migration for a
renamed or deleted Durable Object class is not implemented; historical state
remains durable but cannot activate under a deployment that lacks its class.

The open protocol is also the CMCP deployment escape hatch. Managed push adds
history, policy, and visibility over the same objects; it is not a proprietary
serving format.

## Peer and operator security

Peer HTTP is versioned, body-bound, HMAC-authenticated, clock-bounded, and
replay-protected with a fleet secret stored in the bucket. It does not terminate
TLS. Operators put advertised addresses on a private LAN/VPC or encrypted
overlay such as WireGuard or Tailscale; public literal IPs require an explicit
unsafe override.

Bucket credentials are fleet-administrator credentials. They expose durable
state, deployments, ownership, and the peer secret. Nodes should receive the
narrowest bucket-scoped credentials practical, and parent/provider credentials
must stay off runtime hosts.

celld does not promise hostile-code sandboxing. Run only code trusted to the
same degree as another process under the operator's account.

## Managed Control Plane

CMCP is the commercial operations layer:

- accounts, teams, roles, fleets, and isolated environments;
- managed R2 or BYO bucket enrollment;
- deployment history, rollout, promotion, and rollback;
- fleet diagnostics and advisory presence;
- storage usage, restore/export, containment, and lifecycle;
- safe automatic updates;
- GitHub previews; and
- billing and support.

CMCP runs on Cloudflare Workers/D1/DO infrastructure but remains off the data
path. Its presence WebSocket can improve freshness and push deployments; it
cannot grant ownership or prevent a configured fleet from starting offline.

The implementation already has several private vertical slices. Billing,
multi-user roles/environments, complete fleet operations, update policy, and
support are the main product gaps. See [`cmcp.md`](commercial/cmcp.md) and
[`cmcp-roadmap.md`](commercial/cmcp.md).

## Measured envelope and honest limits

The standalone release lab has demonstrated:

- 10,000 resident cells and 20,000 concurrent WebSockets on ten nodes;
- exact-ledger N-2 behavior with capacity reserve;
- 1,000 recurring inactive-cell alarm schedules across three generations;
- 1,000 simultaneous ten-cell actor rings;
- distributed stateless Worker load; and
- `celld deploy` plus static-asset rolling cutover.

It has also demonstrated red limits: hard-cap operation without fault reserve,
20,000 addressable cells over roughly 10,000 resident capacity, incompatible
historical classes, R2/restore tails under fan-out, and diagnostics that scale
poorly with hundreds of expired process sessions.

Those results, exact conditions, and next workload axes are maintained in
[`release-lab.md`](release/release-lab.md) and [`spec-sheet.md`](release/spec-sheet.md).

## Deliberate non-goals

- hosted multi-tenant customer compute;
- consensus, gossip, or a mandatory membership service;
- CMCP as serving/lease/alarm authority;
- built-in public ingress, TLS termination, or NAT traversal in v0.0.1;
- every Workers binding or arbitrary Node compatibility;
- global active/active ownership across one stretched bucket; and
- automatic destructive interpretation of deployment class changes.
