# crypto-keys-test case ledger

Upstream `crypto_keys-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs). The upstream `.wd-test` binds ~50 PEM
fixtures onto `env`; they are deliberately not vendored yet — every group
that reads them is a known failure for the deeper reason below, so the
fixtures land together with asymmetric key support.

The module under test is `node:crypto` in
`cells/crates/celld/prelude/node_crypto.js`: Workerd's `crypto_keys.ts` with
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

## Not implemented — asymmetric key machinery

Everything below needs PEM/DER/JWK key parsing, asymmetric key generation,
or WebCrypto asymmetric import (spki/pkcs8/EC-JWK) that Cells lacks.
`createPrivateKey`/`createPublicKey` validate their arguments like Workerd
and then throw `ERR_METHOD_NOT_IMPLEMENTED`; `generateKeyPairSync` does the
same after validation, so these groups fail loudly at the first real
operation.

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
