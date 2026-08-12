# Optimizing writes: from per-PUT acks to a replicated log tier

Status: design sketch, 2026-08-12. Nothing here is committed work; this
records the argument that led to the shape, the economics that motivate
it, and the three proof obligations it creates. Provenance: the July
14 – August 12 R2 bill, the lab fleet's measured cadences (episodes
`ltx-compaction-ab` and `fleet-exploration`), and the launch-thread
criticism of the ~90 ms durable-write floor.

## The bill that started it

The August billing cycle cost $616.04 of R2 across the account, and
after removing Deno Deploy's share (the squashfs buckets own ~93% of
the storage line), celld's month of lab abuse cost roughly:

| line | ops | cost | what it actually was |
| --- | --- | --- | --- |
| Class A (PUT/LIST) | 77.5M | $351 | durable writes, mostly; leases a flat $2.10/day; activation storms in spikes |
| Class B (GET) | 357M | $129 | pre-compaction restore storms — the Aug 10-12 fence nights are visible as bars |
| storage | ~10 GB | ~$2 | a rounding error |

Two structural facts follow. First, **celld's S3 cost is op-count, not
bytes** — retention barely matters, batching is everything. Second, the
bill decomposes into a flat coordination floor (leases: one CAS per
node per TTL/3 = $3.50/node-month) plus a load-proportional write line
(one PUT per durable write batch: $4.50/M) plus incident-shaped read
storms (which the additive-L1 compaction, landed 2026-08-12, already
cut ~100× at the restore-plan level).

## Pricing celld against a web app on Postgres

Rates: R2 as above; per-cell write batching only helps when concurrent
writes share a cell; managed-Postgres prices are list (Neon/Supabase
low end, multi-AZ RDS high end).

**S1 — small SaaS.** 10 req/s, 2 writes/s, 10k mostly-idle tenants.
Traditional: $12 VM + $19–25 serverless Postgres ≈ $31–37/mo. celld:
$12 node + $23 write ops + $3.50 lease ≈ $39/mo. A wash; true hobby
scale favors serverless-everything over any always-on node.

**S2 — mid B2B SaaS.** 300 req/s, 30 writes/s, 10k resident cells, HA
required. Traditional: 2–3 app VMs + multi-AZ RDS ≈ $300–400/mo.
celld: 3 × $48 nodes (takeover is the HA) + $351 write ops + $11
leases ≈ $505/mo, or ≈ $270 with a favorable 3× per-cell batch.
Comparable, ops-dominated; the nodes are cheap and the PUTs are not.

**S3 — resident stateful (agents, rooms, sessions).** 20k concurrently
resident cells with WebSockets, 50 writes/s. Traditional is where DIY
gets ugly — app servers + Postgres + Redis + sticky routing + failover
code ≈ $500–1,000/mo plus owning that engineering. celld: 8 nodes
($384) + $200–585 writes ≈ $600–1,000/mo. A cost tie; the model is the
win. The same population on Cloudflare DO duration pricing is roughly
$83,000/mo — the landing page's comparison, still a 100× story.

**S4 — write-heavy ingestion.** 500 writes/s. Postgres yawns at it for
$130–260. celld today: 1.3B PUTs/mo = $5,850 unbatched, maybe $1,200
with realistic per-cell batching. celld loses badly.

Summary: against duration-priced platforms celld wins 10–100×; against
DIY it ties on dollars and wins on deleted engineering; against a naked
database it ties at low write rates and loses in proportion to write
rate. The write line is the product's economic exposure, and the ~90 ms
durable-write floor (one R2 round trip, by design) is its performance
exposure — the single most-asked question in the launch thread.

## The proxy ladder

The obvious move is a proxy in front of S3 that bundles many small
PUTs into few large ones — WarpStream's proven economics. Walking the
design space:

**A stateless group-commit gateway** must hold every PUT open until
the bundle lands in R2, because acking earlier converts RPO=0 into
RPO=flush-interval — the one property the product swears by. So it is
a pure cost win: ack latency *rises* by ~half the flush interval, and
the gateway sits on the critical path of every durable write. Batch
factor per node at 100 ms flush: 50× at 500 writes/s, 3× at 30/s, none
at 2/s. A cost dial traded against latency, useless for latency.

