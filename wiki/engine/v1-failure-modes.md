# v1's ownership failure modes, classified — and whether v2 actually fixes them

**Summary.** ry, 2026-07-23: "between multiple instances deciding on who is the
leader, who owns the cell, etc was very difficult — lots of failure modes
related to network latency." Mined the v1 history (197 commits) for the actual
bugs. The headline number: **`distributed_lock.rs` was modified in 89 of 197
commits — 45% of the project's entire history**, and grew to 2,175 lines with a
four-state machine, sixteen message types, dual TTLs and a hand-rolled actor
loop. That file _was_ the difficulty.

Six distinct failure classes emerge. **Three are structurally impossible in v2,
two are reduced to a single mechanism, and one is unchanged and still needs
respect.**

## Evidence

| file                      | commits touching it | lines     |
| ------------------------- | ------------------- | --------- |
| `main.rs`                 | 155                 | —         |
| `router.rs`               | 89                  | —         |
| **`distributed_lock.rs`** | **89**              | **2,175** |
| `process_manager.rs`      | 85                  | —         |
| `cell_manager.rs`         | 43                  | —         |
| `alarm_processor.rs`      | 38                  | —         |
| `cluster_membership.rs`   | 29                  | 573       |
| `consistent_hash.rs`      | 3                   | 40        |

Plus a long tail of deflaking: `flaky_test` macro adoption,
`wait_for_cluster_settle`, "does this make it less flaky on CI?",
`Deflake test_system_main_cell_relocation`, and a three-commit bisect series
titled `(heartbeat, alarm, process) = (poll_fn, poll_fn, poll_fn) -> hang`.

---

## Class 1 — Takeover was delete-then-create, not compare-and-swap ⚠️ **the deep one**

v1's `try_acquire` on finding an existing lock:

1. `PUT if_none_match:*` → 412, lock exists
2. `GET` the lock, parse it, check expiry
3. **`DELETE` the lock** (unconditional)
4. `PUT if_none_match:*` again to claim it

Step 3 is unconditional. **A node that read a lock as expired, then paused — GC,
scheduler, a slow network round trip — can delete a lock the legitimate owner
renewed in the meantime**, then claim it. Both nodes now believe they own the
cell. This is precisely the "failure modes related to network latency" ry
describes: the bug is not in the logic, it is in the _gap between reading and
acting_, and that gap is exactly what latency widens.

**v2: structurally impossible.** Takeover is a single `PUT if_match:<etag>`.
There is no delete and no window — if the owner renewed, the ETag changed and
the takeover gets 412. Read-decide-act collapses into one atomic operation.

**Measured**: 5,500 contended attempts at up to 500-way concurrency, one winner
per epoch, strictly monotonic epochs, zero violations
([`p0/P0D-PROTOCOL.md`](../history/p0/P0D-PROTOCOL.md)).

---

## Class 2 — Dual TTLs, because expiry was a distributed agreement problem

