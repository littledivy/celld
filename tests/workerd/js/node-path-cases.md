# node:path case ledger

Upstream `path-test.js` (`src/workerd/api/node/tests/`) at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim as
`node-path-test.js`. Run through [`web_platform.rs`](web_platform.rs).
12 groups, 11 passing.

Unblocked by implementing `node:path`
(`cells/crates/celld/prelude/node_path.js`): a port of Workerd's
`src/node/internal/internal_path.ts` — itself Node's `lib/path.js` — with
types stripped and the `node-internal:constants` / `node-internal:validators`
imports inlined. Both `path.posix` and `path.win32` are included (the suite
exercises win32 heavily); the default export is `posix`, matching Workerd.
`matchesGlob` throws "not implemented", as in Workerd. Injected lazily via
`LAZY_MODULES` (`path`, `node:path`, `path/posix`, `node:path/posix`), so an
isolate that never imports it pays nothing.

## Known failures

- **`make_sure_posix_win32_works`** — needs dynamic `import()` of builtin
  specifiers (`await import('node:path/win32')`) and
  `process.getBuiltinModule`. Cells registers module stubs only for
  statically-scanned imports and has no dynamic-import host hook; neither is
  a path defect, and the functions the group would reach are covered by the
  other groups. Revisit if dynamic import of builtins lands.
