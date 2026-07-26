# `worker-getexportedhandler-test.c++` case ledger

Upstream:
`src/workerd/io/worker-getexportedhandler-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b`.

Workerd resolves exported handlers through `Worker::Lock::getExportedHandler()`
with an `isDynamicDispatch` flag: dynamic dispatch surfaces user-configuration
mistakes as JSG TypeErrors, static dispatch logs and throws a non-JSG internal
error (`KJ_FAIL_ASSERT`). Cells resolves every entrypoint name at one call-time
seam (`__entrypointInstance` in `js.rs`), reached by both the fetch and RPC
paths of a service binding with `entrypoint = "Name"`. The translation is
`workerd_get_exported_handler_rejects_do_class_and_missing_entrypoints` in
`../js/actor_sqlite_runtime.rs`.

- `[x]` portable behavior is asserted against Cells
- `[~]` Workerd-internal mechanism absent from Cells, with reason

## Dynamic dispatch (`isDynamicDispatch = true`)

- [x] `getExportedHandler: DO class via dynamic dispatch throws JSG TypeError`
  — naming a Durable Object class as a stateless entrypoint throws Workerd's
  exact TypeError ("refers to a Durable Object class, but the incoming request
  is trying to invoke it as a stateless worker"). Asserted for a configured DO
  class and for an exported-but-unconfigured `extends DurableObject` class, on
  both the fetch and RPC dispatch paths. This was a real gap: Cells previously
  reported both mistakes as the same generic missing-entrypoint error. The fix
  is error-path-only — a load-time prototype walk records DurableObject-derived
  exports (`__cell.doExports`), and the throw site does two O(1) lookups.
- [x] `getExportedHandler: missing entrypoint via dynamic dispatch throws JSG
  TypeError` — a name with no export throws Workerd's exact TypeError ("was
  not found in this worker. Ensure the worker exports an entrypoint with that
  name"), on both dispatch paths.

## Static dispatch (`isDynamicDispatch = false`)

- [~] `getExportedHandler: DO class via static dispatch throws internal error`
  — Workerd classifies the same failure as internal (`LOG_ERROR_PERIODICALLY`
  then `KJ_FAIL_ASSERT` with `worker_do_not_log`) because a statically
  configured entrypoint that fails to resolve is an operator error, not a
  caller error. Cells has no static/dynamic dispatch flag: all entrypoint
  resolution happens at the one call-time seam, so the observable rejection is
  the dynamic case above. The JSG-versus-internal error taxonomy is Workerd's
  own error-attribution machinery.
- [~] `getExportedHandler: missing entrypoint via static dispatch throws
  internal error` — same reason.

All 4 upstream cases are classified: 2 translated, 2 skipped.
