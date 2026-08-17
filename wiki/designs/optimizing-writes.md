# Optimizing writes: from per-PUT acks to a replicated log tier

Status: implemented and fleet-validated, 2026-08-13, on branch
`optimizing-writes` (not yet on main; the private suite has not run
against it). What began 2026-08-12 as a design sketch is now: the
TLA+ models and their broken-variant counterexamples, the
`celld-logic` decision core with DST twins, the v0 engine
(`CELLD_DURABILITY=fleet` + `CELLD_LOG_BUNDLE`), and a day of live
5-node qualification — the kill-test ledgers, the ack fence, the
bundle tier end to end, and the E3 flush sweep whose measured curve
closes the economics argument (§ Worked example). Provenance: the
July 14 – August 12 R2 bill, the lab fleet's measured cadences
(episodes `ltx-compaction-ab`, `fleet-exploration`, `logtier-v0`),
and the launch-thread criticism of the ~90 ms durable-write floor.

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

## Telemetry shares the meters

The OTel pipeline (v0.2.0, off by default) writes Parquet into the
same bucket, so a complete cost model carries a telemetry line. Its
economics differ from the data path in one instructive way: telemetry
was *born* write-behind. It batches spans and logs in memory, flushes
per node on interval-or-size (`CELLD_OTEL_FLUSH_MS` 300 s /
`CELLD_OTEL_FLUSH_BYTES` 5 MiB, whichever first), acks nothing, and
sheds under saturation. That is exactly the bundling shape this doc
proposes for data — chosen freely for telemetry because losing a span
is acceptable and losing an acked write is not. The consequence: its
op cost is structurally negligible (a node emits a few PUTs per
signal per interval; an 18-node fleet at the lab's 1% sampling was
~300k PUTs/mo ≈ $1.4 — invisible inside the August bill), and the
retention sweep is one LIST per node per 6 h with free deletes.

The line that can grow is bytes, and sampling is its dial. At 100%
sampling and ~1 KB per span, 3,000 rps is ~3 MB/s of trace bytes
fleet-wide — ~260 GB/day, which at 30-day retention steadies near
8 TB and ~$115/mo of storage, rivaling the data path's op bill. At
the default-off setting it is zero, and at percent-level sampling it
is pennies. The model rule: telemetry ops are noise at any setting;
telemetry storage = span rate × bytes × sampling × retention, and the
knobs (`OTEL_TRACES_SAMPLER_ARG`, `CELLD_OTEL_RETENTION`) bound it on
both axes. The log tier does not change any of this — bundle tiering
and telemetry flushing coexist as independent writers to the same
bucket — but a future consolidation could ride telemetry Parquet on
the node's WAL flush cadence to share one PUT schedule.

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

## The EBS write-behind rung, designed — then skipped

(Decided 2026-08-12: not pursued as a shipping increment. The plan
skips straight to the in-fleet tier, model-first; this section
stays as the record of the analysis, and its seal-trap warning is
now proven as a model counterexample — `BrokenLogAckLocal` in
`tests/specs/CelldLogTier.tla` — rather than a lab run.)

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
| in-fleet log tier | ~2–5 ms (lab p50 4.8–5.2 ms) | 400/interval + 46k/256 ≈ 260–380/s | ~$3.4–5k (measured constants, 5 s–2 s dial) | 0 incl. AZ loss |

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

Reconfiguration latency is therefore detection plus one flush plus
one CAS. The flush scales with open-fragment size, which the flush
interval caps — the same dial that bounds the RPO window and the S3
op rate also bounds how long a follower swap takes — but it moves
through the bucket's ~90 ms path while acks are stalled, and it is
entered exactly when a follower is already stalling them. Detection
is its own budget, and under write-all it is the dominant one: one
follower's fsync tail is every ack's tail, so ack p99.9 during a
gray failure is set by how fast the leader decides to evict, not by
the swap. What makes aggressive eviction affordable here is the
empty-join trick: a false positive costs one flush plus one CAS and
nothing else, so thresholds can be set far tighter than BookKeeper's
per-entry write timeout (whose per-ledger ensemble metadata makes
eviction expensive, and whose gray-bookie tail pain is the recorded
consequence).

The eviction policy, decided in shape: the leader evicts on a
*relative* signal — a follower's windowed append-ack p99 exceeding
max(an absolute budget, ~25 ms; k× the sibling follower's median,
with the leader's own fsync as a second baseline) sustained for a
short window (1–3 s) — plus a hard backstop (any single append
outstanding ~250–500 ms swaps immediately) and low-rate idle fsync
probes, so a quiet node detects a dying follower disk before load
arrives. Flapping is bounded by hysteresis: an evicted follower is
quarantined from re-recruitment for minutes, reconfigurations are
rate-capped, and when no healthy candidate exists the node degrades
posture visibly through the adaptive machinery instead of
thrashing. The bias is eviction on suspicion — the swap is cheap
and the gray tail is not. A majority-quorum ack to mask stragglers
stays rejected: fast eviction is the masking mechanism, and the
accepted price is p99.9 during the detection window, which E8
measures. This is BookKeeper's ledger-fragment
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
and the tiered-through offset. Its lifecycle carries a load-bearing
invariant: a node must CAS-create the record **before its first
fleet-durable ack**, and the record is never deleted — sealed or
superseded only. Absence is then a proof, not a guess. A takeover
that finds no record knows the dead node never acked anything that
is not in the bucket and runs today's path unchanged;
present-and-unsealed means node-log recovery runs first. That
one-line rule is what makes the mixed fleet safe during rollout —
pre-tier and log-tier nodes are distinguished by a provable
invariant, not a version heuristic — and it is also the public
answer to the launch thread's fencing challenge: bundle segments
are unconditional PUTs, but they are epoch-named keys under a
CAS-guarded record, the same discipline the per-cell path already
defends. Every append carries (leader, log
epoch, offset). A follower accepts an append only if it matches the
follower's current view of the ensemble and epoch, and **persists a
seal mark** when told an epoch is closed, refusing everything at or
below it afterward — obligation #2's mechanism, BookKeeper's fencing
token made explicit.

Modeling the protocol surfaced a requirement this prose had left
implicit: a follower's view of (ensemble, epoch) may only change
with the record. If a follower adopts a new epoch because the
leader's replication stream announced it, a fenced leader can
invent an epoch above the follower's seal mark and talk past the
fence; adoption must be verified against S3, or carry the CAS
result as a signed join token. The spec builds the safe rule in
structurally — view changes and record changes are one step — so
the implementation must enforce it explicitly.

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

One composition needs stating too. Ensemble changes require a CAS,
so during an S3 outage the ensemble is frozen, and a follower
failure inside the outage stalls acks: write-all cannot complete
and no swap is possible. The stall is already bounded — the lease
watchdog caps brownout-riding at the lease tolerance regardless, so
the composed failure shortens a grace window rather than opening a
new failure class, and it fails toward availability, never
durability. The realistic trigger is a correlated AZ event that
cuts both bucket reachability and a follower at once, which is why
it gets a DST case and a live experiment (E9). Reconfiguring
without the CAS — streaming the open fragment to a "pending"
follower — is rejected as unsafe: recovery consults the S3 record,
would seal the old ensemble, and frames acked only on the pending
member would be uncovered.

### Node-log recovery: restore the bucket first, change nothing else

The single most risk-reducing decision in this design: **recovery
makes the bucket complete again before any cell takeover proceeds, so
the entire per-cell ownership, seal, and restore machinery stays
byte-for-byte as it is today.**

When node N dies, the first peer that needs N's cells (or notices via
the existing diagnosis paths) runs node-log recovery, once.
Trigger, decided 2026-08-13: **eager, via the existing dead-node
machinery, with the lazy takeover interlock kept as the correctness
backstop.** Lazy-only leaves an idle dead owner's tail protected by
two follower disks for an unbounded time — the design's exposure
budget is "at most the flush window," and a request that never comes
must not be what upholds it. The dead-node reconciliation and waker
paths already notice an expired node without request traffic; node-log
recovery rides that detection, so a survivor gathers, uploads, and
seals within a scan interval of lease expiry, traffic or none. (v0
implements lazy plus self-restart only; eager is queued.)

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
ensemble change (writes stall or continue per the ack rule — prove
which); a follower death during an S3 outage (the ensemble is
frozen — prove the stall, and that durability never sheds); a node
dying between record creation and its first append; takeover of a
record-absent (pre-tier) node in a mixed fleet; a live posture
transition (bucket → fleet → bucket) racing a takeover; seal-mark
durability across follower restart. The ISR/KIP-966 and
BookKeeper bug catalogs seed this list; FDB's simulation culture is
the existence proof that this grinds to industrial strength. The
TLA+ spec has one non-negotiable: it must model the mixed-fleet
lattice — record-absent nodes and posture transitions as
first-class actions — because the takeover hazard lives at the
model boundary, not inside the protocol; a spec that models only
fleet-posture nodes verifies cleanly and misses it.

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

