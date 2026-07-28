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
celld --features conformance-tests`.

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
  for the duration of an async callback. The async-context primitive now
  exists (V8 `ContinuationPreservedEmbedderData` via `__als_get`/`__als_set`,
  landed with the real `node:async_hooks`), but the masking still needs
  `populate_cf_exports` to serve every `exports` property through a getter
  that consults the current frame — a per-access cost on a hot surface for a
  niche capability. Still deferred until a concrete bundle needs it.
- [~] `nullableExports` — the upstream fixture also asserts a nullable-typed
  export is defined; equivalent to the plain-export path covered by `marker`.

## Cross-references

Namespace RPC (get(id).method()) through an exports-derived namespace uses the
same routing as [`actor-stub-test`](../js/) — see its cases. DurableObjectId
opacity/stability is also covered by the `actor-id-impl` cpp-port.

`ctx.exports` (asserted by js-rpc-test's `sendServiceStubOverRpc`, see
[`js-rpc-cases.md`](js-rpc-cases.md)) is a *separate* surface: it serves
loopback service stubs for entrypoint exports (callable with
`{ props }`), while the importable `exports` here deliberately keeps
plain exports by value — the suite runner and this ledger depend on
that. Workerd serves stubs on both; unify only with a ledger update.
