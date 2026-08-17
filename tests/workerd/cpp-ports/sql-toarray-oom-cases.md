# `sql-toarray-oom-test.c++` case ledger

Derived from Cloudflare Workerd
`src/workerd/api/sql-toarray-oom-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b` (Apache-2.0).

The executable translation is
`../js/actor_sqlite_runtime.rs`, with its raw-V8 fixture in
`../js/actor-sqlite-runtime.js`.

- [x] A healthy `SqlStorage::Cursor::toArray()` returns all five rows.
- [x] A non-empty result throws after the isolate has been marked as
  excessively exceeding its heap limit. **The message diverges from workerd on
  purpose.** Workerd throws `result set is too large to fit in memory`; celld
  names the heap of the isolate and points at `CELLD_V8_HEAP_LIMIT_MB`. The
  guard tests the heap and not the size of the result, so it fires for a
  one-row query against a 40 KB database, and the workerd message then sends
  the reader to SQL and to storage. That cost an hour on issue #41.
- [x] An empty result returns an empty array under the same condemned state
  because the guard runs only after appending a row.

Cells-specific implementation note: ordinary cursor iteration remains
streaming and does not cross the host boundary for a heap-state check.
`toArray()` already allocates one JS object per result row, so it checks the
isolate's atomic condemnation flag after each append. The production V8
near-heap-limit callback sets that flag and temporarily extends the heap enough
to construct the exception rather than triggering V8's process-fatal OOM path.

The flag is also not permanent, which workerd does not need because it discards
the isolate. celld re-reads it against the heap at the start of each turn and
lifts the condemnation once use falls back under 75% of the limit, so a cell
that survived a burst serves again without a restart of the process. A reading
still over that share buys one forced collection, because an idle cell
allocates nothing and V8 therefore leaves the drained heap uncollected and
reading full.
