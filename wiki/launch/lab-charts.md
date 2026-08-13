# Lab charts: one tweetable image per experiment

**Status: charts 1, 2, 5, 7, 8, and 9 are rendered from real runs; the rest is
still catalog.** The renderer lives in `tests/lab/chart/`. Each chart is
produced by a collector that runs the workload and writes JSON, and a
renderer that turns that JSON into a themed SVG — so a chart cannot
show a number nobody measured, and re-running the collector re-renders
the image.

Every image carries a CONDITIONS block, the way a component datasheet
states the conditions a figure was taken under: the host, the load
generator by name, what the request actually does, how it was sampled,
and how celld was configured. A number without those is not a
measurement.

Charts 1 and 2 now run on the fleet, with celld and the load generator
on **separate Vultr nodes** — the co-location confound is gone. Chart 2
names the hardware in its conditions block (EPYC-Genoa Zen 4, 16 vCPU,
32 GB), and every chart is due the same treatment as it is redone.

The fleet numbers are much lower than the laptop's, and that is the
point: 16.4k rps against 49k, with a real network in the path and a
4-core shared vCPU instead of twelve laptop cores. The loopback figure
was measuring a best case that no user ever sees. Fleet charts — fault injection,
cutover, cross-node broadcast, RPO — need the Vultr run and are not
here yet.

## Rendered

### A durable cell costs 0.8 ms and 56% of peak throughput over a network

![Knee chart: stateless vs cell throughput and latency](charts/01-knee.svg)

The load generator is closed loop — the x axis is what `oha -c` means,
one request in flight per connection — and it counts only verified
200s. That matters more than it sounds: `oha` reports a 100% success
rate against a wall of 500s, so an ungated figure here would be
fiction.

At one connection a stateless request costs 971us and a cell request
1,739us, so routing through a cell adds about 0.8 ms. Stateless peaks
at 16.4k rps and the cell path at 7.3k, which is 44% — so a cell costs
just over half the peak throughput here.

Both figures are far worse than the same sweep on loopback (0.1 ms and
84%), and that gap is the useful part: on one machine the cell path
looks nearly free, and across a network it does not. Publishing only
the loopback number would have been a best case no user ever sees.

Two corrections are baked into this figure. An earlier version titled
itself "cell dispatch costs 15% of peak throughput, not a multiple",
which was taken from the peak-to-peak ratio alone and contradicted by
the left half of its own plot — at one connection the gap was 3.5x. And
the fixture spread requests over 997 cells created on demand, so the
early part of every step was paying cell creation and the curve
reported that as dispatch. Cells are now created before timing starts,
which is why the low-concurrency gap fell from 3.5x to 2.2x.

Collect and render:

```sh
deno run -A tests/lab/chart/collect-knee.ts celld/target/release/celld
deno run -A tests/lab/chart/knee.ts \
  tests/lab/chart/data/knee.json wiki/launch/charts/01-knee.svg
```

### Stateless compute scales 12.1x to 14 isolates; hello world tops out at 230k rps

![Isolate scaling, compute and hello world series](charts/02-isolate-scaling.svg)

This is validation item 1 of `designs/isolate-threading.md`, so the
tweet and the engineering gate are the same artifact. Two series on
one plot over the same sweep: one point per
`CELLD_MAX_STATELESS_ISOLATES` setting, 1 through 16, each a fresh
celld under `wrk -t16 -c768` from a second identical node over the
VPC. The measured server CPU for both runs sits under the axis, and
it is what lets each annotation say *why* its curve bends.

The compute curve bends where the machine pins: 100% busy from
thirteen isolates up. The ceiling is the cores, not the runtime. The
hello-world curve is the honest complement: one isolate does 35k rps
(so even a do-nothing handler spends ~29 µs serialized inside an
isolate), and it climbs to 230k rps at eleven isolates with the
server at 100% and the generator at 35%. At that plateau a request
costs roughly 70 µs of CPU with a handler that does nothing — that
overhead, not isolate count, is hello world's ceiling, and shrinking
it is open work.

