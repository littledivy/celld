----------------------------- MODULE CelldIsolatePool -----------------------------
(***************************************************************************)
(* The isolate slot lifecycle (celld_logic::isolate + crates/celld/pool):  *)
(* dispatch, suspension, residency, retirement, freeing, resumption.       *)
(* In-process, not distributed — modeled because denoland/celld#147 found  *)
(* the one interleaving the counters missed: a suspended event holds no    *)
(* turn, and if dispatch takes no affiliation it holds NOTHING, so the     *)
(* pool frees the worker under it and the resumed event enters a freed     *)
(* heap (a process abort under panic=abort).                               *)
(*                                                                         *)
(* Events are modeled suspended-by-default: a turn is atomic here (the     *)
(* executor's synchronous-by-type closure), so the interesting states are  *)
(* between turns. `affiliated` mirrors whether dispatch took the claim.    *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Slots,             \* slot identifiers
    MaxEvents,         \* dispatched-event identifiers 1..MaxEvents
    MaxCells,          \* residencies per slot (bounds the state space)
    BreakNoAffiliation \* dispatch skips the affiliation: the #147 executor

VARIABLES
    cells,      \* [Slots -> Nat]  residencies housed in the slot
    requests,   \* [Slots -> Nat]  live affiliations
    retiring,   \* [Slots -> BOOLEAN]
    freed,      \* [Slots -> BOOLEAN]
    events      \* [1..MaxEvents -> [live: BOOLEAN, slot: Slots,
                \*                   affiliated: BOOLEAN]]

vars == << cells, requests, retiring, freed, events >>

NullEvent == [live |-> FALSE, slot |-> CHOOSE s \in Slots : TRUE,
              affiliated |-> FALSE]

Init ==
    /\ cells = [s \in Slots |-> 0]
    /\ requests = [s \in Slots |-> 0]
    /\ retiring = [s \in Slots |-> FALSE]
    /\ freed = [s \in Slots |-> FALSE]
    /\ events = [e \in 1..MaxEvents |-> NullEvent]

\* A cell's realm is housed in a live slot (pool::place_cell + house).
PlaceCell(s) ==
    /\ ~retiring[s] /\ ~freed[s]
    /\ cells[s] < MaxCells
    /\ cells' = [cells EXCEPT ![s] = cells[s] + 1]
    /\ UNCHANGED << requests, retiring, freed, events >>

\* Dispatch one event against a housed cell. Production takes the
\* affiliation UNDER the registry lock, while the residency provably pins
\* the slot; the Break is the executor that takes nothing (#147).
Dispatch(e, s) ==
    /\ ~events[e].live
    /\ cells[s] > 0 /\ ~freed[s]
    /\ events' = [events EXCEPT ![e] =
           [live |-> TRUE, slot |-> s,
            affiliated |-> ~BreakNoAffiliation]]
    /\ requests' = IF BreakNoAffiliation THEN requests
                   ELSE [requests EXCEPT ![s] = requests[s] + 1]
    /\ UNCHANGED << cells, retiring, freed >>

\* A suspended event's host I/O completes and its next turn ends it. The
\* NoFreedEntry invariant judges the entry itself; the action does not
\* guard on `freed`, because the executor cannot either — that is the
\* whole bug surface.
Resume(e) ==
    /\ events[e].live
    /\ events' = [events EXCEPT ![e] = NullEvent]
    /\ requests' = IF events[e].affiliated
                   THEN [requests EXCEPT ![events[e].slot] =
                             requests[events[e].slot] - 1]
                   ELSE requests
    /\ UNCHANGED << cells, retiring, freed >>

\* stop_cell: the residency drops while events may be suspended.
StopCell(s) ==
    /\ cells[s] > 0
    /\ cells' = [cells EXCEPT ![s] = cells[s] - 1]
    /\ UNCHANGED << requests, retiring, freed, events >>

\* celld_logic::isolate::retire refuses a housed slot.
Retire(s) ==
    /\ ~retiring[s]
    /\ cells[s] = 0
    /\ retiring' = [retiring EXCEPT ![s] = TRUE]
    /\ UNCHANGED << cells, requests, freed, events >>

\* celld_logic::isolate::may_free: retiring, no turns (atomic here), and
\* no live affiliation.
Free(s) ==
    /\ retiring[s]
    /\ requests[s] = 0
    /\ ~freed[s]
    /\ freed' = [freed EXCEPT ![s] = TRUE]
    /\ UNCHANGED << cells, requests, retiring, events >>

Next ==
    \/ \E s \in Slots : PlaceCell(s) \/ StopCell(s) \/ Retire(s) \/ Free(s)
    \/ \E e \in 1..MaxEvents, s \in Slots : Dispatch(e, s)
    \/ \E e \in 1..MaxEvents : Resume(e)

Spec == Init /\ [][Next]_vars

(***************************************************************************)
(* Safety: no live event's slot is ever freed — the resumed entry that in  *)
(* production is Slot::turn's panic and the death of the process.          *)
(***************************************************************************)
NoFreedEntry ==
    \A e \in 1..MaxEvents : events[e].live => ~freed[events[e].slot]

===============================================================================
