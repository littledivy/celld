# actor-kv case ledger

Upstream:

- `src/workerd/api/tests/actor-kv-test.js`
- `src/workerd/api/tests/actor-kv-test.wd-test`
- `src/workerd/api/tests/actor-kv-test-tail.js`
- commit `191a27f941300dd8956f2afeb66c10a651108c0b`

- `[x]` behavior is asserted against Cells through raw `rusty_v8`
- `[~]` intentionally not translated; reason retained
- `[ ]` not yet ported

Ported by `RuntimeStorageDO.exerciseActorKv` in `actor-sqlite-runtime.js`,
driven by `workerd_actor_kv_full_surface_runs_through_raw_v8` in
`actor_sqlite_runtime.rs`. Run by `cargo test -p celld --features
conformance-tests`. The upstream `testKvOperations` only smoke-checks that each call
succeeds; the Cells port additionally asserts every result.

## Functional contract

- [x] single `put`/`get`, and `put({...})` multi-key form.
- [x] `get()` on an absent key returns `undefined` (`missing == null`).
- [x] `get([...])` multi-key returns a Map of the **present** keys only —
  `testKey2` is absent, so `manyKeys == ["foo2", "testKey1"]`.
- [x] single `delete()` returns a boolean (`deleted == true`), after which the
  key is gone (`afterDelete == null`).
- [x] `list()` returns the remaining keys; after `delete("testKey1")` the store
  holds `["foo1", "foo2", "foo3", "foo4"]`.
- [x] `deleteAll()` clears the store (`remaining == 0`).
- [x] `setAlarm()`/`getAlarm()`/`deleteAlarm()` — `hadAlarm == true`,
  `alarmAfter == null`.
- [x] a synchronous `transaction(() => "test")` returns its callback value
  (`txn == "test"`).
- [x] `sync()` resolves.

Multi-key put/get/delete and ranged/reverse/prefix `list()` are additionally
covered by the sibling `exerciseKv`
(`workerd_storage_contract_runs_through_raw_v8`); nested and rolled-back
transactions by `exerciseNestedTransactions` /
`exerciseBatchAtomicityInsideTransaction`; `deleteAll`↔alarm interaction by the
[`delete-all-deletes-alarm-cases.md`](delete-all-deletes-alarm-cases.md) port.

## Deliberately not translated

- [~] `actor-kv-test-tail.js` streaming-tail instrumentation spans and tags.
  Cells does not yet emit Workerd's KV tail spans; this is the same
  observability gap tracked for `sync-kv-instrumentation-test`, not a
  storage-semantics skip.
- [~] the `.wd-test` two-binding runner shape and the exported `test()` handler
  are Workerd runner mechanics, superseded by the direct RPC/assert harness.
