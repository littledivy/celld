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

## In-fleet replicated log tier: the design

This section turns the synthesis sketch into decisions. Each decision
names its rationale and its prior-art anchor; the three proof
obligations above resolve into specific mechanisms here.

### Topology and the ack rule: write-all, ack-all, reconfigure fast

Each node maintains **one log for all its cells** (the node log), and
streams it to **two follower nodes** over the existing signed peer
transport. A durable write acks when the frame is fsync'd on the
leader **and every follower in the current ensemble** — write-all,
ack-all — not a majority quorum.

Why write-all: it is what makes recovery and fencing simple enough to
prove. If every acked frame is on every follower, then sealing *any
one* follower blocks a zombie leader from completing further acks
(ack-all cannot succeed once one member refuses), and the certified
prefix at recovery is just the longest contiguous prefix on any sealed
follower — no quorum-intersection reasoning, no KIP-966-class
unclean-election corners. This is BookKeeper's shape, and chain
replication's f-tolerance-with-f+1-replicas economy: three disks
tolerate two losses of any kind for acked data.

Write-all's classic price is availability — one slow follower stalls
acks — and the classic cure is the one celld is uniquely positioned to
apply: **ensemble change through the external configuration master**,
with **the bucket as the catch-up mechanism**. A follower only ever
holds the open, un-tiered fragment of the log (see follower storage
below), so a replacement follower needs no history at all. The
reconfiguration rule: the leader force-tiers the open fragment to S3
through offset X (a PUT it was about to do anyway, done early), CASes
its log record to the new ensemble with "fragment begins at X," and
the new follower joins empty — every frame it will ever be asked
about is ≥ X. There is no degraded window: at every instant, acked
data = bucket ∪ every member of the current ensemble, so the failure
budget holds through reconfigurations unchanged. The swapped-out
follower's copy becomes garbage that recovery never consults (the log
record names the final ensemble; only its members get sealed), and
the sick follower's cooperation is never needed — the leader holds
every frame locally, so the flush excludes it entirely.

Reconfiguration latency is therefore one flush plus one CAS: it
scales with open-fragment size, which the flush interval caps — the
same dial that bounds the RPO window and the S3 op rate also bounds
how long a follower swap takes. This is BookKeeper's ledger-fragment
model with one improvement: their closed fragments stay on bookies
and recovery walks them; ours are closed by tiering, so S3 holds
every closed fragment and disks only ever carry the open one. In
protocol-family terms it is Vertical Paxos with S3 as the auxiliary
master — the trick celld's ownership already plays, at a second
altitude.

Star topology (leader fans out to both followers) rather than chain:
at replication factor 2 the bandwidth saving of a chain is negligible
and the star keeps one fewer failure mode in the ack path. Chain is
noted as a bandwidth optimization if replication factor ever grows.

### Membership, epochs, and fencing

A new S3 record per node, `log/<node>.json`, CAS-guarded like every
other coordination record, holds: the current ensemble, the log epoch,
and the tiered-through offset. Every append carries (leader, log
epoch, offset). A follower accepts an append only if it matches the
follower's current view of the ensemble and epoch, and **persists a
seal mark** when told an epoch is closed, refusing everything at or
below it afterward — obligation #2's mechanism, BookKeeper's fencing
token made explicit.

The order of operations at any epoch change (reconfiguration or
recovery) is always: CAS the log record first (S3 is the root of
truth), then seal followers, then proceed. A follower that missed the
memo cannot enable acked-write loss, because ack-all requires every
member and at least one member is sealed.

The node lease and cell ownership machinery are **unchanged**. S3
remains the authority root; the log tier changes where durability
lives, not who owns what. Consequence worth stating: an S3 outage
still fences nodes via the lease path exactly as today — the log tier
does not add S3-independence for authority, only for the write path
(writes keep acking through a brownout; tiering lags and follower
disks absorb the window).

### Node-log recovery: restore the bucket first, change nothing else

The single most risk-reducing decision in this design: **recovery
makes the bucket complete again before any cell takeover proceeds, so
the entire per-cell ownership, seal, and restore machinery stays
byte-for-byte as it is today.**

When node N dies, the first peer that needs N's cells (or notices via
the existing diagnosis paths) runs node-log recovery, once:

1. CAS `log/N.json` to a bumped epoch marked `recovering` — the fence.
2. Seal both followers of N's final ensemble; each returns its final
   contiguous offset and refuses further appends for the old epoch.
