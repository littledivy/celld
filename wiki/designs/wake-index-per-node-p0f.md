# Variant B, modelled: what the simulator said

Result of the work the wake-index-per-node design handed off (that page is
retired; this record and [wake-index-cell](wake-index-cell.md) are what
remain of the pair):
model the per-node replicated index in p0f alongside the current design and
count mechanisms. The claim under test was **~11 → ~5**, with the stated
stopping rule *"if the prototype lands above eight, this problem has an
irreducible floor and the right move is to stop shrinking it."*

**It lands at ten, and the count does not fall. Variant B is a
relocation, not a simplification.** It is a materially better relocation —
five times tighter uncovered window, three times fewer orphans, no per-tick
LIST — but the mechanism count is the test that was set, and it fails it.

(Retired: `tests/p0/p0f` was deleted 2026-07-31 after `tests/dst` subsumed it.
This experiment's conclusion stands; the `--features per_node_index` build no
longer exists. The numbers below are the record.)

## Numbers

3,000 seeds × 300 steps each, identical adversary, identical ownership core.
Variant B is graded on a **narrower** orphan exemption than the current
design (its publication window is replication lag, not a sweep tick), so
these are not like-for-like handicaps in its favour.

| | violations | handlers run | max uncovered | crash orphans |
| - | ---------- | ------------ | ------------- | ------------- |
| Current (per-cell entries) | 0 | 4,989 | 17,426 ms | 124 |
| **Variant B (publish at arm)** | **0** | **8,895** | **3,361 ms** | **43** |
| Variant B (publish at sweep) | 0 | 8,852 | 6,104 ms | 259 |

Both designs clean at 10,000 seeds / 3M schedules (baseline 16,440
handlers, max uncovered 18,967 ms, 421 orphans; variant B 29,773 handlers,
max uncovered 3,596 ms, 168 orphans). Variant B fires more
alarms in the same schedule because it recovers faster, not because it is
under more load.

**The single biggest win is publishing at the arm rather than on the
sweep** — 43 orphans versus 259, and it is affordable *only* because the
index write is a local sqlite transaction. The current design cannot do it:
its equivalent is a bucket PUT, ~$2,160/mo at 10k cells arming once a
minute. That is the real content of "lean on litestream" here.

## The mechanism count, honestly

Shared by both designs and unchanged: tier-1 resident scheduling, tier-2
heap wake, SIGTERM drain. Discovery-specific:

| current design | variant B |
| -------------- | --------- |
| entries follow truth | index row written at the arm |
| the reconcile sweep | index follows **ownership**, refreshed on activation |
| replica-verified fail-closed gate | *(deleted — see below)* |
| boot scan (LIST wake buckets) | boot restore of own index from the replica |
| tier-3 waker, LISTs every tick | node lease scan; halt must stop renewal |
| deletion only on completion | publication deleted only once the owner has published |
| entry adoption + verified flag | *(deleted — no adoption)* |
| owner-death sweep | owner-death scan, still required |
| owed-activation retry | activation debt rediscovered from the bucket |
| — | rows pruned only against the cell's current owner |
| — | row removed only once the consume is **durable** |
| **9** | **10** |

Genuinely deleted: the tier-3 polling waker, per-alarm entry objects and
their key identity, entry adoption and the `verified` flag, and the
fail-closed hibernation gate. Genuinely added: five rules governing when a
row may enter or leave a node's index. The trade is real but it is a trade.

## The two claims that did not survive

**"A wholesale-rewritten publication is not incremental, so there is no
deletion protocol and nothing to orphan."** False as stated. A publication
derived from live memory is catastrophic: a restarted node has forgotten
what it owned, and republishing that ignorance erases its own record of
still-armed alarms (seed 11). The index must be durable state maintained
incrementally — add on arm and on activation, remove on durable consume —
which is the same shape as the mechanism it replaces. What actually
improves is the *failure domain*: a local single-writer sqlite table instead
of shared bucket objects, so a stale row costs one spurious wake instead of
a lost alarm.