The sweep runs celld under jemalloc via LD_PRELOAD, and the
conditions block says so. An strace of the busy server found the
syscall ordering already canonical — one recvfrom and one vectored
writev per request, epoll amortised 51:1 — but between the syscalls
sixteen workers were fighting glibc's malloc arena mutexes, with
futex waits up to half a millisecond. Swapping the allocator was
worth +20% on hello world and +12% on compute, and it bought back the
~7% of the machine that arena-lock sleeps had been reporting as idle.
mimalloc was measured too and lost to jemalloc by 7%. jemalloc is now
celld's global allocator, so the next collection needs no preload and
its conditions row will say so by omission.

Every previous version of this chart was wrong, and the history is
worth keeping because each wrongness was invisible from inside the
run that produced it:

1. **A no-op workload** — flat at 46k rps from one isolate to eight,
   reporting as a scaling failure what was really a fixture that gave
   the isolates nothing to contend for.
2. **A harness-bound sweep** — one Deno driver process caps near 20k
   rps and the public network cost another 20%, so the "2.2x then
   plateau" curve was the harness measuring itself
   (`designs/isolate-scaling-harness-bound.md`).
3. **A serving loop pinned to one thread** — with wrk over the VPC the
   curve reached 3.87x and plateaued with the machine 35% busy,
   because every connection was served on the `block_on` thread and
   fifteen cores had nothing to do.
4. **An unenforced cap** — admission raced growth, so under load the
   "1 isolate" and "4 isolate" bars of earlier runs were all really
   sixteen isolates. Both fixes landed as `aa013e35`, and the p50
   halving cleanly from 31.3 ms at one isolate to 15.7 at two is the
   cap visibly binding.
5. **A fixed 256 connections** — wrk is closed loop, so it cannot
   exceed connections ÷ latency. At p50 1.8 ms that is 145k rps,
   and an earlier version of this chart presented exactly that number
   as a celld plateau, "two idle cores that could not be bought." At
   c=768 they could: hello world rose from 145k to 170k and the
   compute tail stopped regressing. The generator's own busy% is now
   recorded per step so this class of lie has a witness in the data.

What remains is near-linear for compute: 12.1x at 14 isolates (86%
of ideal), peaking at 102k — celld's own dispatch work shares the
cores the isolates run on, which is why the knee arrives before
sixteen. (Run-to-run the knee lands between 12 and 14; the renderer
derives it from the data rather than asserting it.)

Collect and render:

```sh
tests/lab/chart/collect-scaling-fleet.sh \
  <target-ssh> <target-vpc-ip> <driver-ssh> <vultr-plan>
deno run -A tests/lab/chart/scaling.ts \
  tests/lab/chart/data/scaling.json wiki/launch/charts/02-isolate-scaling.svg
```

### A resident cell costs 284 KB, and the cost stays flat

![Resident cells against process RSS](charts/03-density.svg)

The slope is the claim, and it holds to 4,000 cells on one 4-core node:
26 MB with nothing resident, 1.16 GB with 4,000 cells live.

Marginal cost is not quite constant, and the chart shows it rather than
hiding it — the measured line sits above the constant-cost fit early on.
The first 500 cells cost 335 KB each, and the marginal cost settles
between 266 and 278 KB from about 1,500 on — isolate overhead amortising
across the 32 cells each one holds. The 284 KB headline is the overall
slope from zero, so it sits slightly above the settled marginal cost;
both are stated rather than picking the flattering one.

This is a memory measurement taken over loopback, so the shared-vCPU
throttling that makes these nodes useless for throughput does not affect
it.

```sh
deno run -A tests/lab/chart/collect-density.ts http://127.0.0.1:8080 /root/celld.pid 500 8
deno run -A tests/lab/chart/density.ts \
  tests/lab/chart/data/density.json wiki/launch/charts/03-density.svg
```

### A cell cold-starts in 3.2 ms, and 12 ms at the tail

![Cold start latency CDF](charts/04-coldstart.svg)

1,200 fresh cells, each one addressed for the first time, measured by
celld's own `cell_isolate_startup_timing` event rather than by the
client — so this is the runtime's cost, not the request's.

