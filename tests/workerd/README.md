# Workerd-derived Durable Object tests

This directory contains tests copied or translated from Cloudflare's Workerd
Durable Object suites. It is intentionally separate from Cells-native tests.

## Provenance

- Upstream repository: `https://github.com/cloudflare/workerd`
- Pinned upstream commit:
  `191a27f941300dd8956f2afeb66c10a651108c0b`
- Upstream license: Apache License 2.0
- Port checklist: [`../wiki/workerd-durable-object-tests.md`](../wiki/workerd-durable-object-tests.md)

Translated files retain an Apache-2.0 SPDX header and identify their upstream
source. The translations and Cells-specific adaptations are maintained by the
Cells project; Cloudflare does not maintain or endorse them.

## Runner

`cpp-ports/*.rs` modules are compiled into `celld`'s Rust test target from the
production module they exercise. This lets the translations test the real
implementation without making internal runtime APIs public. They run with:

```console
cargo test -p celld
```

Future JS ports belong under `js/` and will be driven by a Rust integration
harness so they also appear in ordinary `cargo test` results.

## Translation policy

Workerd's `ActorCache` is an asynchronous cache over a remote actor-storage
RPC service. Cells deliberately uses local SQLite and has no corresponding
cache/RPC boundary. For that suite:

- storage-contract behavior is translated and run against Cells;
- cache-hit observability, RPC batching/coalescing, retry injection, output
  gates, and LRU-pressure mechanics are recorded as implementation-specific
  skips;
- a skip is not replaced by a weaker test carrying the upstream case name.

Case-level coverage and skip reasons are tracked beside each translated suite.


