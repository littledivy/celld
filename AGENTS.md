# Cells Managed Control Plane (CMCP)

This is the closed-source Cells Managed Control Plane (CMCP). It runs on Cloudflare Workers.

Use `deno task check` and `deno task test`.

The private Workerd-derived conformance corpus and ownership simulator live in `tests/`. Design,
research, P0 reports, and project memory live in `wiki/`; immutable source material lives in `raw/`.
Run `deno task test:private` after runtime changes. Set `CELLS_REPO` when the Cells checkout is not
the sibling `../cells` directory.
