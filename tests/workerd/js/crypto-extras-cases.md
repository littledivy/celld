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

## crypto-extras: all 9 groups pass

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

- [x] **AES-CBC and AES-CTR did not exist.** celld implemented AES-GCM
  only. Both now work for 128- and 256-bit keys, CBC with PKCS#7 padding.
  The CTR counter block is copied before use: it belongs to the caller, and
  `aesCounterOverflowTest` exists precisely because incrementing it in
  place is an easy and invisible mistake.
- [x] **AES-GCM accepted only a 12-byte IV, and said nothing when it
  didn't.** `op_webcrypto_aes_encrypt` began `if iv.len() != 12 { return; }`
  — a silent early return that surfaced as "AES-GCM encrypt failed". Web
  Crypto permits any IV length; 96 bits is a recommendation. 128-bit IVs now
  work, with J0 derived by GHASH per NIST SP 800-38D.
- [x] **A zero-length IV was refused for the wrong reason and with the
  wrong message.** It must be refused — GCM with no IV is unsafe — but by
  name: `AES-GCM IV must not be empty.` An earlier attempt here made it
  *succeed*, which the suite caught immediately.
- [x] **Two parallel AES-GCM implementations, with different
  capabilities.** `crypto_operation`'s `aes-gcm-encrypt`/`decrypt` arms
  supported 256-bit keys only and had no JS caller at all; the live path is
  the `$$aesEncrypt` op, which supported both key sizes. The dead pair is
  deleted. Exactly the hazard `finding-parallel-implementations` describes,
  and it cost real time here: the first fix went into the dead copy.

- [x] **ECDH did not exist.** `deriveBits` and `deriveKey` now work on
  P-256, P-384 and P-521 — no new crates, only the `ecdh` feature on curves
  already present. `length` may be null or undefined, a recent spec change:
  the shared secret is the curve's field size, so there is a right answer
  without being told one. A shorter length truncates; a longer one is
  refused rather than padded, which would silently weaken the derived key.

The ledger is empty.
