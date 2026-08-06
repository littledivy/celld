# Outgrow the workerd suites before adopting WPT

**Status: PROPOSED (2026-08-06).** ry: `tests/wpt/` is eventually where we go,
but first work through what workerd has already given us and make sure those
tests are running.

## The correction that set the order

An earlier draft argued that WPT would have caught denoland/celld#124,
`crypto.subtle.verify` accepting HMAC only. That is not what happened, and the
truth points the other way.

The harness did catch it. `tests/workerd/js/web_platform.rs` runs 26 suites
from vendored workerd tests, and `CRYPTO_KEYS_KNOWN_FAILURES` holds 29 named
entries that are exactly this gap — `create_public_key`,
`public_key_tocryptokey`, `rsa_public_key_jwk_import`,
`ec_public_key_jwk_import` — above a comment saying so:

> Secret-key surface is real; every failure below needs asymmetric key
> machinery (PEM/DER/JWK parse, key generation, WebCrypto asymmetric import)
> Cells does not implement.

Those entries are **ours**, not workerd's. `crypto-keys-test.js` is vendored
verbatim, Cloudflare copyright intact; the ledger lives in our `.rs` and was
written in `a9fa62a4` (2026-07-25) in the same commit that imported the suite.
Twenty-nine failures were declared acceptable on day one, before anyone had
used the feature.

The comment names the mechanism and never the consequence: no asymmetric key
machinery means **nobody can verify a JWT**. A user found that in ten days.

So the lesson is not "we lack WPT". It is that a known-failure list is a claim
the gap is understood and accepted, and ours recorded the first half only.
Importing WPT now reproduces that moment at a far larger scale — a first run
with hundreds of failures and an expectations file written in the same commit.
We would get a bigger, better-organised version of what already went wrong.

## What we already have, unfinished

- **26 suites run** — URL, ENCODING, STREAMS, BLOB, FORM_DATA,
  COMPRESSION_STREAMS, five CRYPTO suites, HTTP, EVENTS, JS_RPC, STUB_STORAGE
  and the rest — through `CELLD_CONFORMANCE_WEB_PLATFORM_TESTS`, gated behind
  `celld_internal_tests` and executed by `deno task test:private`. They are in
  the nightly full tier, not the fast one.
- **Some are already WPT**, second-hand: workerd vendors the WPT URL and
  encoding corpora, so `urlConstructorTests` is the real thing.
- **Suites named in the checklist were never ported.**
  `tests/workerd/PORT-CHECKLIST.md:642` lists WebCrypto's sources as
  `crypto-extras-test.js`, `crypto-impl-asymmetric-test.js`,
  `crypto-streams-test.js` *and WPT `WebCryptoAPI`*. None of those three is in
  `tests/workerd/js/`. The file whose name is literally the missing feature
  was in scope and never imported.

## Do these first

1. **Audit every `*_KNOWN_FAILURES` entry** for the shape that failed us: an
   entry describing a *capability gap* rather than a genuine won't-fix. Cross
   it against `celld/docs/cloudflare-compat.md`. If the compat page does not
   name the gap, either the page is wrong or the entry is. The 29 crypto
   entries said "no asymmetric keys" while the page said only "verify other
   than HMAC" — an understatement that hid the JWT consequence.
2. **Port the checklist rows that were never ported**, starting with
   `crypto-impl-asymmetric-test.js`, and re-run. Some of what it covers now
   passes, since RSASSA-PKCS1-v1_5 and ECDSA verify landed in `4e71ab71`.
3. **Write the consequence, not the mechanism.** A ledger entry should say
   what an application cannot do. "No asymmetric key import" is a mechanism;
   "an application cannot verify an RS256 or ES256 JWT" is the thing that
   would have been read and acted on.
4. **Decide where the suites run.** Full tier only means a gap can sit unseen
   between nightlies. That may be right for cost; it should be a decision.

## Then, and only then, `tests/wpt/`

The shape, from `~/src/deno/tests/wpt/`: the suite as a pinned submodule,
`wpt.ts` with `setup`/`run`, a `runner/` holding the manifest and
`testharnessreport.js`, and an `expectations` file that turns a regression
into a diff.

What not to take: Deno runs WPT as a browser-shaped runtime with a live server
and `/etc/hosts` entries, for DOM and HTML tests that are not a Workers
runtime's surface. The relevant subset is what `cloudflare-compat.md` claims —
`url`, `encoding`, `streams`, `fetch`, `WebCryptoAPI`, structured clone,
`FileAPI`, `console` — which is a small fraction, and maps onto suites
`web_platform.rs` already names.

The rule for that import, learned here: **a first-run expectations file is a
work list with owners, not a baseline.** If it is allowed to be a baseline, do
not import it.

## Open questions

- Does the WPT server requirement disappear for the pure subset? Many `url`
  and `encoding` tests need no server; `fetch` does.
- Is `web_platform.rs` absorbed or kept? It covers Workers-specific behaviour
  (JS_RPC, STUB_STORAGE) that WPT does not, so probably kept — but two
  harnesses for one surface is the thing to avoid.
- Sparse checkout of the subset, before accepting a full suite clone.
