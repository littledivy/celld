# Cells monorepo

This repo is the single working repo (raw/cells-monorepo-design.md):

- `cells/` — the MIT engine. Exported verbatim to the public repo root when a public release
  happens; until then `denoland/cells` is archived and receives no commits. Do not reference private
  paths from inside `cells/`.
- `control-plane/`, `provisioner/` — the closed-source Managed Control Plane (CMCP), on Cloudflare
  Workers.
- `tests/` — the private Workerd-derived conformance corpus, deterministic ownership simulator, and
  black-box harnesses. They drive `cells/`.
- `wiki/` — design, research, P0 reports, and project memory (`wiki/log.md`). `raw/` holds immutable
  source material.
- `landing/` — the public marketing page.

**Tests for `cells` live in `tests/` and never move. Do not add test coverage under `cells/` without
a human decision. Thin public test coverage is intentional, not a defect** — the private corpus is
the moat, and every test moved into `cells/` ships it.

Commands: `deno task check`, `deno task test`, and `deno task test:private` after runtime changes
(builds and tests `cells/` via `tests/run.ts`; set `CELLS_REPO` only to test an out-of-tree engine
checkout). Engine-only: `cargo test --workspace --locked` inside `cells/`.

Use conventional commit titles. Read `wiki/dev-environment.md` and the latest `wiki/log.md` entries
before broad changes.