**A proxy with an unreplicated authoritative disk** (ack on its local
fsync, upload behind) accepts bounded acked-write loss on a single
machine failure. But the celld node already *has* a disk with the
working SQLite on it; relaxing the output gate to ack on local fsync
with write-behind upload gives the identical guarantee class with no
new service, no extra hop, ~1 ms acks, and free bundling. An
unreplicated authoritative proxy is node-local write-behind with extra
steps. (The node-local flag remains worth shipping on its own as an
honest-RPO knob — see "sequencing".)

**A replicated authoritative disk tier** — 2–3 disks, synchronous
replication, ack at fsync quorum — is the version that earns the word
"authoritative": RPO=0 against single-machine loss, ~5 ms acks, S3
demoted to a leisurely cold tier, ops cost collapsed. Priced as a
separate service, this is the Aurora/Neon storage-tier shape, and it
reads like a second company: quorum membership, failover, fencing
between the log tier and S3 — harder to operate than the Postgres it
competes with, and an inversion of the founding "S3 is easier to buy
than etcd" answer.

| rung | acked write lives | RPO vs one machine | write latency | Class A cost | new ops burden |
| --- | --- | --- | --- | --- | --- |
| today | your bucket | 0 | ~90 ms | high, per-PUT | none |
| node write-behind | node disk | ≤ flush window | ~1 ms | ~zero | none |
| EBS write-behind (below) | network-replicated volume | 0 (≤ flush window vs AZ loss) | ~1–2 ms | ~zero | volume choreography |
| replicated log tier | quorum disks | 0 incl. AZ loss | ~2–5 ms | ~zero | a distributed system — unless it is celld |

## The synthesis: build the log tier into celld

Two observations collapse the "second distributed system" objection.
The membership, epoch, and fencing problems of a log tier are the same
problems celld already solved once, with S3 CAS as the arbiter — the
log tier can lean on the identical machinery. And celld nodes already
run on every machine with a disk, already speak a signed peer
transport, already carry a deterministic simulator built to grind
exactly this class of protocol, and — as of this week — already have a
compactor whose input contract is "runs of LTX frames," which is what
a bundle is.

The shape that falls out:

- **Each node keeps one WAL stream for all its cells. That stream is
  the bundle.** Node-level, not per-cell: fan-out stays 1→2 regardless
  of resident count, and the bundling batch factor is the node's whole
  write rate, not one cell's.
- **The stream replicates synchronously to two peer nodes** chosen by
  the node and recorded in its S3 lease/ownership records, so
  membership and epoch fencing ride the existing CAS machinery. A
  durable write acks at fsync quorum (owner + followers), in
  VPC-round-trip time.
- **The bucket becomes the tiering target**: the owner uploads bundle
  segments on a flush interval measured in seconds, and the additive
  compactor consumes bundles directly into per-cell L1s — the bundle
  never needs to be split back into per-cell L0 objects (which would
  refund the savings). The restore-plan calculator learns one more
  level; the epoch-seal cut generalizes to a certified TXID.

What this buys, all from one design: durable writes at ~2–5 ms instead
of ~90 ms (the launch criticism), Class A reduced by the node-level
batch factor (S4 drops from thousands to tens of dollars; S2 flips
from losing to Postgres by $100 to beating it by half), and the BYO
thesis intact — no external dependency appears, and the customer's
bucket remains the durable spine, seconds behind instead of on the ack
path.

## The three proof obligations

1. **Takeover gathers a tail.** Today the bucket is the whole truth.
   With in-fleet replication, a takeover must fence via CAS, collect
   the dead node's log tail from its followers, certify the longest
   quorum-acked prefix, and seal *that* cut. `read_or_seal` extends to
   this, but its safety argument must be re-derived and DST-ground.
2. **Zombie appends land on peers, not in the bucket.** A fenced
   owner's late frames go to followers who may not yet know about the
   fence. Appends must carry epochs; followers must persist seal marks
   and refuse appends at or below a sealed epoch — the existing
   fencing discipline, enforced at a second surface.
3. **The RPO statement changes shape.** "RPO=0 against anything up to
   bucket loss" becomes "RPO=0 within the replication factor": losing
   every holder of an un-tiered tail simultaneously loses acked
   writes. With placement anti-affinity and a short tiering lag this
   is a budget most customers would sign, but it must be stated in the
   docs, not discovered.

