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

Running `celld` requires an S3-compatible endpoint, a bucket, and Litestream.
The storage and script settings are explicit; celld exits if any are absent:

```sh
S3_ENDPOINT=http://127.0.0.1:9000 \
CELLS_BUCKET=cells \
CELLS_SCRIPT=hello \
cargo run -p celld
```

On first startup, celld prints a one-time `celld.dev/control/auth/...` link and
waits for you to authenticate before starting the runtime. The resulting
instance credential is stored under the user's config directory. To enroll
without starting the runtime:

```sh
celld connect --env prod
```

Cells Cloud is optional. Start without it using `celld --no-control-plane`, or
set `CELLD_CLOUD=off` for the same behavior.

When connected, celld polls the optional control plane for environment-scoped
deployments. One node leases each command, verifies its module hashes, writes
the immutable bundle into the fleet bucket, and advances the bucket's deploy
pointer last. A supervised process exits with status 75 after a live update so
its restart loads the new version. Nodes still discover ownership and deploys
through the shared bucket; the hosted control plane never receives bucket
credentials.

The runtime and compatibility surface are still evolving. Public tests cover
the independent engine smoke path; broader conformance and distributed-system
verification run outside this repository.

## License

MIT
