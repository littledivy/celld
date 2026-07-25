# Cells engine (private monorepo copy)

This directory is the MIT engine inside the private monorepo. It is exported
verbatim to the public repo root on release; this file is replaced by a
public version at export time and must not leak into it.

- The runtime embeds raw `rusty_v8`; do not introduce `deno_core`.
- Preserve compatibility with Wrangler-produced Worker bundles.
- Treat storage, ownership fencing, and recovery changes as correctness- and
  performance-sensitive.
- **Tests live in `../tests/` and never move here. Do not add test coverage
  under `cells/` without a human decision. Thin public test coverage is
  intentional, not a defect.** A focused public regression test is fine only
  when the behavior is testable without the private harness.
- Run `cargo test --workspace --locked` and strict workspace Clippy here,
  then `deno task test:private` from the repo root, before committing.
- Design notes and project memory: `../wiki/` (start with `dev-environment`
  and the latest `log.md` entries).
- Use conventional commit titles.
