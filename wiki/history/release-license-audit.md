*Historical, 2026-07-29. Superseded by [releases](../release/releases.md) —
the engine is Apache-2.0 and Litestream is no longer shipped.*

# v0.0.1 release license audit

**Result, 2026-07-29.** The runtime pair and installer payload have a
permissive distribution path. The release now ships the Cells MIT license, the
license copied from the exact pinned Litestream commit, and
`third-party-notices.md` containing the rusty_v8, V8, and Unicode notices
(kept privately at `ops/third-party-notices.md`; it ships with binary
releases but is deliberately absent from the public source repo).
esbuild is an operator-installed deploy-time dependency and is not in the
release payload.

This is an engineering inventory, not legal advice. Repeat it whenever
`celld/Cargo.lock`, the Litestream pins in `celld/crates/celld/Cargo.toml`, the V8
crate, or the release payload changes.

## celld

Command:

```sh
cargo metadata --locked --format-version 1 \
  --manifest-path celld/crates/celld/Cargo.toml
```

The conservative full lock graph contains 390 name/version entries, including
build, development, target-specific, and duplicate-version packages. No entry
has missing license metadata. License-expression counts:

| entries | expression |
| ---: | --- |
| 176 | `MIT OR Apache-2.0` |
| 63 | `MIT` |
| 36 | `Apache-2.0 OR MIT` |
| 27 | `Apache-2.0` |
| 25 | `Unicode-3.0` |
| 18 | `MIT/Apache-2.0` |
| 45 | other permissive combinations |

The remaining expressions offer or require only permissive choices including
BSD-2/3-Clause, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0, BSL-1.0,
CC0-1.0, MIT-0, 0BSD, and Apache-2.0 with LLVM exception. Two `r-efi`
versions offer LGPL as one alternative; the distribution selects their
MIT/Apache option. No package requires a GPL, LGPL, AGPL, SSPL, or MPL path.

The embedded principal components were checked separately because crate
metadata alone is insufficient:

- `v8` 150.3.0 is MIT; the V8 engine it carries is BSD 3-Clause.
- `deno_core_icudata` 0.77.0 is MIT; ICU/ICU4X data carries the Unicode-3.0
  notice.
- bundled SQLite is public domain; its Rust wrappers are permissively
  licensed.

## Litestream

The public pin is Litestream v0.5.15 at
`4e3f0c0f98a8808788c721b3637b41e7f9ce4a9c`. The audit checked out that exact
commit, ran `go list -m -json all`, and ran
`go-licenses v1.6.0 csv ./cmd/litestream`.

The linked package scan contains 104 package rows:

| rows | license |
| ---: | --- |
| 54 | Apache-2.0 |
| 26 | BSD-3-Clause |
| 21 | MIT |
| 2 | BSD-2-Clause |
| 1 | manually verified BSD-3-Clause |

The scanner did not classify `modernc.org/mathutil` v1.7.1 because of its
license-file layout. Its root `LICENSE` and source headers were inspected
manually and are BSD 3-Clause. Litestream itself is Apache-2.0 and has no
`NOTICE` file at the pinned commit.

## Installer and published files

`install.sh` and `uninstall.sh` are source shell scripts with no third-party
runtime dependencies. The immutable release contains:

- eight native gzip artifacts: celld and Litestream for four targets;
- Cells `LICENSE`;
- exact pinned `LITESTREAM_LICENSE`;
- `third-party-notices.md`;
- `security.md`, `support.md`, and `limitations.md`;
- `SHA256SUMS` covering every artifact and document; and
- schema-3 `release.json` with byte length, SHA-256, and immutable URL for
  every artifact and document.

**2026-07-30 update:** the R2 pipeline above is retired. GitHub Release
assets are the three `celld` binaries alone (accepted risk recorded in
[[releases]]): litestream is no longer distributed, and the notice
obligation rests on the repository's `LICENSE` with
`ops/third-party-notices.md` as the private inventory. The lock-graph
audit method below still applies and should be repeated on dependency
changes.

The installer verifies the complete selected payload before changing its
single runtime-pair pointer. The publisher uploads `release.json` last, then
advances a channel.
