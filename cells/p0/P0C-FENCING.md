# P0-C: split-brain and fencing — measured

The single-writer guarantee is the product. These two tests ask whether it
actually holds on the chosen storage engine, and what enforces it.

Host and setup as [`RESULTS.md`](RESULTS.md). litestream 0.5.15, MinIO.

---

## Finding 1 — litestream's native lease is **dead code in the daemon**

[`../wiki/design-a-runtime.md`](../wiki/design-a-runtime.md) states that
"litestream's own native lease (v0.5.8+) guards the destination as a second,
independent layer. A zombie node's writes land in a dead prefix **AND** lose the
replica lease."

**The second half is false.** In v0.5.15:

- `Leaser` is referenced only by `leaser.go`, `s3/leaser.go`, and
  `s3/leaser_test.go`.
- `NewLeaser()` is called **only from its own test file**.
- Nothing in `replica.go`, `db.go`, or `cmd/` constructs one, and there is **no
  YAML key** to enable it.
- `DefaultLeasePath = "lock.json"` exists but the daemon never writes it.

The lease is a library API that the `replicate` command does not use. **There is
no second layer.** Epoch-in-prefix is the _only_ fencing mechanism, so it must
be implemented correctly — there is no backstop underneath it.

Corrected in [`../wiki/design-a-runtime.md`](../wiki/design-a-runtime.md) and
[`../wiki/litestream-05.md`](../wiki/litestream-05.md).

---

## Finding 2 — without fencing, split-brain loses committed data **silently**

Two nodes, each with a local copy of the same cell, both replicating to the
**same bucket prefix** — the naive configuration:

|                            | result                                                                                          |
| -------------------------- | ----------------------------------------------------------------------------------------------- |
| Did either process refuse? | **No.** Zero errors, zero lease conflicts in either log                                         |
| Bucket state               | both writers' LTX interleaved in one chain, TXIDs out of order (`…005` written _before_ `…004`) |
| Restore result             | **10 rows — all from B, none from A**                                                           |
| A's 10 committed writes    | **silently lost**                                                                               |
| `PRAGMA integrity_check`   | **ok**                                                                                          |

The database is not detectably corrupt. It is silently, confidently wrong. This
is the exact failure mode
[`../wiki/regional-pinning.md`](../wiki/regional-pinning.md) warns about for
cross-region acquisition, reproduced locally in two minutes.

---

## Finding 3 — epoch-in-prefix fencing **works**

Same scenario, but ownership carries an epoch and the replica path embeds it.
Node A owns at epoch 1 writing to `…/cell1/e1/`; ownership moves; node B
restores from `e1`, resumes at `e2`; **A keeps writing as a zombie**.

```
e1/0000/*.ltx  ×4     ← A's original chain + zombie writes, orphaned
e2/0000/*.ltx  ×3     ← B's live chain
```

Restore of the current epoch (`e2`):

| check                     | result                           |
| ------------------------- | -------------------------------- |
| total rows                | **20**                           |
| committed before takeover | **10** — nothing lost in handoff |
| written after takeover    | **10**                           |
| **ZOMBIE leakage**        | **0**                            |
| `integrity_check`         | **ok**                           |

**The zombie is fully isolated and every committed write survives the handoff.**
The design's primary mechanism is validated.

---

---

## Finding 4 — epoch fencing isolates **state**, but gives the zombie **no signal**

Re-examined the fenced node's log from Finding 3. In the entire time it was
writing to a dead epoch prefix:

```
A error lines: 0
… msg="ltx file uploaded" … level=0 minTXID=…0004 maxTXID=…0004 size=383
… msg="replica sync" … txid.replica=…0004 txid.db=…0004
```

**Zero errors.** Every write _succeeds_ — it just lands somewhere nobody reads.
The zombie has no way to discover it has been fenced, because prefix isolation
means its writes never fail.

That is fine for data and **not fine for side effects**. A fenced cell keeps:

- serving requests and returning answers that will never be durable,
- firing alarms,
- making outbound calls — LLM requests, webhooks, emails, payments.

State is exactly-once. **Side effects are at-least-once for as long as the
zombie runs**, and nothing in the data path bounds that.

### The only discovery path is the lease

A fenced node learns the truth when its own **lease renewal** fails — bounded by
the TTL, ~30 s. Until then it is confidently wrong. So the exposure window for
duplicate side effects is the lease TTL, and it exists by construction rather
than by bug.

### This retroactively justifies v1's local TTL

[[v1-failure-modes]] class 2 treated v1's dual-TTL scheme as fragility that v2
demotes to a liveness hint. **That assessment was too generous to v2.** v1's
_local_ TTL existed precisely to make a node stop touching its resources before
the global TTL let anyone else in — i.e. to bound exactly this window. The
fencing epoch removes the need for it in the **data** path and removes it not at
all in the **side-effect** path.

⇒ **v2 needs a self-fence: on renewal failure, halt the isolate, stop firing
alarms, and refuse requests — without waiting to be told.** That is v1's local
TTL, reintroduced deliberately and for a reason we can now state precisely,
rather than rediscovered under incident pressure.

### Consequence for the headline claim

"Exactly-once" must be qualified in the nameplate:

> **Exactly-once state; at-least-once side effects during a fence window bounded
> by the lease TTL.**

Anything stronger requires checking ownership _before_ each externally visible
action, which costs a bucket round trip per side effect. That is a real option
for a "strict" mode and should be priced, not assumed.

## What this changes

1. **Epoch-in-prefix is load-bearing and unbacked.** It was described as one of
   two layers; it is the only one. A bug in epoch rotation produces Finding 2 —
   silent data loss that passes `integrity_check`.
2. **`celld` must never let two nodes share a replica prefix**, which makes the
   ownership record's epoch a correctness-critical field rather than an
   optimisation.
3. **This belongs in the simulator, not just a cluster test.** Both results were
   produced in minutes by hand; the state space around _concurrent_ takeover,
   partial writes during rotation, and clock skew is far larger and is only
   reachable by
   [`../wiki/deterministic-sim-testing.md`](../wiki/deterministic-sim-testing.md).

## Not yet tested

- Concurrent takeover: two nodes racing to CAS the ownership record at the same
  epoch.
- Crash during epoch rotation — killed mid-write rather than cleanly stopped.
- Whether a restore that _spans_ an epoch boundary reconstructs correctly.
- Clock skew between nodes (litestream's lease has no skew compensation — and is
  in any case unused).

## Reproducing

```sh
bash p0/p0c/split-brain.sh    # Finding 2
bash p0/p0c/epoch-fence.sh    # Finding 3
```
