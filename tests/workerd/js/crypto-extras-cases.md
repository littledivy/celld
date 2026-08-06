# crypto-extras / crypto-streams case ledger

Upstream `src/workerd/api/tests/crypto-extras-test.js` and
`crypto-streams-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Neither
`.wd-test` binds anything. Run by
`workerd_crypto_extras_suite_runs_through_raw_v8` and
`workerd_crypto_streams_suite_runs_through_raw_v8` in
[`web_platform.rs`](web_platform.rs).

The last two WebCrypto sources `PORT-CHECKLIST.md:642` named and nobody
ported. Between them they found six defects on first run.

## crypto-streams: all 4 groups pass

- [x] **`crypto.DigestStream` did not exist.** It is Cloudflare's, not Web
  Crypto: a `WritableStream` that hashes what is written and resolves
  `digest` on close. Implemented over the existing digest ops, including
  `bytesWritten` as a BigInt and `Symbol.dispose`.
- [x] **CRC32, CRC32C and CRC64-NVME.** Not digests, but DigestStream
  accepts them because S3 and the AWS SDKs checksum with them — a Worker
  computing an upload checksum needs them. One crate (`crc`).
- [x] **Disposing a stream did not stop it.** `Symbol.dispose` now errors
  the stream, so a later `write()` rejects with the same reason instead of
  succeeding into a digest nobody will resolve. Disposing twice is a no-op.

## crypto-extras: 5 of 9 groups pass

- [x] **`TextEncoder.encode()` returned a view onto a 4x-oversized
  buffer.** The scratch buffer is `input.length * 4` and `encode` returned
  `subarray(0, written)`. `encode(s).buffer` is a common idiom — into
  `crypto.subtle`, into a `Blob` — and it carried up to three times the
  bytes of trailing garbage. This is the bug in this file with the widest
  blast radius, and nothing in 26 vendored suites had caught it.
- [x] **`crypto.subtle.timingSafeEqual` did not exist.** Cloudflare's
  extension, and a security primitive: comparing a MAC or signature with
  `===` leaks by timing.
- [x] **MD5 was refused by `digest`.** The host op has always implemented
  it; only the JS allowlist omitted it. Cloudflare accepts MD5 here.
- [x] **`exportKey` could not export an asymmetric key.** `spki`, `pkcs8`
  and `jwk` now all work, through the same host op `node:crypto` uses.
- [x] **An EC JWK whose `d` did not match its `x`/`y` imported happily.**
  Two different keys in one object: signing with it produces signatures
  that do not verify against the public point the caller believes they
  imported. Now refused.

## Not implemented

- [~] `cryptoZeroLength`, `aesCounterOverflowTest` — AES-CBC and AES-CTR.
  celld implements AES-GCM only.
- [~] `cryptoGcmIvZeroLength` — a zero-length AES-GCM IV. The `aes-gcm`
  crate refuses one, and it deserves refusing: a zero IV makes GCM
  catastrophically insecure the moment a key is reused. Cloudflare allows
  it; matching that would mean vendoring the primitive.
- [~] `deriveBitsNullLength` — ECDH `deriveBits` on P-384. celld has no key
  derivation at all, and generates P-256 only.
