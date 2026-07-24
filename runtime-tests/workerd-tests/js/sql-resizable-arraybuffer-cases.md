# SQL resizable ArrayBuffer case ledger

Upstream:

- `src/workerd/api/tests/sql-resizable-arraybuffer-test.js`
- `src/workerd/api/tests/sql-resizable-arraybuffer-test.wd-test`
- Apache-2.0

- [x] binding a resizable `ArrayBuffer`, then shrinking it before consuming the
  cursor, preserves the original blob bytes.
- [x] binding a sub-range `Uint8Array` view over a resizable `ArrayBuffer`,
  then shrinking the backing buffer, preserves only the view's original bytes.
- [x] ordinary non-resizable `ArrayBuffer` blob binding remains supported.

Cells copies each buffer or view synchronously at the `sql.exec()` boundary.
Neither SQLite nor the returned cursor retains a pointer into V8 backing
storage. The sub-view case also verifies that `byteOffset` and `byteLength` are
honored.

The upstream suite does not contain a detached-buffer case.


