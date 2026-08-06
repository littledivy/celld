# Running WPT directly

**Status: PROPOSED (2026-08-06).** ry: we should be running WPT, and
`tests/wpt/` is a reasonable home, leveraging what Deno does.

## What exists today, so we do not rebuild it

There is a web-platform harness already: `tests/workerd/js/web_platform.rs`,
1,570 lines, running 26 suites — URL, ENCODING, STREAMS, BLOB, FORM_DATA,
COMPRESSION_STREAMS, CRYPTO_HASH/HMAC/RANDOM/HKDF/KEYS, HTTP, EVENTS,
TRANSFORM_STREAMS, JS_RPC, and the rest — each with a `*_KNOWN_FAILURES`
ledger naming what fails and why.

Some of those already *are* WPT, arriving second-hand: workerd vendors the
WPT URL and encoding corpora, so `urlConstructorTests` is the real WPT URL
corpus. Its one known failure is recorded honestly — `C|/` against
`file://host/dir/file` keeps the host in WPT and drops it in the Rust `url`
crate, judged parser-level and irrelevant to a server-side runtime.

So this is not a greenfield harness. It is a second source of truth for the
same surface, and the reason to add it is that workerd's vendored subset is
chosen for workerd's needs, not ours, and lags upstream.

## Why it is worth it

Two of the four issues fixed on 2026-08-06 were Web Platform conformance
gaps, and WPT covers both directly. `crypto.subtle.verify` accepted HMAC only
(denoland/celld#124) — WebCrypto's WPT suite exercises RSASSA-PKCS1-v1_5 and
ECDSA verification thoroughly, and would have failed loudly on a surface we
shipped and documented as partial without knowing how partial.
`serializeAttachment` losing Date and Map (denoland/celld#126) is structured
clone, which WPT also covers.

Both were found by a user, not by us. That is the argument.

## What to take from Deno

`~/src/deno/tests/wpt/` is the model:

- The WPT suite is a git submodule at `tests/wpt/suite`, pinned.
- `wpt.ts` is the entry point: `setup`, `run`, and an update flow.
- `runner/` holds `runner.ts`, `utils.ts`, `manifest.json`,
  `testharnessreport.js`, and an `expectations` file.
- Setup needs Python 3.11 for the WPT server and `/etc/hosts` entries.

The expectations file is the part to copy without modification in spirit: it
records per-test pass/fail so a regression is a diff, not a judgement. That is
the same discipline `*_KNOWN_FAILURES` already applies here, which makes the
two harnesses compatible in philosophy.

## What not to take

Deno runs WPT as a browser-shaped runtime with a live WPT server and hosts
entries. celld is a Workers runtime: most of WPT — DOM, HTML, CSS, workers-as-
browser-workers — is not our surface and never will be. Importing the whole
runner drags in a server and a hosts requirement for tests that cannot apply.

The relevant subset is the surface `celld/docs/cloudflare-compat.md` claims:
`url`, `encoding`, `streams`, `fetch`, `WebCryptoAPI`, `html/webappapis/
structured-clone`, `FileAPI`, `console`. That is a small fraction, and it maps
onto the suites `web_platform.rs` already names.

## Shape

1. `tests/wpt/suite` — the upstream suite as a pinned submodule.
2. `tests/wpt/run.ts` — loads a directory of WPT tests, serves the
   `testharness.js` shim, executes each inside a celld Worker, and reports.
   The existing `web_platform.rs` already solves the hard half of this:
   loading a suite script into a cell and collecting results.
3. `tests/wpt/expectations.json` — per-test status, checked in. A newly
   passing test is as much a diff as a newly failing one.
4. `deno task test:wpt`, and the full tier in CI, not the fast one.

The first slice should be `WebCryptoAPI`, because it is the one where we
already know we were wrong and cannot presently say how wrong.

## Open questions

- Does the WPT server requirement disappear for the subset we care about? Many
  `url` and `encoding` tests are pure and need no server; `fetch` is not.
  Scope the first slice to the pure ones and find out.
- Does `web_platform.rs` get retired, absorbed, or kept alongside? Keeping two
  harnesses for one surface is the thing to avoid, but its suites cover
  Workers-specific behaviour (JS_RPC, STUB_STORAGE) that WPT does not.
- The submodule is large. Sparse checkout of the subset is worth trying before
  accepting a full clone in the private repo.
