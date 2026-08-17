# Pathological load: where celld strains on the fleet

Findings from deliberately hostile load against a two-node Vultr pair
(16-vCPU EPYC, celld on one node, an open-loop generator on the other over
a private VPC). The aim is not a headline number; it is to find the load
shapes that make celld behave badly and fix the behaviour without changing
the system's structure. Each section is one pathology: what it is, what it
does to the node, why, and the fix.

## 1. Cold-cell storm — a fresh cell fsyncs for data it does not have

**The pathology.** Address many never-seen cells at once — `/c/noop` with
the cell name spread over a large space, so every request activates a cell
that has never existed. The handler does no storage work; it returns a
small JSON body.

**What it does to the node.** Cold-cell activation is ~100x slower than a
warm hit and barely uses the machine:

| workload | throughput | per-request |
|---|---:|---:|
| warm cell (100 reused) | 22,319 rps | 1.4 ms |
| cold cell, closed-loop c=1 | 201 rps | 5.0 ms |
| cold cell, closed-loop c=4 | 451 rps | 8.9 ms |
| cold cell, closed-loop c=16 | 710 rps | 22.6 ms |
| cold cell, closed-loop c=64 | 949 rps | 68.2 ms |

Sixty-four times the concurrency buys 4.7x the throughput: the creation
path is ~85% serialized, and it asymptotes near **1,000 cold cells per
second no matter the core count**. The server's CPU sits at 6-8% busy the
whole time. Under open-loop overload the picture is worse — at 2,000
cold-cells/s offered, served throughput falls to **zero** (everything
times out) and RSS climbs past 3.7 GB, because nothing bounds the in-flight
pileup by default (see pathology 2).

**Why.** A timed strace of the filesystem calls during a cold burst finds
the cost is **fsync**, not `mkdir` or `open`: 2,040 fsyncs summing 0.85 s
in a 4 s window, ~0.4-1 ms each, and they serialise on the ext4 journal —
independent fsyncs still commit through one journal, so the whole node's
fresh-cell rate is bounded by the journal commit rate. `mkdir` does not
even appear in the timed list; the shared-parent-directory lock was the
first guess and the measurement ruled it out.

The fsync is `schema()` in `storage.rs` setting `journal_mode=WAL` on the
new database. Changing the journal mode is a durable operation, so SQLite
fsyncs the header regardless of the `synchronous=NORMAL` that follows. The
sting is that `/c/noop` never writes: **a read-only activation pays a
durability fsync to protect an empty database that has nothing to lose.**
Warm cells never create a file, which is the entire 22k-vs-201 gap.

**The fix, landed.** `schema()` now wraps its work in `synchronous=OFF`
and restores `NORMAL` at the end. schema() writes only pragmas and celld's
own tables — never user data — so a crash mid-schema loses nothing a
re-open does not rebuild, and OFF is the one level under which the
WAL-mode switch does not fsync the header. A repeat of the strace finds
**zero fsync calls from celld on the cold path**. The closed-loop sweep,
before and after:

| concurrency | before | after |
|---|---:|---:|
| c=1 | 201 rps | 380 rps |
| c=4 | 451 rps | 962 rps |
| c=16 | 710 rps | 1,506 rps |
| c=64 | 949 rps | 1,939 rps |

Cold-cell throughput doubles across the board and per-request cost halves
(5.0 → 2.6 ms at c=1), at no durability cost — the first real write is
still gated by `await_durable`, unchanged.

**What still caps it.** Even with every fsync gone, cold-start asymptotes
near 2,000/s and the instantaneous rate decays as the cell map grows —
847/s at 0 cells falling to ~610/s at 33k cells. Two things were run down:

- *The cohost walk's quadratic.* `worker_request` picks a resident cell to
  co-host the top-level Worker, walking `self.cells` and calling
  `is_active` per cell — and `is_active` scanned `active_requests`
  linearly, so the walk was O(cells x active requests). This is the exact
  shape of the two walks `load-under-pressure.md` already removed.
  `is_active` now reads an `active_cells` reverse index in O(1). Measured
  effect on the c=32 cold storm: **neutral** — the iterator short-circuits
  at the round-robin cursor, so the walk rarely runs full length at this
  concurrency. The fix is kept anyway: it removes a genuine collapse mode
  at high `max_requests` x high cell count, and a `validate()` invariant
  now guards the index against drift. It is a defensive fix, not this
  pathology's cause.

