# Regional pinning: what a cell is bound to, and by whom

**Summary.** DO's reliability complaint reduces to one sentence in the
orangecloud review: an object is "simply gone until placement recovers, and the
customer has nothing useful to act on" ([[durable-objects-reliability]]). The
defect is not that DO pins — every single-writer system pins something — it is
_what_ it pins to (one machine, in one colo), _who chooses_ it (the vendor), and
_who can recover it_ (only the vendor). The bucket spine ([[design-a-runtime]])
does not remove pinning; it moves the pin from a machine to a bucket and makes
the writer a lease. What remains pinned is the bucket's region, which is an
honest, far more available, customer-chosen dependency. Eliminating _that_ costs
consensus, and we should not pay it in the base model.

## The invariant you cannot escape

A cell is a single writer with strong consistency. At every instant exactly one
place is allowed to commit. Any design that removes that removes the product. So
"avoid pinning" is the wrong goal. The real questions:

1. Pinned to **what**? (a machine / a bucket / a quorum)
2. Chosen by **whom**? (vendor placement / customer configuration)
3. Recovered by **whom**, in **how long**, and is the wait **legible**?

Three coherent answers exist. DO takes the first; we take the second; Rivet's
paid FDB tier ([[rivet]]) takes the third.

|           | pinned to                 | failover bound                                | who recovers     | cost                                           |
| --------- | ------------------------- | --------------------------------------------- | ---------------- | ---------------------------------------------- |
| DO        | one machine in one colo   | "until placement recovers" — unpublished      | vendor only      | none (it's free and fast)                      |
| Cells     | one bucket (one region)   | node lease TTL + LTX restore (~30s + restore) | any node you run | one CAS + a restore                            |
| Consensus | a quorum spanning regions | election timeout                              | itself           | cross-region RTT on _every_ commit, 3–5× infra |

## Why DO pins to a machine

Not an oversight — it's the cheapest way to get the guarantee. Placement near
first access (or by `locationHint`/jurisdiction) then sticky; storage
co-located; the machine _is_ the writer, so no lease, no fencing, no
coordination round-trip on the commit path. You get single-writer semantics at
zero coordination cost. The bill arrives at failure: identity and location are
the same fact, so losing the location loses the identity, and only the party
that owns placement can restore it. Hence "nothing useful to act on."

## How the bucket spine unpins the machine

Mechanics are already fixed in [[design-a-runtime]] and [[object-storage-cas]];
the point here is what they buy:

- Durable state is LTX in the bucket. The node holds a _cache_ (NVMe replica),
  never the only copy. State has no machine affinity.
- Writer identity is `own.json` — a CAS'd record `{node, epoch, lease_key}` —
  plus the owner node's heartbeat lease. Identity is a **claim**, not a place.
- Failover: any node, in any AZ or region, that can reach the bucket observes a
  stale node lease, CASes `own.json` with `epoch+1`, restores LTX, serves.
  Bounded by lease TTL + restore, both customer-tunable. The epoch fences the
  old owner in the data path, so a zombie in a partitioned colo writes into a
  dead prefix and loses the replica lease.
- **Migration is the same operation as failover.** "Move this cell to Europe" =
  release the lease and let an EU node take it. DO has no such verb; we get it
  for free because ownership was never a location.
- Failure is legible: `own.json` says node X, X's lease expired at T, Y took it
  at epoch 7. Contrast with a status page that declines to name a root cause.

Machine pinning is therefore gone: node loss is a ~30s lease event, not an
outage, and you can run nodes in three AZs against one bucket.

Stronger still if ownership is released on hibernate ([[idle-economics]]): an
idle cell has **no owner at all**, so node loss is not even an event for it —
there is nothing to detect, take over, or race on. All of the failover machinery
above only ever runs for cells that were actively serving at the moment of the
failure, which for an ambient-agent fleet is a small fraction of the whole.

## What stays pinned: the bucket — and this is a real limit

Be honest about it. Buckets are regional, and there is **no commodity
cross-region compare-and-swap**:

- S3 bucket = one region. Cross-region replication is async ⇒ unusable for
  failing over a single-writer log (you would lose committed LTX).
- GCS multi-region buckets exist, but the strong-precondition semantics we rely
  on are not a cross-region consensus; Azure RA-GRS secondaries are async and
  read-only. R2 has location hints/jurisdictions, not a global writer.
- So: **a cell's durability domain = its bucket = one region.** If that region's
  object storage is unavailable, its cells cannot commit.

Three reasons this is still categorically better than DO's pin, and they should
be stated in exactly this order when someone asks:

1. **The pinned thing is orders of magnitude more available.** A machine fails
   routinely; a hardware fault takes a whole object set down. Regional object
   storage failing is a rare, newsworthy event.
2. **The customer chooses it**, and it is their account, their bucket, their
   region — not an assignment they discover during an incident.
3. **Compute is fully unpinned**, so the common failure (a node dies) is a lease
   timeout, and the rare failure (region down) still leaves the state readable
   in an open format with your own tools ([[access-protocols]]).

## If you want to survive a region anyway

Ranked by how much they cost us in principle-violation:

1. **Two buckets, async mirror, explicit promote.** Accepts RPO > 0; promotion
   bumps the epoch so the old region's writers are fenced on return. Cheap,
   honest DR, no architecture change. Document at M2+; do not sell it as
   transparent failover, because it isn't.
2. **A store that is itself globally strong.** If the object store provides
   globally-consistent CAS, the region problem is delegated to the vendor and
   _our design does not change at all_. Tigris claims strong global consistency
   with conditional writes ([[object-storage-cas]]) — this is the cheapest path
   to "no region pin" and it is a store-selection question, not a design
   question. **Open: verify the claim and its partition behaviour, then make it
   a conformance-suite tier.**
3. **Per-cell consensus across regions.** The only zero-RPO answer, and it
   breaks [[design-principles]] #1 (the bucket is the only coordinator) while
   importing the operational cost we are differentiating against. If ever: an
   opt-in tier for a small minority of cells, never the base model.

Latency is a separate axis and must not be confused with availability: DO pins
partly for _locality_. Unpinned writers can end up far from users. Our answer is
that placement becomes a **policy** (a hint recorded alongside ownership) rather
than a fate, and that reads can be served anywhere by replaying LTX, with writes
going to the owner.

## Consequences for v2 (inference)

- **State the durability-domain contract explicitly** in DESIGN.md: "a cell is
  as durable and as available as the bucket you point it at." DO's actual sin is
  having an implicit one that users discover during incidents.
- **DST must simulate region loss**, not just node loss: all CAS ops failing for
  a bounded interval, asserting no split brain, no lost commits, and clean
  resumption ([[deterministic-sim-testing]]).
- **Degraded read-only mode is a feature to build deliberately.** With the
  bucket unreachable a node cannot fence, so it must refuse writes — but it can
  serve reads from its NVMe replica with an explicit staleness label. "Readable,
  labelled stale, refusing writes" is a legible failure DO structurally cannot
  offer.
- Failover bound (lease TTL + restore) is a **published number**. The
  restore half is measured: p50 1.9 ms warm, 57 ms with LTX restore, 0.72 s
  at 62 MB (REMEASURE-2026-07-24). It is the direct answer to "until
  placement recovers."

## Sources

Derived from [[durable-objects-reliability]] (incident + orangecloud review,
snapshots in `raw/`), [[object-storage-cas]] (CAS matrix, lease economics),
[[design-a-runtime]] (ownership mechanics), [[rivet]] (FDB tier as the consensus
comparison). No new external sources; conclusions are inference.