p50 3.2 ms, p90 4.4 ms, p99 11.7 ms, slowest 14.2 ms. Every sample is
plotted rather than summarised, which is why the shoulder at about the
94th percentile is visible: most cells start in under 5 ms and a small
group takes three times that. A mean would have reported 3.6 ms and hidden
the entire tail.

```sh
deno run -A tests/lab/chart/coldstart.ts \
  tests/lab/chart/data/coldstart.json wiki/launch/charts/04-coldstart.svg
```

### A resident cell costs 471 KB in v0.2.0, down from 3.4 MB

![Density before/after: thread-per-cell vs shared isolates](charts/09-density-compare.svg)

The v0.2.0 release image, the catalog's "single best image" delivered:
both engines measured the same hour on the same voc-c-4c node with the
same fixture and collector. v0.1.0 (thread-per-cell) climbs at 3.4 MB
per resident cell from a 411 MB empty-node baseline and the run stops
at 1,000 cells — 2,500 threads would not fit the box. v0.2.0 (shared
isolates via v8::Locker, 32 cells each) climbs at 471 KB from a 42 MB
baseline, linear to 2,500.

The 471 KB figure supersedes chart 03's 284 KB, and honestly: these
cells each opened their SQLite database (today's fixture creates its
write table), and celld now runs under jemalloc, which retains dirty
pages more aggressively than glibc did on 2026-08-08. Real cells have
storage, so the dearer number is the one to publish.

A provenance crack found on the way: the collector/fixture pair *as
committed* at 3bd0f28e can only ever address one cell — the fixture
names cells from the URL path and the collector varied a query param —
so the 08-08 data must have been taken against a differently-deployed
fixture. The collector now varies the path and the pair reproduces
from the repo (`collect-density.ts`).

Collect and render:

```sh
deno run -A tests/lab/chart/collect-density.ts http://127.0.0.1:8091 /root/celld.pid 500 5
deno run -A tests/lab/chart/density-compare.ts \
  tests/lab/chart/data/density-v010-0885fe90.json \
  tests/lab/chart/data/density-v020-807b886d.json \
  wiki/launch/charts/09-density-compare.svg "celld 0.2.0"
```

### Three forced reboots cost 57 error-seconds out of 420, and no data

![Fault timeline: three reboots under 10k rps](charts/05-fault.svg)

The preregistered replacement for the retracted first fault chart,
run 2026-08-11 on the v0.2.0 candidate per
`wiki/designs/fault-chart-protocol.md`: 10 loaded nodes behind a
health-checked haproxy, 10,000 rps paced across 5,000 cells, `reboot
-f` on n3 at t=60 and n6+n7 nearly together at t=300/305. Off-windows
are measured by per-second direct probes, not assumed.

The published run is the median of three (10,315 failed of 4.2M
offered, 0.25%). The shape is the story: ~1,200 fails/s for the two
seconds haproxy's 500 ms × 2 health check needs to eject a dead
backend, then ~300/s — requests to the victim's own cells while their
ownership moves — for the remainder of each ~45 s reboot, then zero.
Every body check passed; the same candidate's controlled SIGKILL on
the 18-node fleet earlier the same day lost zero acknowledged writes
at 20 durable writes/s. The control run: 300 s, 2,999,995 verified,
zero failures.

All three reps are committed (`data/fault-rep{1,2,3}-807b886d.json`);
rep 1, on the freshly loaded fleet, is the worst case at 42,708 —
later reps kill victims already drained of residents by the earlier
ones. Two instrument lessons are baked into the tooling: the run
aborts loudly if a fault's ssh fails to land (a first attempt
"passed" with zero down-seconds because the faulter double-prefixed
`root@` and never rebooted anything), and cells are spread by path
because the fixture routes `idFromName(pathname)`.

Collect and render:

