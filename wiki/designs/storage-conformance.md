# Storage conformance: proving the bucket can fence, before it matters

**Status: shipped (2026-08-13), unreleased.** Merged as
[denoland/celld.dev#38](https://github.com/denoland/celld.dev/pull/38)
(`35919037`), after v0.2.0. Provenance: denoland/celld#137
(SpencerCooley), who ran celld on DigitalOcean Spaces, watched every node
exit 137 about ten seconds after boot, and did the work to prove the
store was at fault — a patched fork, thirty minutes of clean logs, and a
WebSocket app on top of it.

This page owns the reasoning behind the probe: what it checks, what it
deliberately does not, and which questions were answered "no" on purpose.
Everything here is the kind of thing that gets re-litigated by whoever
touches it next.

## The gap

celld decides cell ownership with a conditional write. A store that
accepts `If-Match` and does not enforce it therefore lets two nodes own
one cell — and celld, unable to confirm its own lease, self-fences and
restarts forever.

Nothing caught this before serving. `Bucket::validate()` performed one
`list` and `fleet::diagnose` printed `ok bucket` on the strength of it,
so celld certified a store that would kill the fleet minutes later.
`docs/fencing.md` already named DigitalOcean Spaces as unqualified; there
was simply no way to act on that from the binary.

The contract that would have caught it was already in the tree, as the
`CELLD_CAS_LIVE`-gated `live_cas` test. The work was to promote an
invariant we already asserted into a check an operator can run.

## The four steps

Against one throwaway key, `Bucket::probe_cas`:

1. creates on an absent key — must apply, and answer a token;
2. creates again over it — must be **rejected**;
3. updates with the current token — must apply, retiring that token;
4. updates with the now-stale token — must be **rejected**.

Step 4 is the fencing contract itself. Step 3 exists to make step 4
meaningful: without it the token is still current and step 4 tests
nothing. Step 2 exists because create-conditions and update-conditions
are different code paths in a store, and one can work while the other
does not.

There is no capability API to ask, so the probe provokes the two
rejections a conforming store owes and checks it produced them.

## The two-layer verdict

`probe_cas_steps` returns `Result<CasVerdict>`, and the split is the
design:

| Outcome | `celld diagnose` | Node startup |
|---|---|---|
| `Violation` — the store answered wrongly | fails | **refuses to serve** |
| `Err` — ambiguous | fails | warns and serves |

**This is the part most likely to be "simplified" by someone who does not
know why.** `put_cas` runs on `cas_store`, which is built with retries
OFF — a deliberate choice predating this work, because a retried CAS put
can land on its own first attempt's token change and report a false clean
rejection. The consequence here: a single slow or dropped connection at
boot answers `Err`.

Collapsing `Err` into `Violation` therefore means one transient network
fault stops every node in a fleet at startup. That is a wider outage than
the bug this page exists to fix. The bias is chosen by comparing the cost
of each mistake: erring toward "serve" leaves the pre-existing failure
mode, erring toward "refuse" invents a new and larger one.

`tests/runtime/celld.ts` pins both halves — "a node refuses to start on a
store that cannot fence" and "an ambiguous conditional write does not
stop a node". Mutation-testing confirmed the second one fails when the
`Err` arm is turned into `?`.

## Default-on, with escapes

`celld diagnose` probes by default, which means it now **writes** to the
operator's bucket — a breaking change for read-only diagnose automation,
mitigated by `--read-only`.

The argument for default-on is #137 itself: the reporter ran diagnose,
read `ok bucket`, and lost hours anyway. Nobody opts in to a check for a
failure mode they do not know exists, so an opt-in probe would not have
saved the person it was built for.

Startup probes by default too, gated by `CELLD_STORAGE_PROBE=0`. Cost is
four small writes and a delete per boot, against a bucket a serving node
writes to every few seconds.

A managed node additionally reports `storage_contract_violated`, the way
`validate_managed_bucket` reports its own failures. Without it an
enrolled installation that refuses to serve would simply vanish from
CMCP's view, which is the opposite of this feature's purpose.

## What it deliberately does not check

**Ranged reads.** denoland/celld#129 (shynome, `rclone serve s3`) is the
same class of failure: a store that ignores the `Range` header, breaking
restore with `Received non-partial response when range requested`. It is
not probed, because `548002b5` (2026-08-09, in v0.2.0) removed ranged
reads from the ltx client as dead code — they were Litestream heritage
for fetching a page-index tail that celld never used. Requiring them now
would reject stores celld actually runs on.

**The safeguard is that L0 files are bounded in size.** That premise
weakens as compaction levels roll out, and the crate's own comment names
streaming large snapshots as a follow-on. If a snapshot level lands and
needs to seek within a large object, ranged reads return and this probe
should grow a second half. `docs/fencing.md` carries a one-line public
note; this paragraph is the reason behind it.

**The GCS dialect.** The probe covers `gs://` in production, but the
black-box fixture speaks S3 only, so GCS classification rests on the
env-gated live test. This is smaller than it sounds: celld's own dialect
logic — which field carries the token, which precondition is sent — is
unit-tested for both dialects in `tests/p0/runtime/bucket_backend.rs`.
What is uncovered is `object_store`'s behaviour, not ours.

A cheap option exists if that ever matters: `object_store`'s GCS builder
accepts a `gcs_base_url` override inside the service-account key JSON
(the mechanism `google_env_independent_builder` already uses), so a fake
speaking `x-goog-if-generation-match` would cover it without OAuth or
network. Judged not worth it: `object_store` is a third-party crate, and
testing a dependency's internals is its maintainers' job.

## Answered "no" on purpose

**A 403 at steps 2-4 is attributed to the credential.** `probe_storage`
checks `is_unauthorized` on any probe error, so a store answering 403
where it owes 412 would be reported as a credential problem even though
step 1 proved the credential writes — and the suggested remedy
(`--read-only`) would then skip the very check that would expose it. Not
fixed: the only path there is a store that answers 403 for a precondition
failure, and no such store is known. A branch guarding a hypothetical
failure mode costs clarity and protects nothing. If it ever needs fixing,
the shape is to enter that branch only when *step 1* failed.

**A store that applies a write without returning a token stays `Err`.**
`put_cas` maps applied-without-token to `Err`, so startup warns and
serves. Diagnose still fails on it, and such a store cannot run celld
anyway — so the conservative classification preserves the pre-existing
failure rather than adding a fleet-stopping one. Consistent with the
two-layer bias above.

## Why there is no unit-test layer

A hand-rolled in-process HTTP fake (`FakeStore`, ~190 lines) was written
and then removed before merge. It exercised the same three
classifications the black-box suite already covers through the real
binary, and the black-box layer covers strictly more — it also pins the
startup policy, which is the highest-severity property here.

The usual justification for a unit layer — a faster inner loop — did not
apply. The Rust tests live behind `--cfg celld_internal_tests`, which
only `tests/run.ts` sets, so both layers run under `deno task
test:private` and neither is reachable from a bare `cargo test`. A
190-line hand-written HTTP parser is itself untested infrastructure; if
it were wrong, it could fake a passing result.

Recorded here because squash-merge left no trace of it: if someone asks
"why is there no unit test for the probe classification", this is the
answer, and it was a decision rather than an omission.
