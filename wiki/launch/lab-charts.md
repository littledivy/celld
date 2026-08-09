# Lab charts: one tweetable image per experiment

**Status: charts 1, 2, and 7 are rendered from real runs; the rest is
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

### Killing 1 of 10 nodes costs 4 seconds, not the fleet

![Fault injection timeline](charts/05-fault.svg)

`pkill -9 celld` on one node of ten, under ~515 rps, with no warning
and no drain. 122 requests fail out of 45,802 — **0.3%** — throughput
dips about 10% for three seconds, and steady state is back by t=35s.

The first two versions of this experiment produced dramatic results
that were **entirely my measurement**, and both are worth recording
because the chart would have been a lie:

1. **A shared connection pool across all nodes.** When the victim died,
   every worker that dialled it parked until the 5-second timeout, so
   within two seconds the whole pool was stuck on one dead node and the
   graph showed a total fleet outage. The gap width was my timeout, not
   celld's recovery. Fixed with one pool per node and a 1-second
   timeout.
2. **Every pool walking the same cell-name sequence.** All ten pools
   then asked for the same cell at the same instant, so when its owner
   went away they all failed together — a fleet-wide outage that was
   really one cell. Fixed by giving each worker its own slice of the
   5,000-cell space.

Only after both fixes does the measurement answer the question it was
supposed to: what happens to the nine nodes that are still alive.

```sh
deno run -A tests/lab/chart/fault.ts \
  tests/lab/chart/data/fault.json wiki/launch/charts/05-fault.svg
```

### 0 acknowledged writes lost when the owner was killed

![RPO ack ledger](charts/06-rpo.svg)

`pkill -9 celld` on the owning node mid-write, no warning and no drain.
1,012 writes attempted across 200 cells; celld answered 200 to enough of
them to give every cell a high-water sequence, and after ownership moved
**every one of those sequences was still there**.

45 writes were refused or timed out. Those are excluded, and that
exclusion is the whole discipline of the chart: celld never acknowledged
them, so counting them either as lost or as survived would make the
result meaningless. RPO=0 is a claim about promises kept, not about
requests attempted.

The fixture makes the promise explicit — a 200 on `/w/<cell>/write`
means the output gate proved the row replicated before answering.

```sh
deno run -A tests/lab/chart/rpo.ts \
  tests/lab/chart/data/rpo.json wiki/launch/charts/06-rpo.svg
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

### Goodput peaks at 118k rps, then refusal work eats 37% of it

![Shedding at scale: goodput against offered load](charts/07-shedding.svg)

The shedding chart at the scale ry asked for: wrk2 steps a constant
offered rate from 20k to 320k rps, 20 s per step, against
`CELLD_MAX_REQUESTS=1024` slots of ~7.4 ms stateless work — no cell
in the path — a 139k rps
admission bound. The dashed line is the generator's own measured send count, not an
ideal diagonal. Served hugs it to ~100k, peaks at 117.7k with the box
92% busy, and then the honest part:
goodput *sags* to 74k by 320k offered, because at 234k refusals a
second the machine spends itself saying no. Refusing costs an accept,
a parse, and a response, and at this scale that is no longer nearly
free — the 503s and the 200s are fighting for the same cores. The
served p99 row rises 9 to 30 ms across the sweep, so the protection
the bound buys is real but not absolute.

The ledger discipline survives the scale: 52,514,071 generated =
27,439,538 served + 25,074,533 shed, zero unaccounted for, summed
from wrk2's own counts plus a 300 rps sidecar. The sidecar exists
because wrk2's latency percentiles mix 200s with 503s — a refusal is
fast, so at deep overload the mixed p99 would flatter the server —
and only a probe that separates statuses can state served latency.

Three harness traps are recorded in the collector. The generator's
default fd limit silently halved wrk2's connections and made 60k
offered read as 27k achieved. Cold curl probes overstated the slot
hold time by a TCP handshake, putting the "capacity" line below the
measured peak — the light-load p50 over keep-alive connections is
the honest hold. And a closed-loop generator cannot draw this chart
at all: its offered rate is a function of latency, so the overload
axis has to come from a constant-rate tool.

`engine/load-under-pressure.md` records the open design question the
sag makes concrete: refusal has no middle gear, and both a bounded
wait and a cheaper refusal path (shedding before the full parse)
would move the right side of this curve up.

The 640-rps version of this chart — 32 slots of 50 ms work, an
open-loop Deno ramp, the same flat-p99 story at small scale — is in
the git history of `charts/07-shedding.svg`, superseded by this one.

Collect and render:

```sh
tests/lab/chart/collect-shedding.sh \
  <target-ssh> <target-vpc-ip> <driver-ssh> <plan>
