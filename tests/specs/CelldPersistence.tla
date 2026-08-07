--------------------------- MODULE CelldPersistence ---------------------------
(***************************************************************************)
(* celld's S3-backed persistence: the LTX replica layout, the restore-source*)
(* choice on activation, local hibernation snapshots, and the output gate.  *)
(*                                                                         *)
(* Verifies the headline durability promise: an acknowledged write is       *)
(* durable.  celld "does not acknowledge a write before the data is there   *)
(* (RPO=0)", so "the loss of a node cannot lose an acknowledged write".     *)
(*                                                                         *)
(* S3 is ASSUMED CORRECT: a written object is readable, listings are        *)
(* accurate, and nothing rots.  Mutual exclusion of owners is verified      *)
(* separately in CelldLease.tla and ASSUMED here -- this model is about     *)
(* what the durable bytes say, not who is allowed to write them.           *)
(*                                                                         *)
(* Faithful to:                                                            *)
(*   crates/celld/ltx_repl.rs   activate / hibernate / highest_nonempty_epoch*)
(*   crates/logic/restore.rs    previous_epoch_reusable                     *)
(*   crates/logic/lib.rs        durable_reached (the output gate)           *)
(*                                                                         *)
(* Layout fact established empirically by                                   *)
(* crates/ltx/tests/epoch_handoff.rs::report_epoch_prefix_txid_ranges:      *)
(* each epoch prefix restarts at TXID 1 and its first sync writes a FULL    *)
(* snapshot of the restored-plus-new state, so `cells/<c>/ltx/e<n>/` is     *)
(* self-contained.  `prefix[e]` below is therefore the whole database as of *)
(* the last sync in epoch e, not a delta.                                   *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS
    Nodes,          \* set of node ids
    NoNode,         \* released-record sentinel (OwnerRecord.node = None)
    MaxEpoch,
    MaxWrites,

    (* Deliberate protocol breaks, to prove the invariants can fail.
       docs/testing.md: "a suite that stays green against a broken protocol is
       a broken suite." All FALSE models the real implementation. *)
    BreakPreviousEpochReuse,  \* reuse the previous epoch's local snapshot even
                              \* after taking the cell from another node
    BreakRestorePicksLowest,  \* restore from the OLDEST non-empty epoch
    BreakReuseAnySnapshot,    \* reuse the newest local snapshot at ANY epoch,
                              \* ignoring which epoch it belongs to
    BreakEpochPrefixFence,    \* replicate to ONE shared prefix per cell instead
                              \* of one per epoch -- i.e. remove the data-path
                              \* fence and let a stale owner write live data
    BreakMutualExclusion,     \* let a stale owner keep serving after a takeover,
                              \* i.e. assume CelldLease.tla's guarantee away
    GatedChannels,            \* C2: which egress channels hold their effect
                              \* until the state it depends on is durable.
                              \* Anything outside this set leaves immediately.
    ResetOnFailedProof,       \* C3: a durability proof that fails discards the
                              \* cell's unreplicated state instead of leaving it
                              \* resident and readable
    VerifyOwnershipBeforeReveal, \* C1: after the replica proves a position
                              \* durable under THIS epoch's prefix, re-read
                              \* own.json and require it still names this node
                              \* at this epoch before revealing anything.
    SealOnRestore             \* local extension past a5443ef8 (2026-08-06):
                              \* the first bucket restore of a prefix seals it
                              \* at the content it read, and every later
                              \* restore of that prefix loads the sealed cut
                              \* rather than the prefix's current content —
                              \* LtxRepl::read_or_seal. The cut is RECORDED in
                              \* both modes; this switch decides whether
                              \* restore USES it, so the unsealed model still
                              \* knows which stale uploads landed post-seal.

ASSUME NoNode \notin Nodes

Writes == 1..MaxWrites
Epochs == 1..MaxEpoch

(***************************************************************************)
(* Every way a cell can make something observable outside itself.           *)
(*                                                                          *)
(* They differ in blast radius, not in kind. "response" and "fetch" reach a *)
(* third party; "service" and "cellrpc" reach another Worker or another     *)
(* cell, so an ungated one writes a cell's unproven state into somebody      *)
(* else's DURABLE state, which is worse rather than better. All of them     *)
(* must hold, so the spec enumerates them and quantifies over the set --     *)
(* adding a channel later without gating it fails the check.                *)
(***************************************************************************)
Channels == {"response", "fetch", "ws_hibernatable", "ws_self",
             "service", "cellrpc"}

VARIABLES
    (* ---- bucket ---- *)
    own,            \* cells/<c>/own.json: [present, node, epoch, ver]
    prefix,         \* [Epochs -> SUBSET Writes]  cells/<c>/ltx/e<epoch>/
                    \* {} means the prefix holds no LTX at all

    (* ---- bucket, local extension: the restore-source seal ---- *)
    sealHas,        \* [Epochs -> BOOLEAN]  cells/<c>/ltx/e<n>.seal.json exists
    sealCut,        \* [Epochs -> SUBSET Writes]  the content the sealer read
    staleAfterSeal, \* writes a non-resident owner uploaded into an already-
                    \* sealed prefix and nobody ever acked — exactly what a
                    \* later restore must never serve

    (* ---- local disk, survives a crash ---- *)
    snap,           \* [Nodes -> [Epochs -> SUBSET Writes]]  <e>/db.sqlite.hibernated
    snapHas,        \* [Nodes -> [Epochs -> BOOLEAN]]

    (* ---- resident cell ---- *)
    resident,       \* [Nodes -> BOOLEAN]
    mem,            \* [Nodes -> SUBSET Writes]  the live database
    memEpoch,       \* [Nodes -> Nat]

    (* ---- client-visible ---- *)
    acked,          \* writes whose response was released to the caller
    issued,         \* writes handed to a cell at all
    failed,         \* writes whose durability proof came back negative
    escaped         \* writes the cell's state already included when an outbound
                    \* side effect left the process -- an unretractable fact

vars == << own, prefix, sealHas, sealCut, staleAfterSeal, snap, snapHas,
           resident, mem, memEpoch, acked, issued, escaped, failed >>

NullOwn == [present |-> FALSE, node |-> NoNode, epoch |-> 0, ver |-> 0]

Init ==
    /\ own = NullOwn
    /\ prefix = [e \in Epochs |-> {}]
    /\ sealHas = [e \in Epochs |-> FALSE]
    /\ sealCut = [e \in Epochs |-> {}]
    /\ staleAfterSeal = {}
    /\ snap = [n \in Nodes |-> [e \in Epochs |-> {}]]
    /\ snapHas = [n \in Nodes |-> [e \in Epochs |-> FALSE]]
    /\ resident = [n \in Nodes |-> FALSE]
    /\ mem = [n \in Nodes |-> {}]
    /\ memEpoch = [n \in Nodes |-> 0]
    /\ acked = {}
    /\ issued = {}
    /\ escaped = {}
    /\ failed = {}

(***************************************************************************)
(* Restore-source selection, exactly as LtxRepl::activate resolves it.      *)
(***************************************************************************)

\* highest_nonempty_epoch: the newest epoch prefix holding any LTX.
NonemptyEpochs == {e \in Epochs : prefix[e] # {}}
HighestNonempty ==
    IF BreakRestorePicksLowest
    THEN CHOOSE e \in NonemptyEpochs : \A f \in NonemptyEpochs : e <= f
    ELSE CHOOSE e \in NonemptyEpochs : \A f \in NonemptyEpochs : f <= e

\* restore::previous_epoch_reusable
PreviousReusable(epoch, tookOver) ==
    epoch > 1 /\ (BreakPreviousEpochReuse \/ ~tookOver)

\* The content activation would load. `fresh` means the epoch-1 ownership
\* record was created conditionally, so no replica can precede it.
OwnSnapshots(n) == {e \in Epochs : snapHas[n][e]}
NewestOwnSnapshot(n) ==
    CHOOSE e \in OwnSnapshots(n) : \A f \in OwnSnapshots(n) : f <= e

\* What the bucket branch loads: the sealed cut when the prefix has been
\* restored before and sealing is on, else the prefix's current content
\* (which is also what the first restorer seals it at).
BucketRestore ==
    LET e == HighestNonempty
    IN IF SealOnRestore /\ sealHas[e] THEN sealCut[e] ELSE prefix[e]

RestoreSource(n, epoch, fresh, tookOver) ==
    IF fresh
    THEN {}
    ELSE IF BreakReuseAnySnapshot /\ OwnSnapshots(n) # {}
    THEN snap[n][NewestOwnSnapshot(n)]
    ELSE IF snapHas[n][epoch]                       \* same epoch, always safe
    THEN snap[n][epoch]
    ELSE IF PreviousReusable(epoch, tookOver) /\ snapHas[n][epoch - 1]
    THEN snap[n][epoch - 1]
    ELSE IF NonemptyEpochs # {}
    THEN BucketRestore
    ELSE {}

\* Does this activation take the bucket branch (and therefore seal)?
UsesBucket(n, epoch, fresh, tookOver) ==
    /\ ~fresh
    /\ ~(BreakReuseAnySnapshot /\ OwnSnapshots(n) # {})
    /\ ~snapHas[n][epoch]
    /\ ~(PreviousReusable(epoch, tookOver) /\ snapHas[n][epoch - 1])
    /\ NonemptyEpochs # {}

(***************************************************************************)
(* Activation.                                                              *)
(*                                                                          *)
(* Mutual exclusion is assumed (verified in CelldLease.tla), so a node may   *)
(* only activate when no node is resident.                                  *)
(***************************************************************************)
ClaimEpoch == IF own.present THEN own.epoch + 1 ELSE 1
ClaimFresh == ~own.present
Activate(n) ==
    /\ ~resident[n]
    /\ BreakMutualExclusion \/ (\A m \in Nodes : ~resident[m])
    /\ ClaimEpoch \in Epochs
    /\ LET epoch == ClaimEpoch
           fresh == ClaimFresh
           \* takeover: the record names someone else, or was released
           tookOver == own.present /\ own.node # n
       IN /\ own' = [present |-> TRUE, node |-> n,
                     epoch |-> epoch, ver |-> own.ver + 1]
          /\ mem' = [mem EXCEPT ![n] = RestoreSource(n, epoch, fresh, tookOver)]
          /\ memEpoch' = [memEpoch EXCEPT ![n] = epoch]
          \* read_or_seal: the first bucket restore of a prefix records the
          \* cut it read, before reading a byte. Recorded in both modes so
          \* the unsealed model still knows what landed post-seal.
          /\ IF UsesBucket(n, epoch, fresh, tookOver) /\ ~sealHas[HighestNonempty]
             THEN /\ sealHas' = [sealHas EXCEPT ![HighestNonempty] = TRUE]
                  /\ sealCut' = [sealCut EXCEPT ![HighestNonempty] = prefix[HighestNonempty]]
             ELSE UNCHANGED << sealHas, sealCut >>
    /\ resident' = [resident EXCEPT ![n] = TRUE]
    /\ UNCHANGED << prefix, snap, snapHas, acked, issued, escaped, failed,
                    staleAfterSeal >>

(***************************************************************************)
(* Serving.                                                                 *)
(***************************************************************************)
Write(n) ==
    /\ resident[n]
    /\ \E w \in Writes \ issued :
        /\ mem' = [mem EXCEPT ![n] = mem[n] \cup {w}]
        /\ issued' = issued \cup {w}
    /\ UNCHANGED << own, prefix, snap, snapHas, resident, memEpoch, acked,
                    escaped, failed, sealHas, sealCut, staleAfterSeal >>

\* Replica::sync -- the whole current database becomes durable under THIS
\* epoch's prefix.
Sync(n) ==
    /\ resident[n]
    /\ prefix' = [prefix EXCEPT
                    ![IF BreakEpochPrefixFence /\ own.epoch \in Epochs
                      THEN own.epoch ELSE memEpoch[n]] = mem[n]]
    /\ UNCHANGED << own, snap, snapHas, resident, mem, memEpoch, acked,
                    issued, escaped, failed, sealHas, sealCut, staleAfterSeal >>

\* What this node may safely reveal.
\*
\* Today: whatever this node's own epoch prefix holds -- "durable" scoped to a
\* prefix that may already be orphaned.
\*
\* With C1: the same content, but only while the ownership record still names
\* us at this epoch. The read is what makes it safe. If own.json still names
\* us, no takeover linearised before that read; and the data was uploaded
\* before it, so any LATER takeover restores from highest_nonempty_epoch --
\* which is at least our epoch, and our epoch's prefix contains the data.
\*
\* Note it is `prefix[memEpoch[n]]`, not anything restored: content only
\* counts once it exists under OUR epoch. Until our first sync the prefix is
\* empty and nothing is revealable, which is what stops a stale owner of an
\* intermediate epoch from outranking the epoch that actually holds the data.
Revealable(n) ==
    IF VerifyOwnershipBeforeReveal
    THEN IF own.present /\ own.node = n /\ own.epoch = memEpoch[n]
         THEN prefix[memEpoch[n]]
         ELSE {}
    ELSE prefix[memEpoch[n]]

\* The output gate (durable_reached): a held response is released only once the
\* replica has proved the written position durable.
Ack(n) ==
    /\ resident[n]
    /\ \E w \in (mem[n] \ acked) :
        /\ "response" \notin GatedChannels \/ w \in Revealable(n)
        /\ acked' = acked \cup {w}
    /\ UNCHANGED << own, prefix, snap, snapHas, resident, mem, memEpoch,
                    issued, escaped, failed, sealHas, sealCut, staleAfterSeal >>

\* An OUTBOUND side effect: `fetch()` to a third party, a frame on a socket the
\* isolate opened itself, an RPC to another service. Once it leaves the
\* process the outside world has seen a cell state that included `mem[n]`, and
\* nothing can retract that.
\*
\* celld's gate holds the RESPONSE (Effect::ReleaseResponse) and frames from
\* hibernatable WebSocket handlers. `op_fetch` consults no write position at
\* all: it enqueues the request immediately. GateOutboundEffects = FALSE is
\* that behaviour.
ExternalEffect(n) ==
    /\ resident[n]
    /\ mem[n] # {}
    /\ \E channel \in Channels :
        channel \in GatedChannels => mem[n] \subseteq Revealable(n)
    /\ escaped' = escaped \cup mem[n]
    /\ UNCHANGED << own, prefix, snap, snapHas, resident, mem, memEpoch,
                    acked, issued, failed, sealHas, sealCut, staleAfterSeal >>

\* C3. The durability proof came back negative -- the replica could not prove
\* the write, or C1's ownership check failed. celld today releases the response
\* as an error and leaves the cell RESIDENT with the unreplicated write still
\* in memory and in local SQLite, so the next read serves a write the caller
\* was told had failed (repro/readback.sh).
\*
\* The reset discards everything this epoch has not made durable. Modelled as
\* dropping back to the durable content rather than as a full stop-and-restore,
\* which is the same observable state.
FailedProof(n) ==
    /\ resident[n]
    /\ mem[n] # prefix[memEpoch[n]]          \* something is unproven
    /\ failed' = failed \cup (mem[n] \ prefix[memEpoch[n]])
    \* The reset is a STOP, not a truncation: the runtime is torn down and no
    \* local snapshot is preserved, so the next activation restores from the
    \* bucket. Truncating to this epoch's prefix would be wrong -- right after
    \* activation that prefix is empty, and the restored database is not
    \* something a failed proof invalidates.
    /\ IF ResetOnFailedProof
       THEN /\ resident' = [resident EXCEPT ![n] = FALSE]
            /\ snapHas' = [snapHas EXCEPT ![n][memEpoch[n]] = FALSE]
       ELSE UNCHANGED << resident, snapHas >>
    /\ UNCHANGED << own, prefix, snap, mem, memEpoch, acked, issued,
                    escaped, sealHas, sealCut, staleAfterSeal >>

(***************************************************************************)
(* Leaving.                                                                 *)
(***************************************************************************)

\* Idle hibernation: the core proves durability (EnsureDurable) before it stops
\* the runtime, then LtxRepl::hibernate preserves the local snapshot.
\* OwnershipOnEvict::Sticky keeps the record naming this node.
HibernateSticky(n) ==
    /\ resident[n]
    /\ prefix' = [prefix EXCEPT ![memEpoch[n]] = mem[n]]
    /\ snap' = [snap EXCEPT ![n][memEpoch[n]] = mem[n]]
    /\ snapHas' = [snapHas EXCEPT ![n][memEpoch[n]] = TRUE]
    /\ resident' = [resident EXCEPT ![n] = FALSE]
    /\ UNCHANGED << own, mem, memEpoch, acked, issued, escaped, failed,
                    sealHas, sealCut, staleAfterSeal >>

\* Rebalancing eviction: hand the cell to the fleet. The record is released and
\* the local database is NOT preserved.
HibernateRelease(n) ==
    /\ resident[n]
    /\ prefix' = [prefix EXCEPT ![memEpoch[n]] = mem[n]]
    /\ own' = [own EXCEPT !.node = NoNode, !.ver = own.ver + 1]
    /\ resident' = [resident EXCEPT ![n] = FALSE]
    /\ UNCHANGED << snap, snapHas, mem, memEpoch, acked, issued, escaped,
                    failed, sealHas, sealCut, staleAfterSeal >>

\* Losing the cell without a clean handoff: SIGKILL, or fence_node stopping
\* the runtime because the node lease expired. Nothing is flushed and no local
\* snapshot is taken; snapshots already on disk survive. `mem` is deliberately
\* retained -- see StaleSync.
Crash(n) ==
    /\ resident[n]
    /\ resident' = [resident EXCEPT ![n] = FALSE]
    /\ UNCHANGED << own, prefix, snap, snapHas, mem, memEpoch, acked,
                    issued, escaped, failed, sealHas, sealCut, staleAfterSeal >>

\* THE CONTROL-PLANE / DATA-PLANE RACE.
\*
\* Fencing is a control-plane decision, but the data plane is already in
\* motion: a Replica::sync issued before the fence can still land afterwards,
\* writing into the epoch prefix this node owned. By then another node may
\* have taken over, restored from that very prefix, and be serving.
\*
\* This is what "epoch-in-prefix is the data-path fence" has to survive: the
\* stale owner writes `cells/<c>/ltx/e<old>/`, which nothing will select once
\* a higher epoch prefix exists -- but a takeover that has not yet synced
\* leaves no higher prefix, so the stale write IS what the next owner reads.
StaleSync(n) ==
    /\ ~resident[n]
    /\ memEpoch[n] \in Epochs
    /\ LET target == IF BreakEpochPrefixFence /\ own.epoch \in Epochs
                      THEN own.epoch ELSE memEpoch[n]
       IN /\ prefix' = [prefix EXCEPT ![target] = mem[n]]
          \* A late upload into a prefix somebody already restored-and-sealed:
          \* the never-acked writes it introduces BEYOND the sealed cut are
          \* what the seal exists to keep dead. Content at or below the cut
          \* is restorable no matter who re-uploads it — in the real system
          \* those are TXIDs the seal already covers.
          /\ staleAfterSeal' = IF sealHas[target]
                               THEN staleAfterSeal \cup
                                        ((mem[n] \ acked) \ sealCut[target])
                               ELSE staleAfterSeal
    /\ UNCHANGED << own, snap, snapHas, resident, mem, memEpoch, acked, issued,
                    escaped, failed, sealHas, sealCut >>

Next ==
    \E n \in Nodes :
        \/ Activate(n) \/ Write(n) \/ Sync(n) \/ Ack(n)
        \/ HibernateSticky(n) \/ HibernateRelease(n) \/ Crash(n)
        \/ StaleSync(n) \/ ExternalEffect(n) \/ FailedProof(n)

Spec == Init /\ [][Next]_vars

(***************************************************************************)
(* Safety                                                                   *)
(***************************************************************************)

\* The live owner holds every acknowledged write.
ResidentHasAcked ==
    \A n \in Nodes : resident[n] => acked \subseteq mem[n]

\* RPO=0. With nobody resident, whichever node activates next must load every
\* acknowledged write -- from the bucket or from a local snapshot, whichever
\* LtxRepl::activate would choose.
AckedSurvives ==
    (\A m \in Nodes : ~resident[m]) =>
        \A n \in Nodes :
            ClaimEpoch \in Epochs =>
                acked \subseteq
                    RestoreSource(n, ClaimEpoch, ClaimFresh,
                                  own.present /\ own.node # n)

\* OUTPUT COMMIT / external consistency. The outside world has already acted on
\* a cell state that included these writes, so they must survive. This is
\* strictly stronger than AckedSurvives: a caller who never got a response can
\* retry, but a third party that was already charged cannot be un-charged.
EscapedSurvives ==
    (\A m \in Nodes : ~resident[m]) =>
        \A n \in Nodes :
            ClaimEpoch \in Epochs =>
                escaped \subseteq
                    RestoreSource(n, ClaimEpoch, ClaimFresh,
                                  own.present /\ own.node # n)

\* Everything the outside world has seen is in the epoch prefix that a future
\* restore will select. `EscapedSurvives` is the same statement routed through
\* LtxRepl::activate's actual source choice; this is the blunt form.
EscapedIsDurable ==
    NonemptyEpochs # {} => escaped \subseteq prefix[HighestNonempty]

\* C3's property. A failed proof means INDETERMINATE, not "definitely not
\* durable" -- a timed-out sync can still land, and then serving the write is
\* correct. What must not happen is a node continuing to serve, out of its own
\* unreplicated memory, a write it told the caller had failed and which no
\* lineage holds. That is what repro/readback.sh observes.
DurableAnywhere == UNION {prefix[e] : e \in Epochs}

FailedIsNotServed ==
    \A n \in Nodes :
        resident[n] => ((failed \cap mem[n]) \ DurableAnywhere) = {}

\* A fresh activation must never discard existing durable data.
FreshOnlyWhenEmpty ==
    ClaimFresh => (NonemptyEpochs = {} /\ acked = {})

NodeSymmetry == Permutations(Nodes)

TypeOK ==
    /\ resident \in [Nodes -> BOOLEAN]
    /\ acked \subseteq Writes

\* Local extension: what the seal claims, exactly. A write a non-resident
\* owner uploaded into an ALREADY-SEALED prefix, and that nobody ever acked,
\* never reaches a resident cell. It says nothing about stale uploads that
\* land BEFORE the first restore seals the prefix — those are
\* indistinguishable inside the prefix, and closing them is the per-commit
\* head CAS (wiki/designs/write-ack-fencing.md), not the seal.
NoResurrectionPastSeal ==
    \A n \in Nodes :
        resident[n] => (mem[n] \cap staleAfterSeal) \subseteq acked

===============================================================================
