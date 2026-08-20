# Deterministic simulation operations

Status: S4, S5a, and S5b are implemented on 2026-08-19. This page describes
the repository contract. It does not claim that an external runner or a
week-long observation already exists.

## Ownership and red rules

The engine and DST owner owns a tape divergence, a trace-hash mismatch, and a
tooth that does not redden. These are infrastructure P0s because they can hide
all later findings. The nightly rotation owns a T1 finding until it assigns the
engine or harness investigation. A nightly that stays red for a second night
blocks release qualification. The release owner must run T1 on the exact
release commit and wait for green.

The following results are always red:

- an unedited tape reaches an inapplicable entry;
- two runs of one tape produce different traces or hashes;
- a registered sabotage does not produce its required violation;
- a minimized candidate changes the failure predicate or has a nondeterministic
  failing trace prefix;
- a named regression changes without an explained protocol or harness update.

Do not retry, bless, skip, or update a hash to clear one of these results.

## Automated tiers

| lane | trigger | repository command | content |
| --- | --- | --- | --- |
| T0 | every repository branch push | `deno run -A tests/ci/dst.ts t0` | the S0 replay, the named S4 replay, short S1 and S2 horizons, the fixed 30-seed S3 fleet horizon, all eight S5a cases, and all 15 S5b cases; every seeded horizon runs twice |
| teeth | every repository branch push | `deno run -A tests/ci/dst.ts tooth-sweep` | the static private and decision-core tooth manifests; deletion, rename, compile failure, and a sabotage that stays green all fail |
| T1 | nightly and manual | `deno run -A tests/ci/dst.ts t1` | long S1–S3 horizons and full tooth budgets after the private corpus, script matrices, SimStore checks, and the Versity differential |
| T2 | six-hour bounded shards on an enabled dedicated host | `deno run -A tests/ci/dst.ts swarm` | configurable S1–S3 horizons on one serialized self-hosted runner |

Pull requests run the public jobs, but they do not run the private World corpus
or the dated TLA+ snapshot. These jobs check out the monorepo and receive no
secrets. Repository access controls and the forking policy protect the private
source. A repository push provides the private per-push gate. Run
`tests/specs/check.sh` on demand after a relevant protocol or specification
change, as `tests/specs/README.md` requires.

There is no candidate-policy job. The reset-seal proposal has no accepted
implementation, so an expected-red proposal is not an implementation gate.

## Replay

Run these commands from the repository root. The S4 loader resolves a relative
artifact or tape path from that root, although Cargo starts the test process in
the engine package directory.

Run the committed regression without generating a schedule:

```sh
deno run -A tests/run.ts rust-filter \
  conformance_world_s1_tests::s4::replay_named_or_failure_tape \
  --exact --nocapture
```

Generate the planted demonstration bundle without using the schedule RNG:

```sh
CELLD_DST_ARTIFACT_DIR=artifacts/dst \
  deno run -A tests/run.ts rust-filter \
  conformance_world_s1_tests::s4::planted_bug_shrinks_renders_offline_issue_and_becomes_a_named_tape \
  --exact --nocapture
```

Replay its witnessed failure envelope in the same engine commit:

```sh
CELLD_DST_TAPE=artifacts/dst/failure.json \
  deno run -A tests/run.ts rust-filter \
  conformance_world_s1_tests::s4::replay_named_or_failure_tape \
  --exact --nocapture
```

The failure envelope contains the engine commit, the expected trace hash, and
the failure witness. Replay rejects another commit, a changed trace, and a
missing witness. Both artifact formats use `$CELLD_PRIVATE_TESTS` for corpus
source paths. The loader resolves the placeholder for the current checkout. It
does not ask the master RNG for a schedule. A raw `replay.json` has no witness,
so the proof command rejects it and requires `failure.json`.

S4 increments the raw decision-tape version to 2 because the header gains the
configuration, `ActorStart` gains the incarnation, and the tape gains an
explicit quiescence step. The named regression keeps its independent schema
version and reconstructs the current raw header after it validates the design.

