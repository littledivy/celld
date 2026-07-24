# Main SQL case ledger

Upstream:

- `src/workerd/api/tests/sql-test.js`
- `src/workerd/api/tests/sql-test-tail.js`
- `src/workerd/api/tests/sql-test.wd-test`
- Apache-2.0

## Results and cursors

- [x] numeric and string columns are exposed as object rows.
- [x] `raw()` exposes positional row arrays and consumes the cursor.
- [x] blob columns are exposed as `ArrayBuffer`.
- [x] scalar and multiple positional bindings execute through SQLite.
- [x] multi-row cursors support O(1) `next()` iteration.
- [x] `toArray()`, `one()`, object iteration, and raw iteration consume the
  cursor.
- [x] `one()` distinguishes empty and multiple-result errors.
- [x] `rowsRead` advances with Workerd's one-row-ahead cursor semantics.
- [x] `rowsWritten` is scoped to the current statement instead of leaking the
  previous statement's change count.
- [ ] native SQLite results are still eagerly materialized before the cursor is
  returned; a native statement-backed cursor is needed for bounded-memory
  scans.

## Remaining upstream groups

- [ ] partial/streaming ingestion and syntax remainders.
- [ ] prepared statements, overlap, caching, and schema invalidation.
- [ ] duplicate column names and cursor lifetime/GC regressions.
- [ ] pragma allowlists, SQLite functions, limits, and transaction rejection.
- [ ] FTS5/FTS5Vocab and complex-query coverage.
- [ ] `databaseSize`, bookmarks/sessions, and I/O instrumentation.
- [ ] foreign keys, check constraints, and critical-error rollback.
- [ ] multi-statement execution and streaming request ingestion.
