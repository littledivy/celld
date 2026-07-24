# ActorState serialization case ledger

Upstream:
`src/workerd/api/actor-state-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b`.

- `[x]` portable behavior is asserted against Cells
- `[~]` upstream-only fixture unavailable or mechanism absent

- [x] `v8 serialization version tag hasn't changed` — values written through
  the real JS storage API are SQLite BLOBs beginning with V8 wire-format header
  `FF 0F`, and they round-trip through a fresh deserializer.
- [x] `we support deserializing up to v15` — headerless values and explicit
  V13, V14, and V15 payloads are read through `ctx.storage.get()`.
- [~] `wire format version does not change deserialization behavior on real data`
  — the upstream test is conditional on a private
  `serialization-test-data.txt` corpus that is not present in the Workerd
  checkout. The runtime uses V8's serializer/deserializer directly rather than
  maintaining separate old and new decoding implementations.


