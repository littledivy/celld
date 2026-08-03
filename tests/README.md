# Tests

Tests are grouped by the system they exercise:

- `control-plane/` covers the closed-source Managed Control Plane and provisioner.
- `landing/` covers documentation, starters, and rendered website behavior.
- `lab/` is the ongoing standalone real-fleet harness, its workloads, and their local tests.
- `runtime/` contains black-box celld process, deployment, asset, and Litestream integration tests.
  Despite exercising both managed and standalone modes, these tests do not depend on CMCP.
- `dst/` drives the real coordination core under deterministic faults.
- `celld2-dst/` drives the experimental clean-sheet core. Its scripted process conformance lives in
  `runtime/celld2.ts`; both remain behind the separate `deno task test:celld2` gate. That gate also
  runs the shared Litestream-supervisor, Workerd process, managed-credential, BYO cold-restart,
  read-only SQLite-explorer, native-deploy, and Wrangler/CMCP asset workflows unchanged against
  celld2.
- `p0/` contains deterministic falsification and performance fixtures.
- `workerd/` contains the Workerd-derived Durable Object conformance corpus.
- `fixtures/` contains data shared by the private test suites.

`run.ts` orchestrates the private engine corpus. Its separate `real-litestream` mode drives the same
pinned-replicator fault matrix against both celld and celld2. `install_test.sh` verifies the public
installer. The wiki contains the design, coverage, and results writing; `raw/` contains its
immutable source material.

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
