# encoding-test case ledger

Upstream: `src/workerd/api/tests/encoding-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim (no edits, so it
stays diffable against upstream). Run by `workerd_encoding_suite_runs_through_raw_v8`
in [`web_platform.rs`](web_platform.rs) via `tests/run.ts`
(`deno task test:private`).

This is the first suite through the Web-platform harness. The harness appends a
runner that enumerates the module's own exports through `cloudflare:workers`
`exports` and invokes each `{ test() }` group, so upstream stays untouched.

Prerequisite: this suite imports `node:assert`. Until Cells implemented that
module it resolved to the `__nodeStub` pass-through proxy, under which every
assertion silently succeeded — the whole suite would have reported green
without testing anything. See `feat(runtime): implement node:assert`.

## Passing

All 19 groups pass. `ENCODING_KNOWN_FAILURES` is empty.

## Fixed by this port

- [x] UTF-8 and UTF-16 **label aliases** were incomplete. Cells accepted only
  `utf-8`/`utf8`/`unicode-1-1-utf-8` and `utf-16`/`utf-16le`/`utf-16be`, and
  rejected other WHATWG labels for the *same* encodings — `unicode11utf8`,
  `unicode20utf8`, `x-unicode20utf8`, and the utf-16 aliases `ucs-2`,
  `unicode`, `unicodefeff`, `iso-10646-ucs-2`, `csunicode`, `unicodefffe`. The
  full label set for the implemented encodings is now accepted.

- [x] **WHATWG legacy decoders** (the 15 groups that were ledgered): every
  non-utf label now resolves through `encoding_rs` on the host, via four
  `$$textDecoder*` ops (label→canonical-name, new, decode, free). The
  utf-8/utf-16 decode paths went to the host too in celld.dev#155, so no
  encoding is decoded in JS any more; the host
  decoders keep native streaming state per instance (multibyte carry-over,
  ISO-2022-JP mode), freed on the final decode, on a fatal error, or by a
  FinalizationRegistry when a mid-stream decoder is abandoned.

- [x] `#bomSeen` was never reset when a non-stream decode completed, so a
  *reused* utf-8/utf-16 decoder refused to strip the BOM of a second stream
  (spec resets decoder state at each non-flush decode). Exposed by
  `decodeStreamingTest` once its windows-1252 label assertions passed.

- [x] encoding_rs 0.8 flushes a pending multibyte lead when fed an empty
  non-last chunk (Shift_JIS `0x82`, `""`, `0xA0` decoded to U+FFFD instead of
  あ). Per spec an empty streaming chunk is a no-op, so the decode op returns
  early without touching the native decoder.