**"A dead node costs one object read instead of a fleet-wide scan."** Only
in the common case. A node can commit alarm truth and die before its index
row replicates — two databases, two independent syncs — leaving an alarm
durable and unlisted. Nothing in the publication can reveal that, because
the publication is what is missing. The **owner-death scan is required**
(`no_index_death_scan` violates at seed 7847) and so is a second
ownership scan on boot (`seed 161`), because a node that restarts inside
its own lease is never swept by a peer and has forgotten its own debt. The
index makes the scan *precise*, not unnecessary.

## Design rules the model forced, each from a specific failure

Every one of these was a lost alarm before it was a rule.

1. **Never prune by forgetting.** Publish from durable state, never from
   live memory (seed 11).
2. **The index follows ownership, not arming.** A node that inherits an
   armed alarm through activation must publish it, or its death hides the
   alarm (seed 62).
3. **Rows are driven repeatedly, not once.** A node that probes and finds a
   live owner — including its own not-yet-expired record — must come back
   (seeds 77, 161).
4. **Prune only against the cell's current owner's publication.** Anchoring
   on "some other node" lets two nodes each drop the row believing the
   other holds it (seed 3026), and lets a phantom row that a node has
   already pruned locally authorise deleting the one real publication
   (seed 1506).
5. **A row leaves an index only when the alarm is durably published
   elsewhere or durably consumed.** Dropping on intent loses the alarm
   whenever the consume itself is lost to the RPO window (seed 893);
   dropping because a peer holds it in RAM loses it when that peer crashes
   before replicating (seeds 13, 280).
6. **Halt must stop node-lease renewal.** Discovery is death-triggered, so
   a halted node still advertising itself as alive is invisible and its
   alarms are stranded (seed 94).

Rules 4–6 are one principle with three faces: **exactly one publication is
authoritative for a cell, and coverage may only be handed off, never
dropped.** That principle is the per-node restatement of
deletion-only-on-completion, which is the mechanism this design set out to
delete.

## Things the model changed about the *current* design too

- **The tier-2 timer was dead code in the model.** The core's tier-2 branch
  is gated on `!inflight`, and a sticky owner has a renewal outstanding
  almost every tick, so a hibernated cell only ever woke via a tier-3
  waker hint. The baseline hid this because its waker hints constantly;
  variant B deletes the waker and the alarm simply never fired (seed 7).
  Now modelled explicitly for both designs.

  **And modelling it wrong nearly disarmed a shipped safety gate — read
  this before touching tier-2 in the model.** Driving the heap from the
  cell's in-memory alarm made `no_fail_closed` produce no violation at
  20,000 seeds, because the owner woke the cell whether or not any durable
  entry existed. The runtime does not work that way: `due_cells()` iterates
  `WakeFlusher::flushed` — the entries whose writes actually landed — and
  the fail-closed gate `covered()` reads that same map, so a cell that
  hibernated without a durable entry has **no heap entry and does not
  self-wake**. Gating the modelled heap on the flushed entry restores all
  four baseline teeth. This is failure class 7 (model written from the
  design document rather than the code) caught in the act, and it is an
  argument for the model-vs-code diff process that
  [test-vacuity-2026-07-25](../history/test-vacuity-2026-07-25.md) asks for.
- **Replication was unordered.** A stall could let a consume commit before
  the arm it followed, re-arming a completed alarm forever (seed 1046);
  and per-write jitter could land index snapshots out of order. litestream
  applies LTX frames by txid, so both were artifacts. Fixed for both.
- **The early-fire check had a sampling hole.** `max_abs_skew` was sampled
  at the top of a step while the adversary mutated skew at the bottom, so a
  skew step applied on the last step before cooldown was used by `wall()`
  and never counted — reporting a legitimate skewed fire as a violation.
- **The failure model was too gentle.** Every node restarted quickly with
  its disk intact, so the *published* copy was never load-bearing and three
  of four variant-B sabotages produced no violation. Added: ephemeral disks
  (a hard crash may wipe the local index), long outages, permanent host
  loss, and replication stalls that hold truth and index back together —
  one process, one directory, one bucket.

## Teeth

