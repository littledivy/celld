# v2 CI: what it has to cover

**Summary.** v1's CI was `cargo test` at the repo root plus multi-node
integration tests, and it found concurrency bugs by failing intermittently — the
`flaky_test` macro, `wait_for_cluster_settle`, "does this make it less flaky on
CI?" ([[v1-failure-modes]] class 6). v2 CI is a different shape. **The primary
correctness gate is the deterministic simulator, not integration tests**, and a
second category matters just as much: **guards against failures that are
invisible** — the ones that pass every functional test while silently costing
money or losing data. A third job is new: **CI produces the published spec
sheet**, so the datasheet is generated evidence rather than a claim.

## Two tiers (2026-07-25)

Until today the only automated test execution was the release cron, so
`main` could sit broken for fifteen minutes before anything noticed, and
nothing ran on a pull request at all. CI is now tiered by cost:

- **Quick — `.github/workflows/ci.yml`, every push and pull request.**
  Control-plane check + worker tests, engine unit tests, and the
  simulator at 1,000 seeds *including the teeth meta-test*. The workflow also
  runs the `celld-ltx` S3 compatibility gate against a pinned VersityGW
  fixture. Budget: five minutes. Anything slower belongs in the release gate —
  a slow quick tier gets ignored, and an ignored gate is the same as no gate.
- **Full — `full-tests.yml`, nightly (08:00 UTC) and on demand
  (`workflow_dispatch`); dispatch before staging a release. (Was
  per-`main`-push through 2026-07-30; see the 2026-07-31 note below.)**
  Everything
  above plus the private conformance corpus, the deep simulation
  (40,000 seeds — the faithful entry model needs ~2,050 steps per seed
  against the old ~850, so this explores about as many total schedules as
  100,000 did before, at 3.6 min instead of 8.7), and the alarm wake
  end-to-end against pinned VersityGW v1.7.0 and the in-process `celld-ltx`
  replicator. This real-process E2E exercises hibernation, SIGKILL recovery,
  a boot scan, and entry cleanup, so it runs in Linux CI. It remains
  non-blocking because its process timing is not a deterministic correctness
  gate.

### Nightly cadence and watching it (2026-07-31)

The full tier moved from per-`main`-push to **nightly (08:00 UTC) +
`workflow_dispatch`**. It is ~20 minutes and was running on essentially
every engine/test commit (and, with `cancel-in-progress: false`, queuing
one full run per push) — CI minutes are not free. Determinism means a
nightly cadence still catches regressions; the fast `ci.yml` tier still
runs on every push and PR. Real distributed-systems validation lives in
the on-demand real-fleet `tests/lab`, not here. The scheduled run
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

The teeth meta-test deserves its place in the *quick* tier despite being
a simulation of a simulation: it is what stands between the project and
a corpus that certifies everything because it can no longer fail
([[test-vacuity-2026-07-25]]). It requires an actual violation line, not
merely a non-zero exit — a compile error must not read as a caught bug.

## Implemented baseline (2026-07-24)

Public and private CI have deliberately different jobs:

- `celld.dev/.github/workflows/full-tests.yml` runs the private
  Workerd-derived conformance corpus, deep simulation, and the alarm e2e
  nightly and on demand (was engine-touching `main` pushes through
  2026-07-30; see the nightly-cadence note above). Distribution is separate: the public
  repository's own `Release` workflow builds, attests, and drafts from the
  candidate ref ([[releases]]); nothing publishes from private CI.

Both workflows cache Cargo downloads without caching the multi-gigabyte
`target/` tree. The hidden tests run only after code reaches trusted `main`;
running arbitrary pull-request code beside the private corpus would make the
test source readable to that code.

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
seeded random decision snapshots, and seeded stateful lazy-lifecycle
transitions, alongside the multi-node ownership and alarm schedules (`mnexec`).
New shadow-canary disagreements still need a
required ingestion/triage path before lazy leases can become the default.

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
