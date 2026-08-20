------------------------ MODULE CelldWriterGeneration ------------------------
(***************************************************************************)
(* A focused model of issue #158: an eviction preserves db.sqlite but drops *)
(* the local LTX metadata. Reopening that image starts a new TXID lineage at *)
(* transaction 1. If the wake reuses the ownership epoch, the new lineage   *)
(* overwrites the start of an existing remote prefix and leaves its old tail.*)
(*                                                                         *)
(* The shipping rule is the same one CelldPersistence.tla already assumes:  *)
(* each post-eviction activation claims epoch+1. The preserved SQLite image *)
(* can seed the new epoch because it gets a fresh transaction-ID namespace. *)
(* namespace. BreakEvictionReusesEpoch models the shipping bug.             *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS
    MaxEpoch,
    MaxTxid,
    MaxGeneration,
    BreakEvictionReusesEpoch

ASSUME MaxEpoch >= 2 /\ MaxTxid >= 2 /\ MaxGeneration >= 2

Epochs == 1..MaxEpoch
Txids == 1..MaxTxid
Generations == 1..MaxGeneration

VARIABLES
    ownerEpoch,       \* the epoch in cells/<c>/own.json
    phase,            \* "resident" or "dormant"
    writerGeneration, \* one activation's LTX transaction-zero lineage
    nextGeneration,
    localPos,         \* local LTX position; eviction deletes it back to zero
    remote            \* remote[e][txid] = writer generation, or 0 if absent

vars == << ownerEpoch, phase, writerGeneration, nextGeneration, localPos,
           remote >>

Init ==
    /\ ownerEpoch = 1
    /\ phase = "resident"
    /\ writerGeneration = 1
    /\ nextGeneration = 2
    /\ localPos = 0
    /\ remote = [e \in Epochs |-> [t \in Txids |-> 0]]

(***************************************************************************)
(* A sync writes one L0 object at the next local TXID. An object-store PUT   *)
(* at an existing key replaces that object, while objects above it remain.  *)
(***************************************************************************)
WriteAndSync ==
    /\ phase = "resident"
    /\ localPos < MaxTxid
    /\ LET txid == localPos + 1
       IN remote' = [remote EXCEPT ![ownerEpoch][txid] = writerGeneration]
    /\ localPos' = localPos + 1
    /\ UNCHANGED << ownerEpoch, phase, writerGeneration, nextGeneration >>

(***************************************************************************)
(* The final durability pass has already populated `remote`. The eviction   *)
(* preserves SQLite, but removal of db.sqlite-litestream loses the position *)
(* and therefore makes the next managed Db start at transaction zero.       *)
(***************************************************************************)
Evict ==
    /\ phase = "resident"
    /\ localPos > 0
    /\ phase' = "dormant"
    /\ localPos' = 0
    /\ UNCHANGED << ownerEpoch, writerGeneration, nextGeneration, remote >>

(***************************************************************************)
(* The fixed protocol claims a new epoch for every wake. The broken protocol*)
(* starts a second writer generation in the old epoch's object namespace.   *)
(***************************************************************************)
Activate ==
    /\ phase = "dormant"
    /\ nextGeneration \in Generations
    /\ BreakEvictionReusesEpoch \/ ownerEpoch < MaxEpoch
    /\ ownerEpoch' = IF BreakEvictionReusesEpoch
                     THEN ownerEpoch
                     ELSE ownerEpoch + 1
    /\ phase' = "resident"
    /\ writerGeneration' = nextGeneration
    /\ nextGeneration' = nextGeneration + 1
    /\ UNCHANGED << localPos, remote >>

Next == WriteAndSync \/ Evict \/ Activate

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ ownerEpoch \in Epochs
    /\ phase \in {"resident", "dormant"}
    /\ writerGeneration \in Generations
    /\ nextGeneration \in 2..(MaxGeneration + 1)
    /\ localPos \in 0..MaxTxid
    /\ remote \in [Epochs -> [Txids -> 0..MaxGeneration]]

Lineages(e) ==
    {g \in Generations : \E txid \in Txids : remote[e][txid] = g}

(* One remote epoch is one append-only writer generation. *)
EpochHasOneWriterLineage ==
    \A e \in Epochs : Cardinality(Lineages(e)) <= 1

=============================================================================
