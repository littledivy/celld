# `sqlite-kv-test.c++` case ledger

Derived from Cloudflare Workerd
`src/workerd/util/sqlite-kv-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b` (Apache-2.0).

The executable Rust translation is `sqlite_kv.rs`.

- [x] `SQLite-KV` — byte-valued get/put/overwrite/delete/deleteAll, missing
  keys, half-open begin/end bounds, result limits, and forward/reverse bytewise
  ordering run against Cells' real SQLite connection.
  - [~] Workerd `SqliteObserver` row counters belong to its SQLite wrapper.
    Cells does not expose equivalent per-statement observer callbacks.
- [x] `large key` — a 2,000,000-byte key succeeds and a 2,400,000-byte key
  fails at the installed 2,200,000-byte `SQLITE_LIMIT_LENGTH`.
- [x] `SQLite-KV multi-put` — inserts, overwrites, preservation of untouched
  keys, and an empty batch pass. The empty case additionally runs with SQLite
  `query_only` enabled, proving it does not begin a write transaction.
- [x] `SQLite-KV multi-put rollback on error` — two valid early entries roll
  back when a later 2.4 MB key returns `SQLITE_TOOBIG`; pre-existing data is
  unchanged.
- [~] `SQLite-KV multi-put with allowUnconfirmed` — `allowUnconfirmed` controls
  Workerd's asynchronous output gate. Cells performs local synchronous SQLite
  commits and has no output-gate option; repeating the ordinary multi-put value
  assertions would not test the named behavior.

Cells-specific performance assertion: zero-entry serialized and legacy puts,
plus zero-key deletes, return from the JS storage surface without a host call.
Native callers check only that the scope connection exists and return
immediately. They do not prepare SQL, acquire SQLite's write lock, or
start/commit a transaction.
