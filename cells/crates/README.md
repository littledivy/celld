# Cells Rust workspace

- `protocol` defines the object-storage deployment formats.
- `celld` embeds `rusty_v8` directly, loads Worker modules, dispatches fetch and
  Durable Object events, and manages per-object SQLite state.

## Build

```sh
cargo build --workspace --locked
cargo test --workspace --locked
```

For a local S3-compatible endpoint:

```sh
S3_ENDPOINT=http://127.0.0.1:9000 CELLS_SCRIPT=hello cargo run -p celld
```
