# Arm-time wake durability, reconciliation as GC

Status: accepted 2026-08-01, implementation in flight. Supersedes the
activation-sweep half of dead-node reconciliation; the four wake paths in
[`alarms.md`](../alarms.md) remain otherwise intact.

## The measured problem

Dead-node reconciliation activates every distinct indexed cell of every
expired process generation "far enough to restore alarm truth." On the
2026-08-01 lab fleet this is not a rare-death tax, it is a deploy tax:

- every rolling deploy of ten nodes creates ten expired generations, each
  indexing its whole resident corpus;
- the live actor bucket held 211,172 `node-cells/` markers for 113,443
  distinct cells across 312 generations (1.90x cross-generation
  amplification, one cell indexed 22 times);
- each sweep activation pays 0.3–0.9 s of sequential R2 reads (ownership
  read ~230 ms, node-lease lookup ~100 ms, capacity lookup up to 389 ms)
  plus restore and V8 startup, and at the residency cap it forwards as
  `capacity_peer`, contending with live traffic;
- measured retirement throughput was ~5,800 markers/hour — a ~13 hour
  full-corpus sweep after an afternoon of lab restarts — and incomplete
  passes previously replayed whole generations (57.6-minute sweeps) until
  streaming retirement, dedupe, and backoff were bolted on.

The subsystem exists to close one window: a process can die after
committing an alarm but before the 5-second flusher tick publishes its
wake entry. Everything else the sweep restores is recovered lazily by the
next request (ownership takeover) or by the O(due) `due_scan` waker
(covered alarms).

## Why the old rationale no longer holds

`alarms.md` rejected write-through arming because "a synchronous bucket
PUT on every `setAlarm()` would charge the common arm path to insure the
rare node-death path."

- The PUT is not needed on every arm. Wake entries are minute-bucketed
  lower bounds. Only an arm that *tightens* the durable bound — an earlier
  minute than the covered entry, or no covered entry — needs a synchronous
  PUT. Re-arming a recurring alarm pays one PUT per fire cycle (the fire
  already paid a restore or resident dispatch; ~50–100 ms added).
  Postponing (debounce) loosens the bound and stays lazy: a stale-early
  entry costs one spurious wake, never a lost one. Same-minute re-arms are
  already covered.
- Node death is not rare. Deploys, pressure experiments, and crash
  recovery all mint dead generations, and the sweep cost is O(all cells
  the generation ever owned), not O(cells armed in the 5-second window) —
  the insured event is vanishingly narrower than the premium.
- The sweep does not even close the window it insures. Litestream
  replication lags commits by ~1 s or more under load; a cell whose owner
  dies inside that lag loses the alarm row itself, and activating the
  replica restores truth without the alarm. The unclosable part of the
  window is the data RPO, with or without the sweep.

## The design

1. **Arm-time durability.** A committed alarm mutation that tightens the
   durable-covered bound performs the wake-entry PUT before the JS
   `setAlarm()` promise resolves (through the async op layer). Invariant:
   *acked arm ⟹ covered entry*, with no tick lag. The flusher's periodic
   reconcile remains as repair (e.g. a PUT raced a concurrent loosen), and
   the fail-closed hibernation gate is unchanged.
2. **Replication-gated entry deletion.** An entry is deleted only when the
   Litestream replicated position covers the commit that consumed or
   loosened the alarm (v0.5.15 control socket: `POST /sync {wait:true}`
   returns `replicated_txid`; TXID order is commit order — see
   [`litestream-sync-gate.md`](../litestream-sync-gate.md)). Deleting on a
   merely local commit is a latent lost wake today: die after the delete
   but before replication and the restored replica holds an armed alarm
   with no entry, discoverable only by the accidental full-corpus sweep.
   With the sweep gone this gate is required, not optional.
3. **Reconciliation becomes GC.** With arm ⟹ entry always true, a dead
   generation's armed alarms are all covered; `due_scan` fires them at due
   time with no activation sweep. The elected waker's dead-node pass
   reduces to: delete the generation's `node-cells/` markers in bounded
   batches (no activation, no dedupe, no per-cell futures) and retire the
   node record once its prefix is empty. On a modern bucket this makes the
   pass O(markers) DELETEs — minutes, not hours — and it exists only to
   drain historical buckets.
4. **Delete the marker index.** New processes stop writing `node-cells/`
   markers entirely: the `IndexCellMarker` effect leaves the acquisition
   machine, removing one R2 PUT (Class A op) from every cold activation.
   The streaming-retirement, cross-generation dedupe, and retry/backoff
   machinery over the index is deleted with it. The GC pass in (3) remains
   until existing buckets are drained, then can also be retired.

Lost-wake argument after the change: an entry is created before any arm is
acked and deleted only after the consuming commit is replicated, so entry
existence always covers the armed alarms in replicated truth. A missing
alarm therefore implies it was never in replicated truth — the data RPO —
which the sweep never covered either. Spurious wakes (stale-early entries,
postponed alarms, unreplicated arms) cost one activation and re-hibernate.

## What stays

- `due_scan` (O(due entries)), the advisory waker lease, boot scan, the
  owning-node heap, and the resident scheduler are unchanged.
- Activation debt (CAS won, resident route never published) remains a
  separate local invariant and does not depend on markers.
- Expired node-session records are still retired; `celld diagnose` gains
  from generations no longer accumulating index prefixes.

## Costs and open measurements

- `setAlarm()` tighten latency gains one R2 PUT (~50–100 ms). Measure the
  arm-latency distribution in the lab alarm probes; if recurring re-arm
  cost matters, batch the PUT with the fire cycle's existing entry adopt.
- Entry deletion now waits on replication (seconds under load). A stale
  entry meanwhile is one spurious wake; measure the spurious-wake rate.
- The private `wake-e2e` tooth changes mechanism: kill the owner
  immediately after an acked arm (inside the old flusher window) and
  require the fire — previously reconciliation's job, now the entry plus
  `due_scan`. The old sweep-specific ratchets (dedupe, incremental
  retirement, backoff) are replaced by GC-rate and arm-durability teeth.
- DST: WakeCore gains the arm transition and the replication-watermark
  delete gate; the reconciliation model loses per-cell activation effects.
