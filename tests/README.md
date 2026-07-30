# Private runtime verification

This directory owns CMCP's executable private runtime verification assets.

- `workerd-tests/` contains the Workerd-derived Durable Object conformance corpus.
- `p0/` contains the deterministic simulator and falsification harnesses.
- `cmcp/` contains black-box managed/standalone runtime-mode and outage tests.
- `../wiki/` contains their design, coverage, and results writing.
- `../raw/` contains the wiki's immutable source material.

The Cells engine remains independently buildable and testable. Its `celld_internal_tests` cfg
(enabled by this repository's runner via `RUSTFLAGS="--cfg celld_internal_tests"`, never by a public
Cargo feature) contains no private test source; it only allows this repository to inject test
modules at compile time through explicit environment variables.

Run against the in-repo `celld/` engine by default:

```console
deno task test:runtime
deno task test:sim
deno task test:private
```

Set `CELLD_REPO` to test another checkout. Private CI should check out the desired public celld
revision beside this repository and set that variable.

The Workerd-derived files retain Apache-2.0 SPDX headers and upstream provenance. They are not
maintained or endorsed by Cloudflare.
