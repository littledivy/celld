# Nested cell dispatch is quadratic in concurrency

**Status: MEASURED (2026-08-07). No fix, no root cause yet.**

Three tests in `tests/runtime/runtime_modes.ts` are disabled behind
`SKIP_FLAKY_UNDER_LOAD`. The comment above the switch claimed they were
"flaky on constrained CI runners" and pointed at `wiki/history/log.md`,
which was retired on 2026-08-06. Both halves were wrong: the tests are
not flaky, and the machine is not the problem.

## What was measured

`actorFetchCyclesRemainReentrant` fails five runs out of five on an idle
M4 laptop, not intermittently. The failure is always the same: one of
256 concurrent requests exceeds the 30-second deadline.

Reduced to a standalone probe — one node, one worker script, a waterfall
of N cross-cell hops, W concurrent requests, debug build:

| concurrent | wall time | requests/sec |
|-----------:|----------:|-------------:|
|         32 |      1.6s |           20 |
|         64 |      6.3s |           10 |
|        128 |     28.5s |            4 |
|        192 |       87s |            2 |
|        256 |      185s |            1 |

Doubling the width roughly quadruples the wall time. The throughput
column is the same fact stated as a rate: it halves each time the width
doubles, so total work per second is flat to falling.

## What it is not

- **Not a deadlock.** Every request completes if the client waits. The
  30-second deadline is simply where the curve crosses.
- **Not ingress.** `/health` answers in under 2ms while 256 waterfalls
  are in flight, so the accept path and the select loop are healthy.
- **Not the listen backlog.** That was raised to 4,096 already, and
  256 concurrent requests at 0, 1 or 2 hops all pass.
- **Not the cold-activation budget.** `CELLD_ACTIVATIONS` from 4 to 256
  moves the boundary by almost nothing.
- **Not the stateless worker count.** `CELLD_WORKERS` 4, 8 and 32 are
  indistinguishable.
- **Not width alone, and not depth alone.** 256 concurrent is fine at
  two hops. 10 hops is fine at 128 concurrent. It is the product that
  hurts, which points at per-in-flight-call work rather than a cap.

## What to look at next

The shape — cost growing with the number of *simultaneously suspended*
nested calls — suggests a linear scan over in-flight state on a path
taken once per call. Candidates, in the order worth checking:

1. The in-flight and cancellation registries in `js.rs`, which are
   process-wide maps taken on every op.
2. `dispatch_do_call` and the `FuturesUnordered` sets on the ingress
   select loop, which are polled as a group.
3. `CallOrder`'s per-caller chain, which is per-cell and should be
   short, but is walked on every handoff.

Measure before changing any of them. Every bug found this week was
invisible to inspection and obvious to repetition.

## Why the tests stay off

Raising the deadline would make them pass and would hide the curve.
They stay disabled, and the switch now names the real cause, so the
next person to look does not re-derive this.
