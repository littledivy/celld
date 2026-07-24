<img src="assets/cells.svg" alt="Cells" width="200">

[![CI](https://github.com/denoland/cells/actions/workflows/ci.yml/badge.svg)](https://github.com/denoland/cells/actions/workflows/ci.yml)

# Cells

**A single binary that turns N machines and one S3 bucket into a fleet of
addressable, durable, hibernating actors — the Durable Objects abstraction,
self-hosted.**

> **Status: design and validation.** No runtime is being shipped from this
> branch yet. v1 is archived in [`old-v1/`](old-v1/) for reference only.

Each cell is a uniquely addressed JS/TS isolate with its own private SQLite
database, replicated to object storage. Cells hibernate when idle and wake on
request or alarm. For any given ID the system guarantees exactly one active
writer across the cluster — enforced at the bucket by compare-and-swap, not by a
consensus protocol.

```sh
curl -fsSL https://cells.dev/install.sh | sh
celld up --bucket s3://my-bucket
```

Adding the second machine is the same two commands. There is no join, no seed
list, no quorum — the bucket is the rendezvous, the membership list and the
routing table.

## Why

Cloudflare Durable Objects proved the abstraction and developers like it. What
it lacks is somewhere else to run. Their own documentation records that objects
are evicted by vendor code pushes **1–2× per day**, non-deterministically; a
2026 incident took seven products offline across two continents without ever
publishing a root cause; and duration billing charges 128 MB × wall-clock for
every second an object is resident — including the seconds it spends merely
blocked on a model API.

Cells targets that gap: the same programming model, on machines you control,
with state in a bucket you own and can read with your own tools.

## What's in this repo

| path                                       | contents                                                                         |
| ------------------------------------------ | -------------------------------------------------------------------------------- |
| [`wiki/`](wiki/)                           | the research knowledge base — 31 interlinked pages, sourced and cross-referenced |
| [`DESIGN.md`](DESIGN.md)                   | the design and its rationale                                                     |
| [`PLAN.md`](PLAN.md)                       | staged plan of action, every stage gated on a number                             |
| [`wiki/spec-sheet.md`](wiki/spec-sheet.md) | **predicted** min/typ/max with tolerances, written before measurement            |
| [`designs/`](designs/)                     | candidate designs and the comparison that chose between them                     |
| [`raw/`](raw/)                             | archived source documents                                                        |
| [`p0/`](p0/)                               | Stage 0 validation harness — falsification before implementation                 |
| [`old-v1/`](old-v1/)                       | the v1 runtime, archived for reference                                           |

## How this is being built

Predictions are written down with tolerances **before** they are measured, so a
surprising result reads as falsification rather than as a number to quietly
adopt. Every stage gate in `PLAN.md` is a number, not a judgement. Findings that
contradict earlier conclusions are recorded as corrections in `wiki/log.md`
rather than edited away.

The spec sheet — including the misses — is intended to ship publicly. A vendor
that publishes its own failure modes is making a claim a status page cannot.

## License

MIT
