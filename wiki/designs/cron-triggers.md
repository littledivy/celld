Status: accepted 2026-08-15, **landed** — Cloudflare's cron trigger surface
(`triggers.crons` plus the `scheduled` handler) implemented on the alarms we
already have. Issue #25, from the CLI standup of 2026-08-11.

## The assumption, and what checking it found

ry's assumption was that cron is essentially a wrapper around alarms: a cron
string parsed into a recurring alarm on a reserved cell. He flagged it as one he
had not thought through. It holds, and the three places it looked thin are all
answered by mechanism that already exists.

**Fleet-wide single firing needs nothing new.** [`alarms.md`](../engine/alarms.md)
is explicit that "alarm truth is authoritative; every index and election below
is advisory" — a cell fires once because its ownership record is won by CAS and
its writes are epoch-fenced, not because the waker is careful. Reduce a cron
tick to one addressed cell's alarm and that same arbiter decides it. A design
where every node evaluates the cron expression would have had no arbiter at all
and would have needed one built.

**Missed and overlapping ticks are already decided.** `AlarmState::Firing`
forbids a second concurrent fire per cell, and `begin_alarm` refuses to dispatch
before the deadline. Cron takes the alarm contract verbatim rather than stating
a new one.

**Which cell owns a schedule, across deploys, was the real question.** Keying
the reserved cell on a hash of the expressions — the obvious move — orphans the
old cell on every schedule change, and an orphan with an armed alarm fires
forever. The answer below keys on the script alone and reads the expressions
from the deployment, which removes the migration instead of writing one.

The evidence that the assumption held is negative and worth recording: nothing
in `logic/lib.rs`, `logic/wake.rs`, `storage.rs`, the wake index, or the waker
changed. There is also no new `tests/dst/` core-state case, because there is no
new core state to model — a cron cell is an ordinary cell with an ordinary
alarm, and a test asserting otherwise would fail to fail when the mechanism was
removed.

## The design (as landed)

1. **One reserved cell per script**, scope `.cron:<script>`
   (`celld_logic::cron::RESERVED_CLASS`). A leading `.` is inside
   `cell::valid_cell_scope`'s charset but cannot start a JavaScript identifier,
   so no exported class can collide with the reserved namespace. The name is
   punctuated for that reason and no other.
2. **The schedule is deployment state, never cell state.** `triggers.crons`
   travels on the `Manifest` and reaches the isolate as `__cell.crons`. The cell
   recomputes its next occurrence from the deployment it is running under, so
   changing an expression takes effect on the next activation and migrates
   nothing. Removing every expression retires one cell with a known name.
3. **The cell's `alarm()` is the whole scheduler.** It asks
   `celld_logic::cron` which expressions the occurrence belongs to, awaits
   `__cell.selfScheduled` once per match — the dispatch surface a self-targeted
   service binding's `scheduled()` already installed — and re-arms. The handler
   runs in the cron cell's own isolate; that, and not a lock, is what serializes
   invocations.
4. **Arming is a call, because a cron cell has no client.** After a deployment
   loads, every node calls the cell's `/arm` endpoint through ordinary DO
   routing. One wins the ownership CAS and the rest route to it. Nothing re-arms
   after that: the schedule is in the alarm row, its wake entry is in the
   bucket, and losing the owner is the ordinary alarm-recovery path.
5. **One parser, in the core.** `celld_logic::cron` is zero-dependency and
   sans-IO: `parse`, `next_after`, `next_across`, `matching`, `cron_rearm`. The
   engine validates at deploy time so a malformed expression stops the deploy
   the developer is watching. The control plane's `/schedules` route does a
   shape check only — a second parser is a second set of answers.

## The contract cron takes from alarms

- **Resolution** is one minute, UTC — the same minute buckets the wake index
  already uses, so a schedule is never more precise than the alarm carrying it.
- **Missed ticks fire once, late, and are never backfilled.** One alarm row
  holds one deadline, so there is nowhere for a queue of missed occurrences to
  live and no mechanism was added to make one. After an outage a `*/5` cron
  fires once, with `controller.scheduledTime` set to the missed occurrence, and
  re-arms strictly after now. Cloudflare skips missed crons too.
- **Overlap is impossible per script**, inherited from the single-writer cell.
  The cost is real and stated rather than hidden: a `scheduled` handler slower
  than its period delays the next occurrence.
- **Retry is `alarm::alarm_retry`'s backoff, capped by the next occurrence.**
  `cron_rearm` takes the minimum. A failing cron therefore backs off but can
  never delay or skip a scheduled run, and a cron faster than the backoff simply
  never retries — which is right, because the next attempt is seconds away.
  `controller.noRetry()` goes straight to the next occurrence.

