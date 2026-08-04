# Global topology: geo-DNS pools, cross-region buckets, worked pricing

**Summary.** A four-region pool sharing one us-west bucket works, but the shape
is specific: **steady-state serving is local and fast everywhere; activation and
synchronous durability pay the full distance to the bucket** (~360ms activation
from Tokyo, ~525ms from Sydney, vs ~75ms in us-west). For a fleet of long-lived
warm cells that is an acceptable one-time cost; for sparse or frequently-cycled
cells it is disqualifying. The better answer for a genuinely global deployment
is **one bucket per region with the region encoded in the cell ID** — which is
also exactly what DO does (an object lives in one colo; Cloudflare just hides
it). Worked pricing below: ~800 resident agents across 4 regions costs ~$127/mo
self-hosted vs ~$3,313/mo on DO — but DO buys ~300 PoPs and zero ops, which four
boxes do not.

## Why "global durability, no": buckets are regional

Not a limitation we chose — there is **no commodity cross-region
compare-and-swap** ([[regional-pinning]]). S3 buckets are single-region;
cross-region replication is asynchronous, so it cannot fail over a single-writer
log without losing committed LTX. GCS multi-region and Azure RA-GRS do not give
the strong precondition semantics across regions that the lease depends on.

So one bucket = one durability domain = one region. Four nodes on one bucket
means: **all state lives in us-west.** If us-west object storage is down, all
four regions stop committing, including Sydney. Tokyo's writes also take longer
to become durable — the output gate holds each write's response for the full
round-trip to us-west — so RPO stays zero but write *latency* grows with
distance to the bucket.

## What an Asia node on a us-west bucket actually costs

Estimated public-internet RTTs (not measured this session): us-west↔Tokyo
~105ms, us-west↔eu-west ~150ms, us-west↔Sydney ~160ms. Same-region S3 small-op
latency ~20-30ms p50 ([[object-storage-cas]]); cross-region op ≈ RTT + ~15ms
service.

The critical question is **which operations touch the bucket at all**:

| operation                                 | bucket ops                                  | us-west    | Tokyo           | eu-west    | Sydney     |
| ----------------------------------------- | ------------------------------------------- | ---------- | --------------- | ---------- | ---------- |
| warm request (owned + resident)           | **none**                                    | local      | local           | local      | local      |
| cool activation (unowned)                 | GET own + CAS PUT + LTX GETs ≈ 3 sequential | ~75ms      | ~360ms          | ~495ms     | ~525ms     |
| `stash()` with flush-on-write             | 1 PUT                                       | ~25ms      | ~120ms          | ~165ms     | ~175ms     |
| write, gated (default): 1 upload on the path | 1 PUT                                    | ~25ms      | ~120ms          | ~165ms     | ~175ms     |
| write, gate off (`CELLD_OUTPUT_GATE=0`)   | none on path                                | local      | local           | local      | local      |
| node lease renewal                        | 1 PUT / 30s                                 | background | background      | background | background |
| request to a cell owned in another region | proxy hop                                   | —          | eu→Tokyo ~230ms | —          | —          |

**The good news is the first row.** DESIGN.md's warm tier does zero bucket round
trips, so a Tokyo user hitting a Tokyo-owned resident cell never touches
us-west. Distance is paid on _transitions_, not on traffic.

⇒ Worth it when cells are long-lived and warm: a 360ms activation amortised over
hours of local serving is nothing. **Not worth it** when cells cycle —
`linger=0` plus a far bucket means every request pays half a second, and the
[[durable-execution-fibers]] `stash()` decision compounds it: flush-on-stash
from Sydney is 175ms _per checkpoint_. For a far-from-bucket region, the
async-stash opt-out stops being an optimisation and becomes mandatory.

## How you actually get a global network: shard, don't stretch

DO does not give you a global object either. A DO lives in **one colo**; a
"global network of Durable Objects" means many objects, each somewhere, with
routing that finds them. The honest equivalent:

**One bucket per region, region encoded in the cell ID.** `tok_a1b2c3` lives in
the Tokyo bucket, served by Tokyo nodes; `syd_...` in Sydney. Then:

- Activation is local everywhere (~75ms, not ~525ms).
- `stash()` flush is local — the durability question stops being regional.
- Failure domains are independent: us-west S3 down does not stop Sydney.
- Region is part of identity, so routing needs no registry, no lookup service,
  and no consistent hashing — the SDK reads the prefix and picks the endpoint.
  This mirrors DO's jurisdiction/`locationHint` concept.

Cost: a cell cannot migrate between regions (its state is in another bucket).
That is a real constraint, and it is the same constraint DO has. Migration =
export/import, an explicit operation, not a transparent one. **This is a natural
future control-plane capability** (ry, 2026-07-23): drain the cell, copy its LTX
to the target region's bucket, re-home the region-prefixed ID — tedious by hand,
one operation hosted ([[product-shape]]).

**Recommendation: one bucket per region is the default for multi-region; one
bucket for many regions is a valid special case for warm, long-lived,
latency-tolerant fleets.** Say which one the docs mean.

## A node receives a request for a cell in another region

**First: geo-DNS and region-sharding do not compose, and conflating them is the
source of this question.** They are two topologies with opposite routing rules:

- **One bucket, many regions** — any node can serve any cell, so _nearest node
  wins_ and geo-DNS is exactly right.
- **Bucket per region** — a cell can only be served where its state lives, so
  _the cell's home region wins_ and geo-DNS is actively wrong. You want
  per-region endpoints (`tok.example.com`, `syd.example.com`) with the SDK
  choosing by the cell's ID prefix, not by proximity.

With a region-aware SDK the misdirected case is rare by construction. When it
happens anyway (webhooks, browsers, curl, a stale hint):

1. **307 redirect** to the owning region's endpoint — SDK and browsers follow
   and cache; costs one extra RTT once.
2. **Proxy** for callers that will not follow redirects (some webhook senders).
   Correct, and pays the full cross-region hop on every request — acceptable as
   a fallback, never as the design.

### The correctness trap to write down

A node must **parse the region prefix and refuse before it reaches the
acquisition path.** The naive flow — "no `own.json` for this cell? CAS-acquire
and restore" — would, in the EU, look in the _EU_ bucket, find nothing, and
happily create a **new empty cell with the same name** while the real one keeps
serving in Tokyo. Silent divergence, two live cells, no error raised.

This is the one place where region-sharding introduces a failure mode that
single-bucket does not have, and it must be a hard precondition in the
activation state machine plus a DST assertion ([[deterministic-sim-testing]]):
_acquisition is only legal for cells homed to this node's bucket._

