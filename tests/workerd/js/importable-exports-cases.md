# importable-exports case ledger

Upstream:

- `src/workerd/api/tests/importable-exports-test.js`
- `src/workerd/api/tests/importable-exports-test.wd-test`
- commit `191a27f941300dd8956f2afeb66c10a651108c0b`

- `[x]` behavior is asserted against Cells through raw `rusty_v8`
- `[~]` intentionally not translated / not yet implemented; reason retained

Backed by the Cells runtime feature `feat(runtime): cloudflare:workers exports`
(`populate_cf_exports` in `crates/celld/src/js.rs`, plus `globalThis.scheduler`).
Asserted by `RuntimeStorageDO.exerciseExports` /
`workerd_importable_exports_surface_runs_through_raw_v8`. Run by `cargo test -p
celld --features private-tests`.

## Functional contract

- [x] `import { exports } from "cloudflare:workers"` is populated with the
  worker module's own exports.
- [x] each Durable Object class export arrives as its **namespace**
  (`idFromName`/`get`), not the raw class — `exports.RuntimeStorageDO` has both.
- [x] `idFromName(name)` produces a stable opaque **64-hex** DurableObjectId
  (Cells IDs are hashed, not `class:name`), and is deterministic across calls.
- [x] a plain (non-DO) export is exposed by value (`exports.marker`).
- [x] `default` (the fetch entrypoint) is omitted from `exports`
  (`exports.default === undefined`); `Object.keys(exports)` holds only the named
  exports.
- [x] `globalThis.scheduler.wait(ms)` resolves and the `exports` surface
  persists across the async boundary.

## Deferred

- [~] `withExports(overrides, fn)` — temporarily overriding/masking `exports`
  for the duration of an async callback. Correct semantics require
  continuation-preserved async context (Workerd uses V8
  `ContinuationPreservedEmbedderData`); a naive save/restore would leak the
  override to reentrant work during an await. Niche capability, not a core
  exports assertion — deferred until the async-context primitive lands.
- [~] `nullableExports` — the upstream fixture also asserts a nullable-typed
  export is defined; equivalent to the plain-export path covered by `marker`.

## Cross-references

Namespace RPC (get(id).method()) through an exports-derived namespace uses the
same routing as [`actor-stub-test`](../js/) — see its cases. DurableObjectId
opacity/stability is also covered by the `actor-id-impl` cpp-port.
