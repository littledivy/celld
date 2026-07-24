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

Alarm persistence ordering, deleteAll, transaction, output-gate, and sync cases
follow these in upstream order.
