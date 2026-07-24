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

## Not implemented

- [~] `testFormDataSerializer` — the **write** direction: serializing a
  `FormData` into a multipart request body (`new Request(url, { body: fd })`
  generating a boundary and `Content-Type`). A separate feature from parsing.
- [~] `invalidFormData`, `testFormDataParser` — stricter
  `Content-Disposition` validation. Some malformed parts that must be rejected
  are currently accepted (e.g. a name or filename ending in a backslash).

## Performance

The multipart parser lives in the per-isolate harness. Isolate load was
measured across five rounds of 60 loads: 4106–4275 us, median ~4154 us, which
is unchanged from the pre-change baseline — V8 only pre-parses a function body
it never calls, so an unused parser costs effectively nothing.

Methodology note: a single-shot measurement of this ~4 ms operation carries
roughly +/-170 us of noise, enough to invent a regression that is not there.
Compare medians over rounds, not single runs.
