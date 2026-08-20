------------------------------ MODULE CelldLease ------------------------------
(***************************************************************************)
(* Model of celld's bucket-coordinated ownership: node leases in           *)
(* nodes/<node>.json and per-cell ownership records in cells/<cell>/       *)
(* own.json.                                                              *)
(*                                                                         *)
(* S3 is ASSUMED CORRECT: every get/put_cas below is a linearizable,       *)
(* atomic step on the shared record.  Everything celld does around it --   *)
(* when a node believes it still holds authority, when a peer concludes an *)
(* owner is dead, and the ordering between those two -- is what we verify. *)
(*                                                                         *)
(* Clocks are PERFECT and shared (a single global `clock`).  This is       *)
(* deliberately generous to the implementation: any violation found here   *)
(* needs no clock skew to occur.                                          *)
(*                                                                         *)
(* Faithful to crates/logic/lib.rs:                                        *)
(*   - node_lease_read / node_lease_cas_completed / hold_node_lease        *)
(*   - timer_fired  (NodeLeaseRenew, NodeLeaseFence)                       *)
(*   - owner_read / apply_node_lease_result / owner_cas_completed          *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS
    Nodes,          \* set of node ids
    NoNode,         \* the "released record" sentinel (OwnerRecord.node = None)
    TTL,            \* node lease TTL in ms (Config: lease ttl_ms)
    MaxClock,       \* time bound for model checking
    MaxEpoch,       \* ownership epoch bound

    (* Fix switches.  FALSE reproduces the shipped implementation. *)
    AnchorFenceAtWriteStart,  \* anchor last_ok/fence to the instant expires_ms
                              \* was computed, not to CAS completion
    FenceInclusive,           \* fence at  now - last_ok >= ttl  (matching the
                              \* peer's  expires_ms > now_ms  liveness test)
                              \* rather than  > ttl
    RenewMustPrecedeExpiry,   \* a renewal that lands at/after the PRIOR lease's
                              \* expiry has not preserved authority: fence
                              \* instead of holding
    MaxWrites,                \* bound on lease writes per node (model checking)
    RefuseExpiredInstall,     \* a lease write whose own published deadline has
                              \* already passed when it lands must not be
                              \* installed at all

    (* Lease-fold switches (wiki/designs/lease-fold.md). FALSE is shipped. *)
    BreakTakeoverIgnoresLogGate, \* seize a cell over an expired lease whose
                              \* folded log state is still open — the
                              \* interlock the fold moves into this layer
    BreakRenewalDropsLogState, \* a renewal that fails to carry the folded log
                              \* fields through unchanged — the write
                              \* discipline the fold's safety rests on
    BreakInstallOverOpen,     \* an initial install replaces a predecessor's
                              \* open log state with a fresh empty one
                              \* instead of refusing until recovery sealed
                              \* it — erasing the only evidence recovery
                              \* was needed (cold review, B2)
    ModelRestarts,            \* explore process restarts (the Restart
                              \* action). TRUE wherever tractable; the
                              \* three-node config turns it off — its
                              \* value is multi-peer recovery races, and
                              \* the restart dimension is checked
                              \* exhaustively at two nodes
    BreakGcDeletesOpenLog,    \* dead-lease GC deletes an expired record
                              \* outright, folded log and all — the
                              \* pre-fold retirement the fold forbids
                              \* (second cold review, finding 1)
    BreakFenceWhileStoreAnswers \* a renewal the store REFUSED (it answered,
                              \* so the write path is alive) extends serving
                              \* authority by deferring the local fence —
                              \* denoland/celld.dev#89's proposal to tell a
                              \* throttling response apart from an unavailable
                              \* store

ASSUME NoNode \notin Nodes

VARIABLES
    clock,          \* global time; wall == monotonic (perfect clocks)

    (* ---- bucket state (S3, assumed linearizable) ---- *)
    lease,          \* [Nodes -> [present, expires, ver, log]] nodes/<n>.json;
                    \* log \in {"none","open","sealed"} is the FOLDED node-log
                    \* state (recovering collapsed into the recovery step —
                    \* the fine protocol stays in CelldLogTier)
    own,            \* [present, node, epoch, ver]         cells/c/own.json

    (* ---- per-node authority state (NodeAuthority in lib.rs) ---- *)
    auth,           \* "none" | "writing" | "held" | "fenced"
    pendExp,        \* expires_ms value carried by the in-flight lease write
    pendAnchor,     \* the instant expires_ms was computed (write start)
    pendPrior,      \* was this write a renewal of a lease we already held?
    nWrites,        \* lease writes issued per node (model-checking bound only)
    pendGuard,      \* CAS guard version for the in-flight lease write (0 = Absent)
    heldVer,        \* etag (version) of the lease record we believe we hold
    fenceAt,        \* local self-fence deadline (monotonic)

    (* ---- per-node cell activation state (Phase in lib.rs) ---- *)
    cst,            \* "idle" | "decide" | "leaseread" | "cas" | "resident"
    cobs,           \* snapshot of `own` taken by ReadOwner
    claimEpoch,     \* epoch this node intends to claim
    claimGuard,     \* CAS guard version for the ownership write (0 = Absent)
    cepoch,         \* epoch this node is serving at, when resident

    (* ---- ground truth the record is supposed to mirror ---- *)
    logOpen,        \* [Nodes -> BOOLEAN] an undrained fleet tail EXISTS —
                    \* set when a node opens its log, cleared only by
                    \* recovery. The record's log field is the CLAIM; this
                    \* is the truth the write discipline must preserve.
    tailLost,       \* set once if a takeover proceeds while the dead
                    \* owner's tail exists — the 1,304-writes seam

    (* ---- history, for the epoch-uniqueness proof ---- *)
    epochOwner,     \* [1..MaxEpoch -> Nodes \cup {NoNode}] who ever claimed it
    epochConflict   \* set once if two different nodes ever claim one epoch

vars == << clock, lease, own, auth, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer, fenceAt,
           cst, cobs, claimEpoch, claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

NullOwn == [present |-> FALSE, node |-> NoNode, epoch |-> 0, ver |-> 0]

Init ==
    /\ clock = 0
    /\ lease = [n \in Nodes |-> [present |-> FALSE, expires |-> 0, ver |-> 0,
                                 log |-> "none"]]
    /\ logOpen = [n \in Nodes |-> FALSE]
    /\ tailLost = FALSE
    /\ own = NullOwn
    /\ auth = [n \in Nodes |-> "none"]
    /\ pendExp = [n \in Nodes |-> 0]
    /\ pendAnchor = [n \in Nodes |-> 0]
    /\ pendPrior = [n \in Nodes |-> FALSE]
    /\ nWrites = [n \in Nodes |-> 0]
    /\ pendGuard = [n \in Nodes |-> 0]
    /\ heldVer = [n \in Nodes |-> 0]
    /\ fenceAt = [n \in Nodes |-> 0]
    /\ cst = [n \in Nodes |-> "idle"]
    /\ cobs = [n \in Nodes |-> NullOwn]
    /\ claimEpoch = [n \in Nodes |-> 0]
    /\ claimGuard = [n \in Nodes |-> 0]
    /\ cepoch = [n \in Nodes |-> 0]
    /\ epochOwner = [e \in 1..MaxEpoch |-> NoNode]
    /\ epochConflict = FALSE

(***************************************************************************)
(* Time                                                                    *)
(***************************************************************************)
Tick ==
    /\ clock < MaxClock
    /\ clock' = clock + 1
    /\ UNCHANGED << lease, own, auth, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer, fenceAt,
                    cst, cobs, claimEpoch, claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

(***************************************************************************)
(* Node lease lifecycle                                                     *)
(*                                                                          *)
(* StartNodeLease / the NodeLeaseRenew timer both build the desired record  *)
(* with  expires_ms = now_ms + ttl_ms  (lib.rs:2223) and THEN issue the     *)
(* CAS.  The write takes an arbitrary, unbounded amount of time.           *)
(***************************************************************************)
LeaseWriteStart(n) ==
    /\ auth[n] \in {"none", "held"}
    \* Recovery-before-install (lease-fold): a fresh acquisition may not
    \* begin over a predecessor's un-sealed log state — the install would
    \* replace the record, and with it the only claim that a tail exists.
    /\ \/ auth[n] = "held"
       \/ ~lease[n].present
       \/ lease[n].log \in {"none", "sealed"}
       \/ BreakInstallOverOpen
    /\ nWrites[n] < MaxWrites
    /\ nWrites' = [nWrites EXCEPT ![n] = nWrites[n] + 1]
    /\ auth' = [auth EXCEPT ![n] = "writing"]
    \* expires_ms is sampled BEFORE the round trip
    /\ pendExp' = [pendExp EXCEPT ![n] = clock + TTL]
    /\ pendAnchor' = [pendAnchor EXCEPT ![n] = clock]
    /\ pendPrior' = [pendPrior EXCEPT ![n] = auth[n] = "held"]
    /\ pendGuard' = [pendGuard EXCEPT ![n] =
                        IF auth[n] = "held" THEN heldVer[n]
                        ELSE IF lease[n].present THEN lease[n].ver ELSE 0]
    /\ UNCHANGED << clock, lease, own, heldVer, fenceAt,
                    cst, cobs, claimEpoch, claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

LeaseGuardMatches(n) ==
    IF pendGuard[n] = 0 THEN ~lease[n].present
                        ELSE lease[n].present /\ lease[n].ver = pendGuard[n]

\* hold_node_lease (lib.rs:1825): last_ok_mono_ms and both timers are anchored
\* at the CAS COMPLETION instant.
\* A renewal only preserves authority if it lands while the PRIOR lease is
\* still valid.  fenceAt[n] still holds the prior lease's deadline here,
\* because LeaseWriteStart does not disturb it.
RenewalPreservedAuthority(n) ==
    /\ \/ ~RenewMustPrecedeExpiry
       \/ ~pendPrior[n]
       \/ clock < fenceAt[n]
    \* The initial acquisition has no prior lease to lose continuity with, but
    \* it can still land after its OWN published deadline: the self-lease read
    \* and the compare-and-swap are two round trips, and `expires_ms` was
    \* sampled before both.
    /\ \/ ~RefuseExpiredInstall
       \/ clock < pendAnchor[n] + TTL

LeaseWriteApplied(n) ==
    /\ auth[n] = "writing"
    /\ LeaseGuardMatches(n)
    /\ lease' = [lease EXCEPT ![n] = [present |-> TRUE,
                                      expires |-> pendExp[n],
                                      ver |-> lease[n].ver + 1,
                                      log |-> IF BreakRenewalDropsLogState
                                              THEN "none"
                                              ELSE IF pendPrior[n]
                                              THEN lease[n].log
                                              \* a fresh session's install:
                                              \* empty log, safe only past
                                              \* the gate at write start
                                              ELSE "none"]]
    /\ heldVer' = [heldVer EXCEPT ![n] = lease[n].ver + 1]
    /\ IF RenewalPreservedAuthority(n)
       THEN /\ auth' = [auth EXCEPT ![n] = "held"]
            /\ fenceAt' = [fenceAt EXCEPT ![n] =
                              IF AnchorFenceAtWriteStart THEN pendAnchor[n] + TTL
                                                         ELSE clock + TTL]
            /\ UNCHANGED cst
       ELSE /\ auth' = [auth EXCEPT ![n] =
                          IF pendPrior[n] THEN "fenced" ELSE "none"]
            /\ cst' = [cst EXCEPT ![n] = "idle"]
            /\ UNCHANGED fenceAt
    /\ UNCHANGED << clock, own, pendExp, pendAnchor, pendPrior, nWrites, pendGuard,
                    claimEpoch, claimGuard, cepoch, cobs, logOpen, tailLost, epochOwner,
                    epochConflict >>

