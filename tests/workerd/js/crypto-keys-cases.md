# crypto-keys-test case ledger

Upstream `crypto_keys-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs). The upstream `.wd-test` binds ~50 PEM
fixtures onto `env`; they are deliberately not vendored yet — every group
that reads them is a known failure for the deeper reason below, so the
fixtures land together with asymmetric key support.

The module under test is `node:crypto` in
`celld/src/js/node_crypto.js`: Workerd's `crypto_keys.ts` with
the KeyObject hierarchy layered on Cells' plain-JS `CryptoKey`
(`kHandle`-keyed, `Reflect.construct` past the abstract constructor).
Implemented for real: `createSecretKey` (string/Buffer/DataView/ArrayBuffer,
always a detached copy), `SecretKeyObject` (`export()` as buffer and
`{kty:'oct'}` JWK, `symmetricKeySize`, timing-safe `equals` that refuses
non-extractable handles), `KeyObject.from(cryptoKey)`,
`generateKey`/`generateKeySync` for hmac/aes, and Workerd's full
`generateKeyPairSync` argument validation (Node's exact messages).
`node:util`'s `types.isKeyObject` now recognizes these via the
`__nodeKeyObjectClass` hidden global — this suite plus node-util's
`testTypes` were the drivers.

## Status

33 groups, 6 passing:

`secret_key_equals_test` (WebCrypto raw AES-CBC import was admitted to the
eager `_SECRET_KEY_ALGS` for it), `secret_key_test`,
`generate_hmac_secret_key`, `generate_aes_secret_key`,
`generate_key_pair_arg_validation` (validation-only, no generation needed),
`regression_create_secret_key_dataview`.

## Status: 10 of 33 groups pass, up from 6

**Key import works.** `createPublicKey` and `createPrivateKey` read PEM, DER
and JWK for RSA, EC P-256 and Ed25519, report `asymmetricKeyType` and
`asymmetricKeyDetails`, derive a public key from a private one, and export to
DER or JWK. The 45 upstream PEM fixtures the `.wd-test` binds onto `env` are
now vendored under `fixtures/`, so the groups reach the code they name.

**Vendoring the fixtures is what corrected the record.** Before it, this
ledger said every group failed for want of asymmetric machinery, and a later
edit of mine claimed they all failed merely because the fixtures were absent.
Both were guesses. Running it with the fixtures bound moved the failures from
"fixture undefined" to real algorithm errors and turned four groups green:
`private_key_import_type`, `rsa_private_key_jwk_import`,
`rsa_public_key_jwk_import`, `ec_public_key_jwk_import`.

Three real bugs surfaced only once the fixtures were there, all now fixed:
`asymmetricKeyDetails.publicExponent` was a string where Node reports a
BigInt; DER import trusted the caller's `type` where Node sniffs (the suite
requires the same PKCS#1 blob to import as `pkcs1`, `pkcs8` *and* `sec1`);
and the host's `crypto: ` error prefix leaked into messages that
`throws(fn, { message })` compares exactly.

## What each remaining failure waits on

- **`generateKeyPairSync`** — 9 entries: every `generate_*`, plus
  `export_encrypted_private_key` and `export_encrypted_ec_private_key`, which
  generate before they export. Not implemented for any type.
- **An algorithm celld carries no crate for** — 8 entries. DSA:
  `private_key_hmac_fails`, `private_key_jwk_export`,
  `private_key_tocryptokey` and `export_public_key_jwk` all read
  `dsa_private.pem`, and `public_key_tocryptokey` reads a DSA SPKI. DH:
  `create_public_key`, `create_private_key_test_generic`. X25519:
  `ed_private_key_jwk_import`. Adding `dsa`, a DH implementation or
  `x25519-dalek` is a dependency decision, not an oversight.
- **Encrypted PKCS#8** — `asymmetric_key_equals_test`.
- **Two genuine gaps in the import path** — `private_key_import_rsa_der`
  wants a SEC1 blob declared `pkcs8` to fail in a case the sniffing rule still
  admits; `ec_private_key_jwk_import` needs an EC JWK error path celld words
  differently.

One entry will not clear by implementing anything: `private_key_tocryptokey`
asserts that `toCryptoKey()` **throws**, which workerd still does — its own
TODO says the conversion "currently does not work". celld implements it. Being
more capable than Cloudflare is its own compatibility question, the same shape
as `namedServiceBinding`: code written against celld would not run there.

- [~] `asymmetric_key_equals_test` — spki + EC-JWK WebCrypto import.
- [~] `create_private_key_test_generic`, `private_key_import_type`,
  `private_key_import_rsa_der`, `private_key_jwk_export`,
  `rsa_private_key_jwk_import`, `ec_private_key_jwk_import`,
  `ed_private_key_jwk_import` — createPrivateKey (PEM/DER/JWK parse).
- [~] `private_key_hmac_fails`, `private_key_tocryptokey` — need a working
  createPrivateKey before their actual assertion is reachable.
- [~] `create_public_key`, `public_key_tocryptokey`,
  `export_public_key_jwk`, `rsa_public_key_jwk_import`,
  `ec_public_key_jwk_import`, `ed_public_key_jwk_import` — createPublicKey.
- [~] `generate_rsa_key_pair_modulus_cap`, `generate_rsa_key_pair`,
  `generate_rsa_key_pair_enc`, `generate_ec_key_pair`,
  `generate_ed25519_key_pair`, `generate_x25519_key_pair`,
  `generate_dh_key_pair_by_length`, `generate_dh_key_pair_prime_size_cap`,
  `generate_ed_keypair_promisified`, `export_encrypted_private_key`,
  `export_encrypted_ec_private_key` — generateKeyPairSync generation and
  encrypted export.
