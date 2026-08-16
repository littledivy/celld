# Write-ack fencing: lease timing, ownership read, or head CAS

**Design record, open decision.** Owner: ry. Part of
[`coordination-hardening.md`](coordination-hardening.md) (item 8).
What structural mechanism prevents a stale owner from acknowledging a
write, and how far should we go beyond what shipped on 2026-08-06?

## The problem

An ack is a promise the fleet must keep. A partitioned or clock-paused
owner ("zombie") can locally commit, replicate into its own epoch
prefix (the LTX PUTs are unconditional — S3 checks nothing), open the
gate, and ack — while a peer has already taken over and restored a
lineage that will never contain that write. Epoch-prefix isolation
protects the new owner's *data*; it does not protect the *promise to
the client* (Cellarium §5.4). Both external reviews found this
independently; Heyang's TLC produced the concrete lost-ack trace.

## The three mechanisms

**A. Lease timing alone (pre-2026-08-06).** The zombie is excluded
only because it self-fences before the TTL lets anyone take over.
Correct iff `t_fence < t_take` holds — which requires bounded skew, a
running process, and a monotonic clock that advances. VM suspend,
an 11s skew against the 10s TTL, or a blocked runtime break it, and
TLC showed acked writes lost. No longer the shipped state.

**B. Ownership read after the durability proof (C1 — shipped
2026-08-06).** After the replicator proves position P durable, one GET
of `own.json`; ack only if it still names this node at this epoch.
Correctness argument: the LTX PUT preceded the linearizable read, so a
takeover that linearizes after the read restores a lineage containing
P; a takeover that linearized before it is visible and the ack is
refused. Holds under split brain — no clock assumption on the ack
path. Cost: one GET per proof, on a path already waiting a bucket
round trip. What it does not give:

- It is a *read*, so it cannot arbitrate. A refused ack leaves the
  write durable in the old prefix — a phantom a later restore behind
  an empty intermediate epoch can resurrect
  ([`coordination-hardening.md`](coordination-hardening.md) item 1).
- It lives in the shell (`main.rs` intercepts the proof), against
  [`rpo-zero.md`](rpo-zero.md)'s rule that gate behavior is modeled in
  `celld-logic`. DST cannot drive it.
- Reads and continuous outputs (WS pushes) get nothing from it; their
  authority is still lease timing (item 4).

**C. Per-sync head CAS (Cellarium §6.2).** A per-cell `head.json`
pointer, CAS'd after each replicated batch, and the CAS's success is
the gate condition. The zombie's ack dies on a 412 under any clocks —
write safety becomes clock-free *and* the decision is arbitrated, not
observed. It also buys, structurally:

- **Seals and takeover markers for free**: takeover CASes head with
  the new epoch; old-epoch writes are excluded by the head lineage,
  which closes the empty-epoch resurrection (item 1) without a
  separate seal object.
- A linearization point for strong reads and for the wake-index
  classify decisions Cellarium builds on it.
- A restore rule that is "follow head", not "highest non-empty
  prefix" — the current rule's failure modes disappear rather than
  get patched.

Costs: one conditional PUT per sync batch (rides the existing
group-commit, so throughput-neutral at ~190 w/s batching, but it adds
a serial CAS after the data PUT — roughly one more round trip of gate
latency unless pipelined with the last data PUT's response); R2's
1 write/s per key bounds per-cell sync cadence (the batcher already
runs at that order); a protocol change to the bucket layout
(head.json is a new object family, restore and takeover change); and
the readback discipline for ambiguous 412s (Cellarium's three-way
table) must be implemented and DST-covered.

## Recommendation

B is landed and is the right floor. C is the right target, taken as
one deliberate protocol revision rather than an accretion:

1. Migrate C1 into `celld-logic` as an Effect/Event first (mechanical;
   restores the rpo-zero modeling rule, gives DST the ack path).
2. Take item 1 (marker + seal) only if C is deferred past the next
   release — under C it is subsumed by head lineage, so sequencing
   decides whether we build it at all.
3. Fold the head CAS into the same revision as the fast-durability
   tier ([`rpo-zero.md`](rpo-zero.md) follow-up 2): Tier-2 quorum
   certificates need a per-epoch config record and a linearization
   point anyway, and paying the protocol-revision cost once is
   cheaper than twice.

Until then, the honest statement of the shipped guarantee: **acked
writes survive any single takeover under no clock assumption (C1);
reads and continuous outputs remain bounded by fence-timer
timeliness; phantom resurrection behind empty epochs remains open as
item 1.**

## Decision (2026-08-16): the head CAS is not taken

Closed by finding 3 of
[spec-driven-simplification.md](spec-driven-simplification.md). Since
this page's recommendation, the fleet ack made C1 a
bucket-posture-only read, and the seal-on-restore deletion (finding 2
of the same page) removed the mechanism item 1 would have paired
with. What a per-cell head CAS would still buy is one GET per
bucket-proof ack on a ~90 ms path and the `highest_nonempty_epoch`
listing; what it would cost is a serial conditional PUT per sync
batch, a new object family, and a rewritten restore rule. Not worth
it. The shipped guarantee stands as stated above, with "phantom
resurrection behind empty epochs" now accepted and documented rather
than open: a never-acked write reappearing is the outcome every
object-store-backed system permits, and the pinned verdicts show no
checkable promise depends on preventing it.
