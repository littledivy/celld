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

## Status: 25 of 33 groups pass, up from 6

**Key import works.** `createPublicKey` and `createPrivateKey` read PEM, DER
and JWK for RSA, EC P-256 and Ed25519, report `asymmetricKeyType` and
`asymmetricKeyDetails`, derive a public key from a private one, and export to
DER or JWK. The 45 upstream PEM fixtures the `.wd-test` binds onto `env` are
now vendored under `fixtures/`, so the groups reach the code they name.

**Vendoring the fixtures is what corrected the record.** Before it, this
ledger said every group failed for want of asymmetric machinery, and a later
edit of mine claimed they all failed merely because the fixtures were absent.
Both were guesses. Running it with the fixtures bound moved the failures from
"fixture undefined" to real algorithm errors and turned six groups green:
`private_key_import_type`, `rsa_private_key_jwk_import`,
`rsa_public_key_jwk_import`, `ec_public_key_jwk_import`,
`ec_private_key_jwk_import` and `private_key_import_rsa_der`.

Five real bugs surfaced only once the fixtures were there, all now fixed:

1. `asymmetricKeyDetails.publicExponent` was a string where Node reports a
   BigInt.
2. DER import trusted the caller's `type`. Node sniffs, but asymmetrically:
   `pkcs8` is **exact**, and every other hint falls back. A PKCS#8 blob
   imports whether it is called `pkcs1`, `pkcs8` or `sec1`; a PKCS#1 blob
   called `pkcs8` must fail. The suite pins both halves, and its own comment
   on the second is "just like with Node.js ... tho oddly sec1 is ok. Silly
   software."
3. The host's `crypto: ` throw prefix leaked into messages that
   `throws(fn, { message })` compares exactly.
4. A failed DER import reported celld's wording; Node says
   `Failed to parse private key`.
5. EC and OKP JWKs were validated in the wrong order. Node reports missing
   parameters as crv, then x, then y, then d — so a *private* EC JWK with no
   `x` names `x`, not `d`, even though only `d` is needed to build the key.

## What each remaining failure waits on

- **`generateKeyPairSync`** — 12 entries: every `generate_*`, plus
  `ed_public_key_jwk_import` and both `export_encrypted_*`, which generate
  before they do anything else. Not implemented for any type.
- **An algorithm celld carries no crate for** — 8 entries. DSA:
  `private_key_hmac_fails`, `private_key_jwk_export`,
  `private_key_tocryptokey` and `export_public_key_jwk` all read
  `dsa_private.pem`, and `public_key_tocryptokey` reads a DSA SPKI. DH:
  `create_public_key`, `create_private_key_test_generic`. X25519:
  `ed_private_key_jwk_import`. Adding `dsa`, a DH implementation or
  `x25519-dalek` is a dependency decision, not an oversight.
- **Web Crypto `importKey` for a pkcs8 asymmetric key** —
  `asymmetric_key_equals_test`. Encrypted PKCS#8 itself now works, in both
  directions, via `pkcs8`'s `encryption` feature (6 added crates: pkcs5,
  pbkdf2, scrypt, salsa20, cbc, block-padding).
- **`node:crypto` one-shot `sign()`** — `ed_public_key_jwk_import` imports the
  key fine, then signs with it.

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
