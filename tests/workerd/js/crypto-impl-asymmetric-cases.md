# crypto-impl-asymmetric-test case ledger

Upstream `src/workerd/api/tests/crypto-impl-asymmetric-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run by
`workerd_crypto_impl_asymmetric_suite_runs_through_raw_v8` in
[`web_platform.rs`](web_platform.rs). The upstream `.wd-test` needs no
bindings, so the suite runs as-is.

## Why it was missing

`PORT-CHECKLIST.md:642` named this file as a WebCrypto source and it was
never ported. That is the gap `designs/wpt-harness.md` warns about: the
suite that would have exercised asymmetric keys was listed, skipped, and
then its absence read as "asymmetric keys are not tested" rather than
"asymmetric keys are not tested *because nobody ran this*". It was
vendored once celld had an asymmetric surface worth pointing it at, and
found four failures immediately.

## Status

All 5 groups pass; the ledger is empty.

## Fixed by this port

- [x] **Web Crypto `generateKey` refused every asymmetric algorithm.**
  `RSASSA-PKCS1-v1_5`, `RSA-PSS`, `ECDSA`, `ECDH`, `Ed25519` and
  Cloudflare's pre-standard `NODE-ED25519` spelling now generate real key
  pairs through the same host op `node:crypto`'s `generateKeyPairSync`
  uses. The reported algorithm echoes the name the caller asked for, so
  `NODE-ED25519` stays `NODE-ED25519`.
- [x] **A pathological RSA `publicExponent` reached the prime search.**
  Only 3 and 65537 are legal; anything else is now refused with Node's
  message before generation starts, which is the infinite loop
  `rsa_reject_infinite_loop_test` exists to prevent. celld generates with
  65537, so an explicit 3 is refused as unimplemented rather than
  silently substituted.
- [x] **`publicExponent` came back as the wrong type.** It is echoed as a
  `Uint8Array`, matching what workerd's `crypto_preserve_public_exponent`
  flag fixed; an `ArrayBuffer` there is the bug that flag is named after.
- [x] **A JWK with a non-string `alg` imported happily.** An `alg` that is
  not a string is not an algorithm name, and accepting it leaves a key
  claiming to be something it cannot be. A *mismatched* string is still
  accepted on EC keys, which is cloudflare/workerd#1403 and what
  `ecdhJwkTest` pins.
