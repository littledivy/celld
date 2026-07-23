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
