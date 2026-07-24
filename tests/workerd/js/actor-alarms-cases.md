# Actor alarm integration case ledger

Derived from Cloudflare Workerd:

- `src/workerd/api/tests/actor-alarms-test.{wd-test,js}`
- `src/workerd/api/tests/actor-alarms-delete-test.{wd-test,js}`

Source revision: `191a27f941300dd8956f2afeb66c10a651108c0b`
(Apache-2.0).

The executable raw-V8 translations are in `actor_sqlite_runtime.rs`, with
their Worker fixture in `actor-sqlite-runtime.js`.

- [x] A request can schedule an alarm and remain pending until that alarm
  invokes the same Durable Object instance.
- [x] `alarmInfo.scheduledTime` is the exact scheduled timestamp, and the
  handler does not run before it.
- [x] A first invocation receives `retryCount === 0` and `isRetry === false`.
- [x] `getAlarm()` returns `null` inside the active handler.
- [x] A successful handler automatically consumes the fired alarm.
- [x] An alarm armed after an asynchronous boundary refreshes the cached
  scheduler deadline.
- [x] `deleteAlarm()` cancels an alarm before it runs.
- [x] Deleting the active alarm is harmless; a replacement alarm created and
  deleted inside the handler does not cause a second invocation.

Performance constraint: a request waiting for its alarm must sleep on the
cell's existing job channel until the cached deadline or another event arrives.
It must not busy-poll SQLite or scan actors globally.
