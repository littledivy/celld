# Proposal: external consistency

## The property

> **EC — nothing the outside world can observe may depend on state that is not durable in the live
> lineage.**

Scope, deliberately narrow:

- **Reset on a failed write is in scope** (C3), though it is internal consistency rather than EC
  proper.
- **Clock skew may cost liveness, not durability.** Under skew a stale owner must become unable to
  acknowledge or emit; it must never emit something the fleet then loses.

## Why it fails today

1. **Egress is not gated.** The gate holds the response and hibernatable WebSocket frames.
   `op_fetch` consults no write position at all, nor do service bindings, DO RPC, outbound
   WebSockets, or the R2/AI bindings. Reproduced in `repro/repro.sh`: celld returned 500 for an
   unprovable write and the outbound charge had already left.

2. **"Durable" is scoped to the writer's own epoch prefix, not the live lineage.** Under split brain
   the proof _succeeds_ — the write really is in `e<old>/` — so the gate opens legitimately and the
   prefix is orphaned afterwards. Nothing fails locally, so no failure handling helps.

## The changes

### C1. Confirm ownership after the durability proof, before revealing anything

After the replica proves position P durable under `cells/<cell>/ltx/e<epoch>/`, **GET
`cells/<cell>/own.json`** and require it still names this node at this epoch. If it does not, reveal
nothing.

That is the whole change. No schema change, no extra write, one GET.

**Why a read is enough.** If `own.json` still names us, no takeover linearised before that read. The
LTX was uploaded _before_ the read. So any takeover that linearises later restores from
`highest_nonempty_epoch`, which is at least our epoch, and our epoch's prefix already contains P.
Inductively, every later lineage descends from a state containing P.

**Why a position in `own.json` is _not_ needed.** An earlier draft of this proposal had the record
carry the durable position and made the proof a CAS on it. That was over-built. The CAS buys
serialisation, but EC does not need the proof serialised against the takeover — it only needs to
know that no takeover had happened _yet_, which a linearizable read gives. The position adds a write
to the per-cell object on every proof, contends with the takeover's own CAS, and buys nothing the
read does not. (It would be defence in depth for a future owner to cross-check what it restored — a
separate concern, and `epoch_replicated` already fills that role.)

**Content only counts under your own epoch.** `Revealable` is `prefix[my_epoch]`, never anything
merely restored. Until this node's first sync its prefix is empty and nothing is revealable. TLC
insisted on this: with an inherited baseline, a node activated at epoch 3, acknowledged a write, and
crashed before syncing — and a late sync from a stale epoch 2 then outranked epoch 1 and lost the
acknowledged write.

### C2. Every egress path awaits that proof

One helper — sample the position, take a durability ticket, await it — at each egress boundary:

| site                                                    | before  | after C2                                |
| ------------------------------------------------------- | ------- | --------------------------------------- |
| `op_fetch`                                              | ungated | **gated**                               |
| AI binding                                              | ungated | **gated** — it calls the global `fetch` |
| `SVC_CALL_TX` / `SVC_RPC_TX` (service bindings)         | ungated | **gated**                               |
| `RPC_CALL_TX` / `DO_CALL_TX` (cell-to-cell)             | ungated | **gated**                               |
| self-opened WS frames (`ws_emit`)                       | ungated | **gated**                               |
| response, hibernatable WS frames, co-hosted DO dispatch | gated   | gated                                   |

The four channel ops needed the `send` moved _inside_ the gated future: they dispatch the moment
`send` is called, so gating anywhere after it would let the effect leave while the caller waited for
an answer that no longer decided anything.

The WebSocket path could not await, because `ws.send()` is synchronous. Frames are queued instead
and flushed when the durability ticket resolves, which is also why the deadlock that
`ws_gate_may_hold` documents does not apply: releasing on the ticket does not wait for the handler
to return, so a handler awaiting a reply to a held frame still makes progress. Later frames join the
queue rather than overtaking it, so per-socket order is preserved.

Two corrections to an earlier draft of this table. **R2 is not an egress path at all** —
`__makeR2Bucket` throws from every method, so celld has no R2. And the **AI binding needed no
separate work**, because it goes through the global `fetch`.

The remaining three are cell-to-cell or cell-to-fleet rather than third-party. The callee holds its
own response until its own writes are durable; what is missing is holding the _caller's_ pending
write before the call leaves, so a cell can tell another cell something it later loses. That is the
same class of defect, with the blast radius inside the fleet rather than outside it.

