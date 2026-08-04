# Shrinking the celld binary (89 MB → target ~30–40 MB)

**Status: DONE (2026-08-04).** Landed at **64 MB** stripped / **24.1 MB**
gzip -9 for `x86_64-unknown-linux-gnu` (from 89 MB stripped). The plan's
~33–45 MB target was unreachable: the "~28 MB removable ICU" bucket below was
misdiagnosed. The embedded `deno_core_icudata` blob is 10.8 MB, and the
rusty_v8 152 prebuilt *also* carries the complete data (`icudtl_dat.o`,
10.9 MB, inside `librusty_v8.a` — full locales and `/\p{RGI_Emoji}/v` verified
against a binary with no `set_common_data_78` call at all). celld was linking
the same ICU twice; the fix was to delete the override entirely, not to gate
it. No `full-icu` feature, no runtime data file — the conformance corpus pins
the builtin coverage so a v8 bump that reduces it fails loudly. The rest of
the win is the release profile (fat LTO, `opt-level = "s"`, `panic = "abort"`,
strip — hello RPS flat, three interleaved A/B pairs) and dropping the second
HTTP/TLS stack aws defaults linked (hyper 0.14 with rustls 0.21 and ring,
next to the hyper 1 + aws-lc one celld uses) plus aws-config's SSO SDK
crates. V8's ~35 MB of code plus its builtin ICU is the floor of the current
approach. Owner of the landing `SPEC.binaryMB` number is the measurement
track; this is the engineering track.

## Measured baseline

`cross build --release -p celld` for `x86_64-unknown-linux-gnu`, then `strip`:
**~89 MB** on disk (118 MB unstripped). The landing page claims **21 MB** — off by
~4x. Distribution (`gzip -9`) is smaller and is what `install.sh` actually
downloads (`celld-<target>.gz`); measure and report both, but the on-disk figure
is what the landing row means today.

Section breakdown (`size -A`): `.text` ~51 MB, `.rodata` ~28 MB. Three buckets:

| bucket | ~size | nature |
| --- | ---: | --- |
| V8 code (`v8 = "152"`, prebuilt static lib) | ~35 MB | **inherent** — a prebuilt archive; LTO/opt-level cannot touch it |
| ICU data (`deno_core_icudata = "0.77"`, `.rodata`) | ~28 MB | **removable** — full `icudtl.dat`, embedded via `set_common_data_78` |
| aws-sdk-s3 + smithy + rustls + tokio/hyper + celld | ~26 MB | **prunable** — default build has no LTO, so all of aws-sdk's generated per-operation code links even though celld uses only Put/Get/List/Delete |

Run `cargo bloat --release --crates -p celld` (cargo-bloat is installed) to get
exact per-crate numbers before and after each lever.

## Lever 1 — ICU as runtime data, not embedded (biggest, ~27 MB)

Today `js.rs` calls `v8::icu::set_common_data_78(deno_core_icudata::ICU_DATA)`,
linking the full 28 MB blob. rusty_v8's prebuilt already contains a **reduced**
ICU; celld overrides it only to get Unicode property-of-strings tables that some
bundles use (`/\p{RGI_Emoji}/v`). So the data is optional for most apps.

Plan:
1. Put the `deno_core_icudata` dependency and the `set_common_data_78` call behind
   a non-default cargo feature `full-icu`. Default build links nothing extra and
   uses rusty_v8's built-in reduced ICU.
2. Add a runtime path: if `CELLD_ICU_DATA=/path/to/icudtl.dat` is set, `mmap`/read
   it and pass the bytes to `set_common_data_78` at V8 init (before
   `initialize_platform`). Operators who need full `Intl`/emoji-regex point at a
   data file; the binary stays small. Ship the file as a separate optional release
   asset (`icudtl.dat.gz`).
3. Keep `full-icu` for anyone who wants the fat single-file binary.

**Behavior to preserve/verify:** the `/\p{RGI_Emoji}/v` regex case and
`Intl.NumberFormat`/`DateTimeFormat` locale coverage. Add a conformance test that
(a) default binary: basic Intl works, emoji-regex may be reduced; (b) with
`CELLD_ICU_DATA`: full behavior returns. The existing ICU note in `js.rs` explains
the 77→78 symbol bump — keep it.

## Lever 2 — a real release profile (~10–20 MB of the aws-sdk bucket)

The workspace `celld/Cargo.toml` has `[workspace]` but **no `[profile.release]`**,
so release builds run with no LTO and `codegen-units = 16` — nothing prunes
aws-sdk's unused operations. Add:

```toml
[profile.release]
lto = "fat"
codegen-units = 1
opt-level = "z"     # measure vs "s"/3; "z" usually wins on this dep tree
panic = "abort"
strip = true
```

`panic = "abort"` also drops unwinding tables (`.eh_frame` was ~5.6 MB). Measure
each knob independently — `opt-level = "z"` can cost throughput, so re-run the
hello-world bench (below) after, and keep the profile only if the RPS regression
is acceptable; otherwise `opt-level = "s"`.

## Lever 3 — workspace dependency dedup + aws-sdk feature trim

`cargo tree -d` shows duplicate versions dragged in transitively: `base64`
0.21/0.22, `h2` 0.3/0.4, `hashbrown` 0.14/0.16/0.17, `digest` 0.10/0.11,
`getrandom` 0.2/0.3, `crypto-common`, `const-oid`, `cpufeatures`. Most are
transitive (aws-smithy pulling both `h2` majors is the notable one — check
whether an aws-sdk-s3 bump collapses it). Actions:
1. Introduce `[workspace.dependencies]` and hoist celld's **direct** deps so the
   three crates share one version each; this removes celld-authored dups.
2. Trim aws-sdk-s3 features to only what's used (no `rt-tokio` extras it doesn't
   need, behavior-versioned client only). Confirm rustls-vs-native-tls isn't
   double-linked.
3. Transitive dups (h2, hashbrown) mostly need upstream version alignment; note
   them but don't block on them — LTO already dedups a lot of their *code*.

Expected order of impact: Lever 1 (~27 MB) > Lever 2 (~10–20 MB) > Lever 3 (few
MB). Rough target: **~89 → ~33–45 MB** default, with a `full-icu` build and a
runtime ICU file for the rest.

## Next lever (not taken): one S3 client

The engine links two complete S3 clients: `aws-sdk-s3` (+ aws-config,
aws-runtime, smithy) in `crates/celld`, and `object_store` via `celld-ltx`.
celld's whole S3 surface is put/get/head/delete object, list-v2, head-bucket,
and etag CAS (`if-match`/`if-none-match`) — all of which `object_store`
covers. Converging on `object_store` would drop the aws-sdk tree entirely.
It is not a Cargo.toml edit: the credential chain narrows (env/static only —
probably fine for S3-compatible operators), and the `SdkError` classification
in `ownership_store`/`fleet` that the self-fence correctness argument leans
on would need reproving against `object_store`'s error type. Own design doc
if pursued.

## Validation gates
- `deno task check`, `cargo test --locked`, `deno task test:private` green.
- Conformance: the runtime still executes Workers/DOs (V8 init unchanged except
  the ICU source), Intl basic + `CELLD_ICU_DATA` full path both tested.
- Re-run the hello-world RPS bench after the profile change; record any delta.
- Report final `size` + `gzip` numbers; update `landing/src/App.tsx` `SPEC.binaryMB`
  and, if the download figure is what we advertise, say so in the row label.
