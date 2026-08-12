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

## After the turn model: what a resident cell costs

Re-measured once cells ran as driven entries on the stateless pool. Same
harness, same machine.

| | before | after |
|---|---|---|
| `/hello` c=64 | 77,666 | 78,277 |
| `/c/hello` c=64, 1 cell | 47,923 | 57,500 |
| `/c/slow` c=64 | 854 (p99 262 ms) | 1,226 (p99 53 ms) |
| `/c/hello` c=64, 1500 cells | — | 50,974 |

The slow case is the one the turn model was for: a suspended handler now
interleaves instead of holding its cell, so throughput rises 43% and the
tail falls by a factor of five.

**600 cells sit in 21 isolates at ~283 KB each.** That is the first check of
the engine's 32-cell isolate policy against a measurement rather than a guess:
600 cells wants 19 isolates and got 21, and ten thousand cells projects to
about 2.8 GB and 313 isolates. Resident-cell and RSS admission bound the
node-wide total.

Two costs came off the cell path, both found by profiling `/c/hello` with
`/hello` as the control, and neither of them the plumbing the turn model
added — no `tokio::spawn` or oneshot frame appears in the profile at all.

- **A cell that touched no storage was paying for storage.** The output
  gate samples `write_position` twice per event, and its schema-cookie term
  ran `PRAGMA schema_version` — a real query that takes a shared pager lock,
  an `fcntl` on the database file. Cached against two counters that are free
  to read.
- **`getByName` re-derived its id per request**, two HMAC-SHA256 rounds for
  the same name, 48,000 times a second. Memoized.

## Pathology 3: cost that scales with cells resident, not with the request

The one worth remembering, because reading the code would not have found it.

`/c/hello` against a warm cell fell from 57k rps to 3.5k at 800 resident
cells and 2.1k at 1500 — linear in cells resident, and nothing about the
request had changed. A profile put more time in
`btree::search::find_key_index` than anywhere else in the process.

`State::update_node_lease_dependencies` runs after every state transition,
so on every request. It counted lease dependencies by allocating a
`BTreeSet<String>`, walking every resident cell, and cloning the id of each
one that depended on the lease — roughly eight thousand string comparisons
per request at 800 cells, to decide `if active == 0`.

Asking `any()` instead of counting: 800 cells 3.5k -> 48.5k rps, 1500 cells
2.1k -> 51.0k, flat in resident count.

The lesson is about shape rather than that function. An exact deduplicated
count is what you write when you have not asked what the caller does with
the number, and the cost is invisible at the call site — `let active =
self.node_lease_dependency_count()` reads like a field access. Per-request
paths deserve a profile at a realistic cell count, because a node serving
one cell and a node serving a thousand were not the same system.

## The same shape again, in `occupied()`

Found by profiling cold placement rather than warm requests, which is why
it survived the pass above.

`State::occupied()` walks every cell and counts the ones whose phase holds
capacity. `validate()` runs it after every event of every executor, and
`has_capacity()` runs it on every admission, both to compare it against
`Config::max_resident` — which is `usize::MAX` unless an operator sets a
ceiling. So the default configuration walked every cell on every event to
answer a question whose answer was already known.

The fix is a bound rather than a count. A cell that holds capacity is still
a cell, so `occupied()` can never exceed `cells.len()`, and a `BTreeMap`
knows its length. `occupied_below(ceiling)` returns true immediately when
`cells.len() < ceiling`, so only a node with as many cells as its ceiling
pays for the walk.

Cold placement, 64 concurrent, every request naming a cell nobody has
touched:

| cells placed | before | after |
| --- | --- | --- |
| 2 000 | 990/s | 1 010/s |
| 6 000 | 939/s | 972/s |
| 12 000 | 832/s, p99 172ms | 929/s, p99 131ms |

The interesting column is the slope, not the row: 2 000 to 12 000 cost 16%
before and 8% after, and the `BTreeMap` iterator went from the fourth
entry in the profile to below the noise. Twelve thousand cells is where a
laptop runs out of patience, not where the curve ends.

Twice now the same shape: a per-event exact count of something the caller
only wanted a yes-or-no about. The tell is a `.count()` or a `.len()` fed
straight into a comparison, and it is worth grepping for on sight.

## What the cold path actually costs

With the walk gone, cold placement is filesystem work and almost nothing
else. Profiling 12 000 cold placements, excluding idle: `mkdir` 46%,
`open` 18%, `pwrite` 11%, `fsync` 6%.

`mkdir` dominates because a new cell creates three directory levels —
`<data>/<cell>/ltx/e<epoch>/` — and `create_dir_all` probes downward before
it builds upward, so a fresh cell costs about five `mkdir` calls. Flattening
the layout would remove two of them. That is an on-disk format change with
an upgrade path to think about, so it is recorded here rather than taken:
the measurement says what it would be worth, and no more.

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