v1 needed **both a local and a global TTL** (issue #47, PR #87: _"Ensures no two
nodes have a lock on the same cell simultaneously"_). The local TTL existed so a
node whose renewals were failing would release its own resources _before_ the
global TTL let someone else in — a race against its own clock.

That is two clocks that must stay ordered under network delay, and it is
irreducibly fragile: `renew_ttl` takes **four** parameters, two durations and
two `Pin<&mut Sleep>` timers.

**v2: reduced, not eliminated.** Correctness rests on the **fencing epoch**, not
on time — a stale owner's writes fail at the bucket regardless of what its clock
believes ([[ownership]]). The TTL degrades from a correctness mechanism
to a liveness hint: it only decides _when_ someone may attempt takeover, and
being wrong costs a wasted attempt rather than a second writer.

**Correction 2026-07-23, same day**: the paragraph above is **too generous to
v2**. Measured, a fenced node writing to a dead epoch prefix sees **zero
errors** — every write succeeds into a prefix nobody reads
([`p0/P0C-FENCING.md`](../history/p0/P0C-FENCING.md) Finding 4). So it keeps serving,
keeps firing alarms and keeps making outbound calls, discovering the truth only
when its own lease renewal fails.

**That is exactly what v1's local TTL was for.** It bounded the window in which
a node still touches resources it no longer owns. The epoch removes the need for
it in the _data_ path and not at all in the _side-effect_ path.

⇒ v2 must reintroduce the self-fence deliberately: **on renewal failure, halt
the isolate and refuse requests without waiting to be told.** v1 got this right
for the right reason; the risk is v2 dropping it because "the epoch handles it."

**RESOLVED 2026-07-23** ([`p0/P0D-PROTOCOL.md`](../history/p0/P0D-PROTOCOL.md) §4):
the self-fence was built and measured. It uses the **monotonic** clock, so it
fired correctly with the system clock stepped **back 300 seconds** — a
wall-clock fence would never have fired. Fence latency after a bucket partition
was 4.7 s at TTL 5 s / renew 1 s, overshooting the TTL by 647 ms (bounded by the
renewal interval).

**So NTP is not load-bearing.** The rule: monotonic clock for the self-fence (a
purely local decision needing no agreement); wall clock only for the expiry
stamp in the shared object, where being wrong costs a rejected CAS rather than a
second writer. v1's dual TTL was solving a real problem; v2 solves it with a
clock that cannot be wrong instead of two clocks that must agree.

---

## Class 3 — Consistent hashing forced cell _relocation_ 🗑️ **deleted**

v1 placed cells on a hash ring, so **a node joining or leaving moved cells that
were perfectly healthy** — PR #43, "Cell relocation and self TTL expiry check":
_"cells need to be moved as a result in the consistent hash ring."_ Every
membership change triggered relocation work, and
`test_system_main_cell_relocation` had to be deflaked.

**v2: gone entirely.** Ownership is _recorded_ in the bucket, not _computed_
from membership ([[design-principles]] #1). A node joining moves nothing. This
is the concrete payoff of "no consistent hashing," and [[global-topology]]
independently reached the same conclusion from the locality side — hashing
places cells geographically at random, which is actively wrong under geo-DNS.

---

## Class 4 — Cluster membership was its own subsystem 🗑️ **deleted**

`cluster_membership.rs`, 573 lines, 29 commits, plus `wait_for_cluster_settle`
in the test harness — a phrase that only exists because membership had a
convergence period during which the system was wrong.

**v2: gone.** There is no membership protocol and no failure detector. Liveness
is "is this node's lease object fresh," read from the bucket by whoever cares
([[adding-nodes]]). Nothing to settle.

---

## Class 5 — The lock became an actor holding live resources ⚠️ **partly ours to repeat**

v1's lock did not just guard a key. `LockState::Active` **owned the protected
resource** — the Deno process and the litestream replication — and the lock's
message loop grew sixteen request types including `GetAlarm`, `SetAlarm`,
`DispatchAlarms`, `MutateResource`, `ReleaseIfIdle`. Consequences:

- **Recursive-alarm deadlock** (#106/#107): an alarm handler that set another
  alarm re-entered the lock's loop and deadlocked. Fix: make every handler
  non-blocking, delegate to tokio tasks with cancellation tokens — 587 lines
  changed in one PR.
- **Deadlock again** at #117, worked around by _"use multiple worker threads."_
  A workaround, not a fix.
- The `(poll_fn, poll_fn, poll_fn) -> hang` bisect series: three commits
  systematically permuting how heartbeat, alarm and process loops awaited each
  other, trying to find which combination stopped hanging.
- Timeouts had to be sprayed across lock acquisition, lock release, and
  heartbeat operations (#87) _"to prevent indefinite blocking during S3-based
  distributed locking."_

**This class is not fixed by the bucket.** It is a consequence of coupling
coordination state to resource lifecycle inside one async actor, and v2 can
absolutely rebuild it. The mitigations are already in the design but need
holding to:

1. **sans-IO core** ([[design-principles]] #3) — the state machine takes events
   and returns actions, and cannot await anything, so it cannot deadlock.
2. Ownership records are **data in the bucket**, not an actor that owns a
   process handle.
3. **Every deleted mechanism is a mechanism you don't simulate** — sixteen
   message types is sixteen interleavings.

⇒ **The single most important design discipline carried from v1 is: the thing
that decides ownership must not also own the process.**

---

## Class 6 — Failures were invisible, so bugs were found by flakiness ⚠️ **unchanged**

The tell is the deflaking history: `flaky_test` macro,
`wait_for_cluster_settle`, "does this make it less flaky on CI?", and a bisect
series that permutes await styles. **v1 discovered concurrency bugs by watching
CI fail intermittently** — the slowest and least reliable oracle available.

**v2 must not repeat this**, and the plan already says so: exactly-once is
established by deterministic simulation with seeds, not by a cluster
([[deterministic-sim-testing]], PLAN.md G1.1 — 10⁷ schedules, zero violations).
Today's fencing results took minutes to produce by hand precisely _because_ they
were the easy cases; the hard ones are unreachable this way.

---

## Scorecard

| # | v1 failure class                           | v2 status                                                                |
| - | ------------------------------------------ | ------------------------------------------------------------------------ |
| 1 | delete-then-create takeover window         | **impossible** — single conditional PUT, measured                        |
| 2 | dual TTL as a correctness mechanism        | **reduced** — epoch is correctness, TTL is liveness; skew still untested |
| 3 | consistent-hash relocation                 | **deleted** — ownership recorded, not computed                           |
| 4 | cluster membership convergence             | **deleted** — liveness is a lease object                                 |
| 5 | lock-as-actor owning resources → deadlocks | **ours to repeat**; sans-IO is the discipline that prevents it           |
| 6 | bugs found via CI flakiness                | **unchanged** unless DST actually ships                                  |

**Superseded 2026-07-25** — see "Recurrence check" below. Three of six are
structural wins and have not recurred. Two are disciplines that no
architecture enforces, and both recurred. Class 6 recurred in a stronger
form than v1's. A seventh class, which v1 could not have had, now exists.

The 89-commit churn on `distributed_lock.rs` is the strongest available evidence
for the v2 thesis: that file existed because ownership was _computed and
negotiated between nodes_. When ownership is _a record in a store that
arbitrates with compare-and-swap_, most of it is not code you write correctly —
it is code you do not write.

## Sources

`git log` over the v1 history in `old-v1/` (197 commits): PRs #6, #43, #47, #59,
#84, #87, #90, #106, #107, #113, #117 and the `poll_fn` bisect series; direct
reading of `old-v1/src/distributed_lock.rs` (2,175 lines) and
`cluster_membership.rs` (573). v2 claims cross-referenced to
[[design-principles]], [[adding-nodes]], [[global-topology]],
[`p0/P0C-FENCING.md`](../history/p0/P0C-FENCING.md) and
[`p0/P0D-PROTOCOL.md`](../history/p0/P0D-PROTOCOL.md).

---

## Recurrence check, 2026-07-25

Prompted by a day of audits ([audit-2026-07-25](../history/audit-2026-07-25.md),
[test-vacuity-2026-07-25](../history/test-vacuity-2026-07-25.md)). Scored honestly:
**three of the six are recurring, and two of those were marked fixed.**

### Class 1 recurred twice — the pattern, not the mechanism

Class 1 is scored "structurally impossible." That is true of the
mechanism it was written about: cell-ownership takeover is one
`PUT if_match`, and there is no window. It is **not** true of the
pattern, which is *a multi-step write where correctness requires one
atomic step*. This page's own sentence applies verbatim to both
recurrences: "the bug is not in the logic, it is in the gap between
reading and acting."

- **CMCP installation claims.** Consumption ran
  `INSERT ... ON CONFLICT(id) DO UPDATE SET fleet_id = ...` with no
  predicate — an unconditional write to a row the writer had never
  established it owned. v1's step 3 was an unconditional `DELETE`. Same
  bug, different language, 2026. The fix was to add the comparison:
  `WHERE instances.fleet_id = excluded.fleet_id` — i.e. to make it a
  compare-and-swap, which is what class 1 said to do.
- **Alarm arm vs wake entry.** The alarm commits to durable truth; the
  entry that makes it *discoverable* is written later, by a sweep, over
  resident cells only. Two writes that must both land, with a window
  between them, and death in the window loses the property permanently.
  The design decision recorded in [alarms](alarms.md) — "entries commit
  with truth replication" — is exactly the instruction to collapse them;
  the implementation did not.

### Class 5 is recurring, mildly

"The thing that decides ownership must not also own the process." Two
live violations, neither a deadlock:

- A cell whose thread dies during `storage::open` keeps its committed
  lease permit and its `owned_cells` increment. A **dead resource pins
  the coordination state** — a lazy node lease renews indefinitely for a
  cell that does not exist, and the sweep never evicts it because
  `idle_secs` returns `unwrap_or(0)`.
- `acquire_cell` conflating every S3 error with a lost CAS made
  `ensure_cell` resolve the owner as *itself* and POST to itself,
  re-entering `acquire_cell` — the coordination path calling into the
  serving path, unbounded. Fixed.

### Class 6 recurred in a stronger form than v1's

Scored "unchanged unless DST actually ships." DST shipped — and then:

- the simulator's `main()` returned normally on violations, so nothing it
  found could fail the build; and
- when it was finally wired to the gate, it was checking a model that
  diverged from the runtime.

v1 found concurrency bugs by watching CI fail intermittently: the slowest
and least reliable oracle available, but a **real** one. v2 built a fast,
reliable oracle and did not connect it, then connected it to a fiction.
The failure mode is no longer "found late by flakiness" — it is "not
found at all, and reported as verified." That is worse per unit of
confidence, which is the currency this project trades in.

### Class 7 — the oracle can diverge from the system (new)

v1 could not have this failure: its oracle was a real cluster. v2's
method — sans-IO model plus deterministic simulation — creates it, and
two instances surfaced the same day:

- the model deleted wake entries on restore; the runtime never did, which
  hid a permanent entry leak;
- the model renews a per-cell lease; the runtime writes `own.json` once
  and never renews it, so the model's `seen_lease` staleness rule would
  be **catastrophic** if ported literally — every long-held cell would
  become stealable.

Mitigation is not more simulation. It is periodically diffing the model
against the code it claims to model, and treating any divergence as a
defect in one or the other. Both instances above were found by reading
them side by side.

### What has genuinely improved

v1 spent **89 commits across 45% of its history** on `distributed_lock.rs`
and never structurally fixed class 1. Today's two class-1 recurrences
were found and fixed in a day — by reading and mutation testing, not by
watching CI. The species of mistake is unchanged; the cost of detection
fell by orders of magnitude.

The caveat that keeps this from being reassuring: the immune system was
not running. The gate had never gated, so "found in a day" describes an
event, not yet a property of the system. It becomes a property when the
gates that now exist have caught something no human went looking for.

### Scorecard, corrected

| # | v1 failure class | 2026-07-25 status |
| - | ---------------- | ----------------- |
| 1 | delete-then-create takeover window | mechanism impossible; **pattern recurred twice** |
| 2 | dual TTL as correctness | still reduced; skew now tested, and the first test was wrong |
| 3 | consistent-hash relocation | deleted, no recurrence |
| 4 | cluster membership convergence | deleted, no recurrence |
| 5 | coordination owning resources | **recurring** — dead cell pins lease; self-proxy loop |
| 6 | failures invisible | **recurred, stronger** — the oracle could not fail |
| 7 | oracle diverges from the system | **new**, two instances |