Use this command to inspect the offline issue payload path. It prints JSON and
does not call GitHub:

```sh
deno run -A tests/ci/dst.ts issue --dry-run
```

## Shrinker contract

Every candidate runs through one validator. Replay rejects a missing or
not-ready task, a missing actor ready item, a displaced timer arm, a missing
store operation, a foreign incarnation, and an orphaned causal dependency.
The same validator handles fault healing, the earliest failing prefix, timer
deletion and reordering, and workload causal-cone deletion.

A quiescence marker bounds a serial workload cone. Hierarchical task, timer,
and store identities cover references inside the cone. A candidate remains
only when two replays produce the same trace and the same failure witness.

The planted S4 path records 104 decisions and minimizes them to 74 decisions.
This removes 28.8 percent. The human tape groups internal engine spans by
counts and a SHA-256 digest, so it is at most 20 lines. The machine tape retains
all 74 decisions. The named regression is
`tests/p0/runtime/regressions/s4-planted-target-completion.json`. The planted
predicate exists only in the private S4 test. No production sabotage remains.

## Artifact schema and retention

A failure bundle contains these files:

| file | content |
| --- | --- |
| `failure.json` | the portable witnessed replay envelope with the schema version, the original header, the regeneration key, both trace hashes, both traces, payload hashes, the minimized tape, and shrink statistics |
| `replay.json` | the portable raw machine decision tape for tooling; it is not a witnessed proof input |
| `trace.jsonl` | the portable original append-only observation trace |
| `tape.txt` | the concise review tape with hashed internal spans |
| `issue.json` | an offline issue title, body, labels, and replay command |
| lane log | the complete T0, T1, or T2 command output |

The planted test writes this complete demonstration bundle when
`CELLD_DST_ARTIFACT_DIR` is set. The automated T0, T1, and T2 lanes do not yet
turn an arbitrary S1-S3 failure into this schema. They retain a failing lane log
instead: T0 keeps it for 14 days, and T1 and T2 keep it for 30 days.

These files are private repository artifacts. They replace checkout paths with
`$CELLD_PRIVATE_TESTS`, and they do not contain a private source body. Payload
bodies stay out of the concise tape; the artifact records their SHA-256 hashes.
The engine private type-check and the simulator use non-cached Cargo targets.
The T0 and tooth jobs also cache dependency downloads only. The current
workflow keeps private compiler output outside each configured cache. A pull
request can restore a base-branch cache, so no private target directory can be
added to these cache definitions.

The issue form at `.github/ISSUE_TEMPLATE/dst-finding.yml` accepts the exact
predicate, engine commit, seed/config regeneration key, trace hash, concise
tape, machine attachment, and replay result after an operator reproduces and
classifies a finding.

## External activation

These gates remain external after the local S4 acceptance:

1. GitHub executes the new push-only jobs. Continue to observe them without an
   infrastructure-caused red for one week before claiming S4 completion in
   production operations.
2. The existing nightly schedule must execute T1 on `main`. A manual dispatch
   must run on the exact release candidate.
3. An operator must register a Linux x64 self-hosted runner with the
   `celld-dst` label, Rust 1.97.1, Deno 2.9.4, and 40 GB of free disk. The
   operator must then set `CELLD_DST_SWARM_ENABLED=true`. No runner or variable
   was created during S4.
4. Automatic filing of a tape-specific finding needs an explicit repository
   policy and the workflow's existing GitHub token. S4 renders the payload
   offline and does not file an external issue.
5. Credentialed S3, R2, Tigris, and GCS matrices need approved test accounts.
   S4 runs only the existing credential-free local fixtures.
6. A long subprocess-kill soak belongs to S5c. A local S4 run cannot satisfy
   that duration or hardware gate.

Do not store a cloud key, a runner registration token, or a repository token in
a tape, a trace, a workflow file, or a runner log.