- *The real cost.* An on-CPU profile of the actor during a warm-mapped
  storm puts the top frame in `sqlite3BtreeOpen` inside `Worker::own_cell`
  — opening the fresh SQLite database. Creating a real database and a first
  isolate turn is ~2.6 ms of largely irreducible work against a 0.045 ms
  warm dispatch, and the profile says the residue is the storage engine
  itself, not celld's bookkeeping. Lowering it further (pooled pre-created
  databases, lazy database creation for cells that never write) is a
  change to the storage structure, which this loop is scoped out of. The
  honest state: the needless fsync was the recoverable half; the rest is
  the cost of a durable cell existing.

## 2. No default backpressure on the cell ingress path

**The pathology.** The same cold-cell storm, run without setting
`CELLD_MAX_REQUESTS`.

**What it does.** In-flight requests accumulate without bound: at 4,000
cold-cells/s offered against a ~1,000/s ceiling, three quarters of the
requests are in flight at any moment, each pinning a connection and its
buffers, and RSS grows until the node is useless. Setting
`CELLD_MAX_REQUESTS=512` bounds it cleanly — RSS holds, the excess sheds
(or waits, with the admission middle gear), and served throughput stays at
the ~300-360/s the disk allows.

**Why.** The `/c/...` ingress is a stateless Worker request that holds an
affiliation while it awaits the cell RPC, so `CELLD_MAX_REQUESTS` and the
admission wait (`admit_or_wait`) already bound it — but only when the knob
is set, and it is unset by default, so out of the box the cell path has no
backpressure at all.

**The fix (open question for a human).** A sensible `max_requests` default
would give every node backpressure without an operator having to set it. This
is a default-policy decision, not a mechanism change, so it is recorded here
rather than taken. The safe default depends on the memory that a suspended
request pins.

## 3. Slowloris — connections held open forever on no timeout

**The pathology.** Open many connections, send a partial request head — the
request line and a `Host`, but never the terminating blank line — and
dribble a bogus header every few seconds so the request never completes.
The classic connection-exhaustion attack.

**What it does to the node.** Less than expected, and then suddenly
everything. celld shrugs off thousands of stuck connections: at 3,000 held
open, and again at ~22,000, normal traffic still served at full speed
(20k+ rps, 2 ms) and RSS barely moved (121-173 MB). A stuck connection is
a cheap async task holding no admission slot, no worker, and no isolate —
it just waits. That resilience is real and worth keeping in mind.

The cliff is the file-descriptor limit. Every held connection is one
descriptor, nothing reclaims it, and at `ulimit -n` (65,536 here)
`accept()` starts failing with EMFILE — at which point the node stops
taking any new connection at all, a total outage that does not clear
because the stuck connections never time out. Reaching it takes ~65k
concurrent connections, which one source cannot mount (ephemeral-port
exhaustion caps a single client near 28k), but a small botnet or a
persistent slow accumulation gets there, and once there it stays.

**Why.** `http1::Builder::new().serve_connection(...)` was built with no
timeouts — no `header_read_timeout`, no idle bound, no connection cap. A
connection that never finishes its head is never closed.

**The fix, landed.** The serve builder now sets
`header_read_timeout(30 s)` (with a `TokioTimer`, which hyper requires for
any timeout since it is runtime-agnostic — omitting it panics the worker
on the first connection). A connection that has not sent a complete
request head within 30 s is closed. Verified on the fleet: 3,000 slowloris
connections stand at t=12 s and are **back to zero by t=45 s**, reclaimed
after the timeout, while `wrk2` streaming 40k rps over 256 keep-alive
connections runs clean throughout — zero socket errors, zero non-2xx —
because a healthy request completes in microseconds and never approaches
the bound. 30 s also bounds an idle keep-alive between requests; a client
that idles longer reconnects, which is standard (nginx defaults to 75 s)
and cheaper than the alternative.

