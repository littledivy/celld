# Litestream: the contract

> **Superseded as the default (2026-08-04).** The default replicator is now
> in-process `celld-ltx` (see [[designs/rpo-zero]] and [[replication-density]]);
> Litestream is a fallback behind `CELLD_REPLICATOR=litestream`. This page
> records the Litestream contract — still accurate for the fallback backend and
> as the reference `celld-ltx` was validated against — but read "we delegate
> durability to litestream" as "we own it in-process now, with Litestream as an
> option." The macOS live-sync and control-socket details below apply only when
> the Litestream backend is selected.

What we delegate to litestream, what we deliberately keep, and what is
verified rather than assumed. Version-specific research lives in
[litestream-05](litestream-05.md); this page is the durable contract and
should be read before designing anything that touches durability,
replication, or discovery.

**The project premise in one sentence:** the hard distributed problems
belong to somebody else — durability and replication to litestream,
ownership arbitration to the bucket's compare-and-swap — and our job is
to not re-implement either ([[design-principles]] #4).

That premise is measurable and it holds where the primitive owns the hard
part: ownership 3 mechanisms and unchanged for a week, durability 1
(adopted, not designed).

**It has a tested limit, and alarm discovery is it.** Discovery was long
read as the subsystem litestream ought to absorb. A per-node replicated
index was built and modelled to find out, and it needs *more* mechanisms
than the design it would replace ([[designs/wake-index-per-node-p0f]]).
litestream will replicate an index perfectly well; what it has no opinion
about is which node is responsible for waking a cell and how that
responsibility is handed over when a node dies. That is coordination, and
it stays ours. See [[alarm-index-convergence]] for the full scoring.

## What we delegate

| concern | owner | notes |
| ------- | ----- | ----- |
| SQLite durability | litestream | per-cell database, epoch-prefixed |
| Replication to the bucket | litestream | LTX format, directory watch |
| Point-in-time restore | litestream | `restore -txid`, integrity check built in since v0.5.10 — run it always |
| Reading another node's database | litestream | `ltx` / `restore` accept a `REPLICA_URL` |

## What we keep, and why

- **Ownership and fencing.** The per-node lease and epoch fence are ours.
  litestream's own lease exists but is unwired and cannot serve as
  defence-in-depth while it stays that way ([[litestream-05]]).
- **Alarm truth.** Lives in the cell's SQLite because `setAlarm` must
  commit and roll back with the cell's transaction ([[alarms]] decision
  1). litestream replicates it; it does not own it.
- **Discovery.** Which cells have alarms due is not a durability question
  and litestream has no opinion on it. This is the one place we maintain
  our own derived state, and it is large because the problem is large —
  moving it onto litestream was tried and cost a mechanism rather than
  saving four ([[designs/wake-index-per-node-p0f]]).

## Verified capabilities (v0.5.15, pinned)

Checked against the pinned binary on 2026-07-26, not inferred from docs:

- `litestream ltx DB_PATH|REPLICA_URL` — lists available LTX files.
- `litestream restore [-txid TXID] DB_PATH|REPLICA_URL` — materialises a
  database, optionally up to a given transaction.
- **Both accept a replica URL**, so any node can read any node's
  replicated database straight from the bucket **without talking to its
  writer**. This is the multi-reader primitive behind
  [[designs/wake-index-per-node]] variant B.
- **Control socket + synchronous ack** (help/source-verified 2026-08-01,
  not yet lab-verified): with `socket: {enabled: true}` in the config, the
  daemon serves `POST /sync {path, wait: true}` (CLI `litestream sync
  -wait`), which captures WAL→LTX, blocks on the upload, and returns
  `{txid, replicated_txid}`. A sync-wait issued after a commit returns only
  once that commit is in the bucket — the primitive behind the output-gate
  design in [[litestream-sync-gate]].
- **There is no follow/subscribe command.** Multi-reader means *pull*,
  not push. Any design that wants freshness must poll `ltx` or restore on
  a trigger — which is fine when the trigger is rare (a node death)
  and wrong when it would be continuous.
- Full command surface: `databases, info, list, ltx, register, replicate,
  reset, restore, start, status, stop, sync, unregister, version`.
  `register`/`start`/`stop` suggest databases can join and leave a watched
  directory at runtime — **assumed, not yet confirmed**, and load-bearing
  for the per-node index design.

## Known defects and limits

- **macOS live-sync defect.** WAL frames are not tracked during a
  database's life; only the shutdown flush uploads. Hibernation therefore
  **fails closed on macOS** — the replica presence check refuses to
  delete local files when the bucket holds nothing for the epoch. Linux
  is unaffected. Consequence: the alarm end-to-end harness cannot run on
  a Mac, which is why it runs in CI ([[ci]]), and any future
  litestream-backed index inherits the same caveat.
- **Per-database idle cost** (upstream #1210/#1171) matters at 10k
  cells/node. This is the sharp edge for any design adding databases;
  one small index database per node should be a rounding error, but that
  is a measurement, not an assumption.
- **Pin the version.** The restore-path issue cluster means the pair
  (`celld`, `litestream`) is released together and verified together
  ([[releases]]).
- **VFS write mode: not adopted.** Open correctness bugs. Cells write
  local SQLite; litestream replicates.

## The rule this produces

Before adding a mechanism that maintains state across a failure
boundary, ask whether litestream or the bucket could hold that state
instead. If the answer is yes, the burden is on the new mechanism to
justify itself — and the mechanism count over time is the evidence to
judge it by.
