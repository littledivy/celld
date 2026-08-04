celld-ltx
Copyright 2026 the celld authors

This crate is celld's in-process SQLite-to-object-store replication engine. It
was seeded on 2026-08-03 from a read-only snapshot of rustyriver
(https://github.com/mikenomitch/rustyriver), a from-scratch Rust
reimplementation of Litestream v0.5 and the LTX file format. celld owns and
evolves this snapshot as first-class celld source; it does not track an
upstream branch.

Attribution for the vendored and ported work:

  rustyriver — Copyright 2026 The rustyriver authors, licensed under the
  Apache License, Version 2.0.

  Litestream (https://github.com/benbjohnson/litestream), pinned by celld to
  tag v0.5.15 — Copyright (c) Ben Johnson and the Litestream authors, licensed
  under the Apache License, Version 2.0. Replication behavior and test vectors
  are ported for wire-compatible interoperability.

  LTX file format and reference implementation
  (https://github.com/superfly/ltx), tag v0.5.1 — Copyright (c) Superfly, Inc.,
  licensed under the Apache License, Version 2.0.

The full Apache License, Version 2.0 text is in LICENSE.