```sh
# from a driver with VPC access and root ssh to the nodes
deno run -A chart/collect-fault.ts "$NODES_JSON" \
  --reboot n3@60 --reboot n6@300 --reboot n7@305 \
  --lb http://LB:8080 --lb-ssh LB --duration 420 --threads 4 \
  --rate 10000 --cells 5000 > fault.json
deno run -A tests/lab/chart/fault.ts \
  tests/lab/chart/data/fault-rep2-807b886d.json \
  wiki/launch/charts/05-fault.svg "celld 0.2.0"
```

### Fan-out is nearly free; durability is what costs

Measured but **not yet charted** — the renderer is the remaining work.
Data is in `tests/lab/chart/data/broadcast.json`.

One message into a room, timed at every subscriber, with subscribers
connected through all ten ingress nodes while the room lives on one — so
most deliveries cross the overlay.

| subscribers | p50 | p99 | undelivered |
|---:|---:|---:|---:|
| 10 | ~810 ms | ~918 ms | 0 |
| 100 | ~890 ms | ~1,803 ms | 0 |
| 500 | ~1,005 ms | ~1,030 ms | 0 |

Delivery is **flat in room size** — fifty times the subscribers costs
about 25% more — and every subscriber receives the message at nearly the
same instant, which is why p50 and p99 sit on top of each other.

The absolute number is not fan-out. Sending six messages into one warm
room gives 470, 651, 574, 516, 528, 744 ms, so it is not cold start
either: every broadcast pays it. The fixture appends a durable row
before broadcasting, and the output gate holds the send until that row
replicates — roughly an R2 round trip. Nobody sees a message before it
is durable, and that is the price.

That makes the honest claim "fan-out is nearly free, durability costs
~500 ms", not "broadcast takes a second".

### Hello world peaks at 197k rps served, then refusal work eats 37%

![Shedding at scale: noop goodput against offered load](charts/07-shedding.svg)

The shedding chart at the scale ry asked for, on the workload he
asked for: wrk2 steps a constant offered rate from 20k to 320k rps
against a noop handler, 20 s per step. Served rides the generator's
own measured send line with essentially zero shed to ~170k, peaks at
197k rps with the box at 99%, and then the honest part: goodput sags
37% by 320k offered, because 185k refusals a second are themselves
work and the 503s fight the 200s for cores. The served p99 strip
runs 5 to 32 ms across the sweep.

For a noop, `CELLD_MAX_REQUESTS=1024` is not a rate limiter — 1024
slots of ~1 ms hold is a nominal million rps. It trips as an
in-flight cap when saturation inflates latency, so the bound acts as
a circuit breaker at the machine's own ceiling, converting queueing
collapse into fast 503s. The companion sweep in the same data file
runs a 5 ms handler whose slots do fill at rest: there the bound is
a configured capacity — 1024 slots / ~7 ms hold ≈ 140k rps — served
departs the sent line at it (peak 120k at 160k offered), and the
same refusal tax drags it to 75k by 320k. One knob, two roles, and
the same open question at the end of both curves — refusing needs to
get cheaper, or gain a middle gear. The next chart is that middle
gear, built and measured.
Both served curves were tried on one image; two stories buried each
other, and the noop tells the one a reader can feel.

The ledger discipline: 52,578,179 generated = 40,633,206 served +
11,944,973 shed, zero unaccounted for, from wrk2's counts plus a
300 rps sidecar per step. The sidecar exists because wrk2's latency
percentiles mix 200s with 503s — a refusal is fast, so at deep
overload the mixed p99 would flatter the server — and only a probe
that separates statuses can state served latency.

Harness traps recorded in the collector: the generator's default fd
limit silently halved wrk2's connections (60k offered read as 27k
achieved); cold curl probes overstate slot hold by a TCP handshake
(light-load p50 over keep-alive connections is the honest hold); a
closed-loop generator cannot draw an overload at all; and the
sidecar must probe the same route as the bulk load. Earlier forms —
a 640 rps open-loop ramp, stacked rate areas, a cumulative ledger
panel — are in the git history of `charts/07-shedding.svg`.

Collect and render:

```sh
tests/lab/chart/collect-shedding.sh \
  <target-ssh> <target-vpc-ip> <driver-ssh> <plan>
deno run -A tests/lab/chart/shedding.ts \
  tests/lab/chart/data/shedding.json wiki/launch/charts/07-shedding.svg
```

