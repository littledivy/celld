# Wake index published per node

> **Status: MODELLED AND DECLINED. Not pending work.** Kept as the
> evaluated alternative and for its reasoning; do not pick it up as a
> task. Results: [wake-index-per-node-p0f](wake-index-per-node-p0f.md).
>
> Mechanism count lands at **ten, not five** — the stopping rule this
> page itself set ("above eight, stop shrinking it") has been met. Two
> claims below are now known to be false: that a wholesale-rewritten
> publication needs no deletion protocol, and that a dead node costs one
> object read instead of a scan. Quality genuinely improves (5x tighter
> uncovered window, 3x fewer orphans), and **the change that carried that
> result is publishing at the arm rather than on the sweep** — which
> needs a local durable record, not this redesign. That one idea is on
> the shelf in [alarm-index-convergence](../alarm-index-convergence.md);
> everything else here is history.

Status: evaluated 2026-07-26 and declined. Sibling of
[wake-index-cell](wake-index-cell.md); both were candidates to replace the
per-cell bucket entries described in [alarms](../alarms.md).

The topology in one line: **every node publishes what it owns and what is
armed; nobody coordinates; a dead node's publication is read by whoever
notices it died.**

Two variants differ only in the medium. Names, so we stop saying "the
litestream one":

- **Variant A — published object.** `nodes/<node>/alarms.json`, a bucket
  object rewritten by the sweep.
- **Variant B — replicated index.** `alarms.sqlite` per node, carried by
  the litestream directory the node already replicates, read by other
  nodes straight from the bucket. **This is the preferred variant** and
  the one to explore first; it is what "leaning on litestream 0.5
  multi-reader" refers to.

The topology is the interesting part and is shared by both.

## Why this shape at all

Every mechanism the current design has accumulated — entry adoption, the
`verified` flag, minute-bucket key identity, deletion-only-on-completion,
the owner-death sweep, owed-activation retry — exists to keep a **set of
individually maintained objects** consistent with truth. That is not an
alarm problem, it is an incremental-index problem, and incremental
indexes are where this class of bug lives.

A per-node publication is not incremental. It is **rewritten wholesale**,
so there is no deletion protocol, and therefore nothing to orphan. If a
publication is stale it is stale as a whole, and the next sweep corrects
it. That single property is what deletes adoption, the verified flag, and
the entry-deletion rules — not as fixes, but as concepts that stop
existing.

It also needs no leader, no election, no new cell type, and — critically
— **no re-entrancy surface**, because nothing calls into a cell to
maintain it. Re-entrancy is the mode that killed v1's velocity
([wake-index-cell](wake-index-cell.md), mode 4) and the one shape that
design could not avoid by construction.

## Variant A — a bucket object per node

`nodes/<node>/alarms.json`: the cells this node owns whose alarms are
beyond the stay-resident threshold, with their due times. Rewritten by
the existing 5 s sweep, only when the set changes.

- Cost: one PUT per node per changed tick. At a 5 s sweep that is at most
  ~17k PUT/node-month ≈ $0.09/node-month, and far less in practice since
  most ticks change nothing.
- Discovery: the waker already LISTs `nodes/` to find lapsed leases; on a
  dead node it reads one object and learns exactly which cells to wake.
- Simplicity: no new storage machinery whatsoever.

The sharp edge is **size**. A node holding 10k hibernated armed cells
would rewrite a ~500 KB object every time the set changed. The bound is
that only cells past the stay-resident threshold appear — the ones that
actually hibernate — which should be a minority, but "should be" is
doing real work in that sentence and depends on workload shape.

## Variant B — a SQLite database on the litestream path

ry, 2026-07-26: *"the alarm index is a special sqlite database, managed
by litestream, that multiple nodes look at."*

Same topology; the node writes `alarms.sqlite` locally and litestream
replicates it. Verified against the pinned v0.5.15 binary:

- `litestream ltx DB_PATH|REPLICA_URL` lists available LTX files, and
  `litestream restore [-txid TXID] REPLICA_URL` materialises a database
  **directly from the bucket**. Both accept a replica URL, so **any node
  can read any node's index without talking to its writer.** That is the
  multi-reader primitive this variant needs.
- There is **no follow/subscribe command**. Multi-reader here means pull,
  not push. That is sufficient, because reads are death-triggered (below)
  rather than continuous.

What it buys over variant A:

- **Writes are local SQLite transactions** — atomic, no partial states,
  no hand-rolled encoding, and no size cliff as the set grows.
- **Readers get SQL** instead of parsing objects.
- **Discoverability moves onto the same replication mechanism as truth.**
  Be precise about what this does and does not mean: the cell's alarm row
  and the node's index row are still two databases, so a crash can still
  lose one and keep the other — it remains a dual write. What changes is
  that both are lost the *same way*, in windows of the same kind and
  magnitude, recovered by the same path, instead of alarm truth having an
  RPO window while discoverability has a separate and differently-shaped
  sweep window. One kind of reasoning instead of two.

### A correction to the earlier analysis