\* CAS rejected: another process replaced our record.  With a prior lease this
\* is release_or_fence_node_lease -> fence (lib.rs:2000).
LeaseWriteRejected(n) ==
    /\ auth[n] = "writing"
    /\ ~LeaseGuardMatches(n)
    /\ auth' = [auth EXCEPT ![n] = "fenced"]
    /\ cst' = [cst EXCEPT ![n] = "idle"]
    /\ UNCHANGED << clock, lease, own, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer, fenceAt,
                    cobs, claimEpoch, claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

\* Collapse the production ambiguous-write path: the lease CAS returned a
\* transient error (such as the 503 Slow Down of denoland/celld.dev#89), and a
\* readback did not establish that the new record applied. The decision core
\* then resumes the prior lease and arms a retry. It leaves the fence deadline
\* alone because that deadline mirrors the expiry every PEER reads.
\*
\* With BreakFenceWhileStoreAnswers the node instead treats the answer as
\* evidence that its serving authority is good and pushes its own deadline out.
\* The push is ONE TICK, the smallest grace representable here, so a
\* counterexample shows that no local-only SERVING grace is safe: the record the
\* peers read did not move. This says nothing about delaying process termination
\* after the node has stopped serving.
LeaseWriteRefused(n) ==
    /\ auth[n] = "writing"
    /\ pendPrior[n]                 \* a renewal; a refused acquisition is BUG-4
    /\ auth' = [auth EXCEPT ![n] = "held"]
    /\ fenceAt' = IF BreakFenceWhileStoreAnswers
                  THEN [fenceAt EXCEPT ![n] = fenceAt[n] + 1]
                  ELSE fenceAt
    /\ UNCHANGED << clock, lease, own, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer,
                    cst, cobs, claimEpoch, claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

\* The NodeLeaseFence timer (lib.rs:2186) is enabled once
\* now_mono - last_ok > ttl. The model checks safety and does not add fairness,
\* so it does not prove eventual timer execution or process termination. Past
\* the deadline a non-stuttering node can only fence; a late timer would only
\* widen any serving window found below.
Expired(n) ==
    IF FenceInclusive THEN clock >= fenceAt[n] ELSE clock > fenceAt[n]

NodeFence(n) ==
    /\ auth[n] = "held"
    /\ Expired(n)
    /\ auth' = [auth EXCEPT ![n] = "fenced"]
    /\ cst' = [cst EXCEPT ![n] = "idle"]        \* fence() stops every runtime
    /\ UNCHANGED << clock, lease, own, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer, fenceAt,
                    cobs, claimEpoch, claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

(***************************************************************************)
(* The folded node log (wiki/designs/lease-fold.md).  Two writers join the  *)
(* lease CAS chain.  OpenLog is the held owner opening its fleet log: the   *)
(* same process that renews, serialized with renewals by auth = "held"     *)
(* (never while a write is in flight), so it can bump ver and heldVer      *)
(* together.  RecoverLog is ANY live peer recovering a dead session's      *)
(* log: enabled only past the lease's published expiry, it bumps ver       *)
(* WITHOUT extending expiry, so a zombie's in-flight renewal loses its     *)
(* guard and fences — "recovered while alive" halts by construction.       *)
(***************************************************************************)
\* REFINEMENT NOTE (cold review, B1): the engine implements this atomic
\* action as publish -> immediate renewal -> confirmation. The atomicity
\* modeled here is justified because (a) an OwnLog write lock permits one
\* outstanding publish, (b) the lease writer snapshots the publish ONCE
\* when serializing the CAS body and the applied notification carries
\* that snapshot's sequence — a confirmation names the body that landed,
\* so confirming a body it did not write is unrepresentable — and (c) a
\* nudge arriving mid-write queues a follow-up renewal rather than being
\* swallowed. Any change to that protocol voids this note and must be
\* modeled here instead.
OpenLog(n) ==
    /\ auth[n] = "held" /\ ~Expired(n)
    /\ lease[n].present /\ lease[n].log = "none"
    /\ lease' = [lease EXCEPT ![n] = [@ EXCEPT !.log = "open",
                                              !.ver = @ + 1]]
    /\ heldVer' = [heldVer EXCEPT ![n] = lease[n].ver + 1]
    /\ logOpen' = [logOpen EXCEPT ![n] = TRUE]
    /\ UNCHANGED << clock, own, auth, pendExp, pendAnchor, pendPrior, nWrites,
                    pendGuard, fenceAt, cst, cobs, claimEpoch, claimGuard,
                    cepoch, tailLost, epochOwner, epochConflict >>

\* A process death and replacement on the SAME node name: systemd
\* restarts the fenced process, the lease record (and the ghost truth
\* about its followers' tail) persists, and the new process boots with
\* no authority and no residency. Without this action "fenced" is
\* terminal, no node can ever install over its own predecessor's
\* record, and both the recovery-before-install gate and its
\* BreakInstallOverOpen tooth are vacuous — the model would conflate
\* the process with the node.
Restart(n) ==
    /\ ModelRestarts
    /\ auth[n] = "fenced"
    \* A restart CONSUMES one write-budget slot: it bounds the restart
    \* dimension without a new variable, and a restarted process that
    \* could never write again explores nothing the fenced state did
    \* not. (A budget-free Restart diverged CelldLeaseFixed past 1.7
    \* billion states.) Configs that exercise install-over-predecessor
    \* need MaxWrites >= 3: install, restart, reinstall.
    /\ nWrites[n] < MaxWrites
    /\ nWrites' = [nWrites EXCEPT ![n] = nWrites[n] + 1]
    /\ auth' = [auth EXCEPT ![n] = "none"]
    /\ cst' = [cst EXCEPT ![n] = "idle"]
    /\ UNCHANGED << clock, lease, own, pendExp, pendAnchor, pendPrior,
                    pendGuard, heldVer, fenceAt, cobs, claimEpoch,
                    claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

RecoverLog(n) ==
    /\ \E m \in Nodes :
        \* Either a live peer recovers a dead session, or a booting
        \* process recovers its own expired record before installing —
        \* the engine's recover_self ladder, which runs before the
        \* process's first lease write in every posture. "auth = none"
        \* IS boot in this model: only the window between Restart (or
        \* Init) and the next install has no authority.
        /\ \/ (m # n /\ auth[n] = "held" /\ ~Expired(n))
           \/ (m = n /\ auth[n] = "none")
        /\ lease[m].present /\ lease[m].expires <= clock
        /\ lease[m].log = "open"
        /\ lease' = [lease EXCEPT ![m] = [@ EXCEPT !.log = "sealed",
                                                  !.ver = @ + 1]]
        /\ logOpen' = [logOpen EXCEPT ![m] = FALSE]
    /\ UNCHANGED << clock, own, auth, pendExp, pendAnchor, pendPrior, nWrites,
                    pendGuard, heldVer, fenceAt, cst, cobs, claimEpoch,
                    claimGuard, cepoch, tailLost, epochOwner, epochConflict >>

(***************************************************************************)
(* Dead-lease GC (dead_node_gc.rs).  The shipped engine TOMBSTONES an      *)
(* expired folded record — an etag-guarded CAS that zeroes the expiry      *)
(* and bumps the version, carrying every other field (the log object)     *)
(* through — and NEVER deletes it: object_store has no conditional        *)
(* delete, so a delete could land after a successor generation            *)
(* reinstalled the key.  REFINEMENT NOTE: the shipped tombstone needs     *)
(* no action here.  At this spec's granularity its only observable is     *)
(* a version bump on an expired record — the record stays present,        *)
(* stays expired, and keeps its log — so its whole effect is that some    *)
(* concurrent CAS whose guard named the old version now REJECTS.          *)
(* RecoverLog already exhibits exactly that bump-on-expired               *)
(* interference, and a rejection can only narrow behavior; a safety       *)
(* violation cannot hide behind a write that did not happen.  (An         *)
(* explicit GcTombstone action was tried and grew CelldLeaseFixed         *)
(* past two billion states for no new distinguishable behavior.)          *)
(* GcDelete is the PRE-FIX behavior and exists only as the vacuity        *)
(* tooth behind BreakGcDeletesOpenLog: deleting the record erases the     *)
(* open-log claim while the tail (logOpen) persists, the takeover gate    *)
(* passes on absence, and NoTailLoss fails.                               *)
(***************************************************************************)
GcDelete(m) ==
    /\ BreakGcDeletesOpenLog
    /\ lease[m].present
    /\ lease[m].expires <= clock
    /\ lease' = [lease EXCEPT ![m] = [present |-> FALSE, expires |-> 0,
                                      ver |-> lease[m].ver, log |-> "none"]]
    /\ UNCHANGED << clock, own, auth, pendExp, pendAnchor, pendPrior, nWrites,
                    pendGuard, heldVer, fenceAt, cst, cobs, claimEpoch,
                    claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

(***************************************************************************)
(* Cell ownership resolution.  Every step requires live node authority:     *)
(* Config::require_node_lease keeps a node without one from touching        *)
(* ownership at all.                                                        *)
(***************************************************************************)
Serving(n) == cst[n] = "resident" /\ auth[n] = "held" /\ ~Expired(n)

ReadOwner(n) ==
    /\ auth[n] = "held" /\ ~Expired(n)
    /\ cst[n] = "idle"
    /\ cst' = [cst EXCEPT ![n] = "decide"]
    /\ cobs' = [cobs EXCEPT ![n] = own]
    /\ UNCHANGED << clock, lease, own, auth, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer,
                    fenceAt, claimEpoch, claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

\* owner_read (lib.rs:2762)
DecideOwner(n) ==
    /\ auth[n] = "held" /\ ~Expired(n)
    /\ cst[n] = "decide"
    /\ LET r == cobs[n] IN
       IF ~r.present
       THEN \* Ok(None): create epoch 1 with an Absent guard
            /\ claimEpoch' = [claimEpoch EXCEPT ![n] = 1]
            /\ claimGuard' = [claimGuard EXCEPT ![n] = 0]
            /\ cst' = [cst EXCEPT ![n] = "cas"]
       ELSE IF r.node = n \/ r.node = NoNode
       THEN \* our own record, or a deliberately released one: epoch + 1
            /\ claimEpoch' = [claimEpoch EXCEPT ![n] = r.epoch + 1]
            /\ claimGuard' = [claimGuard EXCEPT ![n] = r.ver]
            /\ cst' = [cst EXCEPT ![n] = "cas"]
       ELSE \* foreign owner: consult its node lease first
            /\ cst' = [cst EXCEPT ![n] = "leaseread"]
            /\ UNCHANGED << claimEpoch, claimGuard >>
    /\ UNCHANGED << clock, lease, own, auth, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer,
                    fenceAt, cobs, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

\* apply_node_lease_result (lib.rs:3023): a lease that has not expired routes
\* the request to its owner; anything else authorizes takeover.
ReadForeignLease(n) ==
    /\ auth[n] = "held" /\ ~Expired(n)
    /\ cst[n] = "leaseread"
    /\ LET m == cobs[n].node IN
       IF lease[m].present /\ lease[m].expires > clock
       THEN \* live owner: route remote, do not take over
            /\ cst' = [cst EXCEPT ![n] = "idle"]
            /\ UNCHANGED << claimEpoch, claimGuard, tailLost >>
       ELSE \* expired / absent lease: seize — GATED on the folded log
            \* state. An Open log means the dead owner's acked tail may
            \* exist only on its followers; RecoverLog must seal it first.
            \* The gate is the takeover interlock, now a decision on the
            \* lease read this action already performs.
            /\ \/ ~lease[m].present
               \/ lease[m].log \in {"none", "sealed"}
               \/ BreakTakeoverIgnoresLogGate
            /\ claimEpoch' = [claimEpoch EXCEPT ![n] = cobs[n].epoch + 1]
            /\ claimGuard' = [claimGuard EXCEPT ![n] = cobs[n].ver]
            /\ cst' = [cst EXCEPT ![n] = "cas"]
            /\ tailLost' = (tailLost \/ logOpen[m])
    /\ UNCHANGED << clock, lease, own, auth, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer,
                    fenceAt, cobs, cepoch, logOpen, epochOwner, epochConflict >>

OwnGuardMatches(n) ==
    IF claimGuard[n] = 0 THEN ~own.present
                         ELSE own.present /\ own.ver = claimGuard[n]

\* owner_cas_completed (lib.rs:3091) + restore + publish, collapsed: a node
\* that wins the CAS becomes resident at the claimed epoch.
CasOwner(n) ==
    /\ auth[n] = "held" /\ ~Expired(n)
    /\ cst[n] = "cas"
    /\ claimEpoch[n] <= MaxEpoch
    /\ IF OwnGuardMatches(n)
       THEN /\ own' = [present |-> TRUE, node |-> n,
                       epoch |-> claimEpoch[n], ver |-> own.ver + 1]
            /\ cst' = [cst EXCEPT ![n] = "resident"]
            /\ cepoch' = [cepoch EXCEPT ![n] = claimEpoch[n]]
            /\ epochOwner' = [epochOwner EXCEPT ![claimEpoch[n]] = n]
            /\ epochConflict' = epochConflict
                  \/ epochOwner[claimEpoch[n]] \notin {NoNode, n}
       ELSE \* Rejected: re-read the record
            /\ cst' = [cst EXCEPT ![n] = "idle"]
            /\ UNCHANGED << own, cepoch, epochOwner, epochConflict >>
    /\ UNCHANGED << clock, lease, auth, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer, fenceAt,
                    cobs, claimEpoch, claimGuard, logOpen, tailLost >>

