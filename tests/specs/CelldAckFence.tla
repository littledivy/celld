----------------------------- MODULE CelldAckFence ----------------------------
(***************************************************************************)
(* The ack fence at the CELL layer: which mechanism stops a stale owner    *)
(* from acknowledging a write, once the log tier makes acks fast.          *)
(*                                                                         *)
(* wiki/designs/optimizing-writes.md ("The ack fence plan") and            *)
(* wiki/designs/write-ack-fencing.md are the design records. The rule      *)
(* under verification: an ack proven by the follower ensemble needs NO     *)
(* ownership read — the ensemble arbitrates (a takeover seals a member     *)
(* first, and a sealed member refuses the zombie's next batch) — while an  *)
(* ack proven by the bucket keeps C1's ownership read verbatim.            *)
(*                                                                         *)
(* CelldLogTier.tla verifies the NODE-log machinery this module abstracts: *)
(* write-all/ack-all, seal-then-certify recovery, and that a takeover      *)
(* finds every acked frame in the bucket after recovery. Here that whole   *)
(* apparatus is one variable (`held`, frames on the ensemble) and two      *)
(* facts: fleet acks require the frame held and the log unsealed;          *)
(* dead-node takeover gathers `held` into the bucket and seals.            *)
(*                                                                         *)
(* What this module adds is the cell lifecycle the log spec abstracts      *)
(* away, because that is where the 2026-08-13 research found the hole:     *)
(* an in-flight ReleaseOwner CAS racing a dormant resume at the same       *)
(* epoch. One cell, its original owner n1, and one successor n2.           *)
(*                                                                         *)
(* S3 is linearizable; every CAS is atomic. The C1 read is modeled as an   *)
(* atomic check of `own` at ack time — generous to C1, since a real read   *)
(* takes a round trip; the race it misses here, it misses in reality too.  *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS
    MaxWrites,
    MaxEpoch,

    (* Protocol switches. The shipped target is
       ResumeReclaimsEpoch /\ BucketAckChecksOwnership /\
       ~FleetAckChecksOwnership /\ ~ReleasedTakeoverRecovers. *)
    ResumeReclaimsEpoch,      \* fix 1: resuming while a release is in
                              \* flight re-claims epoch+1 by CAS instead of
                              \* silently reusing the epoch
    ReleasedTakeoverRecovers, \* the alternative fix: a released-record
                              \* takeover also gathers the ensemble's frames
                              \* (requires the record to carry released_by)
    FleetAckChecksOwnership,  \* v0-as-committed: C1's read also on fleet
                              \* proofs — the 85 ms this plan removes
    BucketAckChecksOwnership  \* C1 on bucket proofs; load-bearing, and
                              \* BrokenBucketAckSkipsRead proves it

ASSUME MaxWrites >= 2 /\ MaxEpoch >= 3

Writes == 1..MaxWrites
None == "none"

VARIABLES
    (* ---- bucket (linearizable) ---- *)
    own,        \* cells/<c>/own.json: [node: {"n1","n2","none"}, epoch]
    bucket,     \* frames durable as per-cell objects
    releasing,  \* the epoch of n1's in-flight ReleaseOwner CAS, or 0.
                \* Deliberately unbounded in time: ReleaseOwner carries no
                \* operation deadline (lib.rs arm_operation_deadlines).

    (* ---- n1, the original owner ---- *)
    phase,      \* "resident" | "dormant" | "gone"
    epoch,      \* n1's cell epoch while resident/dormant
    alive,      \* n1's node lease still live to readers
    committed,  \* frames n1's SQLite has committed
    held,       \* frames on n1's follower ensemble (the abstracted log)
    sealed,     \* n1's node log sealed by recovery: fleet acks fail closed
    acked,      \* frames whose response was released to the caller

    (* ---- n2, the successor ---- *)
    claimed,    \* n2 owns the cell (epoch epoch2)
    restored    \* the frames n2's activation loaded — fixed at takeover

vars == << own, bucket, releasing, phase, epoch, alive, committed, held,
           sealed, acked, claimed, restored >>

Init ==
    /\ own = [node |-> "n1", epoch |-> 1]
    /\ bucket = {}
    /\ releasing = 0
    /\ phase = "resident"
    /\ epoch = 1
    /\ alive = TRUE
    /\ committed = {}
    /\ held = {}
    /\ sealed = FALSE
    /\ acked = {}
    /\ claimed = FALSE
    /\ restored = {}

OwnIs(node, e) == own.node = node /\ own.epoch = e

(***************************************************************************)
(* n1: writing, replicating, tiering, acking.                              *)
(***************************************************************************)
Write ==
    /\ phase = "resident"
    /\ \E w \in Writes \ committed :
        committed' = committed \cup {w}
    /\ UNCHANGED << own, bucket, releasing, phase, epoch, alive, held,
                    sealed, acked, claimed, restored >>

\* The node log ships the frame to every member; write-all makes `held`
\* the certified set recovery can gather. Refused once sealed —
\* CelldLogTier's BrokenLogZombieAppend owns that tooth.
Ship ==
    /\ ~sealed
    /\ \E w \in committed \ held :
        held' = held \cup {w}
    /\ UNCHANGED << own, bucket, releasing, phase, epoch, alive, committed,
                    sealed, acked, claimed, restored >>

\* The paced upload. Keeps running whatever the phase — a fenced or
\* dormant node's staged uploads can still land (idempotent, epoch-keyed).
Tier ==
    /\ \E w \in committed \ bucket :
        bucket' = bucket \cup {w}
    /\ UNCHANGED << own, releasing, phase, epoch, alive, committed, held,
                    sealed, acked, claimed, restored >>

\* A fleet-proof ack: the frame is on every member and the log is not
\* sealed. THE RULE UNDER TEST: no ownership read on this path — the seal
\* discipline is the fence. FleetAckChecksOwnership = TRUE is v0 as
\* committed (C1 on every proof), the 85 ms this plan removes.
AckFleet ==
    /\ phase = "resident"
    /\ \E w \in (committed \cap held) \ acked :
        /\ ~sealed
        /\ FleetAckChecksOwnership => OwnIs("n1", epoch)
        /\ acked' = acked \cup {w}
    /\ UNCHANGED << own, bucket, releasing, phase, epoch, alive, committed,
                    held, sealed, claimed, restored >>

\* A bucket-proof ack: C1's read, kept verbatim. Its correctness argument
\* is exactly the one write-ack-fencing.md records: the upload preceded
\* the (atomic) ownership check, so a takeover that linearizes later
\* restores a lineage containing the frame.
AckBucket ==
    /\ phase = "resident"
    /\ \E w \in (committed \cap bucket) \ acked :
        /\ BucketAckChecksOwnership => OwnIs("n1", epoch)
        /\ acked' = acked \cup {w}
    /\ UNCHANGED << own, bucket, releasing, phase, epoch, alive, committed,
                    held, sealed, claimed, restored >>

(***************************************************************************)
(* n1: eviction, the in-flight release, and the resume race.               *)
(***************************************************************************)

\* Pressure/drain eviction: EnsureDurable (every committed frame in the
\* bucket) strictly precedes the stop, and the stop strictly precedes the
\* release CAS leaving — the ordering the core enforces (the DurabilityChecked
\* -> RuntimeStopped -> ReleaseOwner effect chain; line numbers rot, names
\* don't).
EvictRelease ==
    /\ phase = "resident"
    /\ releasing = 0
    /\ committed \subseteq bucket
    /\ phase' = "dormant"
    /\ releasing' = epoch
    /\ UNCHANGED << own, bucket, epoch, alive, committed, held, sealed,
                    acked, claimed, restored >>

\* Idle eviction, sticky: no release. Dormant at the same epoch.
EvictSticky ==
    /\ phase = "resident"
    /\ committed \subseteq bucket
    /\ phase' = "dormant"
    /\ UNCHANGED << own, bucket, releasing, epoch, alive, committed, held,
                    sealed, acked, claimed, restored >>

\* The release CAS lands. Guarded on "names me at exactly this epoch" —
\* it can never strip a successor, or a re-claimed epoch. A cell still
\* dormant when its release applies drops its local state (`owner_released`
\* on a dormant cell): the next activation is a cold CAS claim, never a
\* same-epoch resume. A cell the race already resumed stays resident —
\* that is the counterexample state.
ReleaseApplies ==
    /\ releasing # 0
    /\ OwnIs("n1", releasing)
    /\ own' = [node |-> "none", epoch |-> releasing]
    /\ releasing' = 0
    /\ phase' = IF phase = "dormant" THEN "gone" ELSE phase
    /\ UNCHANGED << bucket, epoch, alive, committed, held, sealed,
                    acked, claimed, restored >>

ReleaseRejected ==
    /\ releasing # 0
    /\ ~OwnIs("n1", releasing)
    /\ releasing' = 0
    /\ UNCHANGED << own, bucket, phase, epoch, alive, committed, held,
                    sealed, acked, claimed, restored >>

\* THE RACE. As v0 shipped (ResumeReclaimsEpoch = FALSE) a request or waker
\* hint resumed a dormant cell at the same epoch with no ownership I/O —
\* even while this cell's own release CAS was still in flight (nothing on
\* the resume path consulted `releasing`). The core has since adopted the
\* fix: every resume entry point consults `releasing`, so the shipped tree
\* is the ResumeReclaimsEpoch configuration and AckFenceV0.cfg documents
\* the pre-fix history. The fix: while a
\* release is outstanding, resuming re-claims epoch+1 by CAS, which then
\* wins or loses against the release deterministically. A resume with no
\* release in flight legitimately reuses the epoch in both modes — sticky
\* eviction depends on it.
Resume ==
    /\ phase = "dormant"
    /\ releasing = 0 \/ ~ResumeReclaimsEpoch
    /\ phase' = "resident"
    /\ UNCHANGED << own, bucket, releasing, epoch, alive, committed, held,
                    sealed, acked, claimed, restored >>

ResumeReclaim ==
    /\ phase = "dormant"
    /\ releasing # 0
    /\ ResumeReclaimsEpoch
    /\ OwnIs("n1", epoch)
    /\ epoch + 1 <= MaxEpoch
    /\ own' = [node |-> "n1", epoch |-> epoch + 1]
    /\ epoch' = epoch + 1
    /\ phase' = "resident"
    /\ UNCHANGED << bucket, releasing, alive, committed, held, sealed,
                    acked, claimed, restored >>

LeaseExpires ==
    /\ alive
    /\ alive' = FALSE
    /\ UNCHANGED << own, bucket, releasing, phase, epoch, committed, held,
                    sealed, acked, claimed, restored >>

(***************************************************************************)
(* n2: the two takeover shapes.                                            *)
(***************************************************************************)

\* Dead-node takeover: the reader judged n1's lease expired. The node-log
\* interlock runs first — recovery gathers the ensemble's frames into the
\* bucket and seals the log — and only then does the claim CAS and the
\* restore read. CelldLogTier verifies the gather/seal internals.
TakeoverDead ==
    /\ ~claimed
    /\ ~alive
    /\ own.node = "n1"
    /\ own.epoch + 1 <= MaxEpoch
    /\ sealed' = TRUE
    /\ bucket' = bucket \cup held
    /\ own' = [node |-> "n2", epoch |-> own.epoch + 1]
    /\ claimed' = TRUE
    /\ restored' = bucket \cup held
    /\ UNCHANGED << releasing, phase, epoch, alive, committed, held, acked >>

\* Released-record takeover: no liveness check by design, and — the v0
\* assumption under test — no interlock, because "released" is supposed to
\* prove every acked frame is already in the bucket.
\* ReleasedTakeoverRecovers models the belt-and-braces alternative (the
\* record would carry released_by so recovery knows whose log to gather).
TakeoverReleased ==
    /\ ~claimed
    /\ own.node = "none"
    /\ own.epoch + 1 <= MaxEpoch
    /\ IF ReleasedTakeoverRecovers
       THEN /\ sealed' = TRUE
            /\ bucket' = bucket \cup held
            /\ restored' = bucket \cup held
       ELSE /\ sealed' = sealed
            /\ bucket' = bucket
            /\ restored' = bucket
    /\ own' = [node |-> "n2", epoch |-> own.epoch + 1]
    /\ claimed' = TRUE
    /\ UNCHANGED << releasing, phase, epoch, alive, committed, held, acked >>

Next ==
    \/ Write \/ Ship \/ Tier \/ AckFleet \/ AckBucket
    \/ EvictRelease \/ EvictSticky \/ ReleaseApplies \/ ReleaseRejected
    \/ Resume \/ ResumeReclaim \/ LeaseExpires
    \/ TakeoverDead \/ TakeoverReleased

Spec == Init /\ [][Next]_vars

(***************************************************************************)
(* Safety.                                                                 *)
(***************************************************************************)

TypeOK ==
    /\ own.node \in {"n1", "n2", "none"}
    /\ phase \in {"resident", "dormant", "gone"}
    /\ acked \subseteq committed

\* RPO=0 at the cell layer: once a successor owns the cell, every write
\* n1 ever acknowledged is in what the successor restored — and stays
\* ahead of any ack a zombie manages afterward (the invariant is checked
\* in every state, so a post-claim ack that escapes the fences fails it).
AckedSurvives ==
    claimed => acked \subseteq restored

\* The release path's own contract: a released record proves the bucket
\* is complete for this cell. This is the assumption the v0 interlock's
\* released-record fast path rests on.
ReleasedMeansComplete ==
    own.node = "none" => acked \subseteq bucket

===============================================================================
