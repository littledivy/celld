// The knee chart: throughput above, latency below, one shared load axis.
//
// Two stacked panels rather than one plot with two y scales. A dual axis lets
// the reader pick which curve to believe by choosing a scale, and the crossing
// point is an artifact of that choice; stacked panels make the knee land at
// the same x in both, which is the claim.
import { type Sample } from "./load.ts";
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Knee {
  collected: string;
  stepMs: number;
  host: { platform: string; cores: number };
  series: Record<string, Sample[]>;
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: knee.ts <knee.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Knee = JSON.parse(await Deno.readTextFile(input));

const names = Object.keys(data.series);
const all = names.flatMap((n) => data.series[n]);
const xMin = Math.min(...all.map((s) => s.concurrency));
const xMax = Math.max(...all.map((s) => s.concurrency));
const rpsMax = Math.max(...all.map((s) => s.rps));
const latMin = Math.min(...all.map((s) => s.p50));
const latMax = Math.max(...all.map((s) => s.p99));

const W = FRAME.width;
const H = 830;
const xAxis = {
  label: "concurrent connections",
  scale: "log" as const,
  min: xMin,
  max: xMax,
  ticks: [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024].filter((t) => t >= xMin && t <= xMax),
  format: (v: number) => String(v),
};

// Top panel: achieved throughput.
const top = new Plot(
  { width: W, height: H, pad: { top: 96, right: 40, bottom: 530, left: 88 } },
  xAxis,
  {
    label: "achieved rps (verified 200s)",
    min: 0,
    max: Math.ceil(rpsMax / 10_000) * 10_000,
    format: (v: number) => `${(v / 1000).toFixed(0)}k`,
  },
);
// Bottom panel: served latency, log scale.
const bottom = new Plot(
  { width: W, height: H, pad: { top: 400, right: 40, bottom: 206, left: 88 } },
  xAxis,
  {
    label: "served latency (ms)",
    scale: "log" as const,
    min: 10 ** Math.floor(Math.log10(latMin)),
    max: 10 ** Math.ceil(Math.log10(latMax)),
    format: (v: number) => (v < 1 ? v.toFixed(2).replace(/0$/, "") : String(v)),
  },
);

names.forEach((name, i) => {
  const s = data.series[name];
  const colour = SERIES[i];
  top.line(s.map((d) => [d.concurrency, d.rps]), colour, 2);
  top.dots(s.map((d) => [d.concurrency, d.rps]), colour, 2.6);
  // p50 dashed in the series colour, under the solid p99: the median and the
  // tail belong to the same series, so they share its colour and the dash
  // tells them apart.
  bottom.line(s.map((d) => [d.concurrency, d.p50]), colour, 1.5, "4 3");
  bottom.line(s.map((d) => [d.concurrency, d.p99]), colour, 2);
  bottom.dots(s.map((d) => [d.concurrency, d.p99]), colour, 2.6);
});

// The knee: the concurrency at peak throughput. Past it, added load buys
// latency and nothing else, which is the falsifiable part of the title.
const peak = data.series[names[0]].reduce((a, b) => (b.rps > a.rps ? b : a));
top.event(peak.concurrency, `knee c=${peak.concurrency}`, THEME.mute);

// Both ends of the curve, because the ratio between them is not constant:
// quoting only the peak hides that a single connection sees a wider gap.
const summarise = (n: string) => {
  const s = data.series[n];
  const peak = s.reduce((a, b) => (b.rps > a.rps ? b : a));
  const one = s[0];
  return { n, peak, one, serviceUs: (1 / one.rps) * 1e6 };
};
const [a, b] = names.map(summarise);
const peaks = `${a.n} ${(a.peak.rps / 1000).toFixed(1)}k rps peak, ` +
  `${a.serviceUs.toFixed(0)}us at c=1   ·   ` +
  `${b.n} ${(b.peak.rps / 1000).toFixed(1)}k rps peak ` +
  `(${((b.peak.rps / a.peak.rps) * 100).toFixed(0)}% of ${a.n}), ` +
  `${b.serviceUs.toFixed(0)}us at c=1`;

const body = chrome(top, true) + top.parts.join("") + chrome(bottom) +
  bottom.parts.join("") +
  `<text x="88" y="${top.y0 + 34}" font-size="10.5" fill="${THEME.mute}">${peaks}</text>`;

const key = legend(
  [
    ...names.map((n, i) => ({ name: `${n} · p99`, colour: SERIES[i] })),
    ...names.map((n, i) => ({ name: `${n} · p50`, colour: SERIES[i], dash: true })),
  ],
  bottom.x0 + 26,
  bottom.y1 + 24,
);

// The headline is derived, never asserted. An earlier revision hard-coded a
// claim that outlived the data behind it and then contradicted this chart's
// own subtitle, so every number in the title now comes from `data`.
const peakOf = (name: string) => Math.max(...(data.series[name] ?? []).map((s) => s.rps));
const atOne = (name: string) => (data.series[name] ?? []).find((s) => s.concurrency === 1)?.p50;
const statelessPeak = peakOf("stateless");
const cellPeak = peakOf("cell");
const throughputCost = Math.round((1 - cellPeak / statelessPeak) * 100);
const statelessOne = atOne("stateless");
const cellOne = atOne("cell");
const perRequestUs = statelessOne !== undefined && cellOne !== undefined
  ? Math.round((cellOne - statelessOne) * 1000)
  : undefined;
// The c=1 latency delta is only quotable when it clears run-to-run noise.
// The two series are swept at different times, so a small or negative delta
// means the measurement cannot resolve a per-request cost — and a chart must
// not report a difference it did not measure.
const kneeTitle = perRequestUs !== undefined && perRequestUs >= 50
  ? `A durable cell costs ${throughputCost}% of peak throughput and ` +
    `${perRequestUs} us per request`
  : `A durable cell costs ${throughputCost}% of peak throughput`;

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title: kneeTitle,
      subtitle:
        "celld and the load generator on separate machines. Cells are pre-created, so this is dispatch, not cold start",
      version: version ?? "celld 0.2",
      date: data.collected.slice(0, 10),
      conditions: [
        [
          "host",
          `celld on one ${data.host.cores}-core Vultr node, load generator on ` +
          `a second; both ${data.host.platform}, same Vultr region, over the ` +
          `provider network with the port firewalled to the generator`,
        ],
        [
          "generator",
          "wrk on the second node, closed loop: -c connections, one request " +
          "in flight per connection; the cell path spreads over ~1,000 cells",
        ],
        [
          "request",
          "a hello world benchmark: the stateless path returns a small JSON " +
          "body; the cell path returns the same, through a Durable Object",
        ],
        [
          "sampling",
          `${data.stepMs / 1000} s per step; only 200s with the expected body are ` +
          `counted, non-200s and transport errors are reported separately`,
        ],
        ["celld", "release build, CELLD_WORKERS=16, 997 cells created before timing starts"],
      ],
    },
    body,
    key,
  ),
);
console.error(`wrote ${output}`);
