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
- [x] single-statement queries retain an owned native SQLite statement and copy
  one row across the V8 boundary per step, so scans use bounded native memory.
- [x] a failure stepping a later row is deferred until that row is consumed
  instead of making `sql.exec()` eagerly fail.
- [x] multiple live SQL cursors can be interleaved on one actor connection.
- [x] exhaustion and cell close finalize native statements.
- [x] forced full-GC stress confirms exec and prepared cursors retain valid
  native state after their prepared callable, `SqlStorage`, and parent storage
  references are dropped; cursor GC finalization remains installed.
- [x] duplicate column names retain every positional value in `raw()` and
  `columnNames`, while object rows use the last duplicate value as Workerd
  does; column names remain available after exhaustion.
- [x] multi-statement `exec()` delegates statement boundaries to SQLite,
  executes prefix statements without materializing their rows, and streams the
  final statement.
- [x] final-statement bindings, trailing-comment rejection, trigger bodies,
  and trailing whitespace use SQLite's parser tail rather than semicolon
  splitting.
- [x] prepared callables are reusable, accept bindings, tolerate trailing
  whitespace, and return independent overlapping native cursors.
- [x] prepared multi-statement input returns the final statement's cursor.
- [x] single-statement SQL strings use a connection-local native prepared
  statement cache with Workerd's 1 MiB SQL-text LRU budget; idle statements
  are reset and reused, busy statements get an independent one-off compile,
  SQLite schema reprepare refreshes result columns, and the upstream cache-hit
  test property reports reuse.
- [x] `databaseSize` reports logical used SQLite bytes and tracks page
  allocation/reclamation without scanning user tables.
- [x] user SQL cannot start transactions or savepoints; storage transactions
  use a separate host-only control path.
- [x] process/file-affecting pragmas such as `hard_heap_limit` and `page_size`
  are denied, while Workerd's read-only/object/boolean pragma signatures are
  allowlisted and validated.
- [x] attached databases, temporary schema objects, unknown virtual-table
  modules, and public SQLite introspection/extension functions are denied.
- [x] FTS5/FTS5Vocab virtual tables, ordinary scalar functions, `data_version`,
  `table_info`, `quick_check`, and valid boolean pragmas remain available.
- [x] case-insensitive FTS5/FTS5Vocab modules, porter stemming, BM25 ranking,
  `highlight()`, `snippet()`, row/column/instance vocabularies, and
  trigger-driven index insert/update/delete match the upstream cases.

## Remaining upstream groups

- [x] `ingest()` executes only SQLite-complete statement prefixes, preserves
  exact incomplete/comment remainders, reports per-call statement/write
  counts, rejects complete syntax errors, and preserves multibyte text across
  incrementally decoded input chunks.
- [x] duplicate column names and cursor lifetime/GC regressions.
- [x] the Workerd `SQLITE_LIMIT_COMPOUND_SELECT` boundary accepts five terms
  and rejects six; Cells installs the limit once when opening each connection.
- [x] all Workerd connection budgets are installed once at open time: value
  and SQL length, columns, expression/trigger depth, compound terms, VDBE ops,
  function args, attached databases, LIKE patterns, bind variables, and worker
  threads. Boundary behavior is exercised for SQL length, columns, function
  args, LIKE patterns, and bind variables.
- [x] FTS5/FTS5Vocab search and trigger coverage.
- [ ] remaining complex-query coverage.
- [ ] bookmarks/sessions and I/O instrumentation.
- [x] check constraints, `ignore_check_constraints`, `quick_check`, default
  foreign-key enforcement, deferred valid/invalid transaction commits,
  temporary enforcement disablement, and `foreign_key_check`.
- [x] critical `SQLITE_FULL` auto-rollback poisons the live actor, rejects the
  enclosing event even when caught, blocks later SQL, preserves synchronous
  commit/rollback error precedence, and resets only when the database reopens.
- [x] explicit async/sync `txn.rollback()` resolves with the callback value,
  unwinds nested writes, and preserves a critical error when SQLite has already
  destroyed the transaction.
- [x] injected critical-error variants on the live SQLite substrate:
  `SQLITE_INTERRUPT` (a progress handler driving SQLite's real interrupt
  machinery), `SQLITE_NOMEM` (a test-only scalar reporting failure through
  SQLite's own OOM path, the same path a real allocator failure takes), and
  `SQLITE_IOERR` (a wrapper VFS whose writes fail while armed, surfaced
  mid-statement by a one-page cache spill exactly like Workerd's IOERR test).
  Each poisons the actor once SQLite destroys the transaction, fails the
  enclosing event with the original error, blocks later SQL, and resets on
  reopen. A write fault armed before COMMIT exercises the commit-time
  failure: the commit itself fails with `SQLITE_IOERR`, poisons through the
  transaction-control path, and reopening shows only pre-transaction rows.
  Every fault seam is compiled only into the `celld_internal_tests` build.
- [x] request bodies are real `ReadableStream` instances and can pipe through
  `TextDecoderStream` into `ingest()` in bounded 64 KiB JS chunks; the runtime
  test forces a four-byte UTF-8 character across a chunk boundary.
- [ ] stream HTTP request bodies from the host and across node boundaries;
  ingress is still materialized before the bounded V8 stream is constructed.


