# Tests

Tests are grouped by the system they exercise:

- `control-plane/` covers the closed-source Managed Control Plane and provisioner.
- `landing/` covers documentation, starters, and rendered website behavior.
- `lab/` is the ongoing standalone real-fleet harness, its workloads, and their local tests.
- `runtime/` contains black-box celld process, deployment, asset, and Litestream integration tests.
  Despite exercising both managed and standalone modes, these tests do not depend on CMCP.
- `dst/` drives celld's real coordination core under deterministic faults.
- `runtime/celld.ts` contains the additional process coverage developed with the decision-core-first
  engine. It runs as part of `deno task test:private`; `deno task test:celld` is the focused engine
  gate.
- `p0/` contains deterministic falsification and performance fixtures.
- `workerd/` contains the Workerd-derived Durable Object conformance corpus.
- `fixtures/` contains data shared by the private test suites.

`run.ts` orchestrates the private engine corpus. Its separate `real-litestream` mode drives the
pinned-replicator fault matrix against celld. `install_test.sh` verifies the public installer. The
wiki contains the design, coverage, and results writing; `raw/` contains its immutable source
material.

The Cells engine remains independently buildable and testable. Its `celld_internal_tests` cfg
(enabled by this repository's runner via `RUSTFLAGS="--cfg celld_internal_tests"`, never by a public
Cargo feature) contains no private test source; it only allows this repository to inject test
modules at compile time through explicit environment variables.

Run against the in-repo `celld/` engine by default:

```console
deno task test:runtime
deno task test:private
```

Set `CELLD_REPO` to test another checkout. Private CI should check out the desired public celld
revision beside this repository and set that variable.

The Workerd-derived files retain Apache-2.0 SPDX headers and upstream provenance. They are not
maintained or endorsed by Cloudflare.
