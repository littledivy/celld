# url-test case ledger

Upstream: `src/workerd/api/tests/url-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim. Run by
`workerd_url_suite_runs_through_raw_v8` in [`web_platform.rs`](web_platform.rs).

Cells' `URL`/`URLSearchParams` are a lifted deno3 implementation over the Rust
`url` crate (2.5.8): the crate parses, and the JS layer owns the accessors,
setters and serialization. Every bug this suite found was in that JS layer —
the setters had no spec-conformance coverage before this port.

## Passing

All 20 groups except `urlConstructorTests`, including the `constructAndGet`
corpus, all `urlSearchParams*` groups, `urlToJson`, `urlSetSearch`,
`urlParseStatic`, `urlSegfaultRegression`, `urlSearchParamsPipe`, and the
three `urlPattern*` groups (`urlPatternBasics`, `urlPatternFun`,
`urlPatternExecWithNestedRegexGroups`) since `URLPattern` landed: the
`urlpattern` crate parses patterns and canonicalizes match inputs behind
two host ops, and a lazy JS prelude executes the compiled component
regexes as plain `RegExp` (Deno's split).

## Fixed by this port

- [x] **Scheme-default ports were never dropped.** Per the URL serializer a
  port equal to its scheme's default is not serialized. Setting
  `protocol`, `port` or `host` kept it, so `new URL('https://example.com:80/')`
  with `protocol = 'http'` serialized as `http://example.com:80/` instead of
  `http://example.com/`. All three setters now consult a special-scheme
  default-port table (ftp 21, http 80, https 443, ws 80, wss 443).
- [x] **The `search` setter did not percent-encode.** `url.search = '#'`
  stored `?#`, which re-parses as an empty query plus a fragment, instead of
  `?%23`. The setter now applies the WHATWG query percent-encode set (C0
  controls, space, `"`, `#`, `<`, `>`, DEL, and non-ASCII as UTF-8), leaving
  `%` alone so pre-encoded input is not double-encoded.
- [x] **`URLSearchParams` rejected callable record inits.** The constructor
  tested `typeof init === 'object'`, but WebIDL `object` includes callables, so
  `new URLSearchParams(DOMException)` produced an empty instance instead of
  enumerating the interface's constants.
- [x] **`DOMException` had none of its WebIDL legacy constants.** It was a bare
  `class DOMException extends Error`. All 25 (`INDEX_SIZE_ERR` = 1 through
  `DATA_CLONE_ERR` = 25) are now defined on both the interface object and its
  prototype, enumerable and non-writable, in spec order.
- [x] **The form-urlencoded serializer under-escaped.** It relied on
  `encodeURIComponent`, which leaves `!`, `'`, `(`, `)` and `~` unescaped,
  while the urlencoded set exempts only ASCII alphanumerics and `*`, `-`, `.`,
  `_`. `~` now serializes as `%7E`.

Construction is unaffected: `_apply()` writes the parser's already-encoded
fields directly rather than going through the setters, so the `new URL(...)`
path carries none of the added work.

## Not implemented

- [~] `urlConstructorTests` — runs the full WPT URL constructor corpus and
  aborts at the first mismatch, so it gates on the *parser*, not the JS layer.
  Current first mismatch: input `C|/` with base `file://host/dir/file` should
  resolve to `file://host/C:/`, but the `url` crate drops the host and yields
  `file:///C:/`. Windows drive-letter file URLs carry no meaning for a
  server-side Workers runtime, so this is recorded rather than worked around
  in the host op. Cases behind it are unknown until it is addressed.