Not fixed, and recorded as an open question: there is still no hard cap on
concurrent connections, so a burst that opens 65k inside the 30 s window
can still momentarily exhaust descriptors. A `max-connections` bound on
the accept loop would close that, but it is a policy knob with its own
denial-of-service footgun (a low cap is itself an outage), so it is left
for a human decision.

## 4. Connection storm — celld is fine; the fix would have been speculative

**The pathology.** A new connection per request — `Connection: close`, so
the socket is set up and torn down every time — as fast as the generators
can drive it.

**What it does.** Connection-per-request throughput is far below keep-alive
(a deno driver sustained ~15k conn/s against 126k kept-alive rps), and the
server stays at 26% busy. That idle-CPU-with-a-ceiling signature usually
means a real bottleneck, but here it is the **generator**, not celld: wrk2
capped at 8k conn/s and single-threaded deno at 15k, both while celld
idled, and throughput did not scale from c=64 to c=512. Attributing an
accept-path ceiling to celld would need a distributed connection flood the
two-node rig cannot mount. Recorded as unproven, not a fix.

Nagle was checked and ruled out: single-request latency is 1.4 ms with no
40 ms stall, because hyper writes each response vectored as one segment,
so Nagle never holds it. `TCP_NODELAY` was tried and reverted — it changed
nothing measurable, and shipping it would have been a standard-practice
reflex with no experimental backing, which this loop explicitly avoids.

## 5. Hot cell — the single-loop bound is the design working

**The pathology.** Flood one cell (fixed name) while the rest of the
1,000-cell space idles.

**What it does.** Nothing bad. One cell serves 21k noop/s and 7k write/s,
flat across concurrency — the Durable Object contract is one loop per cell,
so a hot cell serializes its own events and no others, and the node does
not wedge. Spread across 1,000 cells, writes scale to 25k/s. This is the
design working, not a pathology.

The one number worth keeping: a single-cell write costs ~143 us against a
~19 us SQLite put, and a profile of that path puts **~35% of the CPU in the
ingress Worker** — `start_fetch` building a fresh Request object to run the
router that only forwards to the cell — versus ~26% in the cell's own work.
That is the same `start_fetch` cost that floored hello world at ~70 us
earlier this session; cold-start, hello world, and the cell write path now
all converge on per-request Request construction as the dominant celld-owned
overhead. Lowering it (lazy header materialization, a reused Request shape)
is the highest-value optimization left, but it is a deliberate change to the
request path and wants its own focused effort with before/after profiles —
not a loop-sized quick fix. Flagged here as the next big lever.

## 6. Idle memory is reclaimed slowly — open, needs a focused session

**The pathology.** Serve a large cell population, then go quiet with
`CELLD_IDLE_EVICT_S` set low, and watch RSS. A node that held 8,000 cells
at 3.4 GB should hand the memory back within seconds of the traffic
stopping; it does not.

**What was observed.** With `CELLD_IDLE_EVICT_S=4`, RSS fell from 3,613 MB
to 3,573 MB over a full minute — essentially flat. Raising the eviction
budget to 64 (`CELLD_EVICTIONS=64`) and giving each cell its own isolate
(using an experimental one-cell engine build, so an eviction can retire a
whole heap) did not change it: 2,000 own-isolate cells sat at ~9.4 GB and
dropped under 100 MB in 32 s, where full reclamation would free ~9 GB.

**What was ruled in and out.** `evict_idle` *is* reached every load sample
(1 s) and *does* identify cold cells — instrumentation showed a single
idle cell going from an eviction candidate to evicted correctly, and at
2,000 cells the scan logged 832 cold candidates. But the map stayed at
2,000 resident for ~20 s with the in-flight eviction permit count at zero
the whole time, then drained in a rush. So the evictions are being
*started* but the cells linger — the reclaim lags the decision badly, and
RSS lags further because a cell's share of a shared V8 isolate frees only
when the whole isolate retires.