New cells choose their region at creation (explicitly, or defaulting to the
receiving node's region) — DO's `locationHint` semantics.

## Do we need consistent hashing? No — and adding it would cost us

Direct answer to "do the nodes do that themselves": they do not, and they should
not. Consistent hashing exists to let every node _compute_ who owns a key
without talking. This design _records_ ownership in the bucket instead
([[design-principles]] #1), which is why there is no membership protocol, no
failure detector, and no quorum ([[adding-nodes]]).

Adopting consistent hashing would require all nodes to agree on the membership
set — reintroducing exactly the machinery we deleted — and it would place cells
**by hash, i.e. at random geographically.** For a geo-DNS pool that is actively
wrong: you want a Tokyo user's cell on the Tokyo node, and a hash function
guarantees it usually will not be.

Demand-driven placement gets locality for free: whichever node receives the
first request acquires the cell, and geo-DNS means that is the nearest node. The
LRU-shedding fix in [[adding-nodes]] inherits this — a released cell re-pins
wherever demand next appears, which is again the nearest node with capacity.

The cost is a lookup on cache miss (one GET, ~25ms local / ~120-175ms
cross-region), mitigated by SDK hint caching. That is the right trade.

## Worked example: 4 regions, geo-DNS, conservative

Assumptions deliberately unfavourable to us: **30 MB per resident cell** (ry's
worst case, before any of the plausible 10× engineering), 6 GB usable per 8 GB
box ⇒ **~200 resident cells/node**, 800 total. Boxes: Hetzner where available
(~€7 ≈ $8 for 8 GB), Vultr/DigitalOcean-class for Tokyo and Sydney where Hetzner
has no presence (~$48 for 8 GB). List prices, approximate, not verified this
session.

| line                                      | cost/mo   |
| ----------------------------------------- | --------- |
| us-west node (Hetzner-class, 8 GB)        | ~$8       |
| eu-west node (Hetzner-class, 8 GB)        | ~$8       |
| Tokyo node (Vultr/DO-class, 8 GB)         | ~$48      |
| Sydney node (Vultr/DO-class, 8 GB)        | ~$48      |
| bucket: R2, 8 GB stored + ~2.4M writes/mo | ~$15      |
| **total, 800 resident agents**            | **~$127** |

**Use R2 or Tigris, not S3, for multi-region.** Cross-region GETs from AWS S3 to
non-AWS compute are internet egress at $0.09/GB — with four regions restoring
LTX across the Pacific that is the line item that eats the budget. Zero-egress
stores remove it entirely ([[object-storage-cas]] already recommends this for
BYOB).

### The same 800 agents on Durable Objects

Duration only (800 × 331,776 GB-s − 400,000 included) × $12.50/M:

| residency profile | DO duration    | self-hosted | ratio |
| ----------------- | -------------- | ----------- | ----- |
| 24/7 resident     | **~$3,313/mo** | ~$127       | ~26×  |
| 8 h/day resident  | **~$1,101/mo** | ~$127       | ~8.7× |

Requests, rows written and storage add to the DO side; ignored here because they
are small next to duration, which is the honest simplification.

### What DO buys for that money, and we should not pretend otherwise

- **~300 PoPs vs our 4 regions.** A user in São Paulo or Mumbai is ~10-30ms from
  a Cloudflare colo and 150-250ms from our nearest box. If end-user latency
  everywhere is the requirement, four boxes are not a substitute and no cost
  argument fixes it.
- Automatic placement, no capacity planning, no box to patch — the operational
  floor is DO's real moat ([[do-cost-crossover]]).
- Adding a region for us is provisioning a VM; for them it is nothing.

The honest pitch is therefore **not** "cheaper global network." It is: _if a
handful of regions is enough for your users, resident agents cost ~10-25× less
and you keep your state._

## Adding the fifth region

Provision a box, `curl | sh`, `celld up --bucket ...`, add the IP to geo-DNS. No
rebalance storm: existing cells stay where they are until released, then demand
re-pins them — and the new region's users trigger local acquisition on their
next activation. Migration is lazy and free. (Under the per-region-bucket model,
the new region starts empty and only serves new cells homed to it, which is the
same property stated differently.)

## Consequences for v2 (inference)

- Support **a bucket per region with region-prefixed cell IDs** as the
  documented multi-region shape; keep single-bucket-many-regions as a labelled
  special case. Region-in-the-ID means routing needs no new infrastructure.
- The `stash()` durability default ([[durable-execution-fibers]]) interacts with
  distance: flush-on-stash must be per-deployment configurable, because 25ms in
  us-west and 175ms in Sydney are different products.
- Recommend zero-egress stores (R2/Tigris) for any multi-region deployment, and
  say why in one sentence in the docs.
- Publish the latency table above **as measured numbers** once there is a
  testbed; everything here is estimated RTT arithmetic.
- Never claim "global network" parity with Cloudflare's PoP count.

## Sources

Inference over [[regional-pinning]], [[object-storage-cas]] (S3 latency, egress,
CAS matrix), [[adding-nodes]] (join/routing model), [[do-cost-crossover]] and
`raw/2026-06-19-cloudflare-do-pricing.md` (duration meter). RTTs and VPS list
prices are estimates, not measurements; density assumption is ry's 30 MB worst
case, 2026-07-22.


