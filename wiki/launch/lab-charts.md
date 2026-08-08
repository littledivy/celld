# Lab charts: one tweetable image per experiment

**Status: two charts rendered from real runs (2026-08-08); the rest is
still catalog.** The renderer lives in `tests/lab/chart/`. Each chart is
produced by a collector that runs the workload and writes JSON, and a
renderer that turns that JSON into a themed SVG — so a chart cannot
show a number nobody measured, and re-running the collector re-renders
the image.

Single-host charts are marked as such in their own footers. They are
honest about what they are: a laptop is not a fleet, and the footer
says so rather than the caption. Fleet charts — fault injection,
cutover, cross-node broadcast, RPO — need the Vultr run and are not
here yet.

## Rendered

### #1 — Cell dispatch costs 15% of peak throughput, not a multiple

![Knee chart: stateless vs cell throughput and latency](charts/01-knee.svg)

The load generator is closed loop and counts only verified 200s, which
matters more than it sounds: `oha` reports a 100% success rate against
a wall of 500s, so an ungated figure here would be fiction.

Stateless peaks at 47.9k rps (c=64, p99 2.8ms); through a durable cell,
40.9k rps (c=128, p99 5.6ms). Past the knee, added concurrency buys
latency and nothing else — which is the falsifiable part, and the
reason the curve is shown rather than the peak alone.

Collect and render:

```sh
deno run -A tests/lab/chart/collect-knee.ts celld/target/release/celld
deno run -A tests/lab/chart/knee.ts \
  tests/lab/chart/data/knee.json wiki/launch/charts/01-knee.svg "$(git rev-parse --short HEAD)"
```

### #2 — Isolates scale linearly to 4x, then the cores run out

![Isolate scaling bars against linear ideal](charts/02-isolate-scaling.svg)

This is validation item 1 of `designs/isolate-threading.md`, so the
tweet and the engineering gate are the same artifact.

The first attempt at this chart was flat — 45.9k rps at one isolate and
46.4k at eight — because the workload was a no-op. Nothing was
contended, so nothing could scale, and the chart would have reported a
failure that was really a badly chosen fixture. Against CPU-bound JS,
where `v8::Locker` admits one thread per isolate at a time, it is 2.01x
at two isolates and 4.06x at four. The roll-off past that is the twelve
cores being shared with the load generator; the ghost bars keep it
visible instead of cropping the axis.

Collect and render:

```sh
deno run -A tests/lab/chart/collect-scaling.ts celld/target/release/celld
deno run -A tests/lab/chart/scaling.ts \
  tests/lab/chart/data/scaling.json wiki/launch/charts/02-isolate-scaling.svg \
  "$(git rev-parse --short HEAD)"
```

## Still catalog
**Hello-world throughput (`worker-probe.ts`).** The knee chart, not a
big number: offered load on x, served p99 latency on log-y, achieved
rps as a second line. The vertical annotation at the knee is the
capacity claim, falsifiable at a glance. Companion: isolate-scaling
bars (rps at 1/2/4/8 isolates) with ghost bars at linear-ideal — this
chart *is* validation item 1 of `designs/isolate-threading.md`, so the
tweet and the engineering gate are the same artifact.

**Load shedding (pressure runs; `engine/load-under-pressure.md`).**
The brownout chart: time on x, stacked areas of admitted vs shed,
served p99 as a line overlay. The story is the latency line staying
flat while the shed area grows — backpressure protecting the served
set. Annotate the watermark crossing on the plot. The measured "641
rps admitted against a theoretical 640" is the corner callout.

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
- **One visual system** across all charts — same theme, footer
  layout, and numbering ("celld lab notes #N") — so the series is
  recognizable before the account is.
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
