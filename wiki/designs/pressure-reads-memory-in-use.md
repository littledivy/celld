# Pressure reads the memory in use, not RSS

Status: open, 2026-08-13. Removes the cause named in
[#36](https://github.com/denoland/celld.dev/issues/36), which was found during
the fleet climb for [#26](https://github.com/denoland/celld.dev/issues/26). It
does not close #36: an overloaded fleet still fails to recover, for the separate
reason in [#50](https://github.com/denoland/celld.dev/issues/50).

## The fault

A five-node `t4g.large` fleet created 50,000 cells over a 300-second ramp, then
all load stopped. Twelve minutes later every node still reported the same
numbers:

```
cells=328   "shedding":"rss"   "restoring":2162   rss=5390MB
```

The load balancer reported five healthy targets. `/__version`, a stateless
Worker route, answered normally. A request for a new cell got no answer in 30
seconds. The journal showed lease renewals succeeding every 3 seconds. The node
was alive, reached its bucket, and declined to serve a cell.

Each node shed from about 20,000 cells to about 350 — 98% of its working set —
and RSS fell only from 5,974 MB to 5,390 MB.

The arithmetic explains the rest. `CELLD_MAX_RSS_MB` defaults to 80% of the
7,813 MB the node has, so the ceiling was about 6,250 MB, and the resume line
sat at 80% of that, about 5,000 MB. RSS held at 5,390 MB, above the line.

The 328 surviving cells held about 100 MB. celld links `tikv-jemallocator`, and
jemalloc keeps freed pages instead of returning them to the operating system, so
the other 5.3 GB was memory no cell used. A restart proved it: RSS fell to 31 MB
with the same data in the bucket, and the fleet served cells again at once.

So the gate read a number the allocator controls. The node shed every cell, RSS
did not move, the node stayed in pressure, and it never admitted a cell again.

## The rule

Shedding can only return the memory that a cell holds. Nothing else may keep
admission closed.

The classifier therefore reads `in_use_bytes`, which is RSS less the allocator's
own difference between resident and allocated bytes. That subtraction removes
exactly the pages jemalloc kept, and it keeps every other consumer inside the
number — V8 isolate heaps, thread stacks, mapped files — because releasing a
cell really does return those.

Two consequences are deliberate:

- The engage path and the release path use the same number, so the latch cannot
  flap between a measurement that sheds and a measurement that resumes.
- A shell that cannot ask its allocator reports RSS as `in_use_bytes`, which is
  the behaviour before this change.

`rss_bytes` stays on the wire and in `/state`, because peers rank a node by it
and an operator needs it. A large gap between the two numbers is allocator
retention, and it is now visible instead of inferred.

## The floor under the rule

Subtracting the allocator's retention is not exact. `stats.resident` less
`stats.allocated` also removes jemalloc's metadata and the fragmentation behind
_live_ allocations, and an eviction does not return those either. So `in_use_bytes`
understates what celld really holds, and a rule with only that number would let a
node keep admitting while its true resident set climbed — trading the wedge for a
kill by the operating system, which is worse, because a kill takes in-flight work
and forces a fenced takeover.

`PressureConfig::rss_hard_bytes` is the floor. It reads the resident set size
directly, at 95% of the machine. The default ceiling is 80% of the machine and the cap is 95%, so the headroom
between the memory a node holds and the cap is whatever the node is not using —
15% of the machine when it sits exactly at its ceiling, and more below that. The
fleet in #36 held 69%.

Three properties keep the floor from becoming the fault it guards against. Two
earlier attempts each had a different one wrong, and neither had a test:

- **The cap is a share of the machine, never derived from the ceiling.** A cap of
  "at least 125% of the ceiling" lands at exactly 100% of the machine for the
  default ceiling of 80%, so the kernel always arrives first and the floor does
  not exist in the configuration that ships. A cap clamped down to the ceiling
  fires first on every sample instead, because the resident set size is never
  below the in-use figure — which is the classifier reading RSS again.
- **Each ceiling latches on its own crossing.** A shared latch fails in both
  directions: a crossing of the ordinary ceiling holds the node on a
  resident-set watermark, and a hard-cap crossing holds it on a ceiling it never
  crossed. `Latches` carries the two separately, and the reported reason names
  only the more serious one.
- **The walk down works against the ordinary ceiling whenever it is latched.**
  Eviction moves the in-use figure and may never move the resident set size, so
  a walk down that reads the cap's number while the node is over its ordinary
  ceiling stops exactly when it is needed. `Metric` travels with the shed
  baseline, and a change of measurement discards it rather than comparing across
  the two — on this fleet the two numbers sit within 2% of each other, so a
  carried baseline reads as flat by coincidence and suppresses every cut.

`PressureConfig::from_limits` owns this arithmetic, in the core, because it is a
policy with a correctness argument and it needs tests. The shell supplies only
the machine size and the environment variable.

The two reasons are named apart. `memory` means the cells hold too much, and
shedding relieves it. `rss-hard` means the process holds too much and shedding
may not relieve it. `/state` reports which one applies, and a change of reason is
logged once, so this fault cannot hide the way the last one did.

## What else changed

celld asks jemalloc to start a background thread at startup. jemalloc already
decays dirty pages after 10 seconds, but the decay runs only when an application
thread next calls the allocator — which is what a node stops doing after it
sheds its working set. A background thread does the same work on a timer.

This repairs the number an operator reads. It does not repair the decision:
macOS has no background threads, and a node must recover there too, so the call
ignores its result and `in_use_bytes` carries the correctness.

## Evidence

`tests/dst/src/pressure.rs` and `pressure_units.rs`. Each case below fails when
the mechanism it names is removed, and the rest of the suite passes:

| case | mechanism |
| --- | --- |
| `a_node_whose_allocator_keeps_freed_pages_admits_again` | a node recovers after it gives its cells back |
| `pages_the_allocator_kept_do_not_hold_the_latch` | the classifier at the watermark |
| `the_cap_stays_between_the_ceiling_and_the_machine` | the watermarks an operator gets |
| `a_crossing_of_one_ceiling_does_not_latch_the_other` | the latches, ordinary to cap |
| `a_cap_crossing_does_not_latch_the_ordinary_ceiling` | the latches, cap to ordinary |
| `a_node_with_both_ceilings_recovers_when_the_allocator_retains` | the same, end to end |
| `a_node_over_both_limits_keeps_walking_down` | the walk down under both limits |
| `a_node_latched_on_the_absolute_cap_keeps_its_working_set` | the walk down under the cap |
| `a_change_of_reason_does_not_carry_the_old_baseline` | the shed baseline |
| `the_resume_line_is_where_the_latch_releases` | one definition of the resume line |
| `a_node_reaches_its_resume_line_when_the_fixed_part_dominates` | the walk down's stopping condition, reachable |
| `a_node_walks_down_to_a_resume_line_its_projection_lands_exactly_on` | the same, at the line itself |
| `an_unsatisfiable_ceiling_holds_its_cells_though_every_cut_returns_memory` | the stopping condition, unreachable |
| `a_late_return_still_walks_the_node_down_to_a_line_it_can_reach` | both, against a delayed sample |
| `a_late_return_does_not_drain_a_node_under_an_unsatisfiable_ceiling` | the same, other direction |

`retention_accounting_does_not_hide_a_real_crossing` guards the other direction:
in-use bytes over the ceiling still shed, however large the gap to RSS. It is
weak, because a classifier reading RSS passes it too, and it is not the proof of
anything.

The `State` cases build their watermarks through `PressureConfig::from_limits`,
so they exercise the spacing a node really gets. An earlier version wrote the
pair by hand and encoded the 125% rule, which meant every case ran against a
geometry the shipped code cannot produce.

## Measured on the fleet, 2026-08-13

Five `t4g.large` nodes, `CELLD_ACTIVATIONS=64`, bucket prefix `verify36`, binary
built from `9e733dba` in an `amazonlinux:2023` container so the glibc matches.

**The retention wedge is gone.** A 50,000-room run at the default ceiling held
all 50,000 cells and never shed at all. Slack — `rss_bytes` less `in_use_bytes` —
settled at 80 MB against 5,640 MB resident, which is 1.4%. The same fleet on the
previous binary shed 98% of its working set and held 5.3 GB of retention. The
run served 100,000 sockets, verified 50,000 rooms, and recorded 180,499 durable
messages against 180,499 expected.

That also answers the review's worry that `resident - allocated` subtracts 10-20%
of legitimate allocator overhead. Under real load it was 1.4%, and it peaked at
2.9% during the ramp.

**The background thread does the work on Linux.** `background_thread::write(true)`
returns `Ok(())` on Linux ARM64 and fails on macOS, which is why `in_use_bytes`
carries the correctness. A holding-then-freeing probe on the fleet's platform
went from 500 MB allocated and 515 MB resident, to 0 MB allocated and 125 MB
resident, to 11 MB resident after 25 seconds of no allocation at all.

**The absolute cap never engaged**, and the reason string reached the log exactly
once per change. Note what that means for coverage: the forced-pressure run used
`CELLD_MAX_RSS_MB=4000` on a 7,813 MB node, so the cap sat far above anything
observed. The fleet has not exercised the cap, and the default configuration has
not been measured under a shed. The `tests/dst` cases cover both.

```
15:08:13 INFO celld: shedding reason="memory" rss_bytes=4232044544 in_use_bytes=4195602312
```

## Re-measured after the review fixes, 2026-08-13

The first fleet run used `9e733dba`, which predates the latch and cap repairs.
`c29a161b` was built the same way and rolled across the five nodes.

**The construction is right on the real machine.** At the default the node starts
silently, and a ceiling above the cap warns with the numbers to check:

```
CELLD_MAX_RSS_MB=7600 -> WARN ... high_bytes=7969177600 rss_hard_bytes=7783606215
```

The node reports `MemTotal: 8001240 kB`, which is 8,193,269,760 bytes, and 95% of
that is 7,783,606,215 exactly. So the cap is a share of the machine, not a
multiple of the ceiling, and it sits below the machine rather than at it.

An earlier draft of this paragraph named a total the node does not have. The cap
came from the log; the total was written from memory to corroborate it, which is
not evidence. The figure above is `/proc/meminfo` on the node.

**The default ceiling still holds the whole workload.** 50,000 rooms, 99,999
sockets held, 50,000 rooms verified, and no shed on any node. Slack settled at
77 to 95 MB against 5,700 MB resident, which is 1.5%.

**The forced-pressure run is unchanged**, which is the point: the same shed to
about 150 cells, the same `memory` reason, slack 87 to 100 MB, and the same
failure to recover afterwards. That failure is #50 and this change does not
touch it.

## What the fleet did not exercise

The absolute cap. It sits at 95% of the machine, and the forced-pressure run
peaked at 4,228 MB of 7,812 MB. Reaching it on a live node means driving the
process to within 5% of the machine, which is the condition it exists to survive
and not one to provoke on a fleet. `tests/dst` covers the cap, the two latches,
and the walk down under each.

## What the fleet run also found

Forcing pressure with `CELLD_MAX_RSS_MB=4000` produced a wedge that this change
does not fix, recorded as
[#50](https://github.com/denoland/celld.dev/issues/50). The node sheds to 144
cells and then holds, with `restoring` at 5,944 and the in-use figure at 3,278 MB
against a resume line of 3,200 MB.

The allocator is not the cause: the gap is 87 MB, or 2.6%. The queued cold
activations look like it. They hold residency the shedding node refuses, and
they are neither cancelled when their client disconnects nor expired by the
15-second operation deadline. So the queue holds part of the node above its own
resume line, and the node keeps refusing the queue.

**The attribution above is wrong about the quantity, and a re-run measured it
(2026-08-15).** The queue is a real defect and it is not where the memory is. A
parked activation costs about 22 KB, near the dormant cell record of #76, and
not the hundreds of kilobytes this section assumed. On a re-run at
`CELLD_MAX_RSS_MB=800` a node shed to 93 cells and held 751 MB against a resume
line of 640 MB; its 93 cells and 1,181 parked activations come to about 108 MB
of that. The other 640 MB is retained V8 isolate heaps, because 93 scattered
cells hold 49 of them open. `wiki/engine/pathological-load.md` carries the
derivation and the two shipped decisions that produce it.

Every health signal stayed green throughout, which is #43 again.

This change is therefore necessary and not sufficient. It removes the cause named
in #36 and it does not make an overloaded fleet recover on its own.

## The stopping condition, 2026-08-14

The walk down's stopping condition is no longer a band on the last two samples.
It projects the yield the last cut measured across the cells the node still
holds. It stops only when shedding every one of them still lands above the
resume line.

The two bands before it — 5%, then 1% in
[#60](https://github.com/denoland/celld.dev/pull/60) — compared a cut that is a
proportion of the *cells* against a sample that also holds memory no cell owns.
Once that fixed part dominates, a cut that helps moves the sample by less than
any band, so the width is not the fault. A narrower band moves the ratio the
wedge fires at, and it costs the working set when the line is out of reach.

A sweep over that ratio measured all three rules, on 200 cells with a ceiling of
100,000 and a line of 80,000. The axis is the share of the sample that is memory
the cells do not own.

| fixed share | 5% band | 1% band | projection |
| --- | --- | --- | --- |
| 0–25% | ok | ok | ok |
| 40% | wedge: held 119, 88 clears | ok | ok |
| 50% | wedge: held 180, 66 clears | ok | ok |
| 60% | wedge: held 180, 33 clears | wedge: held 34, 33 clears | ok |
| 70–81%, unreachable | ok, held 180 | drained 111–151 of 200 | ok, held 180 |
| 85–99%, unreachable | ok, held 180 | ok | ok, held 180 |

The projection has no wedge and no drain on the axis. It over-sheds by at most 7
cells, which is the granularity of the 10% cut and not the stopping rule.

**The seventh was a leak, not a delay.** #50 measured a cut that returned 52 KB
for each cell, against a resident cell priced at about 367 KB. It read that gap
as memory that arrives after the walk down asks for it. The memory does not
arrive. [#76](https://github.com/denoland/celld.dev/issues/76) is the cause: a
cell that stops being resident keeps its JavaScript instance, so `adopt_cell`
frees the host side of the cell and nothing else. The host side is the 52 KB.
The instance is the other 315 KB, and it survives without a bound.
[#77](https://github.com/denoland/celld.dev/pull/77) releases it.

The yield the walk down measured was therefore correct, and the projection built
on it correctly read the line as out of reach. A node that cannot give memory
back must stop spending its working set, which this rule does and the 1% band
did not. The wedge that remained is not a fault in the stopping condition.

**A sample that only lags does not wedge it either.** This is a weaker claim
than this section made before #76, and it is the claim the tests pin. Modelled
as a sample that closes 1/7 of the gap to residency on each round, the node
releases in every reachable case, and holds 180 of 200 cells in every
unreachable one. The cost is an over-shed: a node that can hold 66 cells and
clear its line holds 34. The `removed == 0` arm carries this, so that arm is
load-bearing and not defensive. A change that refreshes the baseline on the stop
path, or that reads "no cells returned" as "no progress", puts the wedge back on
any fleet whose sample lags.

**#77 does not change this rule.** It makes the regime rarer and not absent. A
process has a real memory floor, and a ceiling can sit near it: #50's own 70 MB
reproduction sits about 44 MB above one, with no leak involved. A band is wrong
there whatever the leak does. The projection reads a smaller fixed part as a
larger per-cell yield and keeps walking.

Cost per sample is unchanged: 19–21 ns quiet, and 209–212 ns on the latched path
that runs the condition, against 201–213 ns for the band it replaced.

**Why a rule on the sample cannot finish this, 2026-08-15.** The stopping
condition projects the next cut's yield from the last cut's. The re-run above
shows that yield is bimodal, not lagging: an eviction returns a cell record of
about 26 KB, or a whole isolate heap of about 13 MB when it happens to empty
one. Placement fills the emptiest heap and the walk down evicts by recency, so
which of the two a cut returns is uncorrelated with anything the core can read.
A 5% band, a 1% band, and a projection all read one number for a quantity with
two values. So the change went into what the walk down evicts rather than into
how it measures. `shed_candidate` now drains the isolate closest to empty, and
the stopping condition suspends its projection while any heap can still be
taken whole. The queue gained the deadline it never had: a parked activation
expires like every other stalled operation and answers `CapacityExhausted`, so
a gate that closed on the queue's own memory can open again.

Three related findings stay open. [#43](https://github.com/denoland/celld.dev/issues/43)
is the reporting gap — a node that refuses cells keeps every health signal
green, which is why this fault took twelve minutes to name.
[#42](https://github.com/denoland/celld.dev/issues/42) is the `CELLD_ACTIVATIONS`
default that the fleet had to be raised above to reach this state.
[#41](https://github.com/denoland/celld.dev/issues/41) is the isolate heap
ceiling.
