# `channel-token-test.c++` case ledger

Upstream:
`src/workerd/server/channel-token-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b`.

Workerd's `ChannelTokenHandler` serializes live capability channels
(SubrequestChannel, ActorClassChannel, ActorChannel) into encrypted,
MAC-authenticated capnp tokens so RPC stubs and Durable Object references can
be persisted in DO storage and revived later through a `Resolver`. Cells has no
serialized channel-token mechanism: a Durable Object reference is revived from
its HMAC-authenticated 64-hex ID plus the deployment-derived namespace key, and
storing service/actor stubs in DO storage is not implemented (tracked by the
unported `stub-storage-test` / `persistent-stubs-test` JS suites in
`wiki/workerd-tests.md`). Every case below therefore tests Workerd's own token
encoding rather than an observable DO contract; the durable behaviors each case
rides on are asserted through Cells' equivalent surfaces, cross-referenced per
case.

- `[~]` Workerd-internal mechanism absent from Cells, with reason

## Cases

- [~] `channel token basics` — encode/decode round-trip of
  (serviceName, entrypoint, props), single-byte corruption of magic, MAC, IV,
  key ID, and body all rejected, RPC token unreadable as storage token, and
  subrequest token unreadable as an actor-class token. All assertions are
  about the encrypted capnp wire format. Cells' analog of an unforgeable
  revivable reference is the HMAC'd actor ID: wrong-length and invalid-MAC
  IDs are rejected and valid IDs round-trip
  (`actor-id-impl-cases.md`). The type-separation contract — a Durable Object
  class is not a stateless entrypoint — is asserted at Cells' dispatch seam
  (`worker-getexportedhandler-cases.md`).
- [~] `channel tokens for storage` — the STORAGE-usage token round-trips the
  `Persistent::YES` bit and a `Persistent::NO` target fails to encode with
  `allow_irrevocable_stub_storage`. The observable contract is "a
  non-persistent stub cannot be stored in DO storage", which requires stub
  storage; Cells does not implement storing stubs, so there is no storage
  path to reject. Reopen with `stub-storage-test` /
  `persistent-stubs-test`, not as a token test.
- [~] `actor class channel tokens` — same round-trip and type-mismatch
  assertions for ActorClassChannel tokens. Same reasons as the two cases
  above: token encoding is Workerd-internal, and the DO-class-versus-
  entrypoint separation is asserted at the dispatch seam
  (`worker-getexportedhandler-cases.md`).
- [~] `actor channel tokens` — tokens for a specific actor round-trip
  (namespaceKey, id bytes, name, persistent). The identity triple is the
  portable behavior, and it is asserted through Cells' surfaces: namespace
  keys isolate scripts and survive redeploys, IDs round-trip through
  `idFromString()`, and names are recovered on the actor (`ctx.id.name`) with
  Workerd's 1024-byte cap (`actor-id-impl-cases.md`,
  `server-lifecycle-cases.md`). The token wrapper itself has no Cells analog.
- [~] `channel token with nested channels (all synchronous)` — a props
  cap-table carrying three nested channels re-encodes each nested capability
  and restores it on decode. Frankenvalue cap tables are Workerd's `ctx.props`
  capability plumbing; Cells has neither `ctx.props` capabilities nor stub
  serialization, so there is nothing equivalent to nest. Reopen with the
  `ctx.props`/facet work tracked under `stub-storage-test` and
  `worker-loader-test`.
- [~] `channel token with nested channel that generates token asynchronously`
  — when a nested channel's token is only available later, encoding returns a
  kj promise that resolves after the nested channel is ready. This tests
  Workerd's kj event-loop plumbing for the same cap-table mechanism as above.

All 6 upstream cases are classified: 0 translated, 6 skipped with the durable
identity/dispatch behaviors covered by the cross-referenced Cells suites.