3. Certify the tail: the longest contiguous prefix of the open
   fragment on any sealed follower (write-all makes any follower
   sufficient for acked data; taking the max also preserves
   acked-but-unconfirmed frames, which is safe — delivering an
   unacked write is allowed, losing an acked one is not). Closed
   fragments are already in the bucket by construction.
4. Upload the certified tail to S3 as ordinary bundle segments, then
   CAS the log record to `sealed, tiered-through = certified offset`.
5. Done. Per-cell takeovers now find a complete bucket and run today's
   `read_or_seal` path untouched.

The recovery races (two peers attempt it; recoverer dies mid-way) all
collapse onto CAS idempotency: every step is either a CAS or an
idempotent upload keyed by (epoch, offset), so a second recoverer
re-runs harmlessly. Recovery moves at most one flush window of data —
seconds of megabytes — so cell takeover latency gains a small additive
step, not a new tail.

If every holder of the tail is lost simultaneously (leader disk plus
both followers), the certified prefix stops at the bucket: acked
writes inside the final flush window are lost. That is obligation #3's
budget, bounded by placement (below) and the flush interval.

### Bundles, tiering, and follower storage

Bundle segments are node-scoped objects,
`log/<node>/<epoch>/<seq>.ltxb`, each a concatenation of per-cell LTX
frame runs with a footer index (cell → byte ranges). The additive
compactor consumes bundles directly into per-cell L1 objects — the
bundle is a node-scoped L0 that never gets split back into per-cell
L0 objects (which would refund the savings). The restore-plan
calculator consults the node-log manifest only for the un-compacted
window; steady-state plans read per-cell levels exactly as today.

The leader tiers on a flush interval (seconds; the cost dial) and
gossips tiered-through offsets on the replication stream. Followers
truncate their copy of the log behind that offset, so follower disk
usage is O(flush window + tiering lag) — megabytes, not a second copy
of the database. A follower serves no reads; it is a durability
witness with a small disk.

### Placement

The leader picks followers from the peer records already in S3,
extended with a locality label (AZ on cloud, rack/site on metal).
Anti-affinity is a filter at selection and reconfiguration time:
followers in two distinct localities gives RPO=0 through the loss of
any one locality. Placement is policy over existing records, not new
coordination.

### What the DST must grind

The deterministic model gains the log state machine (append, ack,
seal, reconfigure, recover) and these adversarial scenarios become
named tests: zombie leader appending through a stale follower during
recovery; leader crash mid-append (torn frame at one follower);
follower lag crossing a reconfiguration; a reconfiguration racing
recovery (the CAS decides which ensemble is final); two racing
recoverers; recovery racing a cell takeover; S3 unavailable during
ensemble
change (writes stall or continue per the ack rule — prove which);
seal-mark durability across follower restart. The ISR/KIP-966 and
BookKeeper bug catalogs seed this list; FDB's simulation culture is
the existence proof that this grinds to industrial strength.

### The operator interface

celld's promise is that complex distributed-systems problems collapse
into cells and Workers, and in v0.1.0 the durability half of that
promise was one noun: you provide a bucket. The log tier must not
grow the interface. The test for every decision below is: does the
operator still just provide a bucket and some nodes?

**It is on by default, adaptively, because it provisions nothing.**
Followers are ordinary celld nodes, using disks they already have,
discovered through the peer records that already exist in the bucket.
A node with no available peers — a fleet of one, the first node of a
new fleet, a fleet whose other nodes are down — acks through the
bucket exactly as v0.1.0 did, automatically. As peers appear, nodes
recruit followers and the fleet's write path upgrades itself: faster
acks, collapsed op costs, no flag touched. There is no cluster to
create and no membership to declare; the ensemble is an optimization
the fleet applies to itself when it can.

**One dial replaces the flag zoo.** `CELLD_OUTPUT_GATE`,
`CELLD_LOG_REPLICAS`, and a write-behind toggle are three spellings
of one question — what must be true before celld acknowledges a
write. They should collapse into a single posture:

- `CELLD_DURABILITY=fleet` (default): fsync on the leader and every
  follower it could recruit, bucket tiered within the flush interval;
  degrades to `bucket` semantics when no follower exists.
- `CELLD_DURABILITY=bucket`: the v0.1.0 contract — every ack already
  in object storage. For operators whose threat model includes losing
  three machines in the same second, at ~90 ms and per-PUT pricing.
- `CELLD_DURABILITY=node`: local fsync only — the EBS rung and dev
  loops; honest single-copy semantics.

