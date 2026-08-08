[![Full private tests](https://github.com/denoland/celld.dev/actions/workflows/full-tests.yml/badge.svg)](https://github.com/denoland/celld.dev/actions/workflows/full-tests.yml)

# celld project wiki

The private design and operating record for celld: an open-source
(Apache-2.0), self-hosted Durable Objects runtime built from one Rust daemon
and an S3-compatible bucket. v0.0.2 is tagged; the project is public but
unannounced.

The public engine lives in [`../celld/`](../celld/). It runs Wrangler bundles,
gives each Durable Object its own SQLite database, replicates that database
in-process to the fleet bucket as LTX and holds a write's response until it is
durable (RPO=0), and coordinates a multi-node fleet through bucket leases and
conditional writes. The bucket is the runtime authority. The closed-source
Managed Control Plane is the commercial product around the engine and is never
on the serving path.

## Start here

1. [`index.md`](index.md) — current state, honest limits, and the canonical
   page for each subject.
2. [`DESIGN.md`](DESIGN.md) — architecture and product rationale.
3. [`design-principles.md`](design-principles.md) — the review rules a change
   is held to.
4. [`release/dev-environment.md`](release/dev-environment.md) — build, test,
   and release-lab loops.
5. Recent `git log --oneline -- wiki/` — the commit history is the project
   log.

## Layout

| directory | holds |
| --- | --- |
| (root) | the four pages above |
| [`engine/`](engine/) | how the shipped runtime works, one page per subject |
| [`designs/`](designs/) | design records for shipped work and live proposals |
| [`release/`](release/) | build, CI, release machinery, lab method, measured values |
| [`launch/`](launch/) | the north star, the announcement, and outside reviews |
| [`commercial/`](commercial/) | Managed Control Plane, economics, managed storage |
| [`market/`](market/) | competitive landscape, cost thesis, product boundary |
| [`history/`](history/) | dated evidence, falsification reports, superseded records |

Repository map: [`../celld/`](../celld/) is the Apache-2.0 engine exported to
the public repository; [`../tests/`](../tests/) is the private conformance,
DST, process, and lab corpus; [`../control-plane/`](../control-plane/) is the
private Managed Control Plane; [`../raw/`](../raw/) is immutable source
material.

Tests for the public engine intentionally live outside `celld/`. The private
corpus is the verification moat; thin public coverage is a product decision,
not missing housekeeping.

## Documentation rules

- Current pages state the modern contract. Dated reports in `history/` preserve
  what was believed and measured at the time; do not silently modernize them.
  Link the current conclusion instead.
- The commit history is the chronological log. A wiki change and its log entry
  are one commit; the message body records what happened and why. The retired
  append-only log is frozen in git history: `git show 1100d816:wiki/history/log.md`.
- Predictions and measurements are labeled, and every number carries the
  conditions of its measurement. Surprising results are recorded rather than
  normalized away.
- One canonical page per subject, plus links. Command-level lab instructions
  belong with the executable harness, not here.
- A test earns its place by failing when the mechanism is removed or broken.