\* owner_cas_completed, Err(Failure::Ambiguous) (lib.rs:3134): the write may or
\* may not have landed and the answer was lost. The claim is re-read rather
\* than retried blindly.
CasOwnerAmbiguous(n) ==
    /\ auth[n] = "held" /\ ~Expired(n)
    /\ cst[n] = "cas"
    /\ claimEpoch[n] <= MaxEpoch
    /\ \/ /\ OwnGuardMatches(n)
          /\ own' = [present |-> TRUE, node |-> n,
                     epoch |-> claimEpoch[n], ver |-> own.ver + 1]
          /\ epochOwner' = [epochOwner EXCEPT ![claimEpoch[n]] = n]
          /\ epochConflict' = epochConflict
                \/ epochOwner[claimEpoch[n]] \notin {NoNode, n}
       \/ /\ UNCHANGED << own, epochOwner, epochConflict >>
    /\ cst' = [cst EXCEPT ![n] = "reconcile"]
    /\ UNCHANGED << clock, lease, auth, pendExp, pendAnchor, pendPrior, nWrites,
                    pendGuard, heldVer, fenceAt, cobs, claimEpoch, claimGuard,
                    cepoch, logOpen, tailLost >>

\* owner_read's reconciling branch (lib.rs:2792): a record naming us at exactly
\* the claimed epoch proves the ambiguous acquire applied.
ReconcileOwner(n) ==
    /\ auth[n] = "held" /\ ~Expired(n)
    /\ cst[n] = "reconcile"
    /\ cobs' = [cobs EXCEPT ![n] = own]
    /\ IF own.present /\ own.node = n /\ own.epoch = claimEpoch[n]
       THEN /\ cst' = [cst EXCEPT ![n] = "resident"]
            /\ cepoch' = [cepoch EXCEPT ![n] = claimEpoch[n]]
       ELSE \* not ours: fall back to ordinary ownership resolution
            /\ cst' = [cst EXCEPT ![n] = "decide"]
            /\ UNCHANGED cepoch
    /\ UNCHANGED << clock, lease, own, auth, pendExp, pendAnchor, pendPrior,
                    nWrites, pendGuard, heldVer, fenceAt, claimEpoch, claimGuard,
                    logOpen, tailLost, epochOwner, epochConflict >>