### The model (2026-08-12)

The protocol above is now a TLA+ module,
`tests/specs/CelldLogTier.tla`, checked by `tests/specs/check.sh`
alongside the lease and persistence specs. It models one node's log
against candidate followers — append, ack-all, the tiering CAS,
force-tiered reconfiguration with the empty join, seal-then-certify
recovery, the record lifecycle, and the takeover rule — with S3
linearizable and cell-level exclusion out of scope. The healthy
config passes exhaustively (2.13M distinct states at four frames
and four epochs), and five `BrokenLog*` configs prove the
invariants have teeth: removing the follower seal marks, the
reconfiguration force-tier, the takeover record check, or
seal-before-certify each produces its loss counterexample. One of
them, `BrokenLogAckLocal`, reproduces E1's seal trap as a 9-state
trace — gate-off acks with no tier are unrecoverable by
construction, no fleet run required. Not yet modeled: a restarted
leader incarnation opening a successor record, and divergent leader
views; see the specs README delta ledger.

### The bundle tier, codified (decided 2026-08-13)

The Class A collapse — the Discord table's $600k → $3k line — is
built **around** `crates/ltx`, never inside it. Three binding
constraints, in order of importance:

1. **The envelope rule.** A bundle is a container of verbatim L0 LTX
   files plus a footer index — never a new frame codec. The object is
   `log/<node>/bundle/e<epoch>-<seq>.ltxb`: concatenated raw L0
   bytes, then a footer of `(cell, cell_epoch, txid, offset, len)`
   rows, then the footer length and a magic. Un-bundling is `dd`.
   The differential oracle keeps validating every byte that matters,
   because no byte that matters changes.
2. **The seam is `ReplicaClient`.** Everything in `crates/ltx` that
   touches storage is generic over that trait. celld implements a
   `BundleAwareClient` whose `ltx_files` unions the real per-cell
   objects with this cell's rows from un-drained bundle footers, and
   whose `open_ltx_file` answers a bundle-resident TXID with a
   ranged GET returning byte-identical L0 content. The additive
   compactor consumes it unchanged and its output is ordinary
   per-cell L1 objects — bundles drain into pure layout as a side
   effect of compaction we already run. (The additive compactor
   retains its L0 inputs, so `delete_ltx_files` never has to carve a
   bundle; bundle GC is a later watermark sweep, and retained
   bundles are storage pennies.)
3. **At rest, the bucket is pure Litestream.** Bundles exist only in
   the un-compacted window. The named drain points: continuous
   (compaction through the bundle-aware client), eviction (a cell's
   un-drained frames go up as per-cell objects before its
   `EnsureDurable` gate — the local L0 files are on the leader's
   disk), takeover and self-restart (node-log recovery gathers from
   bundles exactly as it gathers from followers — the same
   idempotent per-cell PUTs, a bucket source instead of a peer),
   graceful shutdown, and an operator `drain` for export/BYO. The
   per-cell restore path, `read_or_seal`, and the restore-plan
   calculator stay byte-for-byte untouched: by the time they run,
   the drain points have made the per-cell prefixes complete.

The write side re-plumbs the paced flush: the staged L0 bytes the
ship loop already reads become one bundle PUT per node per flush
interval instead of one PUT per cell-transaction. At the worked
example's shape that is the 46k/s → ~200/s collapse. Follower
truncation finally gets its cadence — "tiered through sequence X"
becomes real when X is a bundle boundary.

Verification is refinement, not new protocol: `CelldLogTier.tla`'s
`tiered` offset already abstracts "covered by the bucket", and
bundles only change what an offset physically is — so the machine
checking stays as is, and the load-bearing new tests are byte-level:
a bundle round-trip (the client's `open_ltx_file` must return
byte-identical L0s, with a lying-footer tooth), and a differential
restore (through-the-bundle vs. after-drain must produce the same
database, the real Litestream binary as the post-drain oracle).
`crates/ltx`'s only conceivable future involvement is a streaming
`write_ltx_file` for memory, which is a performance nicety and
deferred indefinitely.

**First light (2026-08-13, late):** increment A on the fleet — 100
writes across 20 cells produced 2 bundle PUTs (one 40 KB object
carried the burst) where the per-cell path had made ~100, with ack
latency unchanged. The per-cell prefixes stayed byte- and
path-identical. Open from the run: a silent follower append failure
caused an 85 s degraded window (follower-side refusals need log
lines), and the bundle-aware compactor client, truncation cadence,
and the full E3 interval sweep are the remaining increments.

**Increment B and the kill-test (2026-08-13):** the continuous drain
is live — 300 writes to one cell became 3 bundle PUTs plus one
compacted 3 KB L1 covering 256 transactions, with all 256 inputs
read from the leader's local staged files (zero GETs); the overlay
client supplied the listing, the output was pure per-cell layout.
The bundle kill-test held the ledger: 306/306 acked writes across 15
cells survived SIGKILL of the owner with acked state spanning
follower fragments, bundles, and compacted L1s — recovery stitched
520 entries and every cell answered its full high-water through a
peer. Follower truncation then got its cadence: the ship loop keeps
a ledger of outstanding batches and rides the bundle-covered
watermark on the next append as `truncate_to`; live, a 170-entry
fragment held only the 10-entry un-bundled tail on disk. Residue:
a follower that is not re-recruited keeps one sealed epoch's
fragments per leader until its next recruit clears them — bounded,
and it joins bundle GC in the deferred watermark sweep.

