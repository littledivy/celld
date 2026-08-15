# Working notes: how this repo wants code, comments, and PRs written

Distilled from the cron-triggers work (issue #25, PR #88). `AGENTS.md` is the normative file and
wins on every conflict; this records the conventions that are real but unwritten, plus the traps
that cost time. Read both.

## The one rule underneath all the others

**Refuse rather than guess, and say what the guess would have cost.** This shows up everywhere once
you look for it: `deploy.rs` has an allowlist of config keys, not a denylist, and the comment says
why — "refusing is compat-safe, guessing produces confusing activation failures later." A malformed
cron stops the deploy the developer is watching, not an activation an hour later. Cloudflare's
`L`/`W`/`#` cron extensions are refused rather than approximated, because approximating them fires a
handler on the wrong day. `FEATURE_CRON_V1` exists so an old node rejects a deployment loudly
instead of loading it and silently never firing.

The corollary: when errors are unavoidable, **bias them one way and state the direction**. The
canonical line is in `alarms.md` — "entries can outlive their consumed alarms — the cost is spurious
wakes, never a lost alarm." Any new mechanism should be able to finish that sentence.

## Comments

Comments explain **why this and not the obvious alternative**. They name the failure that would
happen without the code. They are prose sentences, not fragments, and they are allowed to be long
when the reasoning is load-bearing.

Look at `logic/cell.rs`'s charset comment, `logic/wake.rs`'s `deleting` field, and `deploy.rs`'s
`SUPPORTED_KEYS` for the house style. Notice what they do:

- They state the mechanism's job in one line, then the failure it prevents.
- They cite the concrete incident when there was one — `denoland/celld#122`, `#137`, a date.
- They record the rejected alternative, so nobody re-litigates it in six months.
- Security-relevant constraints say so in those words: "The charset is the fence."

Do not write comments that restate the code (`// increment the counter`). Do not annotate a change
as a change (`// now also handles crons`) — the diff and the commit say that; the comment is for
whoever reads the file in a year with no diff in front of them.

When a decision is deliberate and looks wrong at a glance, the comment must say it is deliberate.
Examples worth copying from this branch: the reserved class is `.cron` "because `.` cannot start a
JavaScript identifier, so no exported class can collide — that is the whole reason the name is
punctuated rather than pretty"; the retry count is in memory "on purpose."

## Naming

Test names are full sentences stating the invariant, not labels:
`resident_alarms_are_explicit_versioned_timers_and_never_fire_early`,
`a_settled_alarm_always_says_what_the_bucket_entry_should_be`,
`two_restricted_day_fields_are_a_union_not_an_intersection`. A reader should learn the rule from the
name alone and know what broke from a failure line alone.

## Tests

**A test earns its place by failing when the mechanism is removed or broken.** This is a real
filter, not a slogan. On this branch it meant deliberately _not_ writing a `tests/dst/` core-state
case for cron: the core was unchanged, so such a test would have re-tested alarms under a different
cell name and failed to fail. Not writing it was the finding — it is the evidence the design added
no core state — and that belongs in the design doc rather than in a test file.

Three tiers, in this order:

1. Pure policy → a module in `celld/crates/logic/`, tests in `tests/dst/src/<name>_units.rs`, plus a
   `#[cfg(test)] mod` line in `tests/dst/src/lib.rs`. Mirror `alarm.rs` / `alarm_units.rs`.
2. Core state machine → drive `on_event` in `tests/dst/src/lib.rs`; `state.validate().unwrap()`
   after each slice. Only when there _is_ new core state.
3. Black box → `tests/runtime/celld.ts` (env-injected script, no bucket) or
   `tests/runtime/modes_*.ts` (fake-S3 deploy).

Tests live in `tests/` and never move into `celld/` — every test moved there ships the moat.

One expensive but load-bearing test beats several cheap ones that dodge the actual claim. The cron
work's real claim was "fires once per fleet, not once per node," so it got a two-node test that
costs up to a minute of wall clock, and the cost is written into the test's own comment.

## Registers, by directory

| where                            | register                                                     |
| -------------------------------- | ------------------------------------------------------------ |
| `celld/docs/`, `celld/README.md` | ASD-STE100 Simplified Technical English (see `AGENTS.md`)    |
| `wiki/`                          | compressed declarative prose, decision up top, dated verdict |
| code comments                    | ordinary explanatory prose, em dashes fine                   |
| `wiki/history/`                  | frozen — never modernize; link the current conclusion        |

STE is narrower than "plain English": short sentences, one claim each, "can"/"must" and never
"may"/"should", causation explicit, no idioms. It applies _only_ to the two public doc paths.

Design pages (`wiki/designs/`) follow a fixed shape: status line first, why the old rationale no
longer holds, the design numbered, what stays, **costs accepted**. The costs section is not optional
and is not where you hedge — it is where the known-bad parts get written down in plain terms so
nobody discovers them by surprise.

## Commits

Conventional titles. **The commit message is the project log**, so a wiki-touching commit needs a
body saying what happened and why — and never a separate log-only commit. Bodies here run long and
that is correct: they carry the reasoning, the rejected alternative, and the scope decision.

## Pull requests

Prose only. No `## Summary`, no `## Test plan`, no bullet list of changed files — `git diff` already
says what changed. Hard-wrap the body at 80 columns. One paragraph is usually enough, two is the
maximum. Lead with **why**, mention how only when the diff will not show it. `Closes #N` on its own
line at the end. Title under 70 characters with the project's prefix.

The PR body is a shorter, blunter version of the commit body — not a copy of it.

## How to report work back

State outcomes plainly and prove them. "85 runtime tests pass, 318 DST, 6 control-plane" beats "all
tests pass." When something fired, quote the timestamp. Negative evidence counts and is sometimes
the strongest thing you have: _nothing in the core changed_ was the real answer to "is this a thin
wrapper around alarms?"

Separate your breakage from pre-existing breakage, explicitly, and do not fold someone else's
failing lint into your branch without asking. Flag judgment calls that a reviewer would otherwise
have to reverse-engineer from the diff — on this branch, that cron expressions are deliberately
_not_ an input to `deployment_version`.

When an issue says an assumption was flagged as unchecked, checking it is the deliverable, and the
check has to be against the code, not against plausibility.

## Traps that cost time on this branch

- **`deployment_version` has two implementations** — Rust (`protocol.rs`) and TypeScript
  (`control-plane/wrangler.ts`) — that must agree byte for byte. Changing its inputs means changing
  both, and means deciding what a "version" means on both deploy paths. I added crons to the hash
  and had to back it out; schedules are configuration layered on a version, not part of one.
- **Adding to `SUPPORTED_DEPLOYMENT_FEATURES` breaks a pinned string.** `tests/runtime/celld.ts`
  asserts `presence.capabilities` exactly, by design. Expect to update it.
- **A cell's class must be in `cell_configs`** or `start_cell` fails with "no Worker exports Durable
  Object class X". A synthetic cell needs registering there explicitly.
- **`git stash` is shared across worktrees.** Never bare `stash`/`pop` — use a WIP commit, or
  `git stash push -u -m "<tag>"` and `apply <sha>`.
- **`deno fmt` with bare arguments only**, never with paths. Root markdown wraps at 100 columns;
  `wiki/` is excluded from fmt and hand-wraps at ~76-80.
- **Run the runtime suite as** `deno test -A ../tests/runtime/celld.ts -- <absolute path to celld>`
  from inside `celld/`. It needs the binary as a positional argument.
- Useful test knobs: `CELLD_TEST_SCRIPT_PATH`, `CELLD_TEST_DO_CLASSES`, `CELLD_TEST_DO_BINDINGS`,
  `CELLD_TEST_DATA_DIR`, `CELLD_TEST_CRONS`, `CELLD_ALARM_RESIDENT_MS`, `CELLD_WAKER_TICK_MS`.

## Known-broken locally (not this repo's fault)

- `esbuild` on `PATH` is a `deno install` shim pointing at a deleted
  `/tmp/repro-26860/esbuild-custom.js`. It fails 9 runtime tests until reinstalled. Workaround:
  symlink a real binary from `~/.npm/_npx/*/node_modules/@esbuild/darwin-arm64/bin/esbuild` onto
  `PATH`.
- `cargo clippy --all-targets --locked -- -D warnings` fails in `tests/dst` on a pre-existing
  `nonminimal_bool` at `src/log_tier.rs:375`. CI gates clippy on that tree, so it will show red on
  unrelated branches until someone fixes the one line.