[alarm-index-convergence](../alarm-index-convergence.md) flagged "a
second litestream stream per node" as the risk to measure before
committing to a per-node index database. **That objection was mine and
it was overstated.** The wiki's own position is a litestream binary per
NODE with *directory* replication ([litestream-05](../litestream-05.md)),
so an index database is **one more database in a directory already being
watched**, not a new process or stream. The genuine known risk is per-DB
idle cost (upstream #1210/#1171, called out at 10k cells/node), against
which one extra small database per node is a rounding error — but that
is a measurement, not an assumption.

## Steady-state cost is zero

Both variants compose with the death-driven trigger already shipped:

- A **live** node fires its own alarms from the tier-2 heap. Its
  publication is never read.
- Only when a node's lease lapses does anyone read its publication.

So the read cost in a healthy fleet is **nothing** — no polling, no
per-tick LIST of a wake prefix. This retires today's flat
~$0.44/fleet-month waker poll, and retires the O(all cells) LIST-plus-GET
burst that the owner-death sweep currently performs (recorded as an open
worry in [alarms](../alarms.md)): a dead node costs one object read, or
one small restore, instead of a fleet-wide scan.

## Scored against v1's failure modes

Using the same five as [wake-index-cell](wake-index-cell.md):

| v1 mode | per-node publication |
| ------- | -------------------- |
| Bespoke system-cell ownership machinery | **avoided** — no system cell exists |
| Leader election and write forwarding | **avoided outright** — each node writes only its own publication, so there is no contention, no election, and no cross-node write path at all |
| Polling the index | **avoided** — reads are death-triggered, steady state is zero |
| Re-entrancy deadlock | **avoided by construction** — nothing calls into a cell to maintain the index |
| Shared fate | **avoided** — the blast radius is one node's own cells, not the fleet |

This is the honest reason to prefer this shape over the index cell: it
avoids **all five**, where the index cell avoids three, inherits the
write path, and must actively design against re-entrancy.

## What it does not fix

The publish window. A node that arms an alarm and dies before its next
publication (variant A) or before that write replicates (variant B)
leaves an alarm that is durable but not discoverable. This is the same
window the current design has, and the backstop is the same: the
owner-death sweep scans that node's cells and rebuilds from truth. The
sweep is therefore **not deleted** by this design — it is demoted from
the primary recovery path to the rebuild path, and must stay tested
rather than theoretical.

Variant B narrows the window to replication lag rather than the sweep
interval, which is the strongest argument for it over variant A.

## Comparison of the four candidates

| | mechanisms | leader | re-entrancy risk | steady-state read cost |
| - | ---------- | ------ | ---------------- | ---------------------- |
| Current (per-cell entries) | ~11 | no | none | LIST per waker tick |
| Index cell | ~5 | per-cell owner | **yes, must design against** | none (self-alarming) |
| Per-node object (A) | ~5 | no | none | none |
| Per-node database (B) | ~5 | no | none | none |

## What to verify before believing it

1. **Prototype in p0f alongside the current design** and count mechanisms
   and invariants. If it lands above eight, this problem has an
   irreducible floor and the right move is to stop shrinking it.
2. **Publication size** (variant A) or **marginal idle cost of one more
   database per node** (variant B, upstream #1210/#1171).
3. **Runtime add/remove of a database** from the watched directory —
   `register`/`start`/`stop` suggest this is supported; confirm.
4. **Restore latency** for a kilobyte-scale index database.
5. **Degradation direction**: if a node cannot publish, its cells must
   fail closed and stay resident, never hibernate uncovered. Assert it.
6. **macOS**: the live-sync defect ([litestream-05](../litestream-05.md))
   applies to variant B's index exactly as it applies to cell state, so
   discovery fails closed on macOS. Consistent with existing behaviour,
   but it means variant B cannot be developed against on a Mac without
   the same caveat that already governs hibernation.

## Picking this up (handoff, 2026-07-26) — COMPLETED, DO NOT REDO

> This handoff was executed on the day it was written. Everything below
> was the instruction; [wake-index-per-node-p0f](wake-index-per-node-p0f.md)
> is the answer. Two of its directions are now explicitly reversed: the
> two open worries in [alarms](../alarms.md) are **no longer parked**
> (they would have survived the rewrite, so they are just open items),
> and "do not patch the current design" no longer applies now that the
> current design is the one being kept. Left intact below as the record
> of what was asked.

For the agent taking this further. Read in this order:
[litestream](../litestream.md) for the contract and the *verified*
capabilities, [alarm-index-convergence](../alarm-index-convergence.md)
for why this problem is the one that has not converged, and
[wake-index-cell](wake-index-cell.md) for the v1 archaeology — that
design was tried in 2025 and the failure modes are specific.

**Do this first, before writing runtime code.** The house method now
works and is worth using: p0f is faithful (the entry write happens on the
sweep, not atomically with the arm), its gate exits non-zero on
violations, and four sabotage features must each still produce a
violation. Model variant B alongside the current design and compare
*mechanism count and invariant count*. The claim to test is ~11 → ~5. If
the prototype lands above eight, this problem has an irreducible floor
and the right move is to stop shrinking it and go work the open findings
in [audit-2026-07-25](../audit-2026-07-25.md) instead.

**State of the ground you are building on.** The owner-death sweep and
the activation-debt retry shipped 2026-07-26 (`ownership::dead_nodes`,
`ownership::cells_owned_by`, `Ctx::owed_activations`) and are verified in
both directions by `wake-e2e.sh` phase 5 on Linux. This design does not
delete them — it demotes the sweep from the primary recovery path to the
rebuild path. Two open worries against the current implementation are
recorded in [alarms](../alarms.md): the sweep's burst cost at deploy
scale is unmeasured, and `owed_activations` retries forever with no
backoff. **Both are arguments for this design**, and both would be
retired by it, so do not spend effort fixing them until this question is
settled.

**Things to confirm early, because they are load-bearing and cheap to
check:** that a database can join and leave the watched directory at
runtime (`register`/`start`/`stop`); the marginal idle cost of one more
database per node (upstream #1210/#1171); and restore latency for a
kilobyte-scale index. If any of those goes badly, variant A is the
fallback and loses little.

**What not to do:** do not patch the current per-cell entry design again.
It has taken a new mechanism every time anyone has looked at it,
including twice in one week. If a hole appears before this question is
settled, that is evidence for the rewrite, not a reason to patch.
