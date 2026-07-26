# crypto-random-test case ledger

Upstream `crypto_random-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run through
[`web_platform.rs`](web_platform.rs) with no extra bindings.

The module under test is `node:crypto` in
`cells/crates/celld/prelude/node_crypto.js`: Workerd's `crypto_random.ts`
(randomBytes/randomFill/randomInt/randomUUID over the `$$randomValues` host
op, so no WebCrypto 65,536-byte quota), with the C++
`randomPrime`/`checkPrimeSync` backend replaced by pure-JS BigInt
Miller–Rabin mirroring Workerd's `src/workerd/api/crypto/prime.c++`: the
8192-bit cap, the {12,11}/{24,23}/{60,59} add/rem allowlist (RangeErrors for
anything else), top-two-bits-set odd candidates (so a 3-bit prime is always
7, which the suite asserts), and safe primes via p ≡ 3 (mod 4) stepping.

## Status

7 groups, 7 passing.

Notable: `getRandomValuesIllegalInvocation` forced a Web IDL brand check on
the eager `crypto.getRandomValues` (a detached `webcrypto.getRandomValues`
must throw "Illegal invocation"; the module-level `getRandomValues` export
is bound and must not). `randomFillSyncDataView` pinned byteLength-based
fills for DataViews.
