# Arm-time wake durability, reconciliation as GC

Status: accepted 2026-08-01, **landed** (`03cc848` arm-time durability gate,
`b53e962` reconciliation-as-GC). Supersedes the activation-sweep half of
dead-node reconciliation; the four wake paths in
[`../engine/alarms.md`](../engine/alarms.md) remain otherwise intact, and
the measured marker-debt numbers (211k markers / 113k cells / 312
generations, ~13 h sweep) live there — cited, not restated.

## Why the old rationale no longer held

`alarms.md` rejected write-through arming because "a synchronous bucket PUT
on every `setAlarm()` would charge the common arm path to insure the rare
node-death path." Three counters:

- **The PUT is not needed on every arm.** Wake entries are minute-bucketed
  lower bounds; only an arm that *tightens* the durable bound needs a
  synchronous PUT. Postponing loosens the bound and stays lazy — a
  stale-early entry costs one spurious wake, never a lost one. Same-minute
  re-arms are already covered. A recurring alarm pays one PUT per fire
  cycle (~50–100 ms on a path that already paid a restore or dispatch).
- **Node death is not rare.** Deploys, pressure experiments, and crash
  recovery all mint dead generations, and the sweep cost was O(all cells the
  generation ever owned), not O(cells armed in the 5-second flusher window)
  — the insured event was vanishingly narrower than the premium.
- **The sweep did not close the window it insured.** Replication lags
  commits; a cell whose owner dies inside that lag loses the alarm row
  itself, and the replica restores truth without the alarm. The unclosable
  part of the window is the data RPO, with or without the sweep.

## The design (as landed)

1. **Arm-time durability.** A committed alarm mutation that tightens the
   durable-covered bound performs the wake-entry PUT before the JS
   `setAlarm()` promise resolves. Invariant: *acked arm ⟹ covered entry*,
   with no tick lag. The flusher's periodic reconcile remains as repair, and
   the fail-closed hibernation gate is unchanged.
2. **Replication-gated entry deletion.** An entry is deleted only when the
   replicated position covers the commit that consumed or loosened the
   alarm. Deleting on a merely local commit was a latent lost wake: die
   after the delete but before replication and the restored replica holds
   an armed alarm with no entry, discoverable only by the accidental
   full-corpus sweep. With the sweep gone this gate is required, not
   optional. (See [wake-entry-consume](wake-entry-consume.md) for the
   consume-side follow-up.)
3. **Reconciliation becomes GC.** With arm ⟹ entry always true, a dead
   generation's armed alarms are all covered; `due_scan` fires them at due
   time. The elected waker's dead-node pass reduces to bounded batch
   DELETEs of the generation's `node-cells/` markers and node-record
   retirement — minutes, not hours, and only to drain historical buckets.
4. **The marker index is deleted.** New processes stop writing
   `node-cells/` markers, removing one R2 PUT (Class A op) from every cold
   activation; the streaming-retirement/dedupe/backoff machinery over the
   index went with it.

Lost-wake argument: an entry is created before any arm is acked and deleted
only after the consuming commit is replicated, so entry existence always
covers the armed alarms in replicated truth. A missing alarm therefore
implies it was never in replicated truth — the data RPO — which the sweep
never covered either. Spurious wakes cost one activation and re-hibernate.

What stays: `due_scan` (O(due entries)), the advisory waker lease, boot
scan, the owning-node heap, the resident scheduler, activation debt as a
separate local invariant, and expired node-session retirement.

Costs accepted: `setAlarm()` tighten latency gains one R2 PUT; entry
deletion waits on replication (a stale entry meanwhile is one spurious
wake). The private `wake-e2e` tooth changed mechanism: kill the owner
immediately after an acked arm and require the fire via entry + `due_scan`.
DST: the wake model gained the arm transition and the replication-watermark
delete gate, and lost per-cell activation effects.
