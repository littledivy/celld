-------------------------- MODULE CelldNodeLifecycle --------------------------
(***************************************************************************)
(* The node-authority lifecycle: `NodeAuthority` in crates/logic/lib.rs.    *)
(*                                                                         *)
(* CelldLease.tla proves a node never serves without valid authority. That  *)
(* is a safety property, and safety alone is satisfied by a node that never *)
(* serves anything ever again. This module exists for the other half: a     *)
(* process that is UP must not be permanently unable to serve.              *)
(*                                                                         *)
(* The bug that motivated it: `StartNodeLease` is emitted exactly once, at  *)
(* process start. A continuous node whose first acquisition failed sat in   *)
(* `NodeAuthority::Failed` forever -- alive, holding no lease, answering    *)
(* every request `NodeUnavailable`, with nothing anywhere that would ever   *)
(* ask again. No safety property can see that; it is invisible until an     *)
(* operator notices a running node serving nothing.                         *)
(*                                                                         *)
(* Halting is an acceptable outcome. A process that exits is restarted by   *)
(* its supervisor and comes back with a fresh acquisition. A process that   *)
(* stays up and cannot serve is not.                                       *)
(***************************************************************************)
EXTENDS Naturals, TLC

CONSTANTS
    Mode,           \* "continuous" | "lazy"
    MaxFailures,    \* the bucket eventually cooperates: bounded transient errors

    (* Deliberate break: a failed initial acquisition is terminal, which is
       what shipped before this was found. *)
    BreakNoRetry

VARIABLES
    auth,           \* the NodeAuthority state
    hasPrior,       \* is the in-flight write a RENEWAL of a lease we hold?
    failures        \* transient bucket errors consumed so far

vars == << auth, hasPrior, failures >>

States == {"unstarted", "inactive", "reading", "writing", "held",
           "retrying", "failed", "fenced", "halted"}

Init ==
    /\ auth = "unstarted"
    /\ hasPrior = FALSE
    /\ failures = 0

\* Where a FAILED INITIAL acquisition lands. Lazy returns to Inactive, where
\* the next request re-acquires. Continuous has no such trigger, so it must
\* arm its own retry -- or it is finished.
InitialFailureTarget ==
    IF Mode = "lazy" THEN "inactive"
    ELSE IF BreakNoRetry THEN "failed"
    ELSE "retrying"

(***************************************************************************)
(* Transitions                                                              *)
(***************************************************************************)

\* start_node_lease: the one-shot at process start.
Start ==
    /\ auth = "unstarted"
    /\ auth' = IF Mode = "lazy" THEN "inactive" ELSE "reading"
    /\ UNCHANGED << hasPrior, failures >>

\* A request arrives at an idle lazy node and drives acquisition.
LazyDemand ==
    /\ auth = "inactive"
    /\ auth' = "reading"
    /\ hasPrior' = FALSE
    /\ UNCHANGED failures

\* read_self_node_lease -> begin_node_lease_write
ReadOk ==
    /\ auth = "reading"
    /\ auth' = "writing"
    /\ UNCHANGED << hasPrior, failures >>

ReadFail ==
    /\ auth = "reading"
    /\ failures < MaxFailures
    /\ failures' = failures + 1
    /\ auth' = IF hasPrior THEN "held" ELSE InitialFailureTarget
    /\ hasPrior' = FALSE

\* node_lease_cas_completed, Ok(Applied) with the lease still live.
WriteOk ==
    /\ auth = "writing"
    /\ auth' = "held"
    /\ hasPrior' = FALSE
    /\ UNCHANGED failures

\* The write landed, but after the deadline it published (BUG-3) or after the
\* prior lease expired (BUG-2). A renewal that loses continuity fences; an
\* initial acquisition never became authoritative, so it is only a failure.
WriteExpired ==
    /\ auth = "writing"
    /\ failures < MaxFailures
    /\ failures' = failures + 1
    /\ auth' = IF hasPrior THEN "fenced" ELSE InitialFailureTarget
    /\ hasPrior' = FALSE

\* Err(Definite): resume_node_lease_after_failure keeps a prior lease.
WriteFail ==
    /\ auth = "writing"
    /\ failures < MaxFailures
    /\ failures' = failures + 1
    /\ auth' = IF hasPrior THEN "held" ELSE InitialFailureTarget
    /\ hasPrior' = FALSE

\* The NodeLeaseRenew timer.
RenewDue ==
    /\ auth = "held"
    /\ auth' = "writing"
    /\ hasPrior' = TRUE
    /\ UNCHANGED failures

\* The NodeLeaseFence timer: authority lost.
FenceExpiry ==
    /\ auth = "held"
    /\ auth' = "fenced"
    /\ hasPrior' = FALSE
    /\ UNCHANGED failures

\* fence_node pushes Effect::Halt; the shell exits and a supervisor restarts.
Halt ==
    /\ auth = "fenced"
    /\ auth' = "halted"
    /\ UNCHANGED << hasPrior, failures >>

\* The retry armed by fail_initial_node_lease.
RetryFire ==
    /\ auth = "retrying"
    /\ auth' = "reading"
    /\ hasPrior' = FALSE
    /\ UNCHANGED failures

Next ==
    \/ Start \/ LazyDemand
    \/ ReadOk \/ ReadFail
    \/ WriteOk \/ WriteExpired \/ WriteFail
    \/ RenewDue \/ FenceExpiry \/ Halt \/ RetryFire

(***************************************************************************)
(* Fairness.                                                                *)
(*                                                                          *)
(* Progress steps are weakly fair: a bucket that can answer eventually does, *)
(* an armed timer eventually fires, a halt eventually completes. Failure and *)
(* expiry steps get NO fairness -- they are permitted, never required -- and *)
(* `MaxFailures` bounds them, which is the formal statement of "the store    *)
(* eventually cooperates". Without that bound no liveness property holds of  *)
(* any lease protocol, which would make the check vacuous rather than        *)
(* strict.                                                                  *)
(***************************************************************************)
Fairness ==
    /\ WF_vars(Start)
    /\ WF_vars(LazyDemand)
    /\ WF_vars(ReadOk)
    /\ WF_vars(WriteOk)
    /\ WF_vars(RetryFire)
    /\ WF_vars(Halt)

Spec == Init /\ [][Next]_vars /\ Fairness

(***************************************************************************)
(* Safety                                                                   *)
(***************************************************************************)
TypeOK == auth \in States

\* Authority is never resurrected after a fence: the fleet has reclaimed this
\* node's cells, and only a fresh process may serve them again.
FenceIsTerminal == [](auth = "fenced" => [](auth # "held"))

\* `hasPrior` marks an in-flight RENEWAL, so it holds only while one is
\* actually outstanding -- the write itself, or the read-back an ambiguous
\* write falls into.
RenewalOnlyWhileInFlight == hasPrior => auth \in {"reading", "writing"}

(***************************************************************************)
(* Liveness -- the point of this module.                                    *)
(***************************************************************************)

\* A live process must not be permanently unable to serve. Either it keeps
\* reaching a state where it can serve, or it halts and lets its supervisor
\* replace it. "Up, but finished" is the failure this catches.
NoZombieNode == []<>(auth \in {"held", "halted"})

\* Stated the other way round, closer to how it is observed in production:
\* every non-serving state is transient.
NonServingIsTransient ==
    [](auth \in {"reading", "writing", "retrying", "failed", "inactive"}
        => <>(auth \in {"held", "halted"}))

===============================================================================