**No disk budget in normal operation.** The open-fragment invariant
bounds log disk to flush-window × write rate — megabytes — with
nothing to size. The one case that grows is an extended S3 outage
(fragments cannot close, so disks absorb the write stream: an hour at
5 MB/s is 18 GB), bounded by an automatic cap defaulting to a small
fraction of the volume; at the cap, writes stall rather than shed
durability. The env override exists for operators who want to buy a
longer outage window with disk, but nobody must set it.

**Locality is discovered, preferred, and never required.** At startup
a node probes the cloud metadata endpoint (AWS, GCP, and Azure all
answer "which zone am I in" without credentials, in microseconds, or
time out harmlessly on bare metal) and publishes the label in its
peer record; `CELLD_LOCALITY` overrides for metal and site labels.
Follower selection *prefers* distinct localities and falls back
gracefully: a three-AZ fleet gets AZ-grade RPO=0 automatically, a
single-AZ or single-site fleet still runs the tier at machine-grade,
and no fleet ever refuses to replicate because its topology is
humble. Multi-AZ is an upgrade the fleet notices, not a prerequisite
the operator satisfies.

**The one thing that cannot be transparent is a sentence, not a
knob.** With the tier active, an acknowledged write means "fsync'd on
three machines, in your bucket within seconds" — the durability
posture every serious database ships — instead of v0.1.0's exotic
"already in your bucket." No operational interface can hide a change
in what a word means; the honest design makes the posture *visible*
everywhere rather than configurable anywhere: one startup log line
(`durability: fleet (2 followers, 3 localities), bucket lag ≤ 2 s`),
a field in `celld diagnose` and the peer probe, and one plain
paragraph in the public docs stating the budget — lose every holder
of an open fragment in the same instant and that fragment's acks are
lost; the bucket is never more than the flush interval behind. The
flush interval itself (`CELLD_LOG_FLUSH_MS`, default 1–2 s) stays an
expert dial: it is simultaneously the RPO window, the S3 op rate, and
the reconfiguration bound, and the default serves everyone who never
reads this document.

The ack rule is deliberately not configurable: write-all is
load-bearing for the proofs, and a majority-quorum option would
reopen every corner case the design closed.

### Recovery is one verb

The v0.1.0 disaster story is celld's best sentence: your data is in
your bucket; start nodes pointed at it and everything comes back. The
log tier must not add a second verb. Recovery stays "start celld,"
and three design rules keep it true:

**Graceful shutdown closes fragments.** The shutdown drain gains one
step: force-tier the open fragment before exit — a PUT the node owed
within seconds anyway. Any fleet that stops gracefully therefore
leaves a complete bucket, so rolling restarts, migrations,
scale-downs, and cloud moves carry zero recovery decisions and zero
loss, exactly as today.

**Violent death recovers itself, and the lease bounds the damage.**
One node: survivors run node-log recovery automatically (gather,
tier, seal) — invisible. An AZ: the same, from the followers placed
elsewhere. The whole fleet at once: fresh nodes find log records
naming dead ensembles, attempt the gather, time out against
provably-expired leases, seal each log at its tiered-through point,
and proceed — without prompting, because once the disks are gone,
stalling for a human recovers nothing. The lease is the interlock
that bounds the declared loss: a node can only continue acking
fleet-durable writes while its watchdog lets it, so the un-tiered
exposure is at most the flush interval plus the lease TTL, even in
partition-then-destruction scenarios.

