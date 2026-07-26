# crypto-hkdf-test case ledger

Upstream `crypto_hkdf-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs) with no extra bindings.

The module under test is `node:crypto` in
`cells/crates/celld/prelude/node_crypto.js`: Workerd's `crypto_hkdf.ts`
validation over a new `$$hkdf` host op — a manual RFC 5869 extract+expand in
`js.rs` built from the `hmac` crate. Results are `ArrayBuffer`s (the suite
asserts `instanceof ArrayBuffer`); the 1024-byte info cap and 255×hashLen
length cap match Workerd's error classes.

`getHashes()` returns only what Cells implements (md5, sha1, sha224, sha256,
sha384, sha512) rather than Workerd's BoringSSL list — the suite derives keys
with every listed hash, so the list is a live claim, not documentation.

## Status

3 groups, 3 passing (including `hkdf_secret_key`, which feeds a
`createSecretKey` KeyObject as the IKM).
