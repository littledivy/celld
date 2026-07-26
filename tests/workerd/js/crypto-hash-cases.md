# crypto-hash-test case ledger

Upstream `crypto_hash-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs) with no extra bindings (the upstream
`.wd-test` declares none). The upstream file imports `node:stream`, which
Cells only stubs; the suite runs with `stubbed_ok: ["stream"]` because the
single group touching it fails loudly (see below).

The module under test is `node:crypto` in
`cells/crates/celld/prelude/node_crypto.js`: Workerd's `crypto_hash.ts`
(itself adapted from Node) with the C++ `HashHandle` replaced by a JS handle
that buffers chunks and digests once through the `$$digest` host op. `copy()`
clones the buffered chunks; digest-after-digest matches Workerd's finalized
EVP context ("Hash context has already been finalized."). md5 and sha224
were added to the host op (RustCrypto `md-5`, `sha2::Sha224`).

## Status

6 groups, 5 passing.

## What the suite forced

- The one-shot `crypto.hash()`, `outputLength` validation (equal to the
  digest size for non-XOF algorithms, `ERR_OUT_OF_RANGE`/`ERR_INVALID_ARG_TYPE`
  on bad values), `ERR_CRYPTO_HASH_FINALIZED` state transitions, and
  `Hash('sha256') instanceof Hash` without `new`.
- `HashCopyAfterDigest` reaches inside for `Symbol(kHandle)` and finalizes
  the handle directly — the JS handle keeps the same symbol-keyed layout.
- A minimal write/end/read stream surface on Hash/Hmac (`node:stream`'s
  Transform is not implemented; the stand-in covers the documented hash
  usage: `h.end(data); h.read()`).

## Not implemented

- [~] `hash_pipe_test` — needs a real `node:stream` PassThrough to pipe
  through the hash. The stub namespace has no `PassThrough`, so the group
  throws immediately (loud, not silently green). Unblocks when
  `node:stream` lands.
