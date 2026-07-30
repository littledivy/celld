# Private release process

**Summary.** Users install a prebuilt `celld` plus its pinned Litestream
sidecar; the installer never asks them to compile Rust, V8, or Go. This
private `celld.dev` monorepo is the release authority: releases build from
its `celld/` subdirectory in a single checkout, so release SHAs are
celld.dev `main` commits (opaque — nothing leaks through the channel
file). The gate tests an exact commit with the hidden Workerd-derived
corpus and deterministic simulator, builds four native runtime pairs, attaches
the public support/security/license documents, and publishes them to R2. GitHub Releases are not
required. The public-repo export creates one synthetic root commit per release
in `denoland/celld`, with leak gates and human-approved force pushes; see
`raw/cells-monorepo-design.md`. The export commit's `Co-authored-by:` trailers
are ordered by contribution value, largest first (currently Yusuke Tanaka,
then William Perron). Stable distribution is planned to move to attested
GitHub Releases; see [[github-releases-plan]].

## Contract

- A commit is releasable only after the private gate passes.
- Test source, simulator source, logs, and intermediate artifacts remain in the
  private repository and private Actions run.
- Release objects are addressed by the complete tested commit SHA and are
  immutable.
- `edge` and `stable` are the only mutable objects. They contain one complete
  commit SHA plus a newline and are updated last.
- Stable promotion reuses the already-tested bytes. It never rebuilds.
- The release commit pins the exact Litestream version and source SHA in
  `celld/Cargo.toml` package metadata; the release identifier
  therefore determines both executables.
- The `celld/` tree remains independently buildable and testable; releases
  add a private compatibility gate rather than a private runtime
  dependency.

History: until 2026-07-25 the gate tested a separate public
`denoland/celld` checkout beside this repo. The monorepo import moved that
tree to `celld/`; public history is now generated from the committed subtree.

## R2 layout

Objects use the existing `ARTIFACTS` bucket and its `public/` namespace:

```text
public/releases/<commit>/celld-aarch64-apple-darwin.gz
public/releases/<commit>/celld-x86_64-apple-darwin.gz
public/releases/<commit>/celld-aarch64-unknown-linux-gnu.gz
public/releases/<commit>/celld-x86_64-unknown-linux-gnu.gz
public/releases/<commit>/litestream-aarch64-apple-darwin.gz
public/releases/<commit>/litestream-x86_64-apple-darwin.gz
public/releases/<commit>/litestream-aarch64-unknown-linux-gnu.gz
public/releases/<commit>/litestream-x86_64-unknown-linux-gnu.gz
public/releases/<commit>/LICENSE
public/releases/<commit>/LITESTREAM_LICENSE
public/releases/<commit>/third-party-notices.md
public/releases/<commit>/security.md
public/releases/<commit>/support.md
public/releases/<commit>/limitations.md
public/releases/<commit>/SHA256SUMS
public/releases/<commit>/release.json
public/releases/channels/edge
public/releases/channels/stable
```

The Worker exposes those keys as `https://celld.dev/releases/...`.
SHA-addressed objects receive a one-year immutable cache policy. Channel
pointers receive `no-store`. `release.json` is uploaded last within a release
and acts as its completeness marker; the channel pointer is advanced only
afterward.

`release.json` records schema version, commit, publication time, URL, SHA-256,
and byte length for every runtime artifact and document. `SHA256SUMS` is what
the dependency-free POSIX installer verifies.

## Workflows

### Private release gate

`.github/workflows/release-edge.yml` runs every fifteen minutes and can
also be dispatched manually. It:

1. resolves the exact current `main` SHA of this repository;
2. stops immediately if `edge` already names that SHA;
3. checks out that one commit — the `celld/` runtime and the private
   corpus arrive together;
4. runs `deno task check`, `deno task test`, the `celld/` Rust workspace
   tests, the private conformance corpus, strict private Clippy, and the
   deterministic simulator;
5. builds `celld` and the pinned Litestream on each native Linux
   x86-64, Linux ARM64, macOS Apple Silicon, or macOS Intel runner and validates
   their executable formats without starting either daemon;
6. packages deterministic gzip envelopes, copies the exact Cells and pinned
   Litestream licenses plus the public support/security boundary, recomputes
   all checksums centrally, and writes `release.json`;
7. uploads the immutable release to R2 and advances `edge`.

Only commits already on trusted `main` enter this workflow. Do not run the
private corpus against arbitrary pull-request code: code under test can read
its filesystem and could exfiltrate the tests.

### Stable promotion

`.github/workflows/promote-release.yml` accepts an exact previously published
commit SHA. It verifies that the R2 completeness marker exists, then changes
only `public/releases/channels/stable`. Put an approval rule on the
`stable-release` GitHub environment if stable promotion should require a human
click.

### Break-glass stable promotion

