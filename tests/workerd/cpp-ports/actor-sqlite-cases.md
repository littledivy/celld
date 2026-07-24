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

## Output gates, confirmation, and sync

- [~] `database write operations check for brokenness`
- [~] `allowUnconfirmed put does not block output gate`
- [~] `confirmed put blocks output gate`
- [~] `mixed confirmed and unconfirmed writes in same transaction use output gate`
- [~] `allowUnconfirmed delete does not block output gate`
- [~] `allowUnconfirmed putMultiple does not block output gate`
- [~] `allowUnconfirmed deleteMultiple does not block output gate`
- [~] `unconfirmed write failure still breaks output gate`
- [~] `Direct SQL queries are confirmed writes`
- [~] `An unconfirmed put followed by a direct SQL queries requires the output gate`
  — cases 53–62 concern Workerd's asynchronous durability callback and output
  gate. Cells commits local SQLite writes synchronously, before returning from
  the host op, and does not expose `allowUnconfirmed`.
- [x] `sync() returns immediately when no writes are pending` — the raw-V8 KV
  test calls `sync()`; it resolves immediately because Cells has no deferred
  local commit queue.
- [~] `sync() waits for confirmed writes to complete`
- [~] `sync() waits for unconfirmed writes to complete`
- [~] `sync() waits for multiple unconfirmed writes in a row`
- [~] `sync() only waits for writes before it was called`
- [~] `sync() propagates commit errors`
- [~] `sync() with mixed confirmed and unconfirmed writes`
- [~] `multiple sync() calls for same commit` — cases 64–70 observe an
  asynchronous commit queue absent from Cells. Write failures are reported by
  the storage call itself, so `sync()` has nothing later to propagate.
- [~] `allowUnconfirmed setAlarm does not block output gate`
- [~] `confirmed setAlarm blocks output gate`
- [~] `allowUnconfirmed setAlarm then confirmed put uses output gate`
- [~] `allowUnconfirmed setAlarm with storage ops`
- [~] `allowUnconfirmed setAlarm updating existing alarm`
- [~] `allowUnconfirmed setAlarm to later time`
- [~] `allowUnconfirmed setAlarm to clear alarm`
- [~] `unconfirmed setAlarm failure still breaks output gate`
- [~] `sync() throws after critical error in explicit transaction`
- [~] `allowUnconfirmed put in explicit transaction does not block output gate`
- [~] `confirmed put in explicit transaction blocks output gate on commit`
- [~] `mixed confirmed and unconfirmed puts in explicit transaction use output gate`
- [~] `allowUnconfirmed delete in explicit transaction does not block output gate`
- [~] `allowUnconfirmed putMultiple in explicit transaction does not block output gate`
- [~] `allowUnconfirmed deleteMultiple in explicit transaction does not block output gate`
- [~] `allowUnconfirmed setAlarm in explicit transaction does not block output gate`
- [~] `nested transaction: unconfirmed child commit does not block output gate`
- [~] `nested transaction: confirmed child propagates to parent commit`
- [~] `nested transaction: confirmed parent with unconfirmed child blocks output gate`
- [~] `nested transaction: deeply nested confirmed write propagates to root`
- [~] `nested transaction: rollback resets someWriteConfirmed flag`
- [~] `explicit transaction: commit failure breaks output gate even for unconfirmed writes`
  — cases 71–92 are confirmation/output-gate bookkeeping. Portable nested
  commit and rollback behavior is covered through raw V8 and SQLite
  savepoints, including atomic failed batch operations inside a transaction.

## Alarm abandonment

- [x] `ActorSqlite alarm cleared by abandonAlarm` — Cells deletes the original
  alarm after its counted retry ceiling.
- [x] `ActorSqlite alarm preserved after ALARM_RETRY_MAX_TRIES uncounted (internal) failures`
  — retry state now tracks total attempts separately from counted failures;
  infrastructure failures back off without consuming the user retry ceiling.
- [x] `ActorSqlite abandonAlarm is a no-op when a newer alarm has replaced the abandoned one`
  — generation comparison preserves a handler's replacement alarm.
- [x] `ActorSqlite abandonAlarm returns kj::none when no alarm is stored` —
  retry cleanup against an absent row is a no-op.
- [~] `ActorSqlite abandonAlarm returns kj::none when inAlarmHandler` — Cells
  performs abandonment as part of handler completion on the owning thread, so
  it has no independently callable `abandonAlarm()` that can race the handler.

All 97 upstream cases are now classified.


