[![Private release gate](https://github.com/denoland/celld.dev/actions/workflows/release-edge.yml/badge.svg)](https://github.com/denoland/celld.dev/actions/workflows/release-edge.yml)

# Cells

**A self-hosted Durable Objects implementation, built around one Rust binary
and an S3-compatible bucket.**

> **Status: active prototype, not yet publicly released.** The engine lives
> at `cells/` in this monorepo (MIT; `denoland/cells` is frozen — export
> design in `raw/cells-monorepo-design.md`). It executes real Wrangler
> bundles and implements a substantial Durable Objects surface; remaining
> gates are tracked in [`PLAN.md`](PLAN.md) and
> [`cmcp-roadmap.md`](cmcp-roadmap.md).

Each cell is a uniquely addressed JS/TS isolate with its own private SQLite
database, replicated to object storage. Cells hibernate when idle and wake on
request or alarm. The design is intended to permit exactly one active writer
for any given ID across the cluster, enforced at the bucket by compare-and-swap
rather than by a consensus protocol.

There is no join, seed list, or quorum. The bucket is the rendezvous,
membership list, routing table, ownership authority, and replication target.

## Current state

The prototype embeds raw `rusty_v8`, runs unmodified Wrangler uploads, and has
been exercised with Cloudflare Agents and the full Dactyl Worker. Working paths
include per-object SQLite storage, alarms — including wake-from-hibernation
via the durable bucket index and per-fleet waker ([[alarms]]) — on-demand
activation, multi-node routing, Litestream restore, hibernatable WebSockets,
streaming responses, `waitUntil`, Web Crypto, and Workers AI bindings. R2
binding emulation is deliberately out of scope ([[scope-beyond-do]]);
declared bindings load but throw on use.

`cargo test` currently includes ports of Workerd's ActorCache and ActorSqlite
storage semantics. `cargo build` and `cargo test` pass on the pinned toolchain.

This is not yet a production release. The deterministic simulator, the
conformance corpus, the installable static binary, and the release train
exist; migration tooling, the public repo export, and published
multi-region measurements remain unfinished. See [`dev-environment.md`](dev-environment.md) for the current
handoff and [`running-real-workers.md`](running-real-workers.md)
for the compatibility evidence.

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

## Private project record

| path | contents |
| --- | --- |
| [`index.md`](index.md) | catalog of the sourced, interlinked research knowledge base |
| [`DESIGN.md`](DESIGN.md) | current design and rationale |
| [`PLAN.md`](PLAN.md) | staged plan of action and numeric gates |
| [`spec-sheet.md`](spec-sheet.md) | predicted min/typ/max values and tolerances |
| [`designs/`](designs/) | candidate designs and the comparison between them |
| [`p0/`](p0/) | Stage 0 findings and falsification reports |
| [`../raw/`](../raw/) | immutable archived source documents |
| [`../tests/p0/`](../tests/p0/) | executable Stage 0 harnesses |
| [`../tests/workerd/`](../tests/workerd/) | attributed ports of upstream Durable Objects tests |
| [`../cells/`](../cells/) | the MIT engine (exported verbatim on public release) |

## How this is being built

Predictions are written down with tolerances **before** they are measured, so a
surprising result reads as falsification rather than as a number to quietly
adopt. Every stage gate in `PLAN.md` is a number, not a judgement. Findings that
contradict earlier conclusions are recorded as corrections in [`log.md`](log.md)
rather than edited away.

The spec sheet — including the misses — is intended to ship publicly. A vendor
that publishes its own failure modes is making a claim a status page cannot.

## License

MIT
