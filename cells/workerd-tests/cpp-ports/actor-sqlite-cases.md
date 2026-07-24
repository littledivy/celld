# ActorSqlite case ledger

Upstream:
`src/workerd/io/actor-sqlite-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b`.

This suite tests Workerd's SQLite-backed implementation of the actor storage
interface. Cells also stores each actor in SQLite, but it does not share
Workerd's asynchronous commit callback, output gate, or alarm scheduling hook.
The port therefore separates SQLite-visible contract behavior from those
runtime-internal scheduling mechanisms.

- `[x]` portable behavior is asserted against Cells
- `[~]` Workerd-internal mechanism absent from Cells, with reason
- `[ ]` not translated yet

## Initial state and atomic writes

- [x] `initial alarm value is unset` — a new cell database has no alarm.
- [x] `can set and get alarm` — a stored alarm is immediately readable.
- [x] `check put multiple wraps operations in a transaction` (first upstream
  occurrence) — multi-put commits all entries atomically.
- [x] `check put multiple wraps operations in a transaction` (duplicate
  upstream occurrence) — the upstream case is byte-for-byte duplicated and is
  covered by the same translation.
- [x] `check put multiple wraps operations in a transaction and rollback on error`
  — a failure partway through multi-put leaves none of its entries behind.
- [x] `alarm write happens transactionally with storage ops` — an alarm and KV
  write commit together, and both roll back when a later statement fails.
- [x] `storage op without alarm change does not wait on scheduler` — a KV-only
  write does not create or alter alarm state. Cells has no asynchronous
  scheduler wait to observe.

## Alarm scheduling and handler state

- [~] `alarm scheduling starts synchronously before implicit local db commit`
- [~] `alarm scheduling starts synchronously before explicit local db commit`
- [~] `alarm scheduling does not start synchronously before nested explicit local db commit`
- [~] `synchronous alarm scheduling failure causes local db commit to throw synchronously`
  — these four assert ordering between Workerd's external `scheduleRun()` hook,
  local SQLite savepoints, and an asynchronous durability callback. Cells uses
  its persisted alarm row as the scheduler source of truth and self-polls it on
  the owning cell thread, so there is no separate schedule request to order or
  fail.
- [x] `can clear alarm` — deleting the persisted alarm returns it to the unset
  state.
- [x] `can set alarm twice` — the later write replaces the earlier time.
- [x] `setting duplicate alarm is no-op` — repeating the current time leaves
  the same observable alarm. Workerd's no-commit/no-schedule optimization is
  not an observable Cells contract.
- [~] `tells alarm handler to cancel when committed alarm is empty`
- [~] `tells alarm handler to reschedule when handler alarm is later than committed alarm`
- [~] `tells alarm handler to reschedule when handler alarm is earlier than committed alarm`
  — Workerd reconciles a possibly stale AlarmManager callback with SQLite.
  Cells' scheduler queries the current SQLite row before every firing, so it
  cannot receive these stale callback/time combinations.
- [x] `runs overdue alarm immediately when local alarm time is in the past` —
  the due query returns an alarm whenever its persisted time is at or before
  the current time.
- [~] `does not cancel handler when local db alarm state is later than scheduled alarm`
- [~] `does not cancel handler when local db alarm state is earlier than scheduled alarm`
  — these inspect Workerd's dirty in-transaction alarm state while handling a
  stale external scheduler callback; Cells has neither state split.
- [x] `getAlarm() returns null during handler` — Cells now tracks the active
  firing separately from its persisted alarm, so the original reads as null
  while a handler re-arm is immediately visible.
- [x] `alarm handler handle clears alarm when dropped with no writes` —
  successful-handler cleanup deletes the fired alarm.
- [x] `alarm deleter does not clear alarm when dropped with writes` — cleanup
  for the old firing time preserves a newer alarm set by the handler.
- [ ] `can cancel deferred alarm deletion during handler`
- [ ] `canceling deferred alarm deletion outside handler has no effect`
- [ ] `canceling deferred alarm deletion outside handler edge case`
- [ ] `canceling deferred alarm deletion is idempotent` — these require a
  deliberate mapping from Workerd's RAII deferred-deleter API to Cells'
  success/error return path.
- [~] `alarm handler cleanup succeeds when output gate is broken` — Cells has
  no Workerd output gate.
- [x] `handler alarm is not deleted when commit fails` — a failed handler
  preserves and reschedules the alarm with an incremented retry count.

## Persistence ordering and scheduler failure

- [~] `setting earlier alarm persists alarm scheduling before db`
- [~] `setting later alarm persists db before alarm scheduling`
- [~] `multiple set-earlier in-flight alarms wait for earliest before committing db`
- [~] `setting later alarm times does scheduling after db commit`
- [~] `rejected move-earlier alarm scheduling request breaks gate`
- [~] `rejected move-later alarm scheduling request does not break gate`
- [~] `rapid move-later alarm changes coalesce into bounded scheduleRun calls`
- [~] `armAlarmHandler with coalesced pending alarms schedules reschedule exactly once`
- [~] `coalesced move-later followed by move-earlier does not race`
- [~] `an exception thrown during merged commits does not hang`
- [~] `getAlarm/setAlarm check for brokenness` — these cases 30–40 exercise
  Workerd's asynchronous `scheduleRun()` RPC, merged commit queue, and output
  gate. Cells has none of those layers: the committed SQLite alarm row is the
  scheduler source of truth and is polled by the owning cell thread.

## deleteAll and alarm transactions

- [x] `calling deleteAll() preserves alarm state if alarm is set` — exercised
  through raw V8 with the legacy/default compatibility behavior.
- [x] `calling deleteAll() preserves alarm state if alarm is not set` —
  repeated deletion leaves the alarm unset and KV empty.
- [~] `calling deleteAll() during an implicit transaction preserves alarm state`
  — Workerd-specific implicit commit batching is absent. The portable final
  state is covered by the preceding raw-V8 case.
- [x] `deleteAll with deleteAlarm option deletes alarm` — the
  `delete_all_deletes_alarm` compatibility mode is exercised through raw V8.
- [x] `deleteAll without deleteAlarm option preserves alarm` — the
  `delete_all_preserves_alarm`/legacy mode is exercised through raw V8.
- [x] `deleteAll with deleteAlarm during alarm handler cancels deferred delete`
  — KV and alarm deletion run during a real JS alarm lifecycle without
  creating a later phantom alarm.
- [x] `deleteAll without deleteAlarm during alarm handler still has deferred delete`
  — preserving the row keeps handler cleanup active, and successful cleanup
  consumes the original alarm.
- [~] `deleteAll deleteAlarm does not schedule alarm cancellation if setAlarm interleaves`
  — Cells' deleteAll and setAlarm host calls are synchronous on one cell
  thread, so there is no in-flight commit interval in which this Workerd race
  can occur.
- [x] `rolling back transaction leaves alarm in expected state` — root alarm
  rollback is exercised through the JS transaction API.
- [x] `rolling back transaction leaves deferred alarm deletion in expected state`
  — a rolled-back handler re-arm leaves the original alarm hidden and eligible
  for cleanup.
- [x] `committing transaction leaves deferred alarm deletion in expected state`
  — a committed handler re-arm survives cleanup.
- [x] `rolling back nested transaction leaves deferred alarm deletion in expected state`
  — raw-V8 nested transactions use SQLite savepoints; rollback restores the
  hidden deferred state before the outer transaction commits its replacement.

Later brokenness, `allowUnconfirmed`, output-gate, and `sync()` cases follow
these in upstream order.
