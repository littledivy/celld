[![Full private tests](https://github.com/denoland/celld.dev/actions/workflows/full-tests.yml/badge.svg)](https://github.com/denoland/celld.dev/actions/workflows/full-tests.yml)

# celld project wiki

This directory is the private design and operating record for celld: an
open-source, self-hosted Durable Objects runtime built around one Rust daemon
and an S3-compatible bucket.

The public engine lives in [`../celld/`](../celld/). It runs Wrangler bundles,
gives each Durable Object its own SQLite database, replicates it in-process to
the fleet bucket (holding writes until durable, RPO=0), and coordinates a
multi-node fleet through bucket leases and conditional writes. The bucket is the runtime authority. The closed-source
Managed Control Plane is the commercial product around that engine, but it is
not on the serving path.

## Start here

1. [`index.md`](index.md) — current state, honest limits, and the small set of
   canonical pages.
2. [`DESIGN.md`](DESIGN.md) — architecture and product rationale.
3. [`dev-environment.md`](dev-environment.md) — the current build, test, and
   release-lab loops.
4. [`first-release-roadmap.md`](first-release-roadmap.md) — remaining v0.0.1
   gates.
5. [`release-lab.md`](release-lab.md) — measured multi-node results and the
   hill-climb method.
6. The latest entries in [`log.md`](log.md) — append-only project memory.

## Repository map

| path | purpose |
| --- | --- |
| [`../celld/`](../celld/) | MIT engine exported to the public repository |
| [`../tests/`](../tests/) | private conformance, DST, process, and lab corpus |
| [`../control-plane/`](../control-plane/) | private Managed Control Plane |
| [`designs/`](designs/) | active proposals and design records |
| [`p0/`](p0/) | dated falsification reports; historical evidence |
| [`../raw/`](../raw/) | immutable source material |

Tests for the public engine intentionally live outside `celld/`. The private
corpus is the verification moat; thin public coverage is a product decision,
not missing housekeeping.

## Documentation rules

- Current pages state the modern contract. Dated reports preserve what was
  believed and measured at the time.
- `log.md` is append-only and is never compacted. Corrections are appended.
- Predictions and measurements are labeled; surprising results are recorded
  rather than normalized away.
- Prefer one canonical page plus links over repeating a chronological account.
  Command-level lab instructions belong with the executable harness.

## License

MIT
