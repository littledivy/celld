# v2 CI: what it has to cover

## S4 deterministic tiers (2026-08-16)

S4 adds the decision-tape operational layer to the two historical CI tiers.
Trusted pushes run the World T0 and a separate tooth sweep. The nightly runs
T1 after the complete private gate. The dated TLA+ snapshot remains an
on-demand complement, not a CI gate. The T2 workflow stays disabled until an
operator provisions and enables a dedicated host. These lanes retain failure
logs. The planted S4 test exercises the portable bundle schema, but the lanes
do not yet shrink an arbitrary S1-S3 failure into that bundle.

The replay commands, artifact schema, red rules, ownership, privacy boundary,
and external activation gates are in
[`dst-operations.md`](dst-operations.md). The sections below retain the
historical baseline and the broader release policy.

**Summary.** v1's CI was `cargo test` at the repo root plus multi-node
integration tests, and it found concurrency bugs by failing intermittently — the
`flaky_test` macro, `wait_for_cluster_settle`, "does this make it less flaky on
CI?" ([[v1-failure-modes]] class 6). v2 CI is a different shape. **The primary
correctness gate is the deterministic simulator, not integration tests**, and a
second category matters just as much: **guards against failures that are
invisible** — the ones that pass every functional test while silently costing
money or losing data. A third job is new: **CI produces the published spec
sheet**, so the datasheet is generated evidence rather than a claim.

## Current repository tiers (updated 2026-08-19)

The automated repository checks have three cost and trust boundaries:

- **Public CI — `.github/workflows/ci.yml`, every push and pull request.**
  The workflow runs the control-plane and Worker checks, the public engine
  workspace, the public ownership simulator, and both `celld-ltx`
  compatibility oracles. A pull request does not execute the private World
  corpus.
- **Trusted-push DST — `.github/workflows/ci.yml`, every branch push.**
  T0 replays S0 and the named S4 tape, then runs eight-seed S1 and S2 horizons
  and the fixed 30-seed S3 horizon. A separate job runs every registered
  private and decision-core tooth. Each job has a 45-minute hard timeout.
- **Full — `full-tests.yml`, nightly at 08:00 UTC and on demand.**
  The workflow runs the complete private gate, then T1 with 1,000 S1 seeds,
  1,000 S2 seeds, 300 S3 seeds, and the complete tooth manifest. A parallel job
  runs the private engine mutation sweep. The real-process alarm E2E remains
  non-blocking because process timing is not a deterministic correctness gate.
  Dispatch this workflow on the exact release commit before staging a release.

### The engine mutation sweep moved here (2026-08-21)