\* Ordinary voluntary hibernation/eviction.
StopServing(n) ==
    /\ cst[n] = "resident"
    /\ cst' = [cst EXCEPT ![n] = "idle"]
    /\ UNCHANGED << clock, lease, own, auth, pendExp, pendAnchor, pendPrior, nWrites, pendGuard, heldVer,
                    fenceAt, cobs, claimEpoch, claimGuard, cepoch, logOpen, tailLost, epochOwner, epochConflict >>

Next ==
    \/ Tick
    \/ \E n \in Nodes :
        \/ LeaseWriteStart(n) \/ LeaseWriteApplied(n) \/ LeaseWriteRejected(n)
        \/ LeaseWriteRefused(n)
        \/ NodeFence(n) \/ Restart(n)
        \/ OpenLog(n) \/ RecoverLog(n) \/ GcDelete(n)
        \/ ReadOwner(n) \/ DecideOwner(n) \/ ReadForeignLease(n)
        \/ CasOwner(n) \/ CasOwnerAmbiguous(n) \/ ReconcileOwner(n)
        \/ StopServing(n)

Spec == Init /\ [][Next]_vars

(***************************************************************************)
(* Safety                                                                   *)
(***************************************************************************)

\* The fold's own guarantee: no takeover proceeds while the dead owner's
\* fleet tail exists un-recovered. Vacuity teeth: with
\* BreakTakeoverIgnoresLogGate the seize skips the gate and this fails;
\* with BreakRenewalDropsLogState a renewal erases the open claim while
\* the truth (logOpen) persists, the gate passes on a lie, and this
\* fails — the write-discipline half of the fold.
NoTailLoss == ~tailLost