deno run -A tests/lab/chart/shedding.ts \
  tests/lab/chart/data/shedding.json wiki/launch/charts/07-shedding.svg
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

### Killing 1 of 10 nodes costs 4 seconds, not the fleet

![Fault injection timeline](charts/05-fault.svg)

`pkill -9 celld` on one node of ten, under ~515 rps, with no warning
and no drain. 122 requests fail out of 45,802 — **0.3%** — throughput
dips about 10% for three seconds, and steady state is back by t=35s.

The first two versions of this experiment produced dramatic results
that were **entirely my measurement**, and both are worth recording
because the chart would have been a lie:

1. **A shared connection pool across all nodes.** When the victim died,
   every worker that dialled it parked until the 5-second timeout, so
   within two seconds the whole pool was stuck on one dead node and the
   graph showed a total fleet outage. The gap width was my timeout, not
   celld's recovery. Fixed with one pool per node and a 1-second
   timeout.
2. **Every pool walking the same cell-name sequence.** All ten pools
   then asked for the same cell at the same instant, so when its owner
   went away they all failed together — a fleet-wide outage that was
   really one cell. Fixed by giving each worker its own slice of the
   5,000-cell space.

Only after both fixes does the measurement answer the question it was
supposed to: what happens to the nine nodes that are still alive.

```sh
deno run -A tests/lab/chart/fault.ts \
  tests/lab/chart/data/fault.json wiki/launch/charts/05-fault.svg
```

### 0 acknowledged writes lost when the owner was killed

![RPO ack ledger](charts/06-rpo.svg)

`pkill -9 celld` on the owning node mid-write, no warning and no drain.
1,012 writes attempted across 200 cells; celld answered 200 to enough of
them to give every cell a high-water sequence, and after ownership moved
**every one of those sequences was still there**.

45 writes were refused or timed out. Those are excluded, and that
exclusion is the whole discipline of the chart: celld never acknowledged
them, so counting them either as lost or as survived would make the
result meaningless. RPO=0 is a claim about promises kept, not about
requests attempted.

The fixture makes the promise explicit — a 200 on `/w/<cell>/write`
means the output gate proved the row replicated before answering.

```sh
deno run -A tests/lab/chart/rpo.ts \
  tests/lab/chart/data/rpo.json wiki/launch/charts/06-rpo.svg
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

### A 2x overload is refused, not queued

![Shedding brownout: admitted vs shed with flat p99](charts/07-shedding.svg)

The shedding chart, measured on the fleet: offered load ramps 100 to
1,300 rps over ten minutes against a node holding
`CELLD_MAX_REQUESTS=32` slots of 50 ms work — a hard capacity of 640
rps — drawn as three rate series, one dot per 10 s window with
straight segments between, so the lines read as counted rather than
drawn. Served follows generated until the capacity crossing and then
goes flat at ~610 rps while shed takes all further growth; the served
p99 holds at 54 ms through the 2x overload. The callout reconciles
the generator's own total against the server's responses — 407,101
generated = 293,658 served + 113,443 shed, zero unaccounted for — so
a vanished request would show as counts that do not add up.

Two earlier forms of this image died in ry's review: stacked rate
areas, too smooth to look measured, and a cumulative ledger, harder
to read than rps. The dots-with-segments form keeps what each was
for — measured points, and totals that reconcile.

The driver is open loop, and that is not a detail. A closed-loop
generator's offered load is a function of latency, so the moment the
server sheds, the "offered" curve moves too and the brownout cannot
be drawn. This driver fires at the scheduled rate no matter what
comes back, which is what an overload is. Its first version ticked
every 10 ms, and a slot freed mid-gap sat idle until the next burst
of arrivals — the admitted plateau read ~575 rps, a ~90% figure that
was the driver's clock and not the admission decision. At a 2 ms
tick the node admits 608 rps against the theoretical 640, and the
remaining gap is open-loop arrival spacing, not celld.

The refusals themselves are nearly free — `engine/load-under-pressure.md`
measured 112k 503s/s under a closed-loop retry storm — and the same
doc records the open design question this chart deliberately does not
editorialize: refusal has no middle gear, and a bounded wait would
convert most 503s into 200s at slightly higher latency.

Collect and render:

```sh
tests/lab/chart/collect-shedding.sh \
  <target-ssh> <target-vpc-ip> <driver-ssh> <plan>
deno run -A tests/lab/chart/shedding.ts \
  tests/lab/chart/data/shedding.json wiki/launch/charts/07-shedding.svg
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

**Durability (`counter-restart.ts`, `rpo-writer/`).** The ack ledger:
write sequence on x, two thin rasters — acked, survived — where any
red pixel is a lost acknowledged write. The chart being boring is the
point: "20,000 acks, 20,000 survivors, SIGKILL every 10s." RPO=0 as
an image.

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
