# Cells

Cells is an experimental self-hosted Durable Objects runtime.

- The runtime embeds raw `rusty_v8`; do not introduce `deno_core`.
- Preserve compatibility with Wrangler-produced Worker bundles.
- Treat storage, ownership fencing, and recovery changes as correctness- and
  performance-sensitive.
- Add a focused public regression test for engine behavior that can be tested
  without the private conformance harness.
- Run `cargo test --workspace --locked` and strict workspace Clippy before
  committing.
- Use conventional commit titles.