**E3, run for real (2026-08-13):** three 180 s phases at
`CELLD_LOG_FLUSH_MS` ∈ {500, 2000, 5000} under 24 writers
(~522 acked writes/s fleet-wide, 4 loaded nodes). Bundle PUTs:
1429 / 358 / 142 against the model's `nodes × T / interval` =
1448 / 362 / 144 — within 1.5% at every dial. Compaction PUTs:
360 / 347 / 346 against the `writes/256` floor of ~365–371 — the
un-batchable term, flat as predicted. Ack latency p50
4.8 / 5.2 / 5.1 ms (p99 ≈ 6 ms): a 10× turn of the dial moved the
Class A rate 10× and the write path never saw it. Chart:
`tests/lab/chart/e3.ts` over `data/e3-flush-sweep-20260813.json`.
Scaled to the worked example's shape (400 nodes, 46k writes/s), the
measured constants give ≈ 380 PUT/s at the 2 s default and
≈ 260 PUT/s at 5 s — ~$5k/mo and ~$3.4k/mo against today's ~$600k,
with the compaction floor (~180/s) now the larger term, which is the
correct place for cost to live: it is the term that also builds the
read-optimized levels.

The sweep also earned its keep as a fault harness: its rolling
restarts surfaced three recovery-cost bugs in one afternoon —
recovery gathering all historical bundles (now epoch-filtered),
graceful shutdown leaving the record Open (now sealed behind the
drain barrier), and re-uploading already-drained rows (now one LIST
per cell bounds recovery to the true un-drained tail). Restart
recovery went from a ten-minute hang to seconds, live, between
phases.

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

(2026-08-12: the pre-build and EBS-rung experiments are deferred
with the rung itself — E1's red claim is now the model
counterexample `BrokenLogAckLocal`, proven without a fleet. E6–E10
remain the epic's live acceptance set once the tier exists, plus
E9's composed case; E2's fleet-posture row and everything AZ-shaped
still needs a provider with real AZs — AWS, not Vultr — per the
provider note below.)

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
  p50/p99/p99.9 ack latency per posture — the tail is where
  write-all pays, so the claim is not proven at p50. The fleet-posture number requires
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
- **E8 — reconfiguration has no degraded window.** Throttle (gray),
  then kill (crash), one follower under load. Oracles: ack stall
  bounded by detection + flush + CAS, with detection time reported
  as its own number and p99.9 measured — the throttle case is the
  one that exposes a lazy detector; then immediately kill the leader
  and require zero acked loss — proving the replacement follower's
  emptiness was covered by the bucket, not by luck.
- **E9 — S3 outage behavior.** Black-hole S3 for less than the lease
  tolerance: acks continue, follower disks absorb, tiering resumes
  and drains. Longer, to the disk cap: writes stall, durability
  never sheds. Composed case: kill one follower mid-brownout — the
  ensemble is frozen, so acks stall at min(outage end, lease
  tolerance), zero acked loss, clean drain on heal. Reuses the
  timed black-hole tooling from the lease qualification.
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

Decided 2026-08-12: skip the intermediate rungs and build the
in-fleet tier, model-first. The order: the TLA+ model (done —
`tests/specs/CelldLogTier.tla`, above), then the DST log state
machine ground against the model's invariants (done, same day —
`tests/dst/src/log_tier.rs` drives the sans-IO decision core in
`celld/crates/logic/log_tier.rs`: 512 seeded schedules hold the
spec's four invariants with full path coverage, five teeth mirror
the `BrokenLog*` configs one to one, and the twin gate carries the
wiring debt until the engine calls the core), then the
implementation as the next ownership-scale epic: no upstream to
port this time, safety-core surgery, months not weeks — but one
coherent product at the end, and the cost fix and the latency fix
are the same code. The upload-cadence knob still ships early (days
— it is the tier's tiering flush anyway, and it delivers the bundle
economics standalone), and the fsync-posture verification folds
into the tier's ack path. The flagship claim stays RPO=0-to-bucket
by default until the tier qualifies. The migration story is the
compaction level system — bundles are just another level, and a
mixed fleet reads both — plus the record-lifecycle rule, which
makes the mixed fleet provable rather than plausible.

### v0 implementation (2026-08-12, branch `optimizing-writes`)

The tier's first executable increment is on the branch, unpushed and
deliberately unmerged. `CELLD_DURABILITY=fleet` ships each cell's
captured-but-not-uploaded L0 LTX segments to two recruited followers
over the signed peer transport (`crates/celld/node_log.rs`, driving
the `celld_logic::log_tier` decisions); the output gate accepts
either proof — follower-fsync or bucket upload, whichever lands
first — so degradation to bucket posture is automatic and always
safe. The bucket upload path is untouched and remains the tiering
mechanism, which is v0's central simplification: recovery re-creates
exactly the per-cell objects the dead leader would have uploaded, so
`read_or_seal`, restore, and compaction stay byte-for-byte as
shipped. The takeover interlock runs in every posture.

v0 limits, recorded so discoveries are attributable: the wire is
JSON/base64; Class A cost is unchanged (per-cell tiering — the
bundle format is iteration 2); followers never truncate their
fragments until reconfiguration, so follower disk grows with the
shipped window; a follower failure degrades permanently until
restart (no re-recruit CAS yet); recovery requires one reachable
sealed member — the seal-at-bucket loss-record path is unbuilt, so a
whole-fleet destruction (every disk of a leader and its followers
gone at once) leaves that node's cell takeovers retrying against
unreachable members instead of sealing at the bucket, declaring the
bounded loss, and proceeding as "Recovery is one verb" designs; an
*ambiguous*
takeover CAS skips the prior-owner memo, so a reconcile-confirmed
takeover misses the interlock — the fix threads the prior owner
through the logic core's Claim. Status: model-checked and
DST-ground at the protocol layer, compiles clippy-clean; the
runtime path is untested. Next: a multi-node test in the private
runtime harness (`managedBucket` already simulates a multi-node
fleet), then the real fleet.

#### First fleet findings (2026-08-13, 4+1 lax, episode `logtier-v0`)

The write path works end to end on real hardware. The headline: 160
acked writes across 20 cells through a fleet-posture node, the final
60 inside the flush window (follower-only tail), then SIGKILL of the
owner — **zero acked writes lost**. The restarted node self-recovered
its previous incarnation's log: gathered 180 entries from its
followers, uploaded them to the exact per-cell keys, sealed the
record, and stepped to a fresh epoch; reads through a different node
found every acked write.

