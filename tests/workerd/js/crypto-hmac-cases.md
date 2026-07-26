# crypto-hmac-test case ledger

Upstream `crypto_hmac-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs) with no extra bindings.

The module under test is `node:crypto` in
`cells/crates/celld/prelude/node_crypto.js`: Workerd's `crypto_hash.ts` Hmac
with the C++ `HmacHandle` mapped onto the `$$hmacSign` host op (key material
buffered, one HMAC at digest time). Keys may be strings, buffers,
`KeyObject`s (`createSecretKey`), or WebCrypto `CryptoKey`s.

## Status

3 groups, 3 passing (Wikipedia + RFC 4231 + RFC 2202 vectors over md5, sha1,
sha224, sha256, sha384, sha512 — md5/sha224 were added to the host ops for
this suite).

Notable semantics the suite pinned down: `Hmac` digest-after-digest returns
empty (not a throw, unlike `Hash`); a throwing `toString` on the digest
encoding surfaces the user error (`Buffer.toString` coerces the encoding);
`createHmac(null)` reports Node's exact `ERR_INVALID_ARG_TYPE` message.
