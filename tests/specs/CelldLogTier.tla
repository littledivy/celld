----------------------------- MODULE CelldLogTier -----------------------------
(***************************************************************************)
(* The in-fleet replicated log tier of                                      *)
(* wiki/designs/optimizing-writes.md: one WAL stream per node, replicated   *)
(* write-all/ack-all to a small follower ensemble, tiered to the bucket on  *)
(* a flush cadence, with the S3 log record as the CAS-guarded root of       *)
(* truth for membership, epoch, and the certified cut.                      *)
(*                                                                         *)
(* Models ONE node's log (the leader) against a set of candidate follower  *)
(* peers.  S3 is ASSUMED CORRECT: every record read/CAS is a linearizable  *)
(* atomic step.  Cell-level mutual exclusion is CelldLease.tla's problem   *)
(* and is out of scope; what this module owns is the log tier's own        *)
(* promise, the design's three proof obligations:                          *)
(*                                                                         *)
(*   #1 takeover gathers a tail   -> StartRecovery/SealFollower/           *)
(*                                   FinishRecovery, SealedComplete        *)
(*   #2 zombie appends are fenced -> follower seal marks,                  *)
(*                                   BreakFollowerSealCheck                *)
(*   #3 the RPO budget            -> AckedCovered: every acked frame is in *)
(*                                   the bucket, a retained bundle, or on  *)
(*                                   EVERY member of the current ensemble  *)
(*                                                                         *)
(* plus the record-lifecycle invariant that makes the mixed fleet safe:    *)
(* the record is CAS-created BEFORE the first fleet-durable ack and never  *)
(* deleted, so a takeover that finds no record may treat the bucket as     *)
(* complete (RecordGate, TakeoverComplete).                                *)
(*                                                                         *)
(* THE PER-CELL/BUNDLE SPLIT (2026-08-13): the bucket holds two different  *)
(* kinds of coverage, and conflating them is exactly what hid two          *)
(* acked-write-loss holes in the shipped tier.  `bucket` is the PER-CELL   *)
(* layout -- the only thing a takeover's restore reads.  A bundle object   *)
(* (bep[o] gives its epoch tag) is readable only through recovery's        *)
(* gather and the continuous drain; a bundle row CREDITS durability        *)
(* (bcred, the gate's monotone durable counter) only if the record is      *)
(* still Open at the flushing leader's epoch -- the PUT itself is          *)
(* unconditional and proves nothing.  Followers truncate behind CREDITED   *)
(* coverage, so a bundle row can be an acked frame's only copy; bundle GC  *)
(* may therefore delete a bundle only once the per-cell layout covers it,  *)
(* and recovery must gather EVERY retained bundle, not one epoch's.        *)
(*                                                                         *)
(* Frames are offsets 1..MaxOffset of one contiguous per-node log.  A      *)
(* follower holds the half-open fragment (fbase, fend] of its current      *)
(* fragment epoch.  One epoch counter, bumped by reconfiguration and by a  *)
(* restarted incarnation reopening its record past a seal                  *)
(* (ReviveAndReopen).  Recovery fences by CASing open -> recovering and    *)
(* then sealing followers at the current epoch.                            *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS
    Peers,          \* candidate follower nodes for this log
    MaxOffset,      \* frames 1..MaxOffset
    MaxEpoch,

    (* Deliberate protocol breaks, to prove the invariants can fail.
       All FALSE models the shipped design. *)
    BreakFollowerSealCheck,   \* followers accept appends at a sealed epoch:
                              \* obligation #2 removed, the zombie can keep
                              \* completing ack-all after recovery certified
    BreakReconfigSkipFlush,   \* reconfigure without the coverage barrier:
                              \* acked frames covered only by the old
                              \* ensemble ride under a record that no longer
                              \* names their holders
    BreakTakeoverIgnoresRecord, \* cell takeover proceeds without consulting
                              \* the log record: reads an incomplete bucket
                              \* while acked frames sit only on followers
    BreakAckBeforeDurable,    \* ack on the leader's local fsync alone --
                              \* CELLD_OUTPUT_GATE=0 without the tier, the
                              \* seal trap the doc's E1 describes
    BreakCertifyUnsealed,     \* certify the tail from a follower that was
                              \* never sealed: seal-before-certify ordering
                              \* removed, acks land after the cut
    BreakReopenSkipsRecovery, \* a restarted incarnation reopens its record
                              \* at the next epoch while the predecessor's
                              \* record is still open: the old followers'
                              \* acked tail is orphaned -- the executor's
                              \* owned_epoch recover-first guard removed
    BreakBundleCreditNoCheck, \* a bundle flush credits durability without
                              \* the post-PUT record check: a healed zombie
                              \* acks rows behind an already-sealed record
    BreakBundleGcBlind,       \* bundle GC deletes a bundle the per-cell
                              \* layout does not cover: the only copy of an
                              \* acked, follower-truncated row is destroyed
    BreakRecoveryEpochFilter, \* recovery gathers only the record epoch's
                              \* bundles: rows bundled before a live
                              \* reconfiguration are sealed out forever
    BreakFragmentGcOpen,      \* fragment GC collects the open current-epoch
                              \* fragment -- the durability witness itself
    BreakGracefulSealBundleOnly, \* the graceful shutdown seals on credited
                              \* bundle coverage: the sealed record tells
                              \* every recovery there is nothing to gather,
                              \* and the bundle-resident acked tail is
                              \* orphaned -- the executor's
                              \* all_synced_per_cell guard removed
    BreakSealAmnesiac         \* recovery finding NO fragment anywhere seals
                              \* without consulting the activation flag: an
                              \* all-amnesiac ensemble at an ACTIVE epoch is
                              \* sealed over silently instead of declaring
                              \* the loss -- the executor's active-flag
                              \* check in the no-witness branch removed

ASSUME MaxOffset >= 1 /\ MaxEpoch >= 1

Max(a, b) == IF a >= b THEN a ELSE b

Ensembles == {e \in SUBSET Peers : e # {} /\ Cardinality(e) <= 2}

VARIABLES
    (* ---- bucket (S3, linearizable) ---- *)
    rec,            \* log/<node>.json: [present, state: open|recovering|
                    \*   sealed, epoch, ens, tiered]; never deleted
    pcell,          \* the PER-CELL layout as a SET of offsets -- the only
                    \* coverage a takeover's restore reads.  Keyed, not
                    \* contiguous: drains and recovery uploads land as
                    \* individual objects, and a row can be covered while
                    \* an unacked, never-flushed neighbor is not
    bep,            \* [1..MaxOffset -> 0..MaxEpoch] the epoch tag of the
                    \* retained bundle row holding this offset, 0 = none
    bcred,          \* SUBSET 1..MaxOffset: rows whose flush CREDITED
                    \* durability -- the gate's monotone counter, latched
                    \* even if the bundle object is later GC'd

    (* ---- the leader (the node whose log this is) ---- *)
    ldrAlive,
    ldrLog,         \* highest offset appended and fsync'd locally
    ldrEpoch,       \* the leader's BELIEVED epoch -- CAS guards compare it
    ldrEns,         \* the leader's BELIEVED ensemble -- ack-all consults
                    \* this view, not the record, so a fenced leader's acks
                    \* must be stopped by seals, not by wishful reads

    (* ---- followers ---- *)
    fep,            \* [Peers -> Nat] fragment epoch currently held
    fbase,          \* [Peers -> Nat] fragment is (fbase, fend]
    fend,
    fsealed,        \* [Peers -> Nat] highest epoch sealed; a follower
                    \* refuses appends at any epoch <= fsealed

    (* ---- client-visible ---- *)
    acked,          \* highest offset whose write was acknowledged
    proceeded,      \* a per-cell takeover of this node's cells has run
    takenAcked,     \* acked AT the instant the takeover proceeded: a
                    \* revived incarnation acks new writes afterwards, so
                    \* completeness is judged against the takeover's own
                    \* instant, not against every later ack

    (* ---- the activation fence and the loss record (2026-08-14) ---- *)
    ract,           \* the record's `active` flag: CAS'd TRUE before the
                    \* epoch's FIRST fleet ack credits; reset FALSE when a
                    \* fresh epoch opens.  An INACTIVE epoch provably never
                    \* fleet-acked, so a recovery finding no fragment
                    \* anywhere may seal what it has
    amn,            \* environment bookkeeping, not protocol state: acked
                    \* frames whose LAST copy a wipe destroyed.  Physics
                    \* took them; the protocol's obligation is to DECLARE
                    \* it, never to seal silently past it
    lost            \* the loss record: recovery of an ACTIVE epoch that
                    \* found no fragment anywhere sealed AND declared.
                    \* Loss is a record, not a silent gap

vars == << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch, ldrEns,
           fep, fbase, fend, fsealed, acked, proceeded, takenAcked,
           ract, amn, lost >>

NullRec == [present |-> FALSE, state |-> "open", epoch |-> 0,
            ens |-> {}, tiered |-> 0]

\* Credited coverage: what the gate's durable counter has proven -- a
\* per-cell object or a credited bundle row.  The contiguous prefix is the
\* truncation watermark the followers ride, and the per-cell prefix is
\* where record bookkeeping (fragment bases, the certified cut) lives.
CoveredSet == {k \in 1..MaxOffset : k \in pcell \/ k \in bcred}
Covered == CHOOSE k \in 0..MaxOffset :
               /\ \A j \in 1..k : j \in CoveredSet
               /\ \/ k = MaxOffset
                  \/ (k + 1) \notin CoveredSet
PcellPrefix == CHOOSE k \in 0..MaxOffset :
                   /\ \A j \in 1..k : j \in pcell
                   /\ \/ k = MaxOffset
                      \/ (k + 1) \notin pcell

Init ==
    /\ rec = NullRec
    /\ pcell = {}
    /\ bep = [o \in 1..MaxOffset |-> 0]
    /\ bcred = {}
    /\ ldrAlive = TRUE
    /\ ldrLog = 0
    /\ ldrEpoch = 0
    /\ ldrEns = {}
    /\ fep = [p \in Peers |-> 0]
    /\ fbase = [p \in Peers |-> 0]
    /\ fend = [p \in Peers |-> 0]
    /\ fsealed = [p \in Peers |-> 0]
    /\ acked = 0
    /\ proceeded = FALSE
    /\ takenAcked = 0
    /\ ract = FALSE
    /\ amn = {}
    /\ lost = FALSE

(***************************************************************************)
(* The record lifecycle.  CAS-created before the first fleet-durable ack;   *)
(* the fragment begins at the bucket's current end, so everything a member  *)
(* will ever be asked about is above what the bucket already holds.         *)
(***************************************************************************)
CreateRecord ==
    /\ ldrAlive
    /\ ~rec.present
    /\ \E ens \in Ensembles :
        /\ rec' = [present |-> TRUE, state |-> "open", epoch |-> 1,
                   ens |-> ens, tiered |-> PcellPrefix]
        /\ ldrEpoch' = 1
        /\ ldrEns' = ens
        /\ fep' = [p \in Peers |-> IF p \in ens THEN 1 ELSE fep[p]]
        /\ fbase' = [p \in Peers |-> IF p \in ens THEN PcellPrefix ELSE fbase[p]]
        /\ fend' = [p \in Peers |-> IF p \in ens THEN PcellPrefix ELSE fend[p]]
    /\ UNCHANGED << pcell, bep, bcred, ldrAlive, ldrLog, fsealed, acked,
                    proceeded, takenAcked,
                    ract, amn, lost >>

(***************************************************************************)
(* The write path.                                                          *)
(***************************************************************************)
Append ==
    /\ ldrAlive
    /\ ldrLog < MaxOffset
    /\ ldrLog' = ldrLog + 1
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrEpoch, ldrEns,
                    fep, fbase, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

\* One frame lands on one follower.  Followers advance independently, so a
\* leader crash mid-append leaves the ensemble at different offsets -- the
\* torn-frame case certification must survive.  The seal mark is the
\* follower-side fence: an append at an epoch at or below fsealed is refused.
Replicate(p) ==
    /\ ldrAlive
    /\ p \in ldrEns
    /\ fep[p] = ldrEpoch
    /\ BreakFollowerSealCheck \/ fsealed[p] < ldrEpoch
    /\ fend[p] < ldrLog
    /\ fend' = [fend EXCEPT ![p] = fend[p] + 1]
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch,
                    ldrEns, fep, fbase, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

\* The bucket-proof ack: the gate's durable counter reached the frame -- a
\* per-cell object or a CREDITED bundle row.  Valid in every posture.
AckBucket ==
    /\ ldrAlive
    /\ acked < ldrLog
    /\ acked + 1 \in pcell \/ acked + 1 \in bcred
    /\ acked' = acked + 1
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch,
                    ldrEns, fep, fbase, fend, fsealed, proceeded, takenAcked,
                    ract, amn, lost >>

\* The fleet ack: write-all, ack-all.  The guard consults the leader's VIEW
\* of the ensemble -- a fenced leader still believes its stale ensemble, and
\* nothing here reads the record.  Safety comes from the seal marks: once one
\* member is sealed its fend is frozen, so ack-all cannot reach past the
\* certified cut.  BreakAckBeforeDurable drops the whole guard: an ack means
\* nothing but the leader's local fsync (the E1 seal trap).
AckFleet ==
    /\ ldrAlive
    /\ acked < ldrLog
    /\ \/ /\ BreakAckBeforeDurable
          /\ UNCHANGED ract
       \/ /\ rec.present
          /\ ldrEns # {}
          /\ \A p \in ldrEns : /\ fep[p] = ldrEpoch
                               /\ fend[p] >= acked + 1
          \* THE ACTIVATION FENCE: before the epoch's FIRST fleet ack
          \* credits, the record must say `active` -- a CAS, so it needs
          \* the record Open at the leader's epoch.  An already-activated
          \* leader credits later batches without another record check
          \* (the engine's cached Shipper.activated), which is why a
          \* zombie can keep crediting past a rival's seal: safety there
          \* is the seal marks, not this flag.
          /\ rec.epoch = ldrEpoch
          /\ ract \/ rec.state = "open"
          /\ ract' = TRUE
    /\ acked' = acked + 1
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch,
                    ldrEns, fep, fbase, fend, fsealed, proceeded, takenAcked,
                    amn, lost >>

(***************************************************************************)
(* Tiering, split per the shipped design.  TierPerCell is the per-cell     *)
(* drain -- compaction through the overlay client, eviction sync, the      *)
(* pre-record v0.1.0 path -- an unconditional PUT that grows the layout    *)
(* takeovers read.  BundleFlush is the paced flush: one unconditional PUT  *)
(* whose CREDIT requires the record still Open at the flushing leader's    *)
(* epoch (the executor's bundle_credit_allowed); a fenced leader's late    *)
(* flush lands as an uncredited retained row -- gatherable, never          *)
(* ack-bearing.  Followers truncate behind CREDITED coverage, which is     *)
(* why the credit check and the GC watermark are load-bearing.             *)
(***************************************************************************)
TierPerCell ==
    /\ ldrAlive
    /\ \E o \in 1..ldrLog :
        /\ o \notin pcell
        /\ pcell' = pcell \cup {o}
    /\ UNCHANGED << rec, bep, bcred, ldrAlive, ldrLog, ldrEpoch, ldrEns,
                    fep, fbase, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

BundleFlush ==
    /\ ldrAlive
    /\ ldrEpoch >= 1
    /\ \E o \in 1..ldrLog :
        /\ o \notin pcell
        /\ o \notin bcred
        /\ bep[o] = 0
        /\ bep' = [bep EXCEPT ![o] = ldrEpoch]
        /\ LET credit == \/ BreakBundleCreditNoCheck
                         \/ /\ rec.present
                            /\ rec.epoch = ldrEpoch
                            /\ rec.state = "open"
           IN bcred' = IF credit THEN bcred \cup {o} ELSE bcred
    /\ UNCHANGED << rec, pcell, ldrAlive, ldrLog, ldrEpoch, ldrEns, fep,
                    fbase, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

\* Bundle GC: delete a retained bundle row once the PER-CELL layout covers
\* it -- the watermark that keeps recovery's whole-prefix gather bounded
\* without ever deleting the only copy of an acked row.  The credit latch
\* (bcred) survives, exactly as the engine's durable counter does.
BundleGC ==
    /\ \E o \in 1..MaxOffset :
        /\ bep[o] # 0
        /\ BreakBundleGcBlind \/ o \in pcell
        /\ bep' = [bep EXCEPT ![o] = 0]
    /\ UNCHANGED << rec, pcell, bcred, ldrAlive, ldrLog, ldrEpoch, ldrEns,
                    fep, fbase, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

\* Followers truncate behind the credited watermark (the ship loop's
\* covered_seq riding appends as truncate_to), clamped to their end.
Truncate(p) ==
    /\ fep[p] = rec.epoch
    /\ LET cut == IF Covered >= fend[p] THEN fend[p] ELSE Covered
       IN /\ fbase[p] < cut
          /\ fbase' = [fbase EXCEPT ![p] = cut]
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch,
                    ldrEns, fep, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

\* Follower fragment GC: a fragment whose epoch is closed -- the record
\* moved past it, or recovery sealed the record at it -- is garbage no
\* gather will ever consult, and collecting it extends the seal mark over
\* the closed epoch.  An open current-epoch fragment is the durability
\* witness and must never be collected (the executor's fragment_closed).
FragmentGC(p) ==
    /\ fep[p] # 0
    /\ \/ BreakFragmentGcOpen
       \/ fep[p] < rec.epoch
       \/ (fep[p] = rec.epoch /\ rec.state = "sealed")
    /\ fbase' = [fbase EXCEPT ![p] = fend[p]]
    /\ fsealed' = [fsealed EXCEPT ![p] = Max(fsealed[p], fep[p])]
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch,
                    ldrEns, fep, fend, acked, proceeded, takenAcked,
                    ract, amn, lost >>

(***************************************************************************)
(* Reconfiguration: write-all's availability cure.  The barrier is the     *)
(* executor's may_reconfigure: every ACKED frame must be credited-covered  *)
(* before the epoch steps, because the old fragments become abandonable    *)
(* garbage and the new members join holding nothing.  The joiners start at *)
(* the credited watermark; the unacked tail above it re-ships.             *)
(* BreakReconfigSkipFlush drops the barrier.                               *)
(***************************************************************************)
Reconfigure ==
    /\ ldrAlive
    /\ rec.present
    /\ rec.state = "open"
    /\ rec.epoch = ldrEpoch          \* the CAS conditional
    /\ rec.epoch < MaxEpoch
    /\ BreakReconfigSkipFlush \/ acked <= Covered
    /\ \E ens \in Ensembles :
        /\ ens # rec.ens
        /\ LET x == Covered
           IN /\ rec' = [present |-> TRUE, state |-> "open",
                         epoch |-> rec.epoch + 1, ens |-> ens,
                         tiered |-> rec.tiered]
              /\ ldrEpoch' = rec.epoch + 1
              /\ ldrEns' = ens
              /\ fep' = [p \in Peers |->
                            IF p \in ens THEN rec.epoch + 1 ELSE fep[p]]
              /\ fbase' = [p \in Peers |-> IF p \in ens THEN x ELSE fbase[p]]
              /\ fend' = [p \in Peers |-> IF p \in ens THEN x ELSE fend[p]]
    /\ ract' = FALSE
    /\ UNCHANGED << pcell, bep, bcred, ldrAlive, ldrLog, fsealed, acked,
                    proceeded, takenAcked, amn, lost >>

\* The graceful shutdown's seal: the drain force-tiers, and the record
\* seals only when every ACKED frame is in the PER-CELL layout — credited
\* bundle coverage must not satisfy it, because a sealed record tells
\* every future recovery there is nothing to gather, and bundle-resident
\* tails would be orphaned behind it (the executor's all_synced_per_cell
\* guard, close_gracefully). The only seal producer besides recovery, and
\* it IS the shutdown: the leader stops with the seal, so nothing acks
\* past it.
SealGraceful ==
    /\ ldrAlive
    /\ rec.present
    /\ rec.state = "open"
    /\ rec.epoch = ldrEpoch
    /\ IF BreakGracefulSealBundleOnly
       THEN \A k \in 1..acked : k \in CoveredSet
       ELSE \A k \in 1..acked : k \in pcell
    /\ rec' = [rec EXCEPT !.state = "sealed"]
    /\ ldrAlive' = FALSE
    /\ UNCHANGED << pcell, bep, bcred, ldrLog, ldrEpoch, ldrEns,
                    fep, fbase, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

(***************************************************************************)
(* Death and recovery.                                                      *)
(***************************************************************************)
CrashLeader ==
    /\ ldrAlive
    /\ ldrAlive' = FALSE
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrLog, ldrEpoch, ldrEns, fep,
                    fbase, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

\* Node-log recovery, run by any peer.  Step 1: CAS the record to
\* `recovering` -- S3 is the root of truth, and this single step is what
\* makes every later credit or reconfiguration CAS by the old leader fail.
\* Deliberately NOT guarded on the leader being dead: recovery racing a
\* live, partitioned leader is the case the fencing must survive.
StartRecovery ==
    /\ rec.present
    /\ rec.state = "open"
    /\ rec' = [rec EXCEPT !.state = "recovering"]
    /\ UNCHANGED << pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch, ldrEns,
                    fep, fbase, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn, lost >>

\* Step 2: seal a follower of the final ensemble.  The follower persists the
\* mark and refuses appends at or below the sealed epoch from now on; its
\* fragment end is frozen.
SealFollower(p) ==
    /\ rec.state = "recovering"
    /\ p \in rec.ens
    /\ fsealed[p] < rec.epoch
    /\ fsealed' = [fsealed EXCEPT ![p] = rec.epoch]
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch,
                    ldrEns, fep, fbase, fend, acked, proceeded, takenAcked,
                    ract, amn, lost >>

\* Steps 3-5: certify from ANY sealed member at the record's epoch
\* (write-all makes one sufficient for acked data), gather its fragment AND
\* every retained bundle into the per-cell layout, and CAS the record
\* sealed at the contiguous cut.  EVERY retained bundle, not one epoch's: a
\* reconfiguration steps the epoch behind a barrier that counts bundle
\* credits, so an acked row's only copy can sit in a prior epoch's bundle
\* (BreakRecoveryEpochFilter is that filter).  The nondeterministic member
\* choice models racing recoverers.  BreakCertifyUnsealed certifies from a
\* member nobody sealed.
FinishRecovery ==
    /\ rec.state = "recovering"
    /\ LET bundled == {j \in 1..MaxOffset :
                          /\ bep[j] # 0
                          /\ \/ ~BreakRecoveryEpochFilter
                             \/ bep[j] = rec.epoch}
       IN \/ \E p \in rec.ens :
               /\ BreakCertifyUnsealed \/ fsealed[p] >= rec.epoch
               /\ fep[p] = rec.epoch
               /\ LET gathered == pcell \cup bundled \cup
                          {j \in 1..MaxOffset : j > fbase[p] /\ j <= fend[p]}
                      cut == CHOOSE k \in 0..MaxOffset :
                                 /\ \A j \in 1..k : j \in gathered
                                 /\ \/ k = MaxOffset
                                    \/ (k + 1) \notin gathered
                  IN /\ pcell' = gathered
                     /\ rec' = [rec EXCEPT !.state = "sealed",
                                           !.tiered = Max(rec.tiered, cut)]
                     /\ UNCHANGED lost
          \* The no-witness branch: NO member holds a fragment at the
          \* record's epoch -- an all-amnesiac ensemble, every answer
          \* conclusive.  The ACTIVATION FENCE decides what the seal
          \* means: an inactive epoch provably never credited a fleet
          \* ack, so sealing the gather it has is complete; an ACTIVE
          \* epoch may have credited acks whose only copies the wipes
          \* destroyed, and the seal must carry the LOSS RECORD.
          \* BreakSealAmnesiac ignores the flag and seals silently.
          \/ /\ \A p \in rec.ens : fep[p] # rec.epoch
             /\ lost' = IF ~BreakSealAmnesiac /\ ract THEN TRUE ELSE lost
             /\ LET gathered == pcell \cup bundled
                    cut == CHOOSE k \in 0..MaxOffset :
                               /\ \A j \in 1..k : j \in gathered
                               /\ \/ k = MaxOffset
                                  \/ (k + 1) \notin gathered
                IN /\ pcell' = gathered
                   /\ rec' = [rec EXCEPT !.state = "sealed",
                                         !.tiered = Max(rec.tiered, cut)]
    /\ UNCHANGED << bep, bcred, ldrAlive, ldrLog, ldrEpoch, ldrEns, fep,
                    fbase, fend, fsealed, acked, proceeded, takenAcked,
                    ract, amn >>

(***************************************************************************)
(* The restarted incarnation.  A leader that comes back (or a live leader   *)
(* whose record a racing recoverer sealed) reopens its record at the next   *)
(* epoch with a fresh ensemble joining at the bucket's end -- the           *)
(* executor's maintain() stepping a Sealed record.  The guard is            *)
(* load-bearing: only a SEALED record may be stepped past, because an open  *)
(* record belongs to a previous incarnation whose acked tail may exist      *)
(* only on the old followers, and self-recovery must seal it first (the     *)
(* executor's owned_epoch recover-first rule, and the self half of the      *)
(* activation gate).  The follower view changes in the same step as the     *)
(* record, never from the leader's stream alone.                            *)
(* BreakReopenSkipsRecovery drops the guard: the reopen orphans the old     *)
(* tail behind a record that no longer names its holders.                   *)
(***************************************************************************)
ReviveAndReopen ==
    /\ rec.present
    /\ IF BreakReopenSkipsRecovery THEN rec.state \in {"open", "sealed"}
       ELSE rec.state = "sealed"
    /\ rec.epoch < MaxEpoch
    /\ \E ens \in Ensembles :
        /\ rec' = [present |-> TRUE, state |-> "open",
                   epoch |-> rec.epoch + 1, ens |-> ens,
                   tiered |-> PcellPrefix]
        /\ ldrAlive' = TRUE
        /\ ldrEpoch' = rec.epoch + 1
        /\ ldrEns' = ens
        /\ fep' = [p \in Peers |->
                      IF p \in ens THEN rec.epoch + 1 ELSE fep[p]]
        /\ fbase' = [p \in Peers |-> IF p \in ens THEN PcellPrefix ELSE fbase[p]]
        /\ fend' = [p \in Peers |-> IF p \in ens THEN PcellPrefix ELSE fend[p]]
    /\ ract' = FALSE
    /\ UNCHANGED << pcell, bep, bcred, ldrLog, fsealed, acked, proceeded,
                    takenAcked, amn, lost >>

\* Amnesia: a follower loses its disk -- fragment, entries, and the seal
\* mark, all gone.  Unguarded: any peer can lose a disk at any moment.
\* `amn` is the ENVIRONMENT's bookkeeping, not protocol state: it records
\* which acked frames just lost their last copy (nothing in the bucket,
\* no retained bundle, no other current-epoch member holding them).
\* Physics took those frames; the invariants demand the protocol DECLARE
\* it (lost) before any seal pronounces the bucket complete.
WipeFollower(p) ==
    /\ fep[p] # 0 \/ fsealed[p] # 0
    /\ amn' = amn \cup
         {k \in 1..acked :
             /\ k \notin pcell
             /\ bep[k] = 0
             /\ \A q \in Peers \ {p} :
                  ~(/\ rec.present
                    /\ q \in rec.ens
                    /\ fep[q] = rec.epoch
                    /\ fbase[q] < k /\ fend[q] >= k)}
    /\ fep' = [fep EXCEPT ![p] = 0]
    /\ fbase' = [fbase EXCEPT ![p] = 0]
    /\ fend' = [fend EXCEPT ![p] = 0]
    /\ fsealed' = [fsealed EXCEPT ![p] = 0]
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch,
                    ldrEns, acked, proceeded, takenAcked, ract, lost >>

(***************************************************************************)
(* The per-cell takeover, abstracted to the single decision this module     *)
(* owns: MAY it treat the bucket as complete?  The rule is one line -- no   *)
(* record means the node never acked past the bucket; a sealed record means *)
(* recovery already made the per-cell layout complete; anything else means  *)
(* node-log recovery runs first.                                            *)
(***************************************************************************)
TakeoverProceed ==
    /\ ~proceeded
    /\ ~ldrAlive \/ (rec.present /\ rec.state = "sealed")
    /\ \/ BreakTakeoverIgnoresRecord
       \/ ~rec.present
       \/ rec.state = "sealed"
    /\ proceeded' = TRUE
    /\ takenAcked' = acked
    /\ UNCHANGED << rec, pcell, bep, bcred, ldrAlive, ldrLog, ldrEpoch,
                    ldrEns, fep, fbase, fend, fsealed, acked,
                    ract, amn, lost >>

Next ==
    \/ CreateRecord \/ Append \/ AckBucket \/ AckFleet
    \/ TierPerCell \/ BundleFlush \/ BundleGC \/ Reconfigure \/ ReviveAndReopen
    \/ SealGraceful
    \/ CrashLeader \/ StartRecovery \/ FinishRecovery \/ TakeoverProceed
    \/ \E p \in Peers :
        \/ Replicate(p) \/ Truncate(p) \/ SealFollower(p) \/ FragmentGC(p)
        \/ WipeFollower(p)

Spec == Init /\ [][Next]_vars

(***************************************************************************)
(* Safety.                                                                  *)
(***************************************************************************)

TypeOK ==
    /\ rec.present \in BOOLEAN
    /\ rec.state \in {"open", "recovering", "sealed"}
    /\ acked <= ldrLog
    /\ pcell \subseteq 1..MaxOffset
    /\ bcred \subseteq 1..MaxOffset
    /\ ract \in BOOLEAN
    /\ amn \subseteq 1..MaxOffset
    /\ lost \in BOOLEAN

\* Obligation #3, the doc's failure budget, in the split world: at every
\* instant, acked data = per-cell layout UNION retained bundles UNION every
\* member of the current ensemble.  A frame counts as held by a follower
\* only inside its actual fragment (fbase, fend] at the record's epoch --
\* an empty joiner's declared base is not coverage -- and a retained bundle
\* counts whether or not it credited, because the gather reads objects, not
\* credits.
AckedCovered ==
    \A k \in 1..acked :
        \/ k \in amn       \* physics destroyed the last copy; from here
                            \* the obligation is SealedComplete's: declare,
                            \* never seal silently
        \/ k \in pcell
        \/ bep[k] # 0
        \/ /\ rec.present
           /\ rec.ens # {}
           \* Write-all means any surviving member at the record's epoch
           \* holds every acked frame, so one survivor is a complete
           \* witness; a WIPED member (fep 0) is exempt, not coverage.
           /\ \E q \in rec.ens : fep[q] = rec.epoch
           /\ \A p \in rec.ens :
                fep[p] = rec.epoch => (fbase[p] < k /\ fend[p] >= k)

\* Obligation #1's endpoint, TIGHTENED to the per-cell layout: a sealed
\* record tells every future takeover the bucket is complete, and takeovers
\* read per-cell prefixes only -- a bundle-resident row does not count.
SealedComplete ==
    (rec.present /\ rec.state = "sealed") =>
        \A k \in 1..acked : k \in pcell \/ (k \in amn /\ lost)

\* The record-lifecycle invariant that makes the mixed fleet safe: no record
\* in the bucket proves the node never acknowledged anything the per-cell
\* layout does not hold.  Absence is a proof, not a guess.
RecordGate ==
    ~rec.present => \A k \in 1..acked : k \in pcell

\* A cell takeover that was allowed to proceed found a complete per-cell
\* layout AT THAT INSTANT.  Judged against the takeover's own acked
\* watermark: a revived incarnation (ReviveAndReopen) legitimately
\* acknowledges new writes afterwards, and those are the new epoch's
\* business, not the old takeover's.
TakeoverComplete ==
    proceeded => \A k \in 1..takenAcked : k \in pcell \/ (k \in amn /\ lost)

PeerSymmetry == Permutations(Peers)

===============================================================================
