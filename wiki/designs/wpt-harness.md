# Outgrow the workerd suites before adopting WPT

**Status: THE FIRST PART IS DONE (2026-08-06).** ry: `tests/wpt/` is
eventually where we go, but first work through what workerd has already given
us and make sure those tests are running. That first part ran to completion in
one session; see "What running them found" below. `tests/wpt/` is unchanged as
the destination and unstarted.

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

## What we had when this was written

- **26 suites ran** — URL, ENCODING, STREAMS, BLOB, FORM_DATA,
  COMPRESSION_STREAMS, five CRYPTO suites, HTTP, EVENTS, JS_RPC, STUB_STORAGE
  and the rest — through `CELLD_CONFORMANCE_WEB_PLATFORM_TESTS`, gated behind
  `celld_internal_tests` and executed by `deno task test:private`. They are in
  the nightly full tier, not the fast one. **Now 30.**
- **Some are already WPT**, second-hand: workerd vendors the WPT URL and
  encoding corpora, so `urlConstructorTests` is the real thing.
- **Suites named in the checklist were never ported.**
  `tests/workerd/PORT-CHECKLIST.md:642` listed WebCrypto's sources as
  `crypto-extras-test.js`, `crypto-impl-asymmetric-test.js`,
  `crypto-streams-test.js` *and WPT `WebCryptoAPI`*. None of the three was in
  `tests/workerd/js/`. The file whose name is literally the missing feature
  was in scope and never imported. **All three are vendored now**; WPT
  `WebCryptoAPI` is not, and is the one remaining reason to want `tests/wpt/`.

## What running them found

Every item below was done. The corpus went 207 to 214 groups and stayed at
~10 s. **Roughly twenty defects surfaced, all of them by running a suite
nobody had run; none by reading the code.** That ratio is the finding, more
than any individual bug.

1. **The ledger audit happened, and the ledgers were wrong in both
   directions.** `crypto-keys` went from 27 entries to 6, `form-data` and
   `crypto-extras` to zero. But the instructive case was
   `urlConstructorTests`: one line said "Windows drive letters", and
   measuring it — ten minutes — showed **497 cases, 23 failing, plus a
   `blob:` origin bug in an unrelated scheme**. A single entry had hidden 473
   passing cases and a real defect. Re-measure before trusting any entry that
   aborts on first mismatch.
2. **The unported checklist rows were the richest seam.**
   `crypto-impl-asymmetric-test.js`, `crypto-extras-test.js` and
   `crypto-streams-test.js` were all named at `PORT-CHECKLIST.md:642` and all
   unported. Between them: Web Crypto `generateKey` refusing every asymmetric
   algorithm, `DigestStream` absent, `subtle.timingSafeEqual` absent, an EC
   JWK whose `d` contradicted its `x`/`y` importing happily, AES-GCM silently
   accepting only 12-byte IVs — and, with the widest blast radius,
   **`TextEncoder.encode()` returning a view onto a 4x-oversized buffer**, so
   `encode(s).buffer` carried up to three times the bytes of trailing
   garbage. Twenty-six vendored suites had not caught that one.
3. **"Consequence, not mechanism" held up.** Every surviving entry now says
   what an application cannot do. Two entries survive by *decision* rather
   than absence, and say so: `toCryptoKey()` is implemented where workerd's
   TODO still throws, and DH is four entries nobody is likely to reach.
4. **Where the suites run is still nightly-only** — but the fast gate now
   runs `cargo fmt --check` and a `cargo check --all-targets` of the corpus
   under `--cfg celld_internal_tests`. That does not run the corpus; it
   proves it still compiles against the engine, which is what four breaks on
   `main` needed and did not have.

## One rule this added

**A suite that hangs rather than fails belongs in a design note, not the
corpus.** `abortsignal-test.js` was vendored, run, and removed:
`rpcRequestSignal` stalls until the handler budget expires, so the suite
costs 302 s against a ~10 s corpus, and ledgering does not help because a
ledgered group still runs. It found nine real failures, recorded in
[[abortsignal-over-rpc]]. Land it when `AbortSignal` crosses RPC — the stall
is *waiting for an abort that never arrives*, so the feature removes it.

Deleting the file was deliberate over the two tempting alternatives:
registered-and-`#[ignore]`d, or vendored-but-unregistered. The second is the
exact shape that hid the asymmetric-crypto gap — a suite present on disk,
absent from every run, and its silence read as "this surface is fine".

## Do these next

1. **Keep vendoring suites that need no bindings and fail fast.**
   `streams-*` edge cases, `headers-immutable-prototype`,
   `structuredclone-error-serialize`, `scheduler`, `reporterror`. Each tests
   surface `cloudflare-compat.md` claims outright.
2. **`websocket-hibernation`** is the one to want most — celld's flagship
   feature, and its suite has never run here.
3. **`AbortSignal` over RPC**, which unblocks re-vendoring
   `abortsignal-test.js` and removes its 302 s stall. Seven of its nine
   failures are that one gap. See [[abortsignal-over-rpc]].
4. **`signal.onabort` is inert** — `dispatchEvent` walks registered listeners
   only, so the property form silently does nothing. An accessor that adds a
   listener double-invoked three passing groups; the cause is unexplained and
   worth ten minutes with fresh eyes.
5. **Re-measure `urlConstructorTests`** whenever it is revisited, by the
   method in its ledger comment. Its status line still says nothing about the
   497 cases behind it.

## Then, and only then, `tests/wpt/`

132 of workerd's 177 suites are still unvendored, and the ones testing surface
`cloudflare-compat.md` claims outright are worth more per hour than WPT is.
`streams-*` edge cases, `headers-immutable-prototype`,
`structuredclone-error-serialize` and `websocket-hibernation` all need no
bindings.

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
