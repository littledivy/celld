# Development environment

The source of truth is this monorepo. The public engine is the independently
buildable tree at `celld/`; private tests, deterministic models, release-lab
automation, research, and the Managed Control Plane remain outside it.

Read [`index.md`](../index.md), the relevant design page, and recent
`git log --oneline -- wiki/` before a broad runtime change. Old `road-crib.exe.xyz` and
manual MinIO instructions are historical; local builds, Docker candidates, and
the executable harnesses are the current loop.

## Repository contract

- Do not reference private monorepo paths from inside `celld/`.
- Tests for celld live in `tests/` and do not move into the exported engine
  without a human decision. Thin public coverage is intentional.
- Keep the `celld/` root exceptionally small. Add a top-level item only when it
  is necessary to understand, build, use, or legally distribute the daemon.
- Treat `raw/` as immutable evidence. Put synthesis in `wiki/` and executable
  verification in `tests/`.
- Preserve the ordinary request path. Exceptional cancellation, streaming, or
  fault behavior should pay for its own allocations and tasks.
- For every celld fix, ask whether the invariant can be expressed in
  `tests/dst/`. Record missing simulator effects in
  [`designs/dst.md`](../designs/dst.md) rather than writing a vacuous model.

## Local loop

Repository-wide checks:

```sh
deno task check
deno task test
deno task test:private
```

Engine-only checks:

```sh
cd celld
cargo build --locked
cargo test --workspace --locked
cargo clippy --all-targets --all-features --locked -- -D warnings
```

Deterministic distributed-system tests:

```sh
cd tests/dst
cargo test --locked
```

`test:private` builds the in-tree engine and runs the private corpus. Set
`CELLD_REPO` only when intentionally testing an out-of-tree engine checkout.
The tests that touch Litestream are the `celld-ltx` format, compactor, and
differential tests in `celld/crates/ltx`. By explicit human decision, these
public upstream-port tests live with the public LTX implementation; the celld
runtime corpus remains under `tests/`. The differential tests use a real
`litestream` binary (pinned tag v0.5.16) as their oracle. They self-skip when
the binary is absent or the wrong era; `LITESTREAM_BIN` points those tests at a
specific binary. The `LTX and S3 compatibility` job in `ci.yml` installs the
pinned release from a hash-verified tarball and sets
`CELLD_LTX_LITESTREAM_REQUIRED=1`, which turns those skips into failures — a
gate that installs an oracle and then skips every test in it is green for the
wrong reason. The engine job also runs the workspace tests, but it does not
install either external oracle. Therefore, only the compatibility job proves
the required Litestream and S3 behavior on each push. The engine itself has no
Litestream backend and reads neither `LITESTREAM_BIN` nor `CELLD_REPLICATOR`.

Avoid repository-wide formatting with a different local Rust formatter. It can
produce thousands of unrelated lines. Format touched Rust narrowly, inspect
the diff, and use strict Clippy plus the normal repository check as the gate.

## Test selection

Use the cheapest layer that actually has the required tooth:

| change | first useful checks |
| --- | --- |
| pure ownership/lease policy | engine unit test and `tests/dst/` |
| Worker or DO semantics | focused private corpus, then `test:private` |
| process lifecycle or storage fault | black-box runtime matrix |
| routing/performance | focused process test plus five-number benchmark |
| fleet scheduling or provider behavior | release lab after deterministic coverage |

A test should fail when the relevant behavior is disabled. Retries in the test
harness do not establish correctness; retry behavior belongs in the modeled or
running system.

## Docker candidate loop

The public [`../celld/Dockerfile`](../../celld/Dockerfile) is the normal way to
build a Linux lab candidate locally. BuildKit separately caches the cargo
registry, git dependencies, and Rust target artifacts.
A source-only warm build should rebuild the celld crate rather than V8 or the
complete AWS graph.

For an exact clean commit:

```sh
cd tests/lab
./fast-candidate.sh --build-only HEAD
./fast-candidate.sh HEAD
```

The second command uploads the cached image to the configured lab fleet. It
does not restart a running fleet. Stage everywhere, then roll nodes explicitly
and preserve the previous image as the rollback point. Full commands and
credential boundaries live in [`../tests/lab/README.md`](../README.md).

Fast candidates answer focused questions; they are not release artifacts. A
release claim requires the full private gate and the exact public commit/image
identity described in [`releases.md`](releases.md).

## Lab safety

Lab state and credentials live under ignored `tests/lab/.state/` files.
Parent R2 and Vultr credentials remain on the operator machine. Runtime nodes
receive only scoped temporary bucket credentials; a separate reaper VM holds
the separately scoped provider credential used by the six-hour dead-man lease.

The fleet uses Tailscale for peer reachability because celld authenticates but
does not encrypt peer HTTP. The lab has no CMCP enrollment, presence, or deploy
dependency; it exercises the standalone bucket path.

Do not destroy a useful paid fleet because an interactive step pauses briefly.
Renew the lease during active work and let the dedicated reaper enforce the
bounded unattended lifetime. Capture evidence before changing failed state.

## Runtime configuration

`celld --help` and [`../celld/docs/README.md`](../README.md) are the
authoritative current lists. Common variables are `CELLD_BUCKET`,
`S3_ENDPOINT`, the standard AWS credential chain, `CELLD_ADDR`,
`CELLD_INTERNAL_ADDR`, `CELLD_ADVERTISE`, `CELLD_NODE`, `CELLD_WATCH`,
`CELLD_ESBUILD`, `CELLD_ACTIVATIONS`, the resident hard cap,
and the RSS pressure limit.

Do not copy old `CELLS_*` spellings from dated wiki reports into new services
or tests.

## Landing changes

Record exact commits and measured results in the landing commit's message.
Keep chronological run detail there or in collected lab evidence; update
canonical pages with only the surviving contract, known-green envelope, and
honest frontier. The log entry is the commit message — never a separate
`docs(wiki)` commit. Run history through 2026-08-06 is frozen in the retired
log (`git show 1100d816:wiki/history/log.md`). Rebase on the latest `origin/main`
before landing because other agents regularly contribute to the monorepo.