**Loss is a record, never a prompt.** When recovery seals at the
bucket instead of gathering, it writes a permanent recovery-record
object into the bucket stating exactly what was declared lost and
when ("n7: log sealed at bucket, up to 1.8 s of final writes
unrecovered"). Operators answer no questions during a disaster and
harbor no doubts after one; the audit trail, not a confirmation
dialog, is the trust mechanism. `celld diagnose` surfaces any
recovery records the fleet has ever written. And where volumes
survive their instances — the EBS case — tail adoption reattaches
them and upgrades bounded loss back to zero loss under the same one
verb.

The resulting operator story, in full: stop gracefully and the bucket
is always complete; lose machines violently and the fleet heals
itself; lose everything violently at once and you restart from the
bucket minus at most a stated, recorded flush window. Nothing to
rehearse, nothing to decide, one verb.

## Qualification experiments

Design claims become measurements or they remain prose. Every
experiment below reuses the lab's existing instruments — the
rpo-writer acked-write ledger as the universal oracle (every ack the
driver received must exist in recovered state; unacked writes may),
the mix driver's exactly-once accounting, the per-flow black-hole and
fault-timeline tooling, and preregistration in episodes.jsonl. Each
live experiment has a DST twin: the simulator proves the
interleavings, the fleet run confirms the integration. Ordered by
stage.

**Runnable now (pre-build truths):**

- **E1 — the seal trap is real.** Claim: gate-off today discards the
  acked local tail on a plain crash restart. Method: `CELLD_OUTPUT_GATE=0`,
  rpo-writer load, SIGKILL a node, let systemd restart it. Oracle:
  the ledger. Expected result: acked-write loss bounded by the sync
  lag. This is deliberately a *red* experiment — it proves the doc's
  central warning and becomes the acceptance test that same-epoch
  tail adoption must turn green.
- **E2 — ack latency by posture, baselined.** Claim table: ~90 ms
  bucket / ~1 ms node / ~2–5 ms fleet. Method: identical write load,
  p50/p99 ack latency per posture. The fleet-posture number requires
  a cross-AZ fleet, which constrains the qualification fleet's
  provider (below).

**Gating the cadence knob (days-sized work):**

- **E3 — the flush dial does what the math says.** Claim: Class A
  rate ≈ nodes/flush-interval + un-batchable floor. Method: sweep the
  interval {0, 100 ms, 1 s, 5 s} under the standing mix load; oracle:
  bucket op metrics against the predicted curve, gate-on ack latency
  unchanged. Pass: measured within 20% of predicted at every step.

**Gating the EBS rung:**

- **E4 — tail adoption, same machine.** E1's method, adoption
  enabled. Pass: ledger shows zero acked loss across crash restarts.
- **E5 — tail adoption, dead machine.** Terminate the instance,
  reattach its WAL volume to an in-AZ peer, adopt, replay. Oracles:
  the ledger (zero loss) and the clock (takeover added seconds, not
  minutes). Also races two claimants for the volume: attach
  exclusivity must arbitrate to exactly one adopter.

**Gating the in-fleet log tier (epic acceptance):**

- **E6 — the zombie cannot ack.** Partition a leader from S3 and its
  followers mid-load; run recovery from a survivor. Oracles: no
  write acked after the seal timestamp is missing from recovered
  state, and the zombie's ack stream provably stops once one
  follower seals (ack-all fails closed). DST grinds the
  interleavings first; the live run is confirmation.
- **E7 — the recovery bound holds.** Violent simultaneous kill of a
  leader and both followers. Pass: acked loss ≤ flush window + lease
  TTL (the doc's stated budget, measured, not asserted); a
  recovery-record object exists naming the exact loss; the fresh
  fleet started with one verb and zero prompts.
- **E8 — reconfiguration has no degraded window.** Throttle, then
  kill, one follower under load. Oracles: ack p99 blip bounded by
  one flush-plus-CAS; then immediately kill the leader and require
  zero acked loss — proving the replacement follower's emptiness was
  covered by the bucket, not by luck.
- **E9 — S3 outage behavior.** Black-hole S3 for less than the lease
  tolerance: acks continue, follower disks absorb, tiering resumes
  and drains. Longer, to the disk cap: writes stall, durability
  never sheds. Reuses the timed black-hole tooling from the lease
  qualification.
- **E10 — the interface is actually adaptive.** Start one node:
  posture line reads bucket-sync. Add two: posture upgrades with no
  flag, diagnose shows it, locality auto-detected on the cloud
  provider and gracefully absent on metal. Then run E7's whole-fleet
  kill and confirm recovery stayed one verb end to end.

Provider note: E2's and E5's claims are AZ-shaped, so the
qualification fleet needs a provider with real AZs and reattachable
volumes — AWS, not Vultr. The next lab fleet should be provisioned
accordingly if this design advances.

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

Open questions that survive the design section: flush-interval
defaults and the exact RPO-budget language for docs; the bundle
footer-index format and its torn-write discipline (a frame fsync'd on
one follower and torn on another must certify deterministically);
whether node-log recovery is triggered lazily by the first takeover or
eagerly by a watcher; the mixed-fleet migration story (log-tier nodes
and sync-to-bucket nodes sharing one bucket during a rollout, which
the level system should absorb but must be proven); and whether the
lease cadence itself should ride the log stream once one exists —
which would collapse the last flat line of the S3 bill, at the price
of entangling authority with the durability path it currently stands
independent of.