### A bounded admission wait holds 117k rps where refusing collapses to 52k

![Admission wait against refuse-at-once](charts/08-admission-wait.svg)

The middle gear, landed and measured the same night the previous
chart demanded it. A stateless request that finds every admission
slot held now parks — bounded by `CELLD_ADMISSION_WAIT_MS`, default
one second — until a finishing request hands it the freed slot. One
waiter wakes per release, and the overload queues in kernel socket
buffers at no CPU cost, which is what backpressure is.

The A/B is the same node, the same generator, and the same stepped
schedule, run twice minutes apart. Refusing at once peaks at 147k
rps and collapses to 52k — the parse-and-503 path costs about half a
served hello world, and at 234k refusals a second the machine spends
itself saying no. With the wait, the ledger is the whole story:
**31,960,422 generated = 31,960,422 served + 0 shed**, flat at
~117–120k rps to the end of the sweep, served p99 stable near 75 ms
and bounded by the client's connection count.

The chart prices the trade honestly. Near the ceiling the park/wake
path taxes peak throughput about 19% on this box (147k against
120k); spin-before-park and batched wakes are the known headroom,
recorded as open work. And this pair was collected on an EPYC-Milan
node — Vultr assigned different silicon than the Genoa box behind
the earlier charts, which is exactly why the comparison is run
same-box, same-hour, and why every conditions block names the CPU.

Collect and render:

```sh
WAIT_MS=0 tests/lab/chart/collect-shedding.sh \
  <target-ssh> <target-vpc-ip> <driver-ssh> <plan> data/shedding-wait0.json
tests/lab/chart/collect-shedding.sh \
  <target-ssh> <target-vpc-ip> <driver-ssh> <plan> data/shedding-wait.json
deno run -A tests/lab/chart/shedding-compare.ts \
  tests/lab/chart/data/shedding-wait.json \
  tests/lab/chart/data/shedding-wait0.json \
  wiki/launch/charts/08-admission-wait.svg
```

### The gate must read the memory cells hold, not RSS

![Allocator retention before and after: 98% of RSS versus 1.4%](charts/13-pressure-gate.svg)

