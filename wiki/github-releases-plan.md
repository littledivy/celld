# GitHub Releases with build attestations (design record)

Status: implemented 2026-07-30 and since evolved; the operating
documentation is [[releases]]. This page keeps only the decisions and
their reasons.

- **Builds run in the public repo** because attestations bind artifact →
  repo/workflow/commit; a private build attests to a repo nobody can see.
- **Shipped bytes are tested, not trusted**: candidates build from a
  scratch ref into an invisible draft; the private promote step runs the
  black-box suites against the exact downloaded bytes before publication.
  Reproducible dual-builds were considered and rejected — the Rust side
  depends on runner-image C toolchains and would block releases whenever
  images drift.
- **No speculative commits on public `main`**: the candidate ref is
  scratch; `main` moves only to verified release commits. A failed
  candidate's residue is one public Actions run, acceptable because the
  leak gate runs before any public ref exists.
- **Evolved after implementation** (see [[releases]] and [[log]] for
  each): Apple x86 dropped; litestream removed from distribution
  entirely; assets reduced to the three binaries (no docs, no notices, no
  SHA256SUMS — attestation plus GitHub's immutable digests are the
  integrity story); container publication folded into the single Release
  workflow, firing off the release-published event; the R2 channel
  pipeline retired with `edge` gone (internal builds come from source).