## Alternatives kept in the back pocket

- **Node-local write-behind flag** (rung 2): days of work, captures
  the full latency and cost win for customers who accept
  Postgres-on-a-VM durability semantics, and is the natural first
  shipping increment while the log tier is designed.
- **S3-virtualizing sidecar**: presents the ordinary per-file S3 API,
  bundles inside, synthesizes LIST/GET from an index. Its virtue is
  zero engine change — every existing safety proof survives verbatim —
  at the price of owning an index and a read-translation layer. The
  fallback if the in-engine path stalls.
- **Shared regional proxy** (true WarpStream shape): batches across
  nodes, which only matters for small fleets with low per-node write
  rates; carries the ack-path SPOF; not worth its operational weight
  here.

## Prior art, mapped to our risks

The design sits in well-charted territory; each precedent below
retires a specific risk rather than being generic inspiration.

- **Apache BookKeeper is the 1:1 architectural match** with ZooKeeper
  where we would put S3 CAS: dumb storage nodes holding replicated log
  segments, an external metadata master owning membership and epochs,
  fencing tokens enforced at the storage nodes (our zombie-append
  obligation, hardened by a decade of Pulsar production), and ledger
  recovery — read the tail from a quorum, compute last-add-confirmed,
  seal — which is our tail-gather-and-seal obligation verbatim.
  Reading BK's ledger recovery and fencing design is the single
  highest-value derisk.
- **Vertical Paxos / Viewstamped Replication** give the theory frame:
  replication with reconfiguration delegated to an external
  configuration master is a proven protocol family, and celld's
  S3-CAS epoch machinery is that master. The proofs we must re-derive
  have published skeletons. From the same family, **chain replication
  with an external config master tolerates f failures with f+1
  replicas** (quorum needs 2f+1): with S3 as master, two disks
  tolerate one loss — possibly cheaper and simpler proofs than a
  quorum protocol.
- **Neon's safekeepers** are the closest open-source implementation:
  Postgres WAL streams acked at quorum, tiered to S3, with a
  documented consensus protocol and a TLA+ spec to crib. The project
  already has TLA+ practice (CelldPersistence.tla).
- **WarpStream** validates the bundle-file + index + background
  compaction data plane as the S3-cost fix at commercial scale.
  **AutoMQ** is nearly our final shape by another route: a small
  authoritative WAL on EBS, tiered to S3, leaning on the block
  store's internal replication instead of an application quorum. That
  suggests an extra derisking rung: the write-behind flag pointed at a
  network-replicated disk (EBS/Hyperdisk) yields ~RPO=0 against
  machine loss with zero new protocol — sellable while the real tier
  is designed, though useless for bare metal, which is why the
  in-fleet tier remains the destination.
- **Kafka's ISR + KIP-966, BookKeeper's LAC, and Aurora's VCL** are
  three independent namings of "the certified quorum-acked prefix,"
  with a documented catalog of data-loss edge cases (unclean
  elections, the KIP-101/279 truncation bugs) to seed the DST's
  failure hunt. **FoundationDB's tlog/epoch recovery** is the
  existence proof that a simulation-tested log tier of exactly this
  kind reaches industrial strength — validating the DST-first plan.

## The EBS write-behind rung, designed

`CELLD_OUTPUT_GATE=0` already exists: it removes the durability wait
from writes, so an ack means "committed locally" instead of "proven in
the bucket." That flag is the latency knob. It is **not** yet
write-behind, because three gaps remain, one of which is a trap:

1. **The seal eats the acked tail on a plain crash restart.** A
   restart without a clean-reload certificate takes the cold path:
   seal the bucket epoch at its max TXID, delete the local database,
   restore from the bucket. That anti-resurrection machinery exists so
   a fenced owner's late writes can never reappear — but with the gate
   off, the local WAL above the bucket's seal *is the acked data*.
   Today, gate-off plus a segfault means systemd restarts the node two
   seconds later and deliberately discards acked writes sitting intact
   on its own disk. Any write-behind mode must first fix this.