The fault in [#36](https://github.com/denoland/celld.dev/issues/36) in one
relation: a node had shed 98% of its working set, held an estimated 100 MB of
cells, and sat at 5,390 MB resident. The gate read the resident set size, the resume line was
5,000 MB, and the node never admitted a cell again. A restart dropped it to
31 MB with the same data in the bucket.

The bars are the two numbers and the bracket is the gap between them. The before
column is from the issue and the previous binary, which the plot says on its
face — a figure mixing two binaries has to name which bar came from which.

```sh
deno run -A tests/lab/chart/pressure-gate.ts \
  tests/lab/chart/data/pressure-gate.json \
  wiki/launch/charts/13-pressure-gate.svg "celld 0.2.0"
```

### A node can give back everything and still not reopen

![Forced-pressure timeline: memory, cells, and the queue that never drains](charts/14-shed-recover.svg)

The negative result, and the reason this one is worth posting. The memory gap
runs from 34 MB to 92 MB across the walk down and settles at 88 MB — small
throughout, and never the thing deciding the outcome, so the gate is reading the
truth. That part of the change works. The node still does not recover. 5,944 cold activations stay queued, they need
the residency a shedding node refuses, and nothing cancels them when their client
disconnects. The memory they hold is inferred from what the resident cells cannot
account for; `/state` reports no breakdown. The shaded region carries no
load at all.

The ceiling is forced to 4,000 MB. At the default this fleet holds 50,000 cells
and never sheds, so the default draws a flat line and proves nothing about the
walk down. The y axis starts at 3,000 MB, which the axis label states, because
the question is where two lines sit against a resume line 78 MB away.

```sh
deno run -A tests/lab/chart/shed-recover.ts \
  tests/lab/chart/data/pressure-gate.json \
  wiki/launch/charts/14-shed-recover.svg "celld 0.2.0"
```

## Still catalog
**WebSocket broadcast (`chatroom/`, `swarm.ts`,
`ws-client-bench.ts`).** Fan-out delivery CDF: send-to-delivery
latency on log-x, one curve per room size (10/100/1k subscribers).
Engineers read CDFs natively and the tail is where the truth lives.
The dramatic alternative: a heat-strip — time on x, sampled
connections on y, color = delivery lag — makes stragglers visible as
streaks.

**Cell density (`density-ramp.ts`, `working-set.ts`).** Resident
cells vs RSS as a line whose *slope is the claim* (KB per resident
cell). When step 8's memory work is measured, the before/after
version — thread-per-cell slope vs shared-isolate slope on one plot —
is the single best image this catalog can produce: what deleting a
thousand threads looks like.

**Fault injection (`fault-probe.ts`, `fleet.sh`).** The kill
timeline: per-node served rps as stacked colors over time, events
annotated on the plot — `SIGKILL n3 @ t=30s`, the takeover CAS, the
first request served by the new owner. The visible gap *is* the
recovery time; show it, do not summarize it. Footer stat from the
counter check: "acked writes lost: 0 of N".

**Stateful cutover (`stateful-cutover.ts`).** Request latency scatter
(log-y) through the cutover window, points colored by serving node,
shaded phase bands for drain / handoff / restore. The color
changeover happening without the point cloud jumping is the whole
story.

**Durability (`counter-restart.ts`, `rpo-writer/`).** Tried and
retired: the ack ledger (git history of `charts/06-rpo.svg`) drew two
identical green rasters, and a graphic that carries one bit reads as
padding, not proof. RPO=0 is a sentence, not an image — it belongs as
the footer stat on a fault chart that injects writes, per the fault
injection entry above. The measurement itself (`collect-rpo.ts`)
stays: acked writes survive a SIGKILL of their owner, 0 lost of 967
acknowledged.

**Alarms (`alarm-probe.ts`).** Firing-skew histogram
(scheduled-vs-actual delta, log-x) with p99 marked, and a second
color for the hard case: alarms that fired after eviction — the alarm
outlived the process that armed it.

**Cold start (`cell_isolate_startup_timing`,
`summarize-timings.ts`).** Phase-stacked bars — restore / storage
open / isolate startup / first turn — p50 beside p99. Or one
annotated waterfall of a single real cold activation with actual
microsecond numbers on it; engineers trust one honest trace over an
average.

## Craft rules, shared by every image

- **The title is a falsifiable sentence**, not a topic. "Shedding
  holds served p99 flat at 2x overload", never "Load test results".
  A claim invites the right arguments, and that is the engagement
  worth having.
- **The footer carries the evidence**: commit hash, fleet shape
  ("4x 2 vCPU / 2 GB exe.dev + spare"), date, and the one config
  value that matters (TTL, `CELLD_MAX_REQUESTS`). "Lab, four small
  VMs" said plainly beats implied scale — this is the modesty rule
  applied to images.
- **Percentiles, never means. Log axes for latency. Ghost the raw
  scatter** under any summary line — visible dots are the cheapest
  honesty signal there is.
- **Annotate events on the plot**, not in the tweet text. The image
  must survive being screenshotted away from its caption.
- **One visual system** across all charts — same theme, same
  CONDITIONS block, same axis treatment — so the series is recognizable
  before the account is. No serial numbering: a counter in the corner
  carries no information a reader can use.
- **Post a negative result occasionally.** The disabled-fast-path 2x
  cell cost, a knee that arrived early. Credibility is bought there,
  and it sets up the follow-up image when the fix lands.

## Tooling

The probes already emit what these charts need (`timing` events,
`summarize-timings.ts`, `summarize-working-set.ts`). The next step is
a `tests/lab/chart/` renderer: eat a run's summary output, emit the
themed SVG/PNG for that probe type, so every remote run produces its
image automatically and a tweet is a screenshot plus a sentence.
Build it against a real run's output, one probe type at a time,
starting with whichever experiment is tweeted first.
