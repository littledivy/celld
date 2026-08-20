# Deleting a wake entry once its alarm is consumed

Status: fixed 2026-08-06 — steps 1 and 2 below are built (the FireAlarm
path proves the consuming commit durable, and the owner unchanged,
before the core settles the alarm; the `sync_refused` probe is
deleted), step 3's `take_delete` re-check is retained. The one
departure — the proof was shell-side ordering in the
`Effect::FireAlarm` handler rather than a core-owned `DurableReached` —
closed on 2026-08-19. `Event::AlarmFinished` now carries the consuming
commit's position, `alarm_finished` opens an ordinary `GatedWrite` for
it, and the alarm settles from `settle_gate`. So the proof is the same
`AwaitDurable` -> `DurableReached` -> `VerifyOwnership` sequence a
request's write takes, the DST can drive it, and the hand-rolled C1
read in the shell — the last of its kind — is gone.

That departure was not only a modelling debt. Because the shell proved
the commit privately, the core never learned the cell had an unproven
write, so `read_output` released every concurrent response during the
proof: an alarm's write was invisible to every output gate (#159). One
registration answers for all of them, which is the choke point issue
#146 argues for.

The remaining orphan classes (entries from arms whose
commit never replicated, and failed consume DELETEs, which are never
retried) are tracked in
[`coordination-hardening.md`](coordination-hardening.md) item 10.
Extends
[`arm-time-wake.md`](arm-time-wake.md), which covers writing the entry;
this covers taking it away again.

## What is broken

`wakeEntriesMirrorCommittedAlarms` asserts that consuming an alarm deletes
its bucket entry. That has never worked. The test passes only when an
unrelated delete happens to occur in the same window — an arm landing in a
different due-minute bucket emits `Put` + `Delete`, and the assertion only
counts deletes — so it flickers with the wall clock rather than with the
code. It was recorded as flaky; it is not.

The consume-delete is gated on `consume_durable`:

    consume_durable = next_alarm_ms >= 0 || !sync_refused(cell, epoch)

A consumed alarm has `next_alarm_ms < 0`, so the gate reduces to
`!sync_refused(...)`, and `sync_refused` is true whenever `sync_wait`
returns `Failed` — which it does for a database Litestream never
registered, after `register_db` fails to repair it. `WakeCore::decide`
then correctly emits nothing, and the entry outlives its alarm. Every
later due scan finds a hint for an alarm that already fired and wakes a
cell with nothing to do.

The gate is not wrong to want proof. Removing the hint while the commit
that consumed the alarm is still only local would lose both the alarm and
the record that could have revived it. It is wrong about *where the proof
comes from*.

## How workerd does it

`ActorCache::armAlarmHandler()` returns an RAII `DeferredAlarmDeleter`
(`src/workerd/io/actor-cache.h`) that the caller attaches to the alarm
handler's promise. Destroying it at the end of a successful run performs
the deletion; `cancelDeferredAlarmDeletion()` drops it if the handler
re-armed. Our `WakeCore::take_delete` re-check is the same idea arrived at
independently.

The part we did not copy is the important one. workerd writes the deletion
**through the normal write path**, so it rides the output gate along with
the handler's own writes, and it skips the deletion outright if that gate
is broken (`actor-sqlite.c++`, `~DeferredAlarmDeleter`):

> If the output gate has somehow broken in the interim, attempting to
> write the deletion here will cause the destructor to throw, which the
> caller probably isn't expecting. So we'll skip the deletion attempt, and
> let the caller detect the gate brokenness through other means.

workerd never asks whether the consuming commit is durable. The deletion
is *in* that commit, so it becomes durable exactly when the commit does.
There is no second question, so there is no second answer to disagree
with.

## Why ours cannot be identical, and what to do instead

Our wake entry lives in the bucket, not in the cell's SQLite, so it cannot
share the commit. Some out-of-band ordering is unavoidable. But the signal
should be the one we already have rather than a fresh probe: the output
gate. `wrote()` -> `Effect::AwaitDurable` -> `Event::DurableReached` is
precisely "the consuming commit is replicated", and arm-time entry PUTs
already ride it through `drain_arm_gates`.

There is a gap to close first. An alarm handler's write is not gated
today. `fire_alarm` sends `CellJob::Alarm`, awaits the result, and drains
only the arm gates; `Message::GateWrite` is sent from the request dispatch
path alone. So the consume has no durability signal available to it, which
is why an independent probe was reached for — there was nothing else to
ask.

The shape of the fix:

1. Gate an alarm handler's write the way a request's write is gated, so a
   fired alarm produces a `DurableReached` for its own commit.
2. Order the entry delete after that, replacing the `sync_refused` probe.
   Two mechanisms asking the same question is what produced the
   disagreement; one of them has to go, and the probe is the one that is
   wrong more often.
3. Keep the `take_delete` re-check: an arm may cancel a queued delete, and
   that race is real regardless of how durability is proven.

Ordering against `DurableReached` also puts the decision in state the
deterministic core owns, so the simulation can drive it. The probe never
could be: it lives in the shell, which is the same reason the missing
trigger below went unnoticed.

## The trigger this sits on

Until 2026-08-04 nothing reconciled the entry after a *fired* alarm. A
request that changed an alarm left through `ActivityGuard::drop`, which
reconciled on its way out; a firing goes `Effect::FireAlarm` ->
`Event::AlarmFinished` and does not pass that way. The shell had to
remember on each path separately and forgot one.

The core now emits `Effect::ReconcileWakeEntry` wherever the alarm
settles. Both paths already converge there — `alarm_finished` routes
through `alarm_observed` — so the core says what the entry should be once,
and the shell only executes it. A DST test asserts both edges: an arm says
the entry should exist, a consume says it should be gone.
