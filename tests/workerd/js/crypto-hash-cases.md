# crypto-hash-test case ledger

Upstream `crypto_hash-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs) with no extra bindings (the upstream
`.wd-test` declares none).

The module under test is `node:crypto` in
`cells/crates/celld/prelude/node_crypto.js`: Workerd's `crypto_hash.ts`
(itself adapted from Node) with the C++ `HashHandle` replaced by a JS handle
that buffers chunks and digests once through the `$$digest` host op. `copy()`
clones the buffered chunks; digest-after-digest matches Workerd's finalized
EVP context ("Hash context has already been finalized."). md5 and sha224
were added to the host op (RustCrypto `md-5`, `sha2::Sha224`).

## Status

6 groups, all passing.

## What the suite forced

- The one-shot `crypto.hash()`, `outputLength` validation (equal to the
  digest size for non-XOF algorithms, `ERR_OUT_OF_RANGE`/`ERR_INVALID_ARG_TYPE`
  on bad values), `ERR_CRYPTO_HASH_FINALIZED` state transitions, and
  `Hash('sha256') instanceof Hash` without `new`.
- `HashCopyAfterDigest` reaches inside for `Symbol(kHandle)` and finalizes
  the handle directly — the JS handle keeps the same symbol-keyed layout.
- Hash/Hmac as real streams. They started as a minimal write/end/read
  stand-in ("stream-lite"); when `node:stream` landed as a real lazy
  module, both were rebased onto the real `Transform` (as in Node and
  Workerd — `Transform.call(this, options)` plus a prototype rebase),
  which cleared `hash_pipe_test`: a real `PassThrough` pipes into the
  hash, `_flush` pushes the digest, and `digest('hex')` after the flush
  returns the cached result instead of throwing. Materializing
  `node:stream` inside `node:crypto` is lazy-on-lazy — only isolates that
  import crypto pay for the stream compile, mirroring Workerd's module
  graph where crypto imports node:stream.
