<img src="assets/cells.svg" alt="Cells" width="200">

[![CI](https://github.com/denoland/cells/actions/workflows/ci.yml/badge.svg)](https://github.com/denoland/cells/actions/workflows/ci.yml)

# Cells

Cells is an experimental, self-hosted Durable Objects runtime built around a
Rust process and S3-compatible object storage.

The runtime embeds `rusty_v8` directly. It executes Wrangler bundles, gives
each Durable Object its own SQLite database, supports alarms and hibernation,
and uses object-storage compare-and-swap for ownership fencing. The repository
also contains a small Wrangler-compatible deploy endpoint.

> Cells is an active prototype, not a production release.

## Repository

- `crates/celld/` — the runtime.
- `crates/control-plane/` — the local Wrangler deploy endpoint.
- `crates/protocol/` — shared object-storage formats.
- `old-v1/` — the archived first implementation.

## Build and test

Use the pinned Rust toolchain:

```sh
cargo build --workspace --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- \
  -D warnings -A dead-code -A clippy::too_many_arguments
```

Running `celld` currently requires an S3-compatible endpoint, a bucket, and
Litestream:

```sh
S3_ENDPOINT=http://127.0.0.1:9000 \
CELLS_BUCKET=cells \
CELLS_SCRIPT=hello \
cargo run -p celld
```

The runtime and compatibility surface are still evolving. Public tests cover
the independent engine smoke path; broader conformance and distributed-system
verification run outside this repository.

## License

MIT
