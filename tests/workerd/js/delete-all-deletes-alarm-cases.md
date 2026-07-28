# delete_all_deletes_alarm case ledger

Upstream:

- `src/workerd/api/tests/delete-all-deletes-alarm-test.js`
- `src/workerd/api/tests/delete-all-deletes-alarm-test.wd-test`
- commit `191a27f941300dd8956f2afeb66c10a651108c0b`

- `[x]` behavior is asserted against Cells through raw `rusty_v8`
- `[~]` intentionally not translated; reason retained
- `[ ]` not yet ported

Ported by the `RuntimeStorageDO.exerciseDeleteAll` fixture in
`actor-sqlite-runtime.js`, driven by
`workerd_delete_all_preserves_alarm_by_default_through_raw_v8` (flag off) and
`workerd_delete_all_deletes_alarm_in_modern_compatibility_mode` (flag on) in
`actor_sqlite_runtime.rs`. Run by `cargo test -p celld --features
conformance-tests`.

## Functional contract

- [x] `setAlarm()` then `getAlarm()` reads the alarm back before `deleteAll()`
  (`alarmBefore == 123456`).
- [x] `deleteAll()` always clears KV state (the `value` key is absent from the
  asserted result, so a surviving value would fail the exact-match).
- [x] with the compat flag **off** (`delete_all_deletes_alarm = false`, the
  legacy/default-date behavior), `deleteAll()` **preserves** the alarm
  (`alarm == 123456`).
- [x] with the compat flag **on** (`delete_all_deletes_alarm = true`, the
  modern behavior), `deleteAll()` **also deletes** the alarm (`alarm == null`).
- [x] both compat values are exercised — the upstream ships two services with an
  `EXPECT_ALARM_DELETED` binding; Cells parameterizes the single Rust harness
  with `delete_all_deletes_alarm` instead.

## Deliberately not translated

- [~] the upstream `alarm()` handler throws "alarm handler unexpectedly
  invoked" as a sentinel that the 10-minute alarm never fires during the
  synchronous `fetch`. Cells' RPC-driven test harness never runs the background
  alarm loop during a dispatched method, so it cannot spuriously invoke the
  handler; the sentinel is a Workerd-harness mechanism, not a storage-contract
  assertion. Alarm firing/consumption is covered directly by the adjacent
  alarm suites (see [`actor-alarms-cases.md`](actor-alarms-cases.md)).
- [~] the two-service `.wd-test` configuration and the `EXPECT_ALARM_DELETED`
  runner binding are Workerd runner shape, superseded by the Rust test
  parameter above.

## Cross-references

Related deleteAll/alarm interaction is also covered at the storage layer by the
`actor-cache` port (`actor_cache_delete_all_*` cases) and by
`workerd_delete_all_preserves_deferred_alarm_cleanup` /
`workerd_delete_all_with_alarm_deletion_cancels_deferred_cleanup` in the runtime
harness.
