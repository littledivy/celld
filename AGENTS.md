# Cells monorepo

Read raw/llm-wiki.md

This repo is the single working repo (raw/cells-monorepo-design.md):

- `celld/` — the Apache-2.0 engine, a cargo workspace: `crates/celld` is the engine (a lib + a thin
  bin), `crates/logic` is the pure, zero-dependency `celld-logic` decision core (sans-IO). It
  exports verbatim to the public repo root when a public release happens; until then
  `denoland/celld` is archived and receives no commits. Do not reference private paths — or the
  private test suite — from inside `celld/`; it all ships.
- `control-plane/`, `provisioner/` — the closed-source Managed Control Plane (CMCP), on Cloudflare
  Workers.
- `tests/` — the private Workerd-derived conformance corpus, deterministic ownership simulator, and
  black-box harnesses. They drive `celld/`.
- `wiki/` — design, research, P0 reports, and project memory (the git log of `wiki/` is the project
  log). `raw/` holds immutable source material.
- `landing/` — the public marketing page.

**Tests for `celld` live in `tests/` and never move. Do not add test coverage under `celld/` without
a human decision. Thin public test coverage is intentional, not a defect** — the private corpus is
the moat, and every test moved into `celld/` ships it.

Exception by human decision (2026-08-11): upstream-port and file-format tests for `celld/crates/ltx`
live with that public crate. This includes the codec, compactor, property, fuzz, fixture, and
Litestream differential-oracle tests. Celld runtime, Worker, ownership, fleet, and
failure-integration coverage remains in `tests/`.

## Patch discipline

- Start a bug fix or a review fix with the smallest test that reaches the real failure seam. Run the
  test without the fix, verify the exact reported symptom, then run it again with the fix. A test
  that cannot fail when the mechanism is broken does not protect the behavior. When a test needs a
  threshold, measure it through a gated test seam instead of guessing a magic number.
- Prefer a structural invariant to a comment that asks every caller to remember a rule. Return or
  install values together when using either value alone is invalid, even when this makes an
  interface less convenient.
- Explain why non-obvious code exists. Name the failure it prevents, the cost of the obvious wrong
  answer, and any rejected alternative that a future maintainer could reasonably restore. Do not
  narrate code that already explains itself.
- Gate every engine-only test hook, field, initializer, and helper with
  `#[cfg(all(test, celld_internal_tests))]`. The complete `celld/` tree ships, so an internal test
  seam that reaches a production build is a public mechanism.
- Put every application-visible contract change in `celld/docs/` or `celld/README.md`. Verify each
  published limit against its source constant; the private corpus and the wiki do not ship to an
  application author.
- For a non-trivial commit, use the body to record the symptom, the causal mechanism, the chosen
  change, and the evidence. Record what remains deliberately unchanged when the boundary matters.
- Review a fix at every relevant entry point, and separate correctness findings from redundant code
  and nits. Treat a doc comment as a reviewable claim, not as evidence that the implementation
  enforces it.
- Before branch work, inspect `git status` and `git worktree list`. Reuse an existing worktree for
  its branch, and preserve dirty or untracked state before removing or repurposing a worktree.

Commands: `deno task check`, `deno task test`, and `deno task test:private` after runtime changes
(builds and tests `celld/` via `tests/run.ts`; set `CELLD_REPO` only to test an out-of-tree engine
checkout). Engine-only: `cargo test --locked` inside `celld/`.

**Before every push touching Rust**: run `cargo fmt --all` inside `celld/` and in `tests/dst/`, then
`cargo clippy --all-targets --locked -- -D warnings` in both trees. CI gates fmt on both and clippy
on `tests/dst`; the rusty_v8 patch makes fmt the _only_ engine check CI can run, so an unformatted
push is a red main — it has happened three times, twice on 2026-08-07 alone. Markdown counts too:
`deno task check` before every push, and format with bare `deno fmt`, never with paths.

Use conventional commit titles; the commit message is the project log, so give wiki-touching commits
a body that says what happened and why — never a separate log-only commit. Read
`wiki/release/dev-environment.md` and recent `git log --oneline -- wiki/` before broad changes.

Write all public documentation (`celld/docs/`, `celld/README.md`) in ASD-STE100-style Simplified
Technical English: short sentences (~20-25 words), one claim each, active voice, present tense,
"can"/"must" (never "may"/"should"), an article on every noun, no idioms or metaphors, causation
explicit. Join related claims with "so"/"therefore"/"and" and vary sentence subjects — simple must
not read as staccato. Technical names pass through as-is. Edits must keep the register.

A pull request description is two sentences in that same register: what the problem is, and what the
change does. No headers, no bullet lists, no test plan, no measurements, and no restatement of the
diff. The commit message carries the reasoning and the evidence, so the description must not repeat
it. Hard-wrap the body at 80 columns and end with `Refs #N` or `Fixes #N`. Update the description
after review when a new commit makes either sentence false.
