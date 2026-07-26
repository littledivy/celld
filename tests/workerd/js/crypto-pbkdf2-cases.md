# crypto-pbkdf2-test case ledger

Upstream `crypto_pbkdf2-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs) with no extra bindings.

The module under test is `node:crypto` in
`cells/crates/celld/prelude/node_crypto.js`: Workerd's `crypto_pbkdf2.ts`
validation (Node's exact ERR_* codes/messages) over a new `$$pbkdf2` host op
— a manual RFC 2898 PBKDF2-HMAC in `js.rs` built from the `hmac` crate (no
new KDF dependency). The digest allowlist and the 255×hashLen derived-key
cap (RangeError) live in JS, mirroring where Workerd's C++ throws.

## Status

8 groups, 8 passing (RFC 6070 vectors, argument dances, Float16Array-typed
inputs, the sha1/sha256 keylen caps).