If GitHub fails before creating a promotion job, do not rebuild or republish
the release. First verify that `edge`, `release.json`, `SHA256SUMS`, and every
manifest artifact resolve for the exact tested SHA. With an authenticated
Cloudflare CLI, the equivalent one-object promotion is:

```sh
printf '%s\n' '<full-tested-sha>' |
  deno task wrangler r2 object put \
    cells-cloud-deployments/public/releases/channels/stable \
    --pipe --remote --content-type text/plain --cache-control no-store --force
```

Read `https://celld.dev/releases/channels/stable` back immediately and record
the recovery in [[log]]. This path is only for failure of the promotion
orchestrator; it must never bypass a failed test, build, manifest, checksum, or
immutable-artifact check.

## GitHub configuration

Configure these secrets in the private repository:

| Name | Value |
| --- | --- |
| `R2_ENDPOINT` | Account S3 endpoint, for example `https://<account>.r2.cloudflarestorage.com` |
| `R2_ACCESS_KEY_ID` | R2 S3 API-token access key |
| `R2_SECRET_ACCESS_KEY` | R2 S3 API-token secret |

Set the optional repository variable `R2_BUCKET`; it defaults to
`cells-cloud-deployments`. Scope the R2 token to object read/write on this
bucket. The public repository receives no R2 credential and needs no permission
to the private repository.

The upload job uses the `releases` GitHub environment. Stable promotion uses
`stable-release`. Environment secrets are optional because repository secrets
work, but the environments provide a place to add deployment history,
restrictions, or approval.

## First release bootstrap

The first channel objects must exist before the new installer is deployed:

1. configure the private repository and R2 credentials;
2. run `Private release gate` and wait for it to advance `edge`;
3. inspect
   `public/releases/<sha>/release.json` and promote that SHA with
   `Promote stable release`;
4. deploy `celld.dev`, which publishes the nested release handler and updated
   `/install.sh`;
5. verify:

```sh
curl -fsSL https://celld.dev/releases/channels/stable
curl -fsSL https://celld.dev/install.sh | sh
```

The release handler retains the original single-file URL, so deploying it does
not break the already-published Linux installer.

## Installer behavior

`landing/public/install.sh` is POSIX shell and selects:

| Host | Artifact target |
| --- | --- |
| Linux x86-64 | `x86_64-unknown-linux-gnu` |
| Linux ARM64 | `aarch64-unknown-linux-gnu` |
| macOS Apple Silicon | `aarch64-apple-darwin` |
| macOS Intel | `x86_64-apple-darwin` |

The default is `stable`. Rerunning the command is how a user updates `celld`.
Operators can select the tested tip or pin an exact release:

```sh
curl -fsSL https://celld.dev/install.sh | CELLD_CHANNEL=edge sh
curl -fsSL https://celld.dev/install.sh | CELLD_VERSION=<full-commit-sha> sh
```

The installer downloads `SHA256SUMS`, the selected `celld` and Litestream
gzips, licenses, notices, security policy, support matrix, and limitations. It
verifies every file, builds a complete immutable directory under
`~/.local/lib/celld/releases/<sha>`, and atomically changes the single
`~/.local/lib/celld/current` pointer through which both entrypoints resolve.
It never executes either installed binary. Reinstalling an exact retained SHA
is a runtime-pair rollback, and a guarded uninstaller refuses to remove
unrelated entrypoints. Older immutable releases without a Litestream artifact
remain installable for compatibility. See [[installation-and-updates]] for
standalone startup and the maintainer update procedure.

## Failure semantics

- A failed private test or platform build publishes nothing.
- A failed upload cannot advance a channel.
- A partial new SHA stays unreachable because `release.json` is absent and no
  channel points to it.
- Re-publishing a SHA compares `SHA256SUMS`; different bytes fail rather than
  overwrite the release identity.
- Stable promotion fails if `release.json` does not exist.
- Release runs serialize so the fifteen-minute schedule cannot repeatedly
  cancel a long native build. Before publication, the workflow verifies that
  the tested SHA is still `main`; a stale build cannot advance `edge`.
  The next queued run then selects the newer commit.

SHA-256 currently protects against corruption and accidental mismatch while
trusting `celld.dev` and the private R2 publisher. It does not protect against
compromise of both the installer origin and release credentials. Signed
manifests with a public key embedded in the installer remain required before
unattended automatic runtime upgrades become the default.

## Local verification

```sh
deno task check
deno task test
bash -n scripts/package-release.sh scripts/publish-release.sh
sh -n landing/public/install.sh landing/public/uninstall.sh \
  tests/install_test.sh tests/publish_release_test.sh
```

`deno task test` includes all four installer target selections, runtime-pair
and document checksum verification, no-execution assertions, failed-upgrade
atomicity, exact-SHA rollback, guarded uninstall, legacy-release
compatibility, release-path validation, manifest construction, immutable R2
re-upload checks, and channel-update ordering.
