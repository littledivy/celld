# Release process

**Summary.** Stable releases are attested GitHub Releases on
`denoland/celld`, built by that repository's own GitHub Actions from the
exported public source, verified privately against the exact bytes before
publication, and installed by the POSIX installer at
`https://celld.dev/install.sh`. There are no channels: `main` in the public
repository is an append-only chain of one commit per release, and the
newest published release is what the installer selects. Anything sharper —
an internal build, a lab candidate — we build ourselves from source.

The R2 channel pipeline (edge/stable pointers, per-commit artifact uploads)
was retired on 2026-07-30; existing R2 objects remain for the release lab's
frozen run contracts but nothing new is published there. The design record
for the current flow is [[releases]].

## Contract

- Source is releasable only after the private battery passes on the exact
  monorepo commit: `.github/workflows/ci.yml` (fast tier, every push and
  PR) and `.github/workflows/full-tests.yml` (hidden conformance corpus,
  deep simulation, real minio+litestream alarm e2e — runs on `main`
  pushes touching `celld/`, `tests/`, or the Deno task wiring; docs-only
  commits skip it, and it can be dispatched manually before staging).
- The candidate public commit passes the deterministic leak gate BEFORE any
  public ref exists. Draft verification may only reject bytes that do not
  work, never bytes that should not be public.
- Shipped bytes are directly exercised: the promote step downloads the
  draft's assets and runs the black-box cmcp suites against the exact
  binaries before anything becomes visible.
- Public `main` only ever fast-forwards, to the verified release commit.
  Force-push is break-glass retraction only, and the leak gate — not
  force-push — is the real protection, because GitHub caches unreachable
  objects. **Pre-announcement exception:** the repository has been public
  since 2026-07-30 but is unannounced; until the announcement, refreshes of
  v0.0.1 continue to force-push a single synthetic root commit over `main`
  (and move the tag), keeping the repository at exactly one commit. The
  append-only chain and release immutability begin at the announcement.
- Release identity is the public tag (`v0.0.1`); `celld/crates/celld/Cargo.toml`
  is the version's source of truth. The tag→private-SHA mapping is recorded in
  [[log]] after a successful publication only.
- The release commit is SSH-signed so GitHub shows it **Verified**. This
  is separate from the binary attestations (the stronger guarantee).
  `release.sh stage` signs with `~/.ssh/id_rsa.pub` by default (override
  with `CELLD_RELEASE_SIGNING_KEY`, or set it empty to skip). One-time
  account setup: that key's public half is registered as a **signing** key
  (Settings → SSH and GPG keys → New SSH key → key type *Signing*) on the
  account owning committer email `ry@tinyclouds.org`, and that email is
  verified on the account. When the key is absent, staging warns rather
  than fails.

## Launch sequence

1. ~~Flip repository visibility to public; flip the GHCR package too.~~
   Done 2026-07-30. Attestations attach from the first post-flip cycle.
2. Final verified release cycle, then verify end to end: anonymous
   `curl celld.dev/install.sh | sh`, `gh attestation verify` on a
   downloaded asset, anonymous `docker pull`.
3. Enable **release immutability** in the public repo settings after the
   last v0.0.1 refresh. Everything mutable in this flow happens in the
   draft phase, so immutability is compatible by construction; from then
   on, published releases and their tags are frozen, later releases bump
   the version, and retraction requires an admin visibly disabling the
   setting — the audit trail is the point.
4. Announce. Discovery starts here, nothing before it.

## Closing public issues

Issues filed at `denoland/celld` stay open until the release that carries
their fix, because an issue is only fixed for a user once the fix is in a
release they can install. A merged patch is not a fix they have.

Close them **explicitly at release time**, from the public repo, with a
comment naming the version:

```sh
gh issue close 126 --repo denoland/celld \
  --comment "Fixed in v0.1.1: serializeAttachment now uses structured clone."
```

Do not put `Closes denoland/celld#126` in a commit to this repository. It may
well fire — GitHub keys cross-repository closing on the pusher's permissions
in the target repo, not on repository visibility — and that is the problem,
not the safeguard. The public issue would carry a timeline event pointing at
a commit in this private repository, which every outside reader sees as an
inaccessible reference. "Closed via <unreadable>" is a worse answer to
someone who filed a bug than a sentence naming the release.