Three implementation defects surfaced and were fixed in-run:
`sync_cell` holds the replica mutex across the R2 upload, so unpaced
tiering kept the bucket on the ack path (p50 230 ms with every frame
already fsync'd on the followers) — the upload-cadence knob
(`CELLD_LOG_FLUSH_MS`, default 2 s) is therefore **required for the
latency claim**, not only the cost claim; ensemble recruiting raced
startup (first node stayed bucket-posture forever) — recruiting moved
into a 30 s maintenance loop with an `owned_epoch` incarnation guard;
and TCP_NODELAY was missing on every HTTP surface.

The discovery that outranks them: **the authority-verification
floor.** The ship round meets the design number — capture 1 ms, ship
2 ms, fleet proof reached in 3.3 ms — but end-to-end acks measure
p50 75 ms, because C1 (the external-consistency fix of 2026-08-06)
re-reads `own.json` from the bucket after every durability proof and
before every release. Invisible behind 230 ms bucket proofs; it *is*
the ack latency at 3 ms fleet proofs. The first idea — lease-scoped
authority, "proven headroom means no takeover linearized" — is
mechanism A of [`write-ack-fencing.md`](write-ack-fencing.md), the
rejected pre-2026-08-06 state: [`clock-skew.md`](clock-skew.md)
records that mutual exclusion under skew is deliberately unfixed
(#132), and C1 is exactly what keeps that from costing anything
durable. The correct replacement is below in "The ack fence plan":
for fleet-proof acks, the ensemble itself is the arbitrated,
clock-free fence that page recommended as mechanism C.

The flush collision (p99 spikes of 4–6 s: the paced upload held the
replica mutex while a slow R2 PUT completed, and the ship capture
queued behind it) was fixed the same night by staging under the lock
and uploading lock-free — p99 fell to 307 ms with p50 unchanged. The
final split, measured: 100/100 proofs via the fleet, proof wait
p50 12 µs / p99 3.8 ms; gate total p50 85.8 ms / p99 295 ms — the
ack latency is now entirely the C1 read. The follower-loss test also
ran green: SIGKILL a member mid-load, 40/40 writes acked with zero
failures (the bucket proof carried them), instant degrade, and the
maintenance loop CASed a fresh ensemble 30 s later — failure,
degrade, self-heal, no operator.

Still open from the run: recovery uploads are sequential (~47 s for
180 entries) and want the restore pool's concurrency; follower
fragments never truncate until reconfiguration; recovery is
lazy-only in v0 (takeover interlock or self-restart), so an idle
dead owner's un-tiered tail rides two follower disks indefinitely —
the "Recovery is one verb" section promises eager recovery by
survivors, and hooking it onto the existing dead-node machinery is
queued; and the ack-fence plan below is the gate on the headline
latency.

### The ack fence plan (researched 2026-08-13)

The goal in one sentence: a fleet-proof ack should not pay an R2
round trip to verify ownership, because the mechanism that proved it
durable already arbitrates ownership.

**Why not lease headroom.** A reveal gated on "my lease still has
monotonic headroom" is mechanism A of
[`write-ack-fencing.md`](write-ack-fencing.md) — the state that
shipped before 2026-08-06 and was rejected: it is correct only under
bounded skew, a running process, and an advancing monotonic clock.
[`clock-skew.md`](clock-skew.md) keeps the skew decision open (#132)
precisely because C1 makes the overlap harmless. Making RPO=0
skew-dependent again would trade the product's strongest sentence
for 80 ms. Rejected.

**The thesis.** For an ack proven by the fleet, the follower
ensemble is mechanism C — the arbitrated, clock-free fence
`write-ack-fencing.md` recommended folding "into the same protocol
revision as the fast-durability tier": an ack requires every
member's fsync; a takeover of any of the leader's cells must first
run node-log recovery, which seals a member; a sealed member refuses
the zombie's next append, so ack-all fails closed; and every frame
acked before the seal is, by write-all, on the sealed member that
recovery certifies and uploads before the successor's
`read_or_seal` fixes a cut. That chain is what
`tests/specs/CelldLogTier.tla` and `tests/dst/src/log_tier.rs`
already verify (`AckedCovered`, `SealedComplete`,
`TakeoverComplete`). No clock appears anywhere in it. The rule that
falls out: **skip the C1 read when the proof source is the fleet;
keep it verbatim when the proof source is the bucket** (bucket-proof
acks still ride a ~230 ms path where the read is invisible, and C1's
"upload preceded the read" argument holds there).

**What the research found that must be fixed first.** Mapping every
ownership-move path (all `own.json` writers are `CasOwner` and
`ReleaseOwner`; idle eviction is sticky and local; pressure/drain
release stops the runtime strictly before publishing; dead-node
takeover requires the owner's lease expired in the reader's eyes)
surfaced one genuine counterexample and two housekeeping gaps:

1. **The resume-vs-release race loses an acked write today, in
   fleet posture, even with C1.** Pressure or drain evicts cell C:
   durability proven, runtime stopped, `ReleaseOwner{epoch: e}` CAS
   in flight — with no operation deadline, so the window is
   unbounded. A request or waker hint resumes the dormant cell at
   the same epoch with no ownership I/O (`lib.rs:2406`, `:2450`;
   nothing on that path consults `cell.releasing`). A write lands
   and fleet-acks in 3 ms. The old release CAS then applies (its
   guard "names me at exactly e" still matches) and blanks the
   record. A peer claims the released record — a path with no
   liveness check by design — and the v0 takeover interlock skips
   recovery for released records, because "released" was assumed to
   mean "everything acked is in the bucket." The resumed cell's
   write is on the old node's followers only. The successor restores
   without it. C1 does not save this: its ownership read can
   complete before the release CAS lands, and its correctness
   argument assumed the upload preceded the read — bucket-synchronous
   acks made that true; the log tier makes it false. **Fix in the
   core:** resuming a cell whose `releasing` op is outstanding must
   not silently reuse epoch e — it re-claims `e+1` by CAS (which
   then wins or loses against the release deterministically) or
   parks until the release outcome arrives. With that fix, a
   released record again proves "every acked frame is in the
   bucket," and the interlock's released-record fast path becomes
   sound.
2. **`Event::DurableReached` carries no clock.** It is absent from
   `event_mono_ms`, so any core-side check at reveal time reads a
   possibly-stale `now_mono_ms` (the DST documents the stale-true
   trap). The reveal decision moving into the core wants the event
   to carry `now_mono_ms` like every other event.
3. **The reveal decision lives in the shell, twice.** The
   `AwaitDurable` adapter and a duplicated inline read in
   `FireAlarm` — `write-ack-fencing.md` already flags this as a
   violation of the rpo-zero modeling rule ("DST cannot drive it").
   All six gated channels funnel through the one adapter, and
   nothing coalesces: a handler that writes then performs gated
   egress pays one GET per proof, several per request.

**The staged plan** (each stage gates the next; the fleet stays the
final arbiter):

- **Stage 1 — TLA+ (~2–3 days).** Extend `CelldLogTier.tla` with the
  cell layer it currently abstracts away: owner-initiated release
  (with its durability precondition), dormant resume racing the
  release CAS, released-record takeover (no interlock), and the
  reveal rule "fleet proof suffices without an ownership read;
  bucket proof requires it." Teeth: `BrokenResumeReusesEpoch`
  reproduces the race as a counterexample;
  `BrokenReleasedSkipsRecovery` shows why the resume fix is what
  makes the released-record fast path sound;
  `BrokenBucketAckSkipsRead` proves the C1 read stays load-bearing
  on the bucket path. All wired into `check.sh` with pinned
  verdicts.
- **Stage 2 — celld-logic and DST (~2–3 days).** Migrate the reveal
  decision into the core (`write-ack-fencing.md` recommendation 1):
  `DurableReached` gains `{source: Fleet | Bucket, now_mono_ms}`;
  the core releases directly on a fleet proof and emits a new
  `Effect::VerifyOwnership` → `Event::OwnershipVerified` round trip
  on a bucket proof; `FireAlarm`'s duplicate inline read folds into
  the same path. Fix the resume-vs-release race in the core. DST
  cases mirror the spec's teeth, plus: a releasing cell's acks are
  forced onto the bucket path; a zombie leader's cell-level ack-all
  fails closed after the interlock's seal. The twin gate's
  allowlist shrinks — the reveal predicate becomes production code
  the DST drives.
- **Stage 3 — engine (~1–2 days).** `await_durable` reports which
  proof credited the ticket (it already knows); the adapter performs
  `VerifyOwnership` only when the core asks; the alarm path loses
  its duplicate read. No `crates/ltx` changes.
- **Stage 4 — fleet (~1 day).** Re-measure the posture table:
  expected end-to-end p50 ≈ 2–5 ms (1.1 ms request path + 1–3 ms
  proof), p99 bounded by follower fsync tails, not R2. Adversarial:
  the zombie run (fence a loaded leader with the
  `hang-lease-flows.sh` tooling, prove via the ledger that no ack
  lands after the recovery seal) and a drain-under-load run with
  the waker active, hunting the release race live before and after
  the fix. Then the latency chart gets its final bar.

**Stage results (2026-08-13, all four stages in one day):** the spec
landed with the race pinned (8 states, C1 on); the core took the
reveal decision and the resume fix with DST twins (244 green); the
engine plumbed the proof source through the gate and the alarm
settle; and the fleet measured **p50 3.7 ms, p90 4.0 ms, p99 5.0 ms**
(one 477 ms straggler in 100) against 230 ms on main and 87 ms
before the fence — the claim table's ~2–5 ms is now a measurement.
The ledger held at fence speed: 160/160 acked writes survived owner
SIGKILL. One observation for the zombie run: a single cell's reads
through a non-owner returned empty for ~2 minutes after recovery
before settling — the claim-vs-self-reclaim reconcile's availability
tail. New gaps queued from the day's questions: eager recovery,
seal-at-bucket loss records, and the true-witness check — a
name-reused follower with a fresh disk is a reachable amnesiac that
makes v0 recovery succeed silently empty; the spec's fragment-epoch
check exists, the implementation's does not yet.

**The adversarial set (2026-08-13, late):** E6's zombie run measured
green — a leader cut from S3 mid-load self-fenced at exactly the
TTL, a survivor's sweep sealed its log with all 75 un-tiered frames
gathered, and the ack timeline shows zero acks between the fence and
the heal, with service resuming at a fresh epoch on the restored
bucket. The eager sweep itself shipped, bit (it fenced rolling
restarts — a lease blink is not death), and was fixed with a 3×-TTL
grace plus wait-don't-poison on recovering-while-alive; the fixing
roll doubled as the regression test. Loss records landed: an active
log with no true witness and every member conclusively gone seals
with a permanent `log/<node>.e<epoch>.loss.json` instead of wedging.

**What deliberately does not change:** bucket-posture and degraded
acks keep C1's read; reads and WebSocket continuous outputs keep
lease-timing authority exactly as today; the skew decision (#132)
stays open as an availability question, no longer adjacent to
durability; and the per-cell head CAS remains the long-term arbiter
for bucket-posture cells if it is ever needed — this plan is the
"pay the protocol-revision cost once" outcome
`write-ack-fencing.md` predicted, delivered by the tier it
predicted it for.

### The v1 increments (2026-08-13, late): closing the branch's own debt

With the PR open for human review, the deferred list became the work:
the review-race DST twins, the ambiguous-CAS prior-owner memo,
`PriorOwners` bounding, the spec's successor-record delta, bundle and
fragment GC, the torn-write discipline, the eviction policy, recovery
upload concurrency, and the binary peer wire all landed as follow-on
commits on the branch. Two findings outrank the checklist, both
surfaced by designing GC and both acked-write loss in the shipped
bundle tier:

- **A live reconfiguration orphaned prior-epoch bundles.** The
  ensemble barrier counts bundle coverage as tiered, so `maintain`
  could step E→E+1 while acked rows were durable only in epoch-E
  bundles — which recovery's epoch-filtered gather then never folded
  in, and the followers had already truncated behind the bundle
  watermark. A follower failure plus a leader SIGKILL loses acked
  writes; no clock skew required. Recovery now gathers EVERY retained
  bundle, and what bounds the gather is bundle GC deleting covered
  bundles — a deletion watermark, not a filter that can orphan acked
  rows.
- **A healed zombie could credit bundle PUTs behind a sealed
  record.** Bundle PUTs are unconditional by design, and C1's "upload
  preceded the read" argument assumes uploads land where a successor
  looks — the per-cell prefix — which bundles break: after recovery
  seals the record, nothing ever folds a late bundle in. A flush now
  credits durability only if the record is still Open at the
  shipper's epoch AFTER the PUT (one GET per flush interval); on
  refusal the shipper degrades and acks ride the per-cell path.

Both rules are teeth in the new executor-twin DST module
(`tests/dst/src/log_ship.rs`), which models the ship path in the
executor's own sequence space — per-epoch seqs, the capture-to-credit
window, the activation fence, the per-cell/bundle split — and pins
seven rules total: the three review races, the all-bundle gather, the
GC watermark, the bundle credit check, and the invariant pair
`INV-ACKED-COVERED` / `INV-SEALED-COMPLETE` (the latter tightened to
per-cell coverage, which is what takeovers actually read).

The rest of the increment, briefly: the prior owner now rides the
decision core's `Claim` into `RestoreSpec`, so a takeover confirmed by
reconciliation names its displaced owner exactly like one confirmed by
the CAS response — the v0 interlock window is closed and the unbounded
`PriorOwners` memo is deleted outright. `CelldLogTier.tla` gained
`ReviveAndReopen` (a restart reopens only past a SEALED record;
`BrokenLogReopenOpen` is the counterexample for reopening past an open
one), which forced an honest `TakeoverComplete`: judged at the
takeover's instant, not against a revived incarnation's later acks.
The gray-follower eviction policy is implemented as designed
(`celld_logic::log_evict`, DST-ground; CELLD_LOG_EVICT_* overrides for
the E8 sweep), with a 250 ms watch, idle fsync probes that refuse to
adopt, quarantine, a rate cap, and the append POST bounded by the
backstop so a gray follower cannot pin the reconfigure barrier.
Follower fragments of closed epochs are GC'd under the per-leader
guard with the seal mark extended. Recovery uploads drive per-cell
groups over 16 lanes (~47 s of sequential uploads was the lab number).
The peer wire is binary where bytes dominate (append body, tail
response, on-disk entries); control messages stay JSON. The bundle
envelope's torn-write question closed as argument plus fuzz suite:
object PUTs are atomic so torn bundles cannot exist at rest, every
truncation is refused by the trailing trailer, and the follower-side
union-gather makes any certify a superset of the acked prefix —
`fuzz_bundle.rs` pins the no-panic/no-OOB boundary.

**The v1 re-battery (2026-08-13, episode `logtier-v1`):** a fresh
5-node fleet against the v1 tip, and the battery earned its keep
twice over. The first hard-reboot run FAILED its ledger — 1295 of
1955 acked writes unreadable — and decomposed into one new defect and
one latent v0 hole: the concurrent recovery uploads, multiplied
across racing recoverers, livelocked on R2's same-object 429 rate
limit (the log record sat `recovering` for half an hour); and the
rebooted leader's lease returned before its log recovered, so reads
routed to it, its named-me claims carried takeover=false, the
interlock never ran, and `read_or_seal` sealed the follower-held
acked tail out of every future restore. The acked data was intact on
followers and in retained bundles the whole time — the order of
operations was the failure. v0 carried hole two latently: a SIGKILL
restart leaves the staged files on disk, so only a page-cache-losing
reboot plus a lease that outruns recovery exposes it. Both fixed:
uploads retry refusals with jittered backoff, and the activation gate
now runs on EVERY cold path with a self half — a node's own record
must be absent, sealed, or owned by the current incarnation before
any cell on it may trust the bucket.

On the fixed binary the battery ran green end to end: SIGKILL ledger
82/82; the same sysrq-b hard reboot 2008/2008 with the last ack
inside the reboot second; the zombie run self-fenced 7 s after the
S3 cut with zero acks after the fence and 1551/1551 recovered by a
survivor's eager sweep 51 s later; and E8's first light — a 120 ms
netem gray follower evicted and swapped in ~4.2 s with fleet proofs
at 3.1–3.3 ms straight through the swap, then a leader SIGKILL
mid-load recovered 5590/5590. Bundle GC deleted drained bundles live
and retained exactly the undrained ones; fragment GC removed
closed-epoch fragments; no loss record was ever written.

Open questions that survive the design section: the eviction
policy's exact constants remain E8 targets — first light measured
detection-to-swap at ~4.2 s under a 120 ms gray delay with latency
flat, but the defaults also produced mutual evictions under
cold-start load spikes, so the full sweep must set the budget and
sustain values;
flush-interval defaults and the exact RPO-budget language for docs;
the mixed-fleet migration story (log-tier nodes
and sync-to-bucket nodes sharing one bucket during a rollout, which
the level system should absorb but must be proven); and whether the
lease cadence itself should ride the log stream once one exists —
which would collapse the last flat line of the S3 bill, at the price
of entangling authority with the durability path it currently stands
independent of.

### The availability arc (2026-08-14, overnight fleet campaign, episode `logtier-v1`)

The night's question was the one v0 left open: what does a crash cost,
and does that cost stay put? The first full chaos soak answered badly.
Fifteen rotating SIGKILLs across the four loaded nodes, one hour, 240 s
cadence, continuous load: the ledger read 32/32 cells with zero
acked-write loss over 807,792 acks — durability held — but each kill's
write outage GREW, 133 s at the first kill to ~390 s by the last round,
nearly touching the kill cadence. Phase instrumentation (the seal line
now carries members_ms / bundles_read / bundles_ms / upload_ms /
total_ms) pinned the whole floor on one cause with three legs: recovery
uploaded the gathered tail as one single-txid L0 PUT per row under R2's
same-object throttle; the whole-prefix gather read 1,300+ retained
bundles serially; and bundle GC, examining 32 keys per 30 s tick,
arithmetically could not outpace ~1 bundle/s of production, so the
backlog only ever grew and every recovery paid for the accumulation.

Three fixes, each gate-green before deploy: recovery merges each cell's
contiguous tail into ONE L0 segment via the ltx Compactor (the merged
header needs HEADER_FLAG_NO_CHECKSUM over the no-checksum WAL-segment
inputs — the first cut silently fell back to per-row uploads on every
call because the compact error was swallowed, and a full fleet round
measured zero improvement before the logs gave it away; the fallback
now warns); the bundle gather runs 16 GETs concurrently; gc_bundles
examines 512 keys per tick. The identical closing soak: 32/32 zero
loss over 1,045,314 acks — 29% more throughput under identical faults
— log recovery at 3.3–3.9 s, every outage between 10 and 42 s, flat
across the hour. Between the two soaks, a double-kill round (two nodes
SIGKILLed in the same second, twice, the dead leader's ensemble member
among the dead) also closed 32/32 with the interlock converging once
the dead member's follower store returned.

One transitional behavior is on the books as tuning debt: while a node
drains a large bundle backlog, its followers answer appends slowly
enough to trip the median eviction signal, and the leader cycles
through evictions riding bucket acks at ~300 ms until the drain
completes. Self-healing and bounded by the drain — the steady-state
retained set is ~100 bundles — but GC pacing should not be able to
gray out followers at all.

The same day closed the verification gaps a three-layer audit (TLA+ vs
celld-logic vs executor) surfaced: the graceful seal — the only seal
producer with no mechanical coverage in any layer — now has a spec
action (SealGraceful, the seal IS the shutdown), a twin-gated logic
function (graceful_seal_allowed), and a DST tooth; the spec gained
follower amnesia, the activation fence, and the loss record
(WipeFollower / ract / lost — the loss-declaration branch's first
mechanical coverage anywhere, with BrokenLogSealAmnesiac producing the
silent-seal counterexample); maintain()'s reopen match was extracted to
log_tier::maintain_step so the twin gate protects it and the DST's
schedules reopen past graceful seals. The suite pins 38 verdicts, all
green.

Review state: Nathan approved the branch after deep review
(2026-08-14); Yusuke's review is pending. The agreed remaining gaps
before the production-ready claim: profile the ~10 s outage floor
(mostly per-cell restore fan-out), pace bundle GC under drain, exercise
the loss-record path beyond its single hardware firing, and land the
second review.

### The class A ledger (2026-08-14, measured twice — the second time correctly)

The first pass at pricing the soak hour misread compaction's
`input_objects` as remote reads; they are LOCAL files
(`remote_input_objects=0` across the board), and the correction flips
the verdict. n1's closing-soak hour, ~261k acked writes, actual class
A: 7,240 bundle PUTs (the group-commit flush, ~2/s under this load),
992 L1 compaction PUTs, 9,127 bundle GC deletes, 1,210 node lease
writes, ~4k LISTs — plus ~27k per-transaction L0 PUTs from the 29
DEGRADED windows (379 s, 10.5% of a deliberately kill-heavy hour),
where acks ride the bucket and the sync loop runs unpaced. Roughly 5x
under chaos, ~14x in a quiet hour — and the healthy-posture cost is a
FIXED FLOOR, decoupled from the write rate: the same few thousand
operations an hour price out to 100x and far beyond as load grows,
which is the design's actual promise. The bundle tier already
delivers the decoupling; what remains is shrinking the floor and the
degraded tax.

The levers, in order of measured size: batch the bundle GC deletes
(R2's DeleteObjects takes up to 1,000 keys per class A operation —
9,127 becomes ~40); pace the degraded-window sync with the same
Compactor merge recovery uses (one ranged L0 per cell per pass instead
of one per transaction — strictly faster for the bucket-riding acks
too, since one PUT completes before N serial PUTs); consider the
bundle flush cap and the lease cadence (1,210/hour) last. To be
re-measured with OTEL export on (LAB_OTEL=0 tonight; journald carried
both passes of this accounting).

### The class A hour, measured (2026-08-14, build 6255a314)

One quiet hour at ~690 requests/s/node (hey bulk load beside the
ledger-tracked drivers; 2.47M acked requests on n1, ~9.9M fleet-wide;
ledger 32/32, zero loss). Group-commit folded requests 7.9:1 into
~313k WAL transactions. n1's complete class A bill: 3,720 bundle PUTs
— the flush pacing WIDENED under load, down from 7,240 in the slower
soak hour — 1,223 compaction PUTs, 45 batched delete requests covering
3,903 bundles (the prior hour's 9,127 single deletes, eliminated), 591
lease writes, and roughly a thousand LISTs: ~6.6k operations.

The ratio, stated both ways: 374x against one PUT per request, and 47x
against the honest baseline — sync-to-bucket batches the same
concurrency into one PUT per transaction, ~313k. Because the floor is
cadence-priced, both ratios rise roughly linearly with load; the 100x
mark against even the batched baseline needs either ~2x more per-node
load or one turn of the compaction min_txids dial. Next measurement:
the same load against sync-to-bucket posture — the A/B that makes the
multiplier a ratio of two measurements.

### The A/B (2026-08-14): 208x, measurement over measurement

Same hardware, same offered load (24 tracked writers plus 16 bulk
connections per node), both postures closing with a clean 32/32
ledger. Sync-to-bucket, 30 minutes on n1: ~209k acked requests at a
~116/s throughput ceiling — every ack waits its batched PUT — costing
116,224 per-transaction L0 PUTs, 227 compaction PUTs, and 540 lease
writes: 0.56 class A per acked request (group-commit folded 1.8:1
under the PUT's latency). Fleet posture, one hour on the same node:
2.47M acked requests at ~690/s, ~6.6k class A total: 0.0027 per
request.

The measured ratio is 208x fewer class A operations per acked write —
alongside 6x the throughput and ~40x lower ack latency from the same
machines. Both numerator and denominator improve with load: the
bucket posture's cost is per-transaction while the fleet posture's is
cadence-priced, so the multiplier grows as nodes get busier. This is
the number the tier exists for.

### P0 from the hole-proof audit (2026-08-14): the graceful seal's barrier has a seam

The rpo-writer gained a /dump read and every zero-loss claim was
re-audited as acked ⊆ stored over 280 cells and 3.7M acked pairs. The
fault rounds all survive — the soaks, kill rounds, and double-kill are
hole-free, so the availability arc's claims stand strengthened. The
loss rounds show their declared, bounded loss (1,042 seqs under true
triple amnesia — the branch's first measured loss declaration, with
the refusal firing loudly for the nine seconds member fates were
open).

The P0: 1,304 acked seqs are missing from class-A-hour cells that saw
NO fault in their window. They died at the fleet->bucket->fleet
posture switch: n4's graceful close logged "sealed epoch 156" —
SUCCESS — while ~1,300 acked rows were not in the per-cell layout,
which is SealedComplete violated in production, the exact case the
BrokenLogGracefulSealBundleOnly tooth models. The suspected seam:
all_synced_per_cell sums the LIVE per-(cell, epoch) handles, so rows
belonging to handles dropped at an epoch swap or a shed are invisible
to the barrier. The rows survive, orphaned, in n4's 120 retained
bundles — bundle GC correctly refuses to delete what per-cell does not
cover — so the loss is recoverable by a gather that does not trust the
sealed record. Three deliverables follow: the barrier fix (the seal
must also demand zero un-covered retained bundle rows), a DST tooth
for the dropped-handle seam, and a healing sweep for fleets already
carrying an orphaned seal. Until they land, the mixed-posture
migration story is measured-unsafe, not merely unproven.

### Healing, its limit, and the 0.2.1 path (2026-08-14)

The reopen healing pass works: n4's first reopen on the fixed build
folded 1,685 orphaned bundle rows back into the per-cell layout and
bundle GC began draining the healed bundles. Its limit is also now
measured: the 2,017 posture-switch victims stay missing, because
bucket-window takeovers fixed epoch seal cuts below the orphaned rows
— the bytes are back in the prefix, but the lineage forked past them.
Healing repairs orphans whose epochs are unsealed or sealed above;
seal-cut victims are permanent. (Cut-cap verification on one cell is
the outstanding confirmation.)

The guard-input fidelity audit (every celld-logic call site: inputs,
their writers, the assumed semantics) returned three DRIFTED verdicts
— live bugs: the fleet batch's in_flight flag clears before ship_loop
applies the credit, leaving a window invisible to may_reconfigure and
the seal guard; the graceful seal's uncovered-scan is computed seconds
before a CAS that does not fence the still-active bundle sink; and
eviction discards its own failed final sync while all_shipped_tiered
quantifies over resident cells only. Seven FRAGILE findings ranked
(covered_txid's unchecked max-implies-prefix assumption first) and six
fact-computations named for extraction into celld-logic.

Release shape: everything rides CELLD_DURABILITY (default bucket) +
CELLD_LOG_BUNDLE + CELLD_LOG_FLUSH_MS, so a 0.2.1 with defaults
untouched is structurally shippable. Before the tag: the second
review, the three DRIFTED fixes, the all-posture takeover gate (a
bucket-mode node must consult log/<node>.json before taking over a
fleet-mode node's cell — the posture-switch P0 measured exactly what
its absence costs), and a mixed-posture transition test in the gate.
Downgrade is drain + graceful seal per node, refusing while any record
will not seal — which the fixed barrier makes a real proof.

### CELLD_DURABILITY=disk (proposed 2026-08-14): the flag names the floor

Proposal (ry): a third posture, `disk` — a single node acks on local
WAL fsync and scales seamlessly into fleet replication as peers join.
The framing that makes it compose: THE FLAG NAMES THE WEAKEST PROOF
THE GATE MAY ACK ON. `disk` = local fsync, `bucket` = R2-proven,
`fleet` = ensemble-proven. The gate always acks on the strongest proof
available; the flag is the floor the operator accepts, which also
defines the degrade target when followers vanish (`fleet` degrades to
bucket acks as today; `disk` degrades to fsync acks — that difference
is the flag's whole meaning).

Why this is safe where the old gate-off posture (E1) was not: the
record lifecycle plus the loss machinery. The record is created before
the first disk-only ack; a takeover finding it Open recovers-first,
gathers the bundles, finds no witness on an active epoch, and DECLARES
the bounded loss — the amnesia path validated on hardware 2026-08-14.
Disk posture's contract is "single-machine loss costs at most the
flush window, loudly, as a record", and CELLD_LOG_FLUSH_MS is the RPO
knob. The disk->fleet transition is the empty-join reconfigure already
specified (force-tier, then CAS the real ensemble). Work items: the
fsync proof source in the gate, an AckDisk spec action judged under
the amn/lost invariants, DST teeth for the transition barrier, the
posture-grade visibility decision (a degrade that lowers the ack grade
must be observable), and the same all-posture takeover gate 0.2.1
already requires. Sequenced after the 0.2.1 list.

Confirmed the same day: the healing limit is a clean tail cut — the
posture-switch victims' cells end exactly one seq below their first
missing row (ca-n4-1: /max 14213, first missing 14214), the seal-cut
signature, not an interior hole.

### Fleet by default (decided 2026-08-14)

Decision (ry): the sane default is the one the staggered-join round
measured — CELLD_DURABILITY defaults to `fleet` and CELLD_LOG_BUNDLE
defaults to on. A single node behaves exactly like sync-to-bucket (no
peers, no record, bucket-proven acks), and adding nodes upgrades to
fleet replication automatically at the next maintenance tick — one
value serves the first node and the fleet it grows into. `bucket` and
`0` remain the explicit opt-outs.

Consequence for the release path: the default flip HARDENS the 0.2.1
requirement. A rolling binary upgrade of an existing bucket fleet now
mixes old bucket-only binaries with new fleet-default binaries — the
posture seam the hole-proof audit measured at 1,304 lost acked writes
— so the all-posture takeover gate moves from "required before
flipping the flag" to "required before shipping the release", and the
release notes must state the upgrade order regardless.

### Upgrade path decision, and the lazy interaction (2026-08-15)

Decision (ry): option A. No quorum machinery now — the
special-instructions burden is a one-time cost of leaving 0.2.x,
because every binary from this release forward understands log
records. The 0.3.0 follow-up PR carries the all-posture takeover gate
(one record GET per takeover in any posture; absence still means
proceed) and the release notes carry one paragraph: upgrade binaries
everywhere, fleet mode activates itself; a crash-downgrade onto a
0.2.x binary over an Open record is the one unsupported move (a
graceful stop seals first). Capability/version quorum waits for a
second coordination feature to give it a real customer.

The quiet deciding gate also surfaced a real feature interaction: a
lazy-released idle node (CELLD_LAZY_NODE_LEASE=lazy) promises zero
periodic bucket I/O, and fleet-mode maintenance ticks (maintain,
sweep, bundle GC) break that promise. (This interaction is what later
killed the mode: the lazy/shadow lifecycle was deleted on 2026-08-17,
cleanup 51343846.) Follow-up beside the takeover
gate: fleet maintenance must quiesce while lease authority is
released and no record is Open — the design question is exactly when
an Open record permits skipping, so it is not a pre-merge patch. The
modes suites pin CELLD_DURABILITY=bucket throughout: they assert
pre-fleet-default semantics, and the fleet posture has its own
batteries. This branch targets 0.3.0 (0.2.1 shipped 2026-08-14);
earlier "0.2.1" references in this section read as "the release after
this branch".

### The upgrade drill (2026-08-15, episode `upgrade-drill-20260815`)

Option A met a real fleet: 3+1 lax nodes on the RELEASED v0.2.1
binary (0147acb5), seeded rpo-writer data and ~40 writes/s of
ledgered traffic, rolled node-by-node to the candidate (b3dde444,
lab profile). Headline: **6,444 acked writes through the whole roll,
zero missing** (54 unacked restart-window rejections, never
acknowledged). Steady state after the roll: fleet acks p50 4.3 ms,
every record Open/active. The candidate's dead-leader sweep also
sealed the 20260812 fleet's four stale Open records (`active:false`,
members long-dead) with no member contact and no loss declarations —
the record lifecycle handled a dead predecessor fleet exactly as
designed.

Three findings, none a durability hole:

1. **Mixed-version recruiting flaps (#95).** A 0.3.0 leader recruits
   0.2.1 peers from their healthy capacity records, opens, fails the
   first append, degrades to bucket acks — then immediately
   re-recruits: 46 flaps/min at first, ~6/min at the 10 s backoff
   ceiling, because a successful open resets the backoff before the
   append fails. Epochs inflated 20→187 in ~15 minutes; one record
   CAS per flap. Safe throughout, but a real roll would flap for its
   whole duration, and post-roll convergence took minutes because
   gray evictions during restart churn quarantined the capable peers.

2. **A graceful stop under load may not seal (#96).** The 25 s
   shutdown drain deadline fired with 13 cells still evicting; the
   close refused the seal and left the record Open (loudly, and
   correctly — the successor recovered and sealed `entries=0`). The
   release-notes contract must therefore be "verify the seal", not
   "stop seals".

3. **The unsupported move, quantified.** A SIGKILL followed by a
   downgrade to 0.2.1 over the Open record cost **1,434 of 1,435
   acked writes** — not one flush window. The bundle tier (default
   on) keeps acked data bundle-resident until the lazy per-cell
   drain, and 0.2.1 cannot read bundle objects, so the loss window
   is the whole undrained bundle window. The data was not destroyed:
   restoring the 0.3.0 binary recovered all 1,484 entries from the
   followers in 4.4 s and sealed. But the 0.2.1 stint had already
   served and written on the stale base, which is a fork.

Release-notes paragraph for the tag (STE register), drafted from the
drill:

> celld 0.3.0 changes the default durability from `bucket` to
> `fleet`. A single node keeps the same behavior as 0.2.x, and a
> fleet of two or more nodes turns on fleet replication
> automatically. To upgrade a fleet, replace the binary on every
> node and restart the nodes one at a time; the fleet stays
> available, and every acknowledged write stays durable through the
> roll. A mixed fleet is safe but noisy: a 0.3.0 node cannot
> replicate to a 0.2.x peer, so it acknowledges writes through the
> bucket and retries until its peers upgrade. Do not start a 0.2.x
> binary on a node after it has run 0.3.0 unless the node's log
> record is sealed: a graceful stop tries to seal and logs the
> result, and a stop under load can leave the record open. A 0.2.x
> binary cannot see writes that wait in the replicated log or in
> bundle objects, so a downgrade over an open record loses
> acknowledged writes.