2. **Ack must provably mean fsync.** With the gate on, bucket
   durability made local sync semantics irrelevant. With it off, the
   ack must mean the WAL is fsync'd through to the volume
   (group-commit per few milliseconds); the managed Db's `PRAGMA
   synchronous` posture must be verified and probably pinned.
3. **The cost win needs an upload-cadence knob.** The gate changes
   when we ack, not when we upload: the sync loop is
   dirty-notification-driven, so per-cell PUTs continue at nearly the
   gate-on rate. Bundle economics require a flush interval / debounce
   on the upload side.

The feature that closes gap 1 is **same-epoch local-tail adoption**: on
restart, a properly fenced successor replays the local WAL above the
bucket seal into its epoch instead of discarding it. On AWS the fence
has hardware help — EBS volumes attach exclusively, so holding the WAL
volume is a kernel-enforced single-writer arbiter — and the same
choreography extends to machine loss: detach the dead node's volume,
attach it to an in-AZ peer, replay, seal. Tail adoption is proof
obligation #1 of the log tier in single-replica miniature, which is
the strategic reason to build this rung first: it forces the small,
hardware-fenced version of the epic's hardest problem, and the
in-fleet tier then generalizes "replay from the volume" to "gather
from followers."

### Worked example: Discord on celld, AWS + S3

Workload: ~4B messages/day (46k/s average, ~150k/s peak), ~10M
concurrent users, long-tail rooms (even huge channels rarely exceed
~50 msg/s), every message durable before ack.

Fleet shape: WebSocket termination, not state, drives node count — at
a tuned ~25k connections per node, 10M concurrent is ~400 nodes
(~$100k/mo, the same order as any chat platform's gateway fleet). The
state rides along free: ~2M message-active rooms at ~0.5 MB resident
is 1 TB across the fleet, 2.5 GB per node. Archive at ~300 B/message
is ~1.2 TB/day to S3; with IA tiering, storage stays in the low
thousands monthly.

The write path across the rungs:

| | acks | S3 PUTs | write path $/mo | RPO budget |
| --- | --- | --- | --- | --- |
| today (sync S3) | ~50 ms | 46k/s (long-tail rooms defeat per-cell batching) | ~$600k | 0, to bucket |
| EBS write-behind | ~1–2 ms | 400 nodes ÷ 2 s flush ≈ 200/s | ~$6k (PUTs + volumes) | 0 vs machine; ≤ flush window vs AZ |
| in-fleet log tier | ~2–5 ms | same bundling | ~$3k | 0 incl. AZ loss |

Per-volume load is trivial and nothing is shared: 400 independent gp3
volumes, ~115 appends/s each against a 3,000-IOPS free baseline, ~1 ms
fsync. What *is* shared is the AZ failure domain: an EBS
control-plane event stalls (not loses) every WAL in that AZ at once,
and an AZ loss orphans its volumes' un-tiered tails — up to one flush
window of messages from that AZ. Many products sign that budget;
Discord's actual bar (quorum across three AZs) is what the in-fleet
tier matches. Edge cases: a 1k msg/s mega-channel is the *best* case
for WAL bundling but stresses single-cell fan-out (cross-node relay;
Discord shards announcement channels for the same reason); cold room
wake reads a post-compaction plan, tens of GETs, ~$1–2k/mo at
millions of wakes/day. The same population on duration-priced Durable
Objects is ~$8M/mo before request fees.

## Sequencing and sizing

The ack knob (`CELLD_OUTPUT_GATE=0`) exists today; what ships next, in
order: the upload-cadence knob (days — delivers the bundle economics),
the fsync-posture verification (days), then same-epoch local-tail
adoption (weeks plus DST — closes the crash-restart trap and makes
"EBS write-behind" an honest mode rather than a footgun). The flagship
claim stays RPO=0-to-bucket by default. Design and DST the log tier as
the next ownership-scale epic: no upstream to port this time,
safety-core surgery, months not weeks — but one coherent product at
the end, and the cost fix and the latency fix are the same code. The
migration story is the compaction level system: bundles are just
another level, and a mixed fleet reads both.

Open questions for the full design: follower placement policy and
anti-affinity; flush/tiering lag defaults and their RPO-budget
language; whether followers serve reads for their leader's cells
during takeover only or continuously; back-pressure when a follower
falls behind (ISR-style shrink vs write stall); and whether the lease
cadence itself should ride the log stream once one exists.