The mechanism exists and ships today: `GateReq` samples the position, sends a ticket, awaits a
oneshot inside `asyncrt::enqueue`; `dispatch_gate` services it; `sync_loop` is an independent
`tokio::spawn` that replicates without the isolate. The ticket resolves off the isolate thread,
which is why this does not deadlock — the hazard `ws_gate_may_hold` documents is specific to the
WebSocket _capture_ model, where frames are released only after the handler returns.

Held effects must join `fence()`'s existing drain, as `gated_writes` does today: fencing discards
held egress, never releases it.

### C3. A failed durability proof resets the cell

Today a failed proof releases the response as an error and leaves the cell `Resident` with the
unreplicated write still in memory and in local SQLite, so the next read serves a write the caller
was told had failed (`repro/readback.sh`: 500, then `{"charged":"yes"}` from the same live node).

The runtime is torn down and no local snapshot is preserved, so the next activation restores from
the bucket. It is a stop, not a truncation — right after activation this epoch's prefix is empty,
and a failed proof does not invalidate the database that was restored into it.

**The property is narrower than it first looks.** A failed proof means _indeterminate_, not
_definitely not durable_: a timed-out sync can still land, and then serving the write is correct.
What must not happen is a node continuing to serve, out of its own unreplicated memory, a write it
told the caller had failed and which no lineage holds. TLC forced this distinction — the stronger
reading is violated by an in-flight sync landing after the reset, which is legitimate behaviour.

## Verification

`CelldPersistence.tla`, constants `VerifyOwnershipBeforeReveal` (C1), `GatedChannels` (C2) and
`ResetOnFailedProof` (C3). `BreakMutualExclusion` models split brain.

`GatedChannels` is a _set_, and the spec quantifies over `Channels` rather than testing a single
flag, so adding a channel later without gating it fails the check. Each one is load-bearing:
omitting `ws_self` violates `EscapedIsDurable`, omitting `cellrpc` violates `EscapedSurvives`.

| configuration                   | result                                          |
| ------------------------------- | ----------------------------------------------- |
| shipped                         | `EscapedSurvives`, `FailedIsNotServed` violated |
| C1+C2+C3, mutual exclusion held | no error                                        |
| C2 only, split brain            | `EscapedIsDurable` violated                     |
| C1 only, split brain            | `EscapedIsDurable` violated                     |
| **C1+C2+C3, split brain**       | **no error**                                    |

C1 and C2 are each load-bearing for EC, and together they hold EC and durability even when mutual
exclusion does not. C3 carries `FailedIsNotServed` independently.

## What `BreakMutualExclusion` corresponds to in the implementation

It relaxes one precondition: a node may activate a cell while another node is still resident.
Everything else stays — the claimant still takes `own.epoch + 1`, still CASes `own.json`, and epoch
uniqueness still holds (verified separately as `EpochUniqueOwner` in `CelldLease.tla`).

So it models exactly what `repro/splitbrain.sh` produces on real nodes: B reads `own.json`, reads
A's node lease, judges it expired, takes the cell at epoch+1 and serves — while A is still serving
at its epoch because A's own fence timer has not fired. It is _not_ modelling two nodes at the same
epoch; that cannot happen.

Reachable today via clock skew (demonstrated: intermittent at 8s, deterministic at 11s+, against the
default 10s TTL). Two further paths are untested but follow from the same code: `Instant` is
`CLOCK_MONOTONIC`, which does not advance across system suspend, so a suspended VM's fence timer
fires late; and a blocked runtime delays fence delivery.

## What this costs

- **One GET per durability proof**, on the path that already waits for replication.
- **Latency on egress.** An outbound `fetch` after a write now waits for replication. That is the
  promise being bought; an `allowUnconfirmed`-style opt-out is the natural escape hatch.
- **Liveness under skew.** A stale owner's ownership check fails, so it stops acknowledging and
  stops emitting. Requests fail rather than lie.

## What this does not buy

With split brain, `ResidentHasAcked` — "the live owner holds every acknowledged write" — still
fails, and no gate can fix it: two live instances means a client writing through A and reading
through B sees its acknowledged write missing.

So under skew this preserves **durability** and **external consistency**, and does not preserve
**single-copy read semantics**. That needs mutual exclusion, which needs the clock dependency
removed (`repro/splitbrain.sh`) — a separate change, not in this proposal.

## Deliberately unchanged

- **Clock skew.** EC holds without it.
- **Epoch-prefix GC.** Unrelated; still open.