Work done ahead of a release references the issue as plain text
(`denoland/celld#126`), with no closing keyword, so an intermediate commit
can neither close it early nor leak a private link.

## Flow

`scripts/release.sh` drives it:

1. `release.sh stage` — exports `HEAD:celld` as a synthetic commit whose
   parent is the current public `main` tip, runs the leak greps, drafts the
   release notes (`release-notes.sh`), and force-pushes the scratch
   `candidate` ref for review. Force here is fine: the ref is invisible
   staging. The subject is the tag; the body is the notes, gated by the
   same leak greps. `CELLD_RELEASE_BODY=file` supplies notes instead of
   drafting them. Co-authors are derived from who actually touched
   `celld/` since the last release, so a solo release carries none.
2. The public repository's `Release` workflow (trigger: `candidate`
   push) builds `celld` for the three native targets (Linux x86-64/ARM64,
   macOS Apple Silicon — Apple x86 was dropped 2026-07-30: slowest runner,
   no users) on GitHub-hosted runners, runs
   `actions/attest-build-provenance` (skipped automatically while the
   repository is not public), and uploads the binaries to a **draft**
   release named from the Cargo version. Drafts are invisible without push
   access; a rerun replaces the draft.
3. `release.sh promote` — downloads the draft assets, unpacks the host
   target's binary, runs `tests/runtime/assets_runtime.ts`,
   `runtime_modes.ts`, and `native_deploy.ts` against the exact release
   binary, publishes the release, fast-forwards public `main` to the
   candidate commit, and deletes the candidate ref. Publishing fires the
   same Release workflow's container phase: GHCR images built from the
   tagged commit, with the same provenance attestation. Candidate pushes
   already smoke-build the container's test stage, so a Dockerfile break
   cannot first appear after publication. Release assets are deliberately minimal —
   the three binaries alone; licensing text lives in the repository, and
   the release body is the release commit's message. (Accepted risks,
   decided 2026-07-30: no license or third-party-notice files ship in the
   release assets — the V8/ICU binary-notice obligation is covered only by
   the repo's LICENSE being adjacent, with `ops/third-party-notices.md` as
   the private inventory — and no SHA256SUMS: integrity is the attestation
   plus GitHub's immutable per-asset digests, with gzip's CRC catching
   corruption; a same-origin checksum file defended nothing.)
4. `release.sh abandon` — deletes the draft and the candidate ref; public
   `main` and tags are untouched. Residue of an abandoned candidate is one
   public Actions run for an orphaned commit, acceptable under the
   leak-gate-first rule.

## Installer behavior

`landing/public/install.sh` is POSIX shell, served at
`https://celld.dev/install.sh`. It resolves the newest release tag from
GitHub's `releases/latest/download` redirect, then fetches the binary from
that exact release so a concurrent publication cannot mix versions. It
stages a complete immutable directory under
`~/.local/lib/celld/releases/<tag>`, and atomically switches the single
`current` pointer the entrypoint resolves through. It never executes the
installed binary. Litestream and esbuild are ordinary external `PATH`
dependencies; the daemon verifies Litestream at boot.

```sh
curl -fsSL https://celld.dev/install.sh | sh                        # newest
curl -fsSL https://celld.dev/install.sh | CELLD_VERSION=v0.0.1 sh   # pinned
```

Rerunning with a previous tag is a rollback. Retained releases
installed by the retired R2 flow (40-hex ids) keep launching through the
entrypoints. Anyone can verify provenance of a downloaded asset once the
repository is public:

```sh
gh attestation verify celld-aarch64-apple-darwin.gz --repo denoland/celld
```

The installer itself relies on TLS and gzip's CRC — it cannot require the
`gh` CLI.

## Failure semantics

- A failed private battery publishes nothing: staging is manual and comes
  after green CI on the exact commit.
- A failed public build leaves at most a draft; `abandon` clears it.
- A failed promote-time verification leaves the draft unpublished and
  public `main` unmoved.
- Re-running the build workflow for the same version replaces the draft
  wholesale; published releases are never rebuilt, and the workflow
  refuses to touch a published tag — bump the version instead.
- GitHub release assets under an internal repository are not anonymously
  downloadable; end-to-end installer verification against real URLs is
  only possible after the visibility flip.

## Local verification

```sh
deno task check
deno task test          # includes tests/install_test.sh
bash -n scripts/release.sh
sh -n landing/public/install.sh landing/public/uninstall.sh
```