Two contributing smells were found. `evict_idle` evicted at most one cell
per load sample — the same one-per-pass shape as the reap in section 2 —
and batching it to fill the eviction budget is a sound change (idle
coldness is per-cell independent, unlike a pressure walk-down). But
batching alone did not move RSS, because the binding constraint is
downstream in the eviction/durability/ownership state machine, not the
selection rate. Chasing it properly means tracing a cell from
`begin_eviction` through `EnsuringDurability` to removal and isolate
retirement, with the memory-ownership `Sticky` path in view — more than a
load-loop iteration should change blind. **Left unshipped and flagged
here**: the batch-eviction tidy is ready but was reverted for want of an
experimental result, and the real reclaim lag wants a focused debugging
session. This is the most valuable open lead in this document.

**Root cause found (next pass).** The reclaim path runs correctly:
`begin_eviction` moves a cold cell to `EnsuringDurability`, `durability_checked`
moves it to `Cleaning` and emits `StopRuntime`, and the cell is removed. The
memory does not come back because **the cell-isolate pools have no reaper.**
The stateless pool spawns a reap loop in `StatelessRuntime::start` whose own
comment says "Without this the pool only grows, and every heap a burst
created is held for the life of the process" — and the cell pools, built in
`RuntimeManager::new`, never got one. A cell's eviction frees its SQLite and
drops its residency, but the emptied V8 isolate (the bulk of RSS) is only
disposed by `retire`, which nothing calls for a cell pool. So a node that
served a large cell burst holds every cell-isolate heap forever.

Adding the reaper — a one-line `spawn_pool_reaper(pool)` per cell pool,
mirroring the stateless pool, with `retire` already cell-safe (it only picks
isolates with zero cells) — **does** reclaim: RSS declined 2,136 to 2,093 MB
over three idle minutes where before it was flat. But it **deterministically
breaks** the `capacity` conformance suite
(`concurrentCapacityHandoffsReserveBeforeActivation`, 3/3 runs), because the
reaper races the capacity-handoff isolate accounting. So the fix is real and
its shape is known, but landing it needs the reaper integrated with the
handoff path — and a faster empty-isolate reclaim than one per 30 s reap
(~1 hour for a large population). That is correctness-critical work on the
capacity state machine, out of a load-loop's safe scope, and it is the
precise task the focused session should pick up: **give cell pools a reaper
that is safe against concurrent capacity handoffs.**

**The reaper landed, and it reclaims almost nothing (2026-08-15).**
`RuntimeManager::new` now spawns the reap loop the paragraph above asks for —
`reap_empty()` on every cell pool, every 30 s. The heaps still do not come
back, and the reason is not the reaper. It is that shedding almost never
empties an isolate.

Two shipped decisions produce that, and neither is wrong alone:

- `isolate::place_cell` puts a new cell in the emptiest heap, so a node that
  grows to 2,000 cells grows about 63 of them at `MAX_CELLS_PER_ISOLATE = 32`.
- `State::shed_candidate` evicts the least recently used idle cell. Which cell
  that is depends on which rooms went quiet, and the core does not know where
  any cell was placed.

Nothing relates the two orders, so the walk down takes one cell from this heap
and one from that. `isolate::retire` refuses every isolate that still hosts a
cell, for the reason its own comment gives: a retiring isolate empties itself
only when its occupants leave, and a cell does not leave on its own. So the
survivors hold nearly every heap open. Derived from the shipped rules in
`shedding_the_working_set_gives_the_isolate_heaps_back`: 93 cells left of
2,000 hold **49 heaps** where 3 would hold them, and a reap pass frees 14 of
63.

Measured on the five-node fleet on 2026-08-15, at `CELLD_MAX_RSS_MB=800` on a
binary carrying #60 and #62. A node shed from 703 cells to 93 and held 751 MB
against a resume line of 640 MB, twelve minutes after the last client left. Its
93 cells and 1,181 parked activations come to about 108 MB; the remaining
640 MB is 49 heaps at about 13 MB each.