\* The headline guarantee: "object-storage compare-and-swap ensures that
\* exactly one node owns a cell at a time".
MutualExclusion ==
    \A n1, n2 \in Nodes : (n1 # n2) => ~(Serving(n1) /\ Serving(n2))

\* A serving node must be the node the ownership record actually names.
ServingOwnerAgrees ==
    \A n \in Nodes : Serving(n) => (own.present /\ own.node = n /\ own.epoch = cepoch[n])

\* A node may only serve while the authority record it published is still
\* valid to everyone else reading the bucket.
ServingWithinPublishedLease ==
    \A n \in Nodes : Serving(n) => (lease[n].present /\ lease[n].expires > clock)

NodeSymmetry == Permutations(Nodes)

\* EPOCH UNIQUENESS -- the linchpin of the data-path fence.
\*
\* S3 has no multi-object transaction, so the ownership record and the LTX
\* objects can never be written together. celld does not need them to be: the
\* epoch is part of the LTX key (`cells/<c>/ltx/e<epoch>/`), so if each epoch
\* has at most ONE claimant for all time, two writers can never address the
\* same object -- whatever a stale owner is still doing lands in a key space
\* nobody will read again.
\*
\* That argument is worth exactly as much as this invariant.
EpochUniqueOwner == ~epochConflict

\* A lease may only be INSTALLED while it still has time left. This is an
\* action property, not a state invariant: a held lease legitimately reaches
\* its deadline later, but it must never be adopted already past it.
\* `hold_node_lease` drains waiting requests inline, so a lease installed
\* expired admits work no peer still considers this node entitled to do.
\*
\* A changed shared-record version makes this an INSTALL rather than any return
\* to authority. A refused write (LeaseWriteRefused) also goes writing -> held,
\* but it changes neither the shared record nor its published expiry. The
\* property reads the published expiry directly, so local ETag or timer
\* bookkeeping cannot hide an expired install.
NeverInstallExpiredLease ==
    [][ \A n \in Nodes :
          (auth[n] = "writing" /\ auth'[n] = "held"
             /\ lease'[n].ver # lease[n].ver)
            => clock' < lease'[n].expires ]_vars

TypeOK ==
    /\ clock \in 0..MaxClock
    /\ auth \in [Nodes -> {"none", "writing", "held", "fenced"}]
    /\ cst \in [Nodes -> {"idle", "decide", "leaseread", "cas", "reconcile",
                          "resident"}]

===============================================================================
