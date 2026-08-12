# Adding nodes: joining, routing, and shedding

**Summary.** Adding the second and third box is the easiest part of this design
and should be marketed as such: **there is no join.** You run the same binary
with the same bucket URL and each node's private address; the bucket is the
rendezvous, the membership list, and the routing table ([[design-principles]]
#1). No seed list, no quorum, no consistent hashing, no even-node-count problem
— two nodes is a valid cluster, so is one. Routing is the SDK reading the
ownership record and connecting straight to the owner, which also means **no
load balancer** (DigitalOcean's is $12/mo — more than two droplets). One honest
limit remains: nodes must be mutually reachable on a private network. The other
limit this page originally named — sticky ownership meaning a new node absorbs
no existing load — is closed by pressure shedding (Limit 2 below, shipped).

## The target UX (ry, 2026-07-22): "as easy as Tailscale"

```sh
curl -fsSL https://celld.dev/install.sh | sh     # prebuilt binary; no local compilation
private_ip=10.0.0.12
celld --no-control-plane --bucket s3://my-bucket \
  --listen 0.0.0.0:8080 \
  --internal-listen "$private_ip:8081" \
  --advertise "$private_ip:8081"                # creds from env / ~/.aws
```

The second and third VMs use the same command shape with their own private IPs.
That is the whole cluster setup. The Tailscale analogy is exact in the part that
matters — Tailscale is easy because a control plane does discovery and key
exchange for you, and **our control plane is the bucket the user already
supplies.** The bucket is the discovery plane; the VPC or overlay supplies
reachability.

**Bucket credentials should be the only credential.** The first node to start
generates the cluster secret and writes `cluster.json`; later nodes read it with
the same bucket creds they already need. So there is no token to copy between
machines, no `--token` flag in the happy path, and no join key to leak. This is
not a security downgrade: anyone holding bucket credentials already has every
cell's state, so bucket access _is_ the trust boundary. (Supersedes the
`--token` sketch in the original draft of this page.)

Each node writes `nodes/<id>.json` (its lease, TTL ~30s) containing its
reachable address, and reads others' when it needs them. That is the entire
membership protocol. Consequences worth stating out loud, because they are the
things distributed systems normally get wrong:

- **No seed list / bootstrap ordering.** Nodes do not need to know about each
  other before starting; they need the bucket.
- **No quorum ⇒ no odd/even node count rule.** A 2-node cluster is not a
  liability. Raft-shaped systems cannot say this.
- **Removing a node is killing it.** Its lease expires; its cells are taken over
  on next demand. Graceful shutdown (release ownership, final LTX sync) is an
  optimisation, not a correctness requirement.
- **No failure detector to tune.** Liveness is lease freshness, read from the
  bucket by whoever cares.

Node↔node auth uses the bucket-held cluster secret (HMAC or TLS-PSK).
Deliberately not mTLS: certificate management is exactly the kind of operational
tax that makes "add a second box" stop being easy.

**Where the Tailscale analogy breaks — and the answer is to compose, not
build.** Tailscale is easy for two reasons: a hosted control plane (which we
have, as the bucket) _and_ NAT traversal via STUN/DERP relays (which we do not
have, and which the 2026-07-16 routing-plane rejection forbids us from
building). So:

- VMs sharing a VPC (same DO/Hetzner region) → bind and advertise each node's
  VPC address. No separate overlay is necessary.
- VMs behind NAT, mixed providers, home boxes → **tell the user to run actual
  Tailscale.** Bind the internal listener with
  `--internal-listen "$(tailscale ip -4):8081"`, then set
  `--advertise "$(tailscale ip -4):8081"`. The public listener stays separate.
  The mesh problem is solved by the people who solved it. This composes
  perfectly and costs us zero engineering.

Documenting "use Tailscale for the hard topology" is a stronger position than a
half-built relay network, and it keeps the promise honest: we do discovery, not
connectivity.

## Plaintext HTTP: defensible, with three conditions

ry, 2026-07-22: "You serve celld on port 80 — plaintext HTTP — because we don't
want to deal with TLS."

This is more defensible than it first sounds, because it composes with a
decision already made. The documented default topology is the customer's app
tier talking to a small celld tier **inside their own VPC** (2026-07-16 topology
honesty), and plaintext on a private network is unremarkable — Postgres, Redis
and internal RPC are routinely run that way. And where the topology _does_ cross
untrusted networks, the standing answer is already "bring Tailscale/WireGuard"
(above) — **a mesh VPN provides the encryption, so celld genuinely does not need
TLS.** Refusing TLS is a real scope win: no cert issuance, renewal, SNI, or
rotation, and no ACME client in a `curl | sh` binary.

Three conditions make it safe rather than negligent:

1. **State the trust boundary loudly and refuse to be ambiguous about it.**
   "celld speaks plaintext peer HTTP and must expose its internal listener only
   on a network you trust: a VPC, a LAN, or a WireGuard mesh." Enforce the
   common mistake: refuse a public advertised IP unless
   `--unsafe-public-advertise` is passed.
2. **Never send a replayable credential.** A bearer token over plaintext is
   harvested by anyone on-path and replayed forever — this is the one place
   where "no TLS" turns into a real vulnerability rather than a scope decision.
   Use **per-request signing** (SigV4-style HMAC over method, path, body hash
   and timestamp) so an intercepted request cannot be reused. Same for the
   node↔node cluster secret.
3. **Do not bind port 80 by default.** It needs root or `CAP_NET_BIND_SERVICE`,
   which fights the `curl | sh` non-root install. Default to a high port; make
   80 opt-in.

The control-plane connection is the exception: it crosses the public internet,
so it is TLS outbound to celld.dev — which costs nothing, because being a TLS
_client_ is free while being a TLS _server_ is what carries all the operational
burden.

## Routing: three paths, in preference order

1. **SDK → owner, direct (the default).** The client SDK reads
   `cells/<id>/own.json`, learns the owner's address, connects to it, and caches
   the hint. On a stale hint it gets an error or a redirect and re-reads. One
   hop, no proxy tier, no LB. This is [[design-principles]] #4 ("client SDK is
   the ingress") doing real work: **the bucket is the routing table**, so
   service discovery costs one GET and needs no new infrastructure.
2. **Any node proxies (the fallback).** A request arriving at a non-owner is
   proxied over the private network — the path already in [[design-a-runtime]]'s
   activation flow. Needed for callers that are not our SDK: Stripe webhooks,
   curl, a browser. Point a DNS record at all node IPs (round-robin) and it
   works; the extra intra-VPC hop is sub-millisecond.
3. **A real load balancer**, if the user already has one. Never required, and on
   a $5-droplet fleet it is the single most expensive line item — worth saying
   plainly in the docs, because "add a load balancer" is what every other
   system's scale-out guide says next.

Routing hints must stay an optimisation, never a correctness dependency
([[design-principles]] #2): a wrong hint costs a redirect, never a second
writer. Correctness is the CAS'd ownership record and the fencing epoch.

## Limit 1: nodes must be able to reach each other

Single-writer forces caller→owner reachability (the topology honesty recorded
2026-07-16). Concretely:

- **Same DigitalOcean region + VPC**: private networking is free and automatic;
  nodes publish their VPC IP. This is the recommended and documented path.
- **Mixed providers / home boxes / NAT**: the user brings WireGuard or
  Tailscale. We document the pattern and do **not** build tunnels or a routing
  plane — rejected 2026-07-16 (TLS, custom domains, proxy feature creep,
  phishing desk, and the customer still runs the nodes).

Say this limit in the README rather than letting people discover it. It is the
one thing that makes "add a third node" hard, and it is hard in a way the user
can fix in ten minutes with Tailscale.

## Limit 2: the rebalance gap — closed by shedding (SHIPPED)

With sticky ownership, starting node 3 does nothing for a loaded fleet *by
itself*: existing cells stay on nodes 1–2, and node 3 only picks up cells that
activate while unowned. The fix this section originally proposed has since
shipped, in keeping with principle #1 (no node↔node coordination):

- Each node publishes coarse load in its own node lease (resident cells, CPU,
  RSS, fds, pressured flag — `NodeLoadWire`, read back as advisory
  `CapacityPeer` records). Membership and expiry stay authoritative; load is
  only used to choose where an unowned cell should try to land.
- A pressured node **sheds**: `shed_one` in `celld/crates/logic/lib.rs`
  evicts the least-recently-used idle cell that holds no owed alarm, driven
  by the pure pressure classifier in `celld/crates/logic/pressure.rs`
  (watermarks, ceilings, a shedding latch that walks down to the low
  watermark). Demand shedding and pressure shedding share one candidate
  path, so they cannot disagree about what is safe to take.
- Released cells are re-acquired on next demand — the next request, or an
  alarm wake ([[alarms]]). A fresh node with spare capacity is the natural
  winner. No rebalancer service, no placement authority; the bucket stays
  the only coordinator and shedding is a local decision.

See
[placement-sheds-at-the-watermark](../designs/placement-sheds-at-the-watermark.md).
`linger` ([[cost]]) is the same mechanism seen from another angle:
linger is time-based release, shedding is pressure-based release. One code
path, two triggers.

## Limit 3: serverless containers thrash on hot cells

Deploying celld to Cloud Run/Lambda (`linger=0`) works for alarm-driven and
low-concurrency cells. But with a round-robin platform LB and no
container→container reachability, two concurrent requests for the same hot cell
land on two containers, and the second **steals ownership** rather than proxying
— ownership ping-pongs and every steal costs a CAS plus a restore. Correct
(fencing holds), but slow and expensive.

⇒ Serverless deployment is for sparse/scheduled workloads. Request-heavy cells
want addressable nodes. Do not let the serverless story imply otherwise.

## Local vs global pools

A "local cluster" (one region, one VPC) is the clean case: private IPs, free
intra-region traffic, bucket in the same region, sub-ms proxy hops.

A "global pool" works with the same zero-join mechanics, but the bucket is an
anchor with honest consequences ([[regional-pinning]]): every node coordinates
through one bucket in one region, so a node in Singapore acquiring a cell pays a
cross-region round-trip for the CAS plus the LTX restore, and egress if the
bucket is AWS S3 rather than a zero-egress store ([[ownership]]
recommends R2/Tigris for exactly this). Cell _placement_ should therefore prefer
the node nearest the caller — which the demand-driven acquisition in this design
already produces naturally — while durability stays anchored to the bucket's
region. Global pool: yes. Global durability: no, and do not imply it.

## The honest ladder

- **1 node.** Correct and complete. All durable state is in the bucket, so node
  loss costs availability until restart, never data. Most users stop here.
- **2 nodes.** Bought for _availability_, not capacity: node 1 dies, node 2
  takes over on demand within lease TTL + restore.
- **3+ nodes.** Bought for capacity — real now that shedding (Limit 2 above)
  is shipped: a pressured node releases idle cells and spare capacity wins
  them on next demand.

## Consequences for v2 (inference)

- Ship `curl | sh` + `celld --no-control-plane --bucket ...` as _the_
  standalone scale-out documentation.
  The headline is "there is no join command," and it is a genuine differentiator
  against every Raft-shaped competitor ([[competitors]]).
- Requirements this puts on the binary: **static musl build, no runtime deps**
  (V8 is linked in, so the artifact is large but self-contained), arch detection
  in the installer, systemd/launchd unit generation, and cluster-secret
  bootstrap through the bucket so no flag is needed on node 2. None of these are
  research problems; all of them are the difference between the demo landing and
  not.
- Load-publication + LRU shedding shipped (Limit 2 above), so "add a node"
  is no longer a false promise for capacity.
- Document the private-network requirement and the Tailscale recipe explicitly.
- DST should cover: node joins mid-flight, node dies holding N cells,
  partitioned node self-fences on lease loss, and two nodes racing to acquire
  the same released cell ([[deterministic-sim-testing]]).

### Direct reachability diagnostic

`celld diagnose --peer NODE_ID` distinguishes an advertised address from a
verified peer. It validates the local listener, advertise address, and bucket;
reads the selected live node lease; connects directly to its recorded address;
and verifies a fresh Ed25519 challenge against the public key in that lease.
The command never acquires a lease or writes cell ownership. Managed mode uses
the cached installation and does not require CMCP to be reachable. Standalone
mode accepts the ordinary `--no-control-plane --bucket ... [--endpoint ...]`
flags and standard AWS credential chain.

Loopback is reported as same-host-only, RFC1918/ULA as private-network scope,
and neither is promoted to “peer reachable” without a successful direct probe.
An idle lazy-lease node has no authoritative node record and therefore cannot
be verified by this bucket-rooted probe until it owns a cell.

## Sources

Inference over [[design-a-runtime]] (activation/proxy path, node leases),
[[design-principles]] #1/#2/#4, [[ownership]] (lease mechanics,
fencing), and the 2026-07-16 topology/routing-plane decisions in the retired log
(`git show 1100d816:wiki/history/log.md`).
DigitalOcean list prices (droplets from ~$4–6/mo, VPC free, load balancer
$12/mo) as of 2026-07, not re-verified this pass.
