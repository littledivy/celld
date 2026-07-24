# encoding-test case ledger

Upstream: `src/workerd/api/tests/encoding-test.js` at commit
`191a27f941300dd8956f2afeb66c10a651108c0b`, vendored verbatim (no edits, so it
stays diffable against upstream). Run by `workerd_encoding_suite_runs_through_raw_v8`
in [`web_platform.rs`](web_platform.rs) via `cargo test -p celld --features
private-tests`.

This is the first suite through the Web-platform harness. The harness appends a
runner that enumerates the module's own exports through `cloudflare:workers`
`exports` and invokes each `{ test() }` group, so upstream stays untouched.

Prerequisite: this suite imports `node:assert`. Until Cells implemented that
module it resolved to the `__nodeStub` pass-through proxy, under which every
assertion silently succeeded — the whole suite would have reported green
without testing anything. See `feat(runtime): implement node:assert`.

## Passing

- [x] `textEncoderTest` — `TextEncoder` encode/encodeInto.
- [x] `encodeWptTest` — the WPT-derived encode corpus.
- [x] `utf16leFastTrack` — the utf-16le decode fast path.
- [x] `textDecoderStream` — `TextDecoderStream` over utf-8.

## Fixed by this port

- [x] UTF-8 and UTF-16 **label aliases** were incomplete. Cells accepted only
  `utf-8`/`utf8`/`unicode-1-1-utf-8` and `utf-16`/`utf-16le`/`utf-16be`, and
  rejected other WHATWG labels for the *same* encodings — `unicode11utf8`,
  `unicode20utf8`, `x-unicode20utf8`, and the utf-16 aliases `ucs-2`,
  `unicode`, `unicodefeff`, `iso-10646-ucs-2`, `csunicode`, `unicodefffe`. The
  full label set for the implemented encodings is now accepted.

  Note `ansi_x3.4-1968`, `ascii`, and `us-ascii` are **not** utf-8 labels: the
  Encoding Standard maps them to windows-1252, so they correctly remain
  invalid until that decoder exists.

## Not implemented — legacy decoders

Cells implements utf-8, utf-16le, and utf-16be only. The groups below each
require a WHATWG *legacy* decoder, which is a decoder-table feature rather than
a bug. They are listed in `ENCODING_KNOWN_FAILURES`; the harness fails if one
starts passing, so landing a decoder forces the ledger to be updated.

- [~] `decodeStreamingTest` — needs windows-1252 (via `ansi_x3.4-1968`).
- [~] `windows1252Decode` — windows-1252.
- [~] `big5`, `big5OrphanedLeadOnFlush`, `legacyStreamEmptyInput`,
  `replacementPushbackAsciiCharactersLoose` — Big5.
- [~] `gbkDecoderIsGb18030Decoder`, `gbkVersionAndRanges`,
  `gb18030VersionAndRanges`, `gb18030OverridesEmbedded`,
  `fatalStreamGb18030Gbk` — GBK/GB18030.
- [~] `stickyMultibyteStateIso2022JpLoose` — ISO-2022-JP.
- [~] `xUserDefinedDecode`, `xUserDefinedFatal` — x-user-defined.
- [~] `allTheDecoders` — exercises the whole registry (first missing label
  observed: `866`/IBM866), so it passes only once the legacy set is complete.

Implementing the legacy set is a sizeable data-table addition. Worth scoping
against real Wrangler bundles before committing to it: `TextDecoder('utf-8')`
dominates in practice, and each legacy decoder carries an index table.
