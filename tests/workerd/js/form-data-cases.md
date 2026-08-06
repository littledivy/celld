# form-data / navigator / misc case ledger

Upstream suites at commit `191a27f941300dd8956f2afeb66c10a651108c0b`, vendored
verbatim: `form-data-test.js`, `navigator-test.js`, `no-to-string-tag-test.js`,
`response-json.js`, `request-clone-test.js`. Run through
[`web_platform.rs`](web_platform.rs).

## Fixed by this port

`Request`/`Response`:

- [x] **`formData()` did not exist.** Real Worker bundles use it for form
  handling. Implemented for both `multipart/form-data` (boundary parsing,
  quoted or bare, `Content-Disposition` name/filename with backslash escapes,
  per-part `Content-Type`, files as `File`) and
  `application/x-www-form-urlencoded`.

`FormData` — the class existed but diverged from the spec in four ways:

- [x] **Values were not stringified.** `append('k', 0)` stored the number `0`
  rather than `"0"`.
- [x] **`set()` moved the entry.** It was `delete()` + `append()`, so the
  replaced entry jumped to the end. The spec replaces the first match *in
  place* and drops later matches.
- [x] **Iteration was a snapshot.** `forEach`/`entries` iterated a captured
  array, and `delete()` reassigned `_entries`, so entries appended by a
  callback were never visited (2 iterations where 4 are required). Iteration
  now holds an index and re-reads the live list; `delete()` splices in place.
- [x] **Iterators could not resume.** Exhausting an iterator on an empty
  `FormData` then appending must yield the new entry. Generators cannot do
  this — once returned they are done forever — so the iterator is now an
  index-holding object.
- [x] `forEach` now rejects a non-callable callback.

`navigator`:

- [x] Only `userAgent` was present. Added `hardwareConcurrency` (1),
  `language` (`"en"`) and `languages` (`["en"]`).

## Also fixed: the write direction, and a lenient parser

All three former known failures now pass; the ledger is empty.

- [x] **A `FormData` body was never serialized.** `new Request(url, { body:
  fd })` and `new Response(fd)` stringified it to `"[object FormData]"`, so
  posting a form sent five bytes short of nothing. Both constructors now share
  `__typedBody`, which serializes a `FormData` to `multipart/form-data` with a
  random 16-byte boundary and sets the `Content-Type`. `URLSearchParams` went
  the same way — it stringified correctly by accident but carried no
  `Content-Type`, so a receiver could not know it was urlencoded.
- [x] **A filename ending in a backslash was serialized, not refused.** It
  would escape the closing quote of the `Content-Disposition` parameter and
  run the header into the part body. Now a `TypeError`, with Workerd's
  message.
- [x] **The parser accepted eight kinds of malformed body.** It split on the
  delimiter and `continue`d past anything it could not read, so an empty body,
  a body whose boundary never appears, a truncated body with no closing
  delimiter, a bad terminal delimiter, a delimiter not followed by CRLF/LF/`--`,
  and a part with no blank line after its headers all parsed as "zero or more
  parts, no error". The parser now walks delimiters with `indexOf` and refuses
  each of those, so a corrupt upload fails instead of silently yielding the
  parts that happened to parse.
- [x] **A non-UTF-8 `charset` on a urlencoded body was ignored.** The body has
  already been decoded as UTF-8 by that point, so honouring `charset=big5` is
  impossible; it is now refused rather than mis-decoded.

## Performance

The multipart parser lives in the per-isolate harness. Isolate load was
measured across five rounds of 60 loads: 4106–4275 us, median ~4154 us, which
is unchanged from the pre-change baseline — V8 only pre-parses a function body
it never calls, so an unused parser costs effectively nothing.

Methodology note: a single-shot measurement of this ~4 ms operation carries
roughly +/-170 us of noise, enough to invent a regression that is not there.
Compare medians over rounds, not single runs.