| sabotage | verdict |
| -------- | ------- |
| `no_index_death_read` | violates (I6, seed 80) |
| `no_index_boot_scan` | violates (I4', seed 481) |
| `eager_index_delete` | violates (I7, seed 99) |
| `no_index_death_scan` | violates (I7, seed 7847) |
| `no_index_publish_gate` | **no violation at 15,000 seeds** |

The last is a result, not a gap, and it matches the shape of the existing
`no_entry_with_truth` note: under variant B the fail-closed hibernation
gate is redundant, because the activation-debt and owner-death scans cover
the same window. Treat it as a **candidate** for deletion rather than a
proven one — the model has one cell, and the gate may still earn its place
on cost (avoiding scans) rather than on correctness.

## What this model cannot tell you

It is a **single-cell** model, inherited from the existing simulator. It
therefore says nothing about:

- publication **size**, the sharp edge for variant A and a real question
  for B at 10k cells/node;
- **O(nodes) versus O(cells)** discovery cost — the strongest remaining
  argument for the design, and entirely analytic here, because with one
  cell "read the publication" and "scan the cells" collapse to the same
  action;
- multi-cell aggregation, and whether the per-node index stays small.

The cost case is unmeasured. What is measured is that the correctness
mechanisms do not reduce.

## Decision (2026-07-26)

**Keep the current design. Park the subsystem.** Alarm discovery is
treated as close enough to correct until other areas of the system are
further along. The floor is around ten mechanisms either way, so the
stopping rule set in the handoff has been met and there is no rewrite
pending — see
[alarm-index-convergence](../engine/alarm-index-convergence.md).

On the shelf, if this is ever reopened, in order:

1. **Publish at the arm, not on the sweep.** The one change that carried
   the entire quality result (orphans 259 → 43, uncovered 17.4 s →
   3.4 s). It needs a local durable record, not this redesign, and it is
   the cheapest available improvement to the subsystem.
2. **The two open worries in [alarms](../engine/alarms.md)** — deploy-scale cost
   of the death sweep, and backoff for `owed_activations`. Both were
   previously deferred as arguments for the rewrite; both would have
   survived it (the prototype needs the same scan), so they are now
   simply open.
3. **The model-vs-code diff process**, which this exercise made the
   highest-value item on the list — see the tier-2 finding above.

## Litestream capabilities, verified 2026-07-26

Checked hands-on against the pinned v0.5.15 binary, resolving the
"assumed, not yet confirmed" line in the litestream page (since retired —
the external backend left the engine; see
[retire-fake-litestream](retire-fake-litestream.md)):

- **Runtime add/remove works, by two independent mechanisms.** Directory
  watch auto-discovers a new database (~268 ms debounce, matching
  `replication.rs`) and drops it when the file is removed. Separately,
  `register`/`start`/`stop`/`unregister` over the control socket manage
  membership for databases anywhere, including outside the watched tree.
  `unregister` additionally *suppresses* fsnotify rediscovery, which a
  plain `rm` does not. Note that `databases`/`status` read the config and
  do **not** reflect dynamic membership — only the socket-based
  `list`/`info` do.
- **Restore latency for a 12 KB index database: p50 53.8 ms, max 56.6 ms**
  over 15 runs against local minio, with no daemon running — which also
  demonstrates the pull-based multi-reader claim end to end. About 31 ms of
  that is Go process start-up, so the restore work itself is ~22 ms.
  Real S3/R2 RTT sits on top and will dominate.
- **Two wiki claims need re-checking, and neither is settled by this.**
  `dev-environment.md` says v0.5.15 lacks the dynamic directory-watch
  membership that litestream-HEAD has; the relevant commits are ancestors
  of our pin and the behaviour demonstrably works, so that line is at least
  imprecise. More importantly, **the macOS live-sync defect did not
  reproduce**: writes made while the daemon ran synced cleanly, repeatedly.
  That was tested with the `sqlite3` CLI, not with `celld`, so it does not
  clear the defect — the fault may be specific to celld's rusqlite
  connection handling. **Do not relax the macOS fail-closed behaviour on
  the strength of it**; re-test with real `celld` first.
- macOS wart: the control socket path must be short (`sockaddr_un` limit).
  Deep per-node scratch directories will break it.
