# Shrinking the celld binary (89 → 64 MB)

**Status: DONE in `49a85c7` (2026-08-04).** Landed at **64 MB** stripped /
**24.1 MB** gzip -9 for `x86_64-unknown-linux-gnu`, from **89 MB** stripped
(118 MB unstripped). The plan's ~33–45 MB target was unreachable because its
biggest lever rested on a misdiagnosis.

## The double-ICU misdiagnosis (Lever 1, disproven)

The plan counted "~28 MB removable ICU": drop the embedded
`deno_core_icudata` blob behind a `full-icu` feature plus a runtime
`CELLD_ICU_DATA` file. Wrong twice over. The embedded blob is 10.8 MB, not
28, and the rusty_v8 152 prebuilt **already carries the complete ICU data**
(`icudtl_dat.o`, 10.9 MB, inside `librusty_v8.a` — full locales and
`/\p{RGI_Emoji}/v` verified against a binary with no `set_common_data_78`
call at all). celld was linking the same ICU twice; the fix was to delete
the override entirely. **Never re-embed icudtl.dat.** No `full-icu`
feature, no runtime data file — the conformance corpus pins the builtin
coverage so a v8 bump that reduces it fails loudly.

## Where the 25 MB actually came from

- **Release profile** (there was none — no LTO, `codegen-units = 16`):
  fat LTO, `codegen-units = 1`, `opt-level = "s"`, `panic = "abort"`
  (dropped ~5.6 MB of `.eh_frame`), strip. Hello-world RPS stayed flat
  across three interleaved A/B pairs, so the profile kept `"s"`.
- **Dropping the second HTTP/TLS stack** aws defaults linked (hyper 0.14
  with rustls 0.21 and ring, next to the hyper 1 + aws-lc stack celld uses)
  plus aws-config's SSO SDK crates.

## The floor

V8's ~35 MB of code (a prebuilt static archive LTO cannot touch) plus its
builtin ICU is the floor of the current approach. The next lever — one S3
client, dropping the aws-sdk tree for the `object_store` the tree already
linked via `celld-ltx` — got its own design and shipped:
[[s3-client-dedup]].

The landing `SPEC.binaryMB` number is owned by the measurement track;
distribution (`gzip -9`) is what `install.sh` downloads, the on-disk figure
is what the landing row means.
