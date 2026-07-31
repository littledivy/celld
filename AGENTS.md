# Cells monorepo

This repo is the single working repo (raw/cells-monorepo-design.md):

- `celld/` — the MIT engine, a cargo workspace: `crates/celld` is the engine (a lib + a thin bin),
  `crates/coord` is the pure, zero-dependency `celld-coord` coordination core (sans-IO decisions). It
  exports verbatim to the public repo root when a public release happens; until then `denoland/celld`
  is archived and receives no commits. Do not reference private paths — or the private test suite — from
  inside `celld/`; it all ships.
- `control-plane/`, `provisioner/` — the closed-source Managed Control Plane (CMCP), on Cloudflare
  Workers.
- `tests/` — the private Workerd-derived conformance corpus, deterministic ownership simulator, and
  black-box harnesses. They drive `celld/`.
- `wiki/` — design, research, P0 reports, and project memory (`wiki/log.md`). `raw/` holds immutable
  source material.
- `landing/` — the public marketing page.

**Tests for `celld` live in `tests/` and never move. Do not add test coverage under `celld/` without
a human decision. Thin public test coverage is intentional, not a defect** — the private corpus is
the moat, and every test moved into `celld/` ships it.

Commands: `deno task check`, `deno task test`, and `deno task test:private` after runtime changes
(builds and tests `celld/` via `tests/run.ts`; set `CELLD_REPO` only to test an out-of-tree engine
checkout). Engine-only: `cargo test --locked` inside `celld/`.

Use conventional commit titles. Read `wiki/dev-environment.md` and the latest `wiki/log.md` entries
before broad changes.