This is also why no threshold on the walk down works, which is the substance of
#50. An eviction returns a cell record of about 26 KB, or a whole heap on the
eviction that happens to empty an isolate. The yield is **bimodal**, so #60's
5% band and #62's projection from the last cut both read a number that does not
describe the next cut.

**Fixed (2026-08-15).** The two orders are related now. `Event::RuntimeStarted`
carries the isolate the shell placed the cell in, `State` records it per cell,
and `shed_candidate` orders by that isolate's occupancy before recency — so the
walk down drains the emptiest heap instead of taking one cell from each. The
stopping condition gained the matching rule: while a heap can still be emptied,
the last cut does not price the next one, so the projection does not apply and
the walk down keeps going. It still refuses to empty the final isolate, which
is the walk-to-zero the condition exists to prevent.

Confirmed on the same five-node fleet, same ceiling, same 10,000-room load,
on a binary built from the fix:

| | before | after |
| --- | --- | --- |
| cells once shedding stops | 93, frozen | 691-906, serving |
| queued activations at idle | about 1,181 for twelve minutes | 0 |
| in-use against a 640 MB line | 751 MB | 738-763 MB, latch clear |
| `shedding` | `memory`, latched | `None` |
| a request for a cell | no answer in 20 s | 200 in 0.18 s |

The shedding log's new `heaps` field read 41, then 23, then 36 across the walk
down, so the cuts are emptying isolates rather than spreading over them.

It also found a flaw in the fix. At a forced 800 MB ceiling a node settled at 18
resident cells holding 690 MB against a 640 MB resume line, with the in-use
figure flat for four minutes while the reaper ran. Placement and eviction were
aiming at the same isolate: `place_cell` took the emptiest, and the walk down
now evicts from the emptiest because that is the one a cut can empty. So a node
that admitted anything during a walk down refilled the heap it was draining, and
paid an eviction plus a cold start per cell for no memory back. `place_cell`
now packs instead, taking the fullest isolate that still has room, so the two
decisions push the same way. Re-measured on the fleet at the same ceiling and
load: four of five nodes clear the latch where none did before, and the best
node holds 673 cells in 728 MB, or 1.08 MB for each cell. A freshly filled node
measures 0.63 MB for each cell, so packing costs no density.

**A residue survives all of this, and it is not the walk down.** A node that
sheds very hard still ends holding about 630 MB with about 20 cells, and the
memory does not return inside the process. The census separates it from the
cells: a node with 11 residents holds 642 MB while a node with 673 residents
holds 728 MB, so 662 extra cells cost 86 MB and roughly 600 MB is fixed. A
restart returns the node to 27 MB with the same state in the bucket.

The cause is a leaked replication handle, tracked as #92.
`RuntimeManager::stop_cell` releases it only when the stop is an eviction and
the cell was in the runtime registry, and `StopCause` has four variants, so
`Cleanup`, `Fence`, and `Reset` leave it alive for the life of the process.
Each handle holds two open SQLite connections. A node fence stops every
resident cell in one pass with `StopCause::Fence`, so one fence leaks the whole
working set's connections -- which is why the residue tracks shedding rather
than serving, and why the 50,000-room run at the default ceiling, which never
fenced, does not show it.

Do not read a small gap between `rss_bytes` and `in_use_bytes` as evidence that
the allocator is innocent of a residue. `memory.rs` computes `in_use_bytes` as
the resident set less the allocator slack, so that gap is the slack term by
construction. Memory outside jemalloc -- V8 isolate heaps, SQLite connections --
is counted in `in_use_bytes` at full size either way.

The run also found something else. Two nodes self-fenced mid-load with
`node_lease_watchdog_fence`, after S3 answered `503 Slow Down` often enough that
a lease renewal missed its TTL. That is the watchdog working, and it is new here
only because it was unreachable before: a wedged node serves nothing and so
makes almost no object-store requests. A fleet that actually serves 10,000 rooms
does, and it meets a request-rate limit. Tracked separately; it is not a memory
fault.

---

_Rig: `tests/lab/chart/` collectors plus the ad-hoc drivers in the loop's
scratchpad. celld built with frame pointers and no strip for profiling;
jemalloc is the global allocator as of `ffd2fa30`._
