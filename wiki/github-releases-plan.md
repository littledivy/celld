# GitHub Releases with build attestations (plan)

Status: agreed, not started. Sequenced for just before launch so its first
real release is the launch release. See [[releases]] for the current R2
pipeline this augments.

## Goal

Distribute stable releases as GitHub Releases on `denoland/celld` with full
GitHub Actions build-provenance attestations, so anyone can run
`gh attestation verify celld-*.gz --repo denoland/celld` and get a
cryptographic answer to "who built this, from what source."

## Constraints that shaped the design

1. **Attestations are only publicly verifiable if the build runs in the
   public repo.** Provenance binds artifact → repo/workflow/commit. A private
   build attests to a repo nobody can see. So the release build moves into
   `denoland/celld` Actions.
2. **We do not ship bytes the private gate has not directly exercised.**
   Reproducible dual-builds were considered and deferred: Go/Litestream is
   trivially reproducible, but the Rust side depends on runner-image C
   toolchains (aws-lc-rs, bundled SQLite) and would block releases whenever
   images drift. Instead the private gate tests the exact publicly built
   artifacts before anything becomes visible (path B below).
3. **No speculative commits on public `main`, and no force-push as standard
   practice.** Candidates build from a scratch ref; `main` only ever
   fast-forwards to verified release commits. The current force-push-over-
   `v0.0.1` practice is pre-launch staging only. Post-launch, public history
   is an append-only chain: one commit per release, each the child of the
   previous release commit.

## Flow

1. Private gate passes on the monorepo commit (unchanged; corpus, simulator,
   Deno suites — still the only gate that can approve source).
2. Export constructs the candidate public commit (child of the public `main`
   tip), runs all leak gates, then pushes it to a scratch ref
   (`refs/heads/candidate`). Leak gates run BEFORE any public ref exists: a
   candidate must already be publication-clean; draft verification may only
   reject bytes that do not work, never bytes that should not be public.
3. Public workflow (trigger: candidate ref) builds the four native targets
   plus the pinned Litestream (pins already live in `celld/Cargo.toml`; the
   public Dockerfile already builds Litestream from them), runs
   `actions/attest-build-provenance`, and uploads binaries + `SHA256SUMS` to
   a **draft** release. Drafts are invisible without push access.
4. Private verification downloads the draft assets (authenticated) and runs
   the black-box suites against those exact bytes — `tests/cmcp/*.ts` already
   take a binary path argument — plus executable-format checks.
5. Green: fast-forward `main` to the candidate commit (normal push), push the
   `v0.0.x` tag, undraft the release. Failure: delete the draft and the
   candidate branch; `main` and tags untouched. Residue of a failed
   candidate: a public Actions run for an orphaned commit — acceptable under
   the leak-gate-first rule.

## Installer changes

- Stable path switches to GitHub release-asset URLs; `SHA256SUMS`
  verification stays (the POSIX installer cannot require the `gh` CLI;
  attestation verification is documented as optional).
- Release identity for users becomes the public tag/commit
  (`CELLD_VERSION` pinning, rollback). Accepted.
- `edge` stays on R2 unchanged (per-green-main-commit cadence cannot map to
  one-commit-per-release public history). Accepted.
- Rework `tests/install_test.sh`, `tests/releases_test.ts`,
  `tests/publish_release_test.sh` accordingly.

## Later hardening (explicitly deferred)

- Advisory reproducibility job: rebuild privately, compare checksums, report
  only. If stable in practice across releases, promote to a hard gate —
  then attested bytes are also provably the private build's bytes.
- The corpus still tests source, not shipped bytes; unchanged from today and
  structurally unfixable without shipping test seams.

## Not testable until the visibility flip

Anonymous asset downloads, public attestation verification, and the GHCR
anonymous-pull check. Everything else (~90%) can be exercised while the repo
is internal via authenticated access.