## Costs accepted

- **A version does not name a schedule.** Cron expressions are deliberately not
  an input to `deployment_version`. Cloudflare models schedules as their own
  resource, set by their own API call after the upload, and hashing them would
  make the native and managed paths disagree about what a version is. The
  consequence is that a cron-only change does not mint a new version.
- **The dialect is Cloudflare's, read out of `saffron` and not out of a cron
  manual.** The two disagree on the day-of-week numbers: Cloudflare counts 1 to
  7 from Sunday and rejects 0, so `1-5` is Sunday to Thursday there and Monday
  to Friday in Vixie cron. The first implementation followed Vixie and would
  have fired every weekday schedule one day early, in silence, on both sides of
  the week. `L`, `W`, and `#` are implemented arm for arm from the same source
  rather than refused, and `?` stays refused because `saffron` has no case for
  it either. `tests/dst/src/cron_oracle.rs` runs both implementations over
  twelve years of minutes so the next divergence is a failing test.
- **A day field is "restricted" when it is not literally `*`**, so `*/2` in the
  day-of-month field puts the expression into the union rule. This is
  Cloudflare's rule. Vixie decides the same question on the field's first
  character and would call `*/2` unrestricted, which makes `0 0 */2 * MON` mean
  "every other day, or a Monday" here and "Mondays only" there.
- **Two expressions Cloudflare accepts are refused.** A descending range wraps
  there and takes one value too many doing it — `SAT-SUN` matches Friday, which
  contradicts the worked example in `saffron`'s own comment — and a `*` inside a
  list is read as the field's minimum, so `1,*` is minute 0 and minute 1.
  Copying either ships a schedule that fires when nobody asked; correcting
  either in silence makes one expression mean two things. The deploy stops
  instead, and the oracle test fails the day Cloudflare fixes the range.
- **The retry count and what a retry owes are held in memory**, not in the
  cell's storage. The record has to exist at all: a retry deadline is a backoff
  instant rather than an occurrence, so a cell that reads what to run out of the
  deadline it woke on repeats the expressions that already succeeded and reports
  the backoff instant as `scheduledTime` — and once the backoff crosses the
  minute, matches nothing and drops the tick in silence. Holding it in memory
  biases the loss one way: an eviction costs a retry, never a scheduled run.
- **Only the node's own deployment has a schedule.** The reserved class is one
  `cell_configs` key, so a second script's cron cell would resolve to the first
  script's config and run the wrong `scheduled` handler. A script reached
  through a service binding therefore has its `triggers.crons` dropped, with a
  warning naming the script, and it needs its own deployment to run them.
- **The boot arm can fail.** It retries five times with backoff and then logs.
  A fleet that cannot route for a minute has a larger problem, but this is the
  one path where a cron stays silent until a restart.
- **`FEATURE_CRON_V1` gates the deployment.** Without it an older node would
  load the manifest, ignore `crons`, and never fire — the quiet failure the
  feature list exists to prevent.

## What proves it

`tests/dst/src/cron_units.rs` covers the parser and the schedule policy,
including the day-field union (`0 0 1 9 MON` is the 1st *and* every Monday),
Cloudflare's weekday numbers, the `L`, `W`, and `#` forms against months that
begin or end on a weekend, and termination on `0 0 30 2 *`.
`tests/dst/src/cron_oracle.rs` is the differential against `saffron` itself: the
same expressions through both implementations for every sampled minute of twelve
years. The lookahead is one Gregorian cycle, so an expression with no match in
it has none ever — `0 0 29 2 *` waits eight years across a century that skips
its leap year, and `0 0 * 2 SUN#5` waits twenty-eight, and estimates short of
that retire a live schedule in silence. `tests/runtime/celld.ts` covers arming with no request; a failed
tick, where the retry has to repeat the one expression that threw and report the
occurrence rather than its own deadline; and — the load-bearing one — two nodes
against one bucket where exactly one tick is logged across the fleet, with the
wake entry present. `tests/control-plane/wrangler_test.ts` covers the
`/schedules` route that `wranglerUnknown` used to answer with a success
envelope, which is why `wrangler deploy` could report a cron trigger as deployed
and drop it. That test asserts the deployment is queued again, because the
manifest a node reads is the one in the fleet bucket and only applying the
deployment puts it there.

## Scope

[`scope.md`](../engine/scope.md) listed "cron beyond our own alarms" as
permanently out. That is narrowed, not reversed: the trigger API over our alarms
is in because it passes scope.md's own test — it is a Durable Object with a
different API binding, and the hard part was already built. Independent platform
scheduling, with its own clock and its own fanout, stays out.
