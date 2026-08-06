# Load under pressure

Local load measurements of the two invocation paths after the pump was
deleted, and the two pathologies they found. Apple Silicon, release build,
loopback, `oha` 0.5.2, 6 s per point after a 2 s warm-up.

Numbers here are local and comparative. They say what scales and what does
not; they are not fleet capacity figures.

## Reading the numbers honestly

Two traps, both hit before, both designed out of the harness:

- **Every figure is gated on a verified 200 first.** `oha` counts a refused
  connection as a response, so a binary that is not running reports a
  throughput. A point whose probe is not 200 prints `SKIPPED` and no number.
- **`Success rate` is ignored.** It counts responses received, so a wall of
  503s reports `1.0000`. The harness parses the status-code distribution and
  reports a real 2xx percentage next to every result.

## Stateless

| load | rps | p50 | p99 | 2xx |
|---|---|---|---|---|
| `/hello` c=1 | 16,895 | 0.10 ms | 0.10 ms | 100% |
| `/hello` c=8 | 58,435 | 0.10 ms | 0.30 ms | 100% |
| `/hello` c=64 | 77,666 | 0.70 ms | 2.30 ms | 100% |
| `/hello` c=256 | 96,329 | 2.60 ms | 4.10 ms | 100% |
| `/slow` (50 ms) c=1 | 19 | 51.8 ms | 54.5 ms | 100% |
| `/slow` c=64 | 1,226 | 52.0 ms | 55.1 ms | 100% |
| `/slow` c=256 | 4,908 | 51.8 ms | 56.1 ms | 100% |
| `/cpu` c=1 | 461 | 2.10 ms | 3.10 ms | 100% |
| `/cpu` c=64 | 3,759 | 12.9 ms | 66.8 ms | 100% |

**The isolate really is released across an await**, which is the claim D1
rests on. At c=256 a 50 ms handler reaches 4,908 rps against a theoretical
5,120 — **96% of ideal**, with p50 unmoved at 51.8 ms. If a suspended
request held its isolate this would be bounded by the isolate count instead,
two orders of magnitude lower.

CPU-bound work saturates cores as it should: 461 rps on one, 3,759 on the
machine, with p99 growing because runnable work now queues.

## Cells

| load | rps | p50 | p99 | 2xx |
|---|---|---|---|---|
| `/c/hello` c=1 | 8,075 | 0.10 ms | 0.20 ms | 100% |
| `/c/hello` c=8 | 27,790 | 0.30 ms | 0.60 ms | 100% |
| `/c/hello` c=64 | 47,923 | 1.30 ms | 2.60 ms | 100% |
| `/c/write` c=1 | 6,406 | 0.10 ms | 0.30 ms | 100% |
| `/c/write` c=64 | 25,626 | 2.50 ms | 4.20 ms | 100% |
| `/c/slow` c=8 | 135 | 63.6 ms | 65.9 ms | 100% |
| `/c/slow` c=64 | 854 | 65.6 ms | 262.5 ms | 100% |
| `/c/cpu` c=8, one cell | 481 | 18.4 ms | 24.1 ms | 100% |

A cell invocation costs about **2x a stateless one** at every concurrency —
8.1k against 16.9k at c=1, 47.9k against 77.7k at c=64. That is the host
round trip and the cell's job channel. The in-isolate fast path that would
remove it is off deliberately (it nests handlers; see
`designs/deleting-the-pump.md`), so this is the price of correctness today
and the first thing to win back.

**One cell gets one core.** `/c/cpu` at c=8 against a single cell reaches
481 rps, which is what *one* stateless request achieves (461) — not the
1,750 that eight stateless requests reach. That is the Durable Object
contract working: a cell's events are serviced by one loop, so CPU-bound
work inside one cell does not parallelise. It is also the noisy-neighbour
bound, since cells sharing an isolate share that loop.

Concurrency within one cell is real but lossy: `/c/slow` at c=64 reaches 854
rps against an ideal 1,280 (67%), and p99 stretches to 262 ms against a p50
of 66 ms. Events interleave, but they queue behind the loop rather than
fanning out, and the tail shows it.

## Pathology 1: refusal has no middle gear

`CELLD_MAX_REQUESTS=32`, offered load 64 concurrent 50 ms requests:

```
shed slow c=64    112,979 rps   2xx=0.6%   503:674,146  200:3,844
```

**The admission decision is exactly right.** 3,844 successes over 6 s is
641 rps, against a theoretical capacity of 32 affiliations / 50 ms = 640
rps. The node does precisely the work it can hold and refuses the rest.

**The client experience is still terrible**, and the shape is the problem.
A 2x overload becomes a 99.4% refusal rate rather than 2x latency, because
there is nothing between "admit" and "refuse" — no queue, no wait. Refusing
is so cheap that the node serves **112,000 refusals a second**, which is
itself work: a load generator that retries immediately gets a 503 storm,
and each refusal costs an accept, a parse and a response.

The same ceiling is invisible to fast handlers — `shed hello` at c=256 is
99.9% 2xx — because affiliations end before they accumulate. Only handlers
that hold affiliations long enough to fill the bound expose it.

A bounded wait before refusing would convert most of those 503s into 200s
at slightly higher latency, which is what a client actually wants. Today
`celld_logic::isolate::admit` returns `Placement` or `Refusal` and has no
third answer.

## Pathology 2: the pool grows in seconds and shrinks in minutes

Two identical 128-connection bursts of 50 ms work, 35 s idle between them:

```
burst 1        9 isolates built
35 s idle      2 freed
burst 2        13 isolates built (4 more)
```

`Pool::reap` runs every 30 s and marks **at most one retirement per pass**,
deliberately — the decision is made against one snapshot, and retiring two
would judge the second against a pool that still contained the first. But
growth has no such limit: a burst adds isolates as fast as requests arrive.

So the pool grows in seconds and gives back at roughly one heap per 30 s.
Nine isolates take four and a half minutes to return; a workload whose
bursts are closer together than that never returns to baseline, and the
count ratchets up — 9 to 13 across two bursts here.

Not a leak: `retire` and the free path both work, and an idle pool does
drain. It is a rate mismatch, and the fix is either a faster reap interval
or more than one retirement per pass with the snapshot taken per decision
rather than per pass.