`tests/ci/engine_mutations.ts` applies each of 25 faults as a source
transformation in a throwaway engine copy, and it requires the named private
invariant to redden with its own failure marker. It replaced the
`EngineSabotage` runtime switches, which exposed failure-only state and
branches in the exported engine (#188).

The mechanism costs more than the switches did. A runtime switch compiles once
and flips 20 times, but a source mutation rebuilds the crate it edits, so the
sweep pays 25 compiles. Measured on `ubuntu-24.04`: 471s of setup — copy,
boundary audit, cold build, and 23 baseline invariants — then 25 rebuilds at
about 61s each, or about 2,010s in total. The one mutation in `celld-ltx` costs
double, because `celld` rebuilds behind it.

At that size the sweep was the long pole of every branch push. `main` runs
serialize under `cancel-in-progress: false`, so at the observed merge rate it
took the `main` queue from about 4.5 hours a day to about 11.7. It therefore
runs in the full tier.

The tradeoff is real and it is not yet closed: a vacuous engine invariant now
stays green for up to a day. Release-time coverage still holds, because the
full tier must be dispatched on the release commit, but that dispatch is a
human step and no code enforces it. Two follow-ups remain open. Cache the
mutation build behind a stable path and shard the loop across runners, which
the measurements above put near 400s and which would allow a return to the
per-push tier. Then gate `scripts/release.sh stage` on a green full-tests run
for the release commit.

### Nightly cadence and watching it (2026-07-31)

The full tier moved from per-`main`-push to **nightly (08:00 UTC) +
`workflow_dispatch`**. Before S4 it took about 20 minutes and ran on
essentially every engine/test commit (and, with `cancel-in-progress: false`,
queued one full run per push) — CI minutes are not free. The current workflow
has a six-hour hard timeout because T1 extends the complete private gate.
Determinism means a nightly cadence still catches regressions; the public
`ci.yml` jobs still run on every push and pull request. Real
distributed-systems validation lives in the on-demand real-fleet `tests/lab`,
not here. The scheduled run
also skips itself when `main` is unchanged since the last full-tests run
(a `changes` gate compares SHAs), so quiet days cost nothing.

**The tradeoff is that a nightly failure has no commit/PR to surface it,
so it is easy to miss.** Two things close that gap, and future agents
should rely on both:

1. **Automated:** on a *scheduled* failure the workflow opens (or comments
   on) a GitHub issue titled `Nightly full private tests failed`. Check the
   repo's open issues; a fresh comment there means last night broke.
2. **Manual — do this before trusting `main` or staging a release:**
   `gh run list --workflow "Full private tests" --branch main --limit 5`
   and confirm the latest scheduled run is green. To force a fresh run,
   `gh workflow run "Full private tests" --ref main` and wait for it.

Before cutting a public release, always dispatch the full tier on the
release commit and wait for green — do not rely on the last nightly.

Known local one-offs worth recognizing if the nightly ever shows them
(2026-08-11, neither reproduced): `celld enrolls and serves with managed
storage credentials` once failed its `diagnose` probe assertion under
load, and one engine lib-test run died with SIGTRAP mid-panic with the
message lost to a truncated log — capture full corpus output when
chasing it.

The teeth sweep deserves its per-trusted-push lane despite being a simulation
of a simulation: it is what stands between the project and
a corpus that certifies everything because it can no longer fail
([[test-vacuity-2026-07-25]]). It requires an actual violation line, not
merely a non-zero exit — a compile error must not read as a caught bug.

### The LTX differential oracle actually runs (2026-08-18)

`celld-ltx` is a Rust fork of Litestream v0.5 and the superfly/ltx format, not
a dependency on either, so no upstream CI catches format drift on our behalf.
`differential_xtool` is the oracle for that: it drives a real `litestream`
binary in three directions (we write / it restores, it writes / we restore, and
both restore the same replica to byte-identical files).

It was running nowhere. The tests self-skip when the binary is absent, `ci.yml`
installed no binary, and `scripts/release.sh` runs the black-box runtime suites
rather than `cargo test` — so the README's claim that "the release gate builds
the pinned binary and runs the real oracle" described nothing. Worse, the
golden fixtures and the byte-exact v0.5.2 encoder/compactor/lz4 vectors live in
`--lib`, and the only per-push `celld-ltx` invocation was `--test
integration_s3`, so those ran nightly at best. At that time, the engine job's
workspace `cargo test` was disabled by the temporary rusty_v8 patch.

The `ltx-compatibility` job now installs litestream v0.5.16 from its published
tarball, pinned by sha256 literal the way VersityGW is pinned by OCI digest,
and runs `--lib --test integration_s3 --test differential_xtool --test
integration_file`. One compile of the crate's dependency graph covers all four;
the fuzz, property, and fault suites stay nightly because they test our own
invariants, not upstream compatibility.

The load-bearing part is `CELLD_LTX_LITESTREAM_REQUIRED=1`, mirroring the
existing `CELLD_LTX_S3_REQUIRED`. It turns every skip in those two files into a
failure. Without it a botched install would leave the job green having verified
nothing — the same vacuity the teeth meta-test exists to prevent on the
simulator side. Verified both ways before landing: with the wrong-era binary on
PATH the five differential tests fail with the required-mode message, and
against a real v0.5.16 binary all 114 tests pass.

v0.5.16 is the pin because it carries superfly/ltx v0.5.2, so it reads both the
frame layout our L0 writer emits and the block layout our compactor emits. A
version bump is manual by design: it means porting work, new byte fixtures, and
a new sha256, none of which a bot can do.

Three follow-ups landed with it.

**D4 closes the compaction hole.** D1 only ever exercised the L0 writer, which
still emits the pre-v0.5.2 frame representation. The compactor emits the block
representation, and nothing made a real reader look at one: the crate compared
its encoder against bytes from Go, then decoded its own compaction output with
its own decoder. "Litestream v0.5.16 reads our block files" was a README claim,
not a test, and the compaction scheduler is on by default. D4 publishes one L1
object over a prefix of the L0 tree — the tail stays at L0 on purpose, so the
restore plan has to interleave both representations — and hands the tree to
the real binary. Proven non-vacuous before landing: corrupting the L1 payload
makes the real binary fail with `decompress block: lz4`, so it is genuinely
reading our block file rather than falling back to the L0 objects underneath.

**`tests/conformance.rs` is gone.** It was a stub carried over from the
rustyriver seeding commit, containing one comment pointing at a `PLAN.md` this
repository never had. It ran zero tests while its name suggested it held the
conformance corpus; the real coverage is in `litestream_helpers.rs` and the
`--lib` byte fixtures. (46 other references to `rustyriver`, `PLAN.md`,
`AGENTS.md`, and `OPEN_QUESTIONS.md` still ship inside `celld/` — a separate
cleanup, and the same category as #63.)

**The version pin has one home.** It was in three: the workflow env, a string
comparison in the test, and README prose. `PINNED_LITESTREAM_VERSION` in
`differential_xtool.rs` is now the only one, and the install step reads the
constant rather than repeating it. The sha256 stays a literal in the workflow
because it is a different fact — a claim about the published artifact, not
about which version the tests demand. That split is deliberate: moving the
constant without re-pinning the hash fails the checksum, so a bump cannot
quietly swap the oracle. The constant cannot live outside `celld/` and the
workflow cannot live inside it, because `celld/` ships verbatim.

## Implemented baseline (2026-07-24)

Public and private CI have deliberately different jobs:

- `celld.dev/.github/workflows/full-tests.yml` runs the private
  Workerd-derived conformance corpus, deep simulation, and the alarm e2e
  nightly and on demand (was engine-touching `main` pushes through
  2026-07-30; see the nightly-cadence note above). Distribution is separate: the public
  repository's own `Release` workflow builds, attests, and drafts from the
  candidate ref ([[releases]]); nothing publishes from private CI.

The private conformance, T0, tooth, and simulator steps keep their compiler
output outside the Cargo caches. The public engine cache contains its public
target only because the private type-check uses a separate temporary target.
Pull-request jobs check out the monorepo, so repository access controls and the
forking policy protect source confidentiality. Pull requests receive no
deployment secrets and do not execute the private World targets.

This is the green baseline, not the finished Tier 1 design. The quick workflow
runs the provider-neutral `celld-ltx` S3 integration gate against VersityGW
v1.7.0, pinned by an OCI digest. The gate fails when the fixture is unavailable
or the required S3 behavior fails. Real-store bucket conformance does not yet
have a single release-gate harness. The full workflow uses the same pinned
fixture for the non-blocking, real-process Alarm wake E2E. A static musl build
also remains an unproved target; the initial Linux release artifacts are native
GNU builds on Ubuntu 22.04 runners. `rustfmt --check` gates `celld/` in the
engine job and `tests/dst/` in the simulator job. The mechanical baseline-format
commit landed on 2026-08-07, so a formatting failure is a regression, never
pre-existing state.

## The governing rule

> **If a test is nondeterministic, it does not belong in CI. It belongs in the
> simulator, where nondeterminism is seeded.**

No retries. No `flaky_test`. No "re-run the job." A flaky test is either a bug
in the test or a bug in the design, and v1 demonstrates where the alternative
leads: months of intermittent failures and a three-commit bisect series titled
`(heartbeat, alarm, process) = (poll_fn, poll_fn, poll_fn) -> hang`.

---

## Tier 1 — every trusted main commit, target < 10 minutes

| check                                        | gate                                        | why                                                                                                                        |
| -------------------------------------------- | ------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| **Simulator, smoke**                         | ~10⁷ steps, **zero violations**             | ~10 s at the measured 1M steps/s ([`p0/P0F-SIMULATION.md`](../history/p0/P0F-SIMULATION.md)). Cheap enough to run on every push |
| **Seed corpus**                              | every historical failure seed replays clean | see below — this is the regression suite                                                                                   |
| `core` purity                                | zero I/O deps, build-enforced               | class 5 is only closed while the core stays sans-IO. A dependency creeping in is the regression to catch                   |
| Unit tests                                   | pass                                        |                                                                                                                            |
| S3 compatibility vs pinned **VersityGW**     | `integration_s3` passes                     | a local S3 fixture proves the adapter contract without cloud credentials                                                   |
| LTX compatibility vs pinned **litestream** | `differential_xtool` D1–D4, `integration_file`, and the `--lib` byte fixtures pass | `celld-ltx` is a fork, not a dependency, so nothing upstream catches format drift for us. D4 is the only case a real reader sees a compacted block file |
| Static musl build                            | artifact produced                           | the install story depends on one self-contained binary                                                                     |
| `deno fmt` / `clippy`                        | clean                                       |                                                                                                                            |

## Tier 2 — nightly

| check                                       | gate                                                                                                                     |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| **Simulator, deep**                         | ≥10⁸ steps across 3/5/9 nodes, zero violations (~2 min)                                                                  |
| **Bucket conformance, real stores**         | S3, R2, Tigris, GCS — the support matrix is a _product claim_ and must be verified, not assumed ([[ownership]]) |
| **`cloudflare/agents` suite** against celld | pass rate ≥ target, every failure triaged (PLAN.md G4.1)                                                                 |
| **wrangler leak check**                     | **zero** escaping requests with `api.cloudflare.com` blocked, trap verified by canary first (G0.7)                       |
| Install matrix                              | Debian/Ubuntu/Fedora/Amazon Linux, ≥95% clean-box success (G7.2)                                                         |
| Restore integrity under chaos               | random kills, known checksums, zero committed-write loss                                                                 |
| **Gate-liveness** (if concurrency is ours)  | a reentrant/held-gate schedule yields a typed error or bounded resolution, never an unbounded stall ([[do-reliability]])       |

## Tier 3 — release

Full spec-sheet measurement on **dedicated hardware**, publishing the datasheet.
Not on shared runners: see the noise problem below.

---

## The seed corpus — the regression suite that matters

Every simulator failure prints a seed that reproduces it exactly. **The seed
goes into a committed corpus and is replayed forever.**

This is the FoundationDB/Antithesis discipline and it is the reason the
simulator is worth building. It already earned its keep: the first two runs
rejected two of my own invariants — that epochs strictly increase (renewals
legitimately rewrite the same epoch) and that a serving node is never past TTL
(the fence cannot fire between events). Both were specification errors, found in
seconds.

A corpus entry should record the seed, the invariant violated, and one line on
what was wrong — so it reads as documentation of a real failure mode, not an
opaque number.

The first explicit non-seed corpus now lives privately as the golden table in
`tests/dst/src/lazy_shadow.rs` (migrated out of the retired p0f driver). It
holds named snapshots with the invariant and expected authority decision, and
validates the REAL `celld_logic::lease::decide` — not a model copy. The same
`conformance` gate runs the DST crate's unit tests and strict Clippy, 200,000
seeded random decision snapshots, and the multi-node ownership and alarm
schedules (`mnexec`). The seeded lazy-lifecycle transitions and the
shadow-canary ingestion question left with the lazy mode itself (deleted
2026-08-17, cleanup 51343846).

---

## Guards against invisible failure

These are the checks that exist because the failure **passes every functional
test**. They are the highest-value CI in the project.

| assertion                                             | what it prevents                                                                                                                                                          | evidence                                                 |
| ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- |
| **idle bucket ops per DB per hour == 0**              | litestream's defaults emit 540/DB/hr from three global timers. A future upstream default change silently reintroduces **~$8,000/month at 10k cells** with nothing failing | [`p0/RESULTS.md`](../history/p0/RESULTS.md) G0.1              |
| **warm request bucket ops == 0**                      | the whole latency and multi-region story; a stray lookup on the hot path is invisible until the bill or the p99 moves                                                     | [[spec-sheet]] §7                                        |
| **two writers to one prefix is impossible**           | measured: split-brain loses committed data _silently_, `integrity_check` returns `ok`                                                                                     | [`p0/P0C-FENCING.md`](../history/p0/P0C-FENCING.md) Finding 2 |
| **committed-write loss == 0** under SIGKILL           | async replication that quietly falls behind                                                                                                                               | [`p0/P0D-PROTOCOL.md`](../history/p0/P0D-PROTOCOL.md) §2      |
| **self-fence fires within TTL + eval interval**       | the duplicate-side-effect window; a regression here means agents double-charge cards                                                                                      | P0D §4                                                   |
| RSS returns to baseline after N hibernate/wake cycles | a slow leak does not change the headline density but destroys it in production                                                                                            | G0.6                                                     |

Every one of these is a **binary assertion**, not a benchmark — they either hold
or they do not, so they can hard-fail on shared runners without noise.

### Async-op invariants (added 2026-07-23)

The async-op layer's hang bug ([[async-ops]]) is the canonical
invisible failure: it passed every functional test and would have parked a
request forever. The region redesign ([[async-ops]], [[design-principles]]
#12) makes it structural — but "structural today" is not "enforced forever," so
these become binary gates:

| assertion                                                                   | what it prevents                                                                    |
| --------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| after a handler returns, its region is empty and no `PROMISES` entry from it survives | an op outliving its request — the orphan/obligation leak, v1 class-6 hang            |
| a panicking / aborted / over-budget op yields a promise **rejection**, never a hang   | the exact invisible failure that started this — a leaked `PENDING` parking the loop  |
| a duplicated / retried `env.DO.get` proxy hop does **not** double-apply                | the one async hazard that is not structural — a committed cross-node effect (#3)      |

**Coverage gap, named honestly.** The deterministic simulator
([[deterministic-sim-testing]]) covers the ownership/lease **core**, not the JS
**event loop** — so these three are not reachable by it today. Closing them
needs a small failure-injection harness that drives `run_loop` with ops rigged
to panic, abort, exceed the budget, and complete _after_ the response, checking
the region invariants each time. That harness is the async-layer equivalent of
the seed corpus, and it should exist **before** streaming bodies and WebSocket
hibernation add more futures to own.

---

## Spec-sheet enforcement, and the noise problem

The spec sheet carries min/typ/max. The temptation is to fail the build when a
measurement lands outside. **On shared CI runners that produces exactly the
flakiness we are trying to eliminate** — throughput and latency on a noisy
neighbour can move 2× for reasons unrelated to the change.

So split them:

- **Binary assertions** (the table above) → hard-fail anywhere, every PR.
- **Performance numbers** (RPS, dRSS/dN, restore time, CAS latency) → **track
  and alert on drift**, hard-fail only on dedicated hardware at release.

A regression of 5% in throughput should open a conversation, not block a merge.
A single non-zero idle bucket op should block everything.

---

## Release output is public; falsification remains private

The README leads with the spec sheet, _including the misses_, as the credibility
play — a vendor publishing its own failure modes is making a claim a status page
cannot ([[reliability-vs-cf]]). That does not require publishing the private
Workerd corpus or deterministic simulator.

That only works if the numbers are **generated**, not written. Release CI should
eventually emit the datasheet — predicted vs measured vs verdict — as a public
derived artifact while keeping its harness, seeds, and detailed logs private.
When a measurement lands outside tolerance, the published sheet says so and the
wiki page named in the spec gets corrected. The public surface is the result and
the released bytes, not the private falsification machinery.

---

## What v2 CI deliberately does not do

- **No multi-node integration tests as a correctness gate.** They are slow,
  flaky, and cover a vanishingly small slice of the state space the simulator
  covers in seconds. Keep a _small_ smoke test that the binary starts, joins and
  serves — as a wiring check, never as the proof of exactly-once.
- **No retry logic anywhere.**
- **No testing archived v1 or the throwaway p0 harness as part of the ordinary
  engine gate.** The public root is the single `celld` package; archived code
  lives outside `celld/`, so `cargo test --locked` covers the daemon only.

---

## Open questions

- At what corpus size should compact failure seeds replace full decision
  snapshots? The initial corpus remains in this private repository so hidden
  failure modes cannot leak into the public runtime tree.
- Which real-store credentials can CI hold safely, given the project's
  no-custody posture ([[product-shape]])? R2 and Tigris test buckets are cheap;
  GCS and Azure add matrix cost for stores no customer has asked for yet.
- Dedicated hardware for release benchmarks: a persistent Hetzner box is ~€4/mo
  and removes the noise problem entirely. Probably worth it before the first
  published datasheet.
- Does the `agents` suite run against celld cheaply enough for nightly, or is it
  a release-tier check? Unknown until celld exists.

## Sources

Shaped by [[v1-failure-modes]] (especially class 6), the measured results in
`p0/` (G0.1, G0.6, G0.7, P0C, P0D, P0F), [[spec-sheet]], PLAN.md stage gates,
and [[deterministic-sim-testing]]. v1's CI was deleted 2026-07-23 rather than
patched, because it was shaped around a runtime that is now reference material.
