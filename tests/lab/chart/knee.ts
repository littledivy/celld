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
const H = 720;
const xAxis = {
  label: "offered concurrency (closed loop)",
  scale: "log" as const,
  min: xMin,
  max: xMax,
  ticks: [1, 2, 4, 8, 16, 32, 64, 128, 256, 512].filter((t) => t >= xMin && t <= xMax),
  format: (v: number) => String(v),
};

// Top panel: achieved throughput.
const top = new Plot(
  { width: W, height: H, pad: { top: 96, right: 40, bottom: 420, left: 88 } },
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
  { width: W, height: H, pad: { top: 400, right: 40, bottom: 96, left: 88 } },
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
  // p50 under p99, thinner rather than dashed: the summary line is never the
  // only thing shown, but the second line should not fight it either.
  bottom.line(s.map((d) => [d.concurrency, d.p50]), colour, 1);
  bottom.line(s.map((d) => [d.concurrency, d.p99]), colour, 2);
  bottom.dots(s.map((d) => [d.concurrency, d.p99]), colour, 2.6);
});

// The knee: the concurrency at peak throughput. Past it, added load buys
// latency and nothing else, which is the falsifiable part of the title.
const peak = data.series[names[0]].reduce((a, b) => (b.rps > a.rps ? b : a));
top.event(peak.concurrency, `knee c=${peak.concurrency}`, THEME.mute);

const peaks = names
  .map((n) => {
    const p = data.series[n].reduce((a, b) => (b.rps > a.rps ? b : a));
    return `${n} ${(p.rps / 1000).toFixed(1)}k rps @ c=${p.concurrency}, p99 ${p.p99.toFixed(1)}ms`;
  })
  .join("   ·   ");

const body = chrome(top, true) + top.parts.join("") + chrome(bottom) +
  bottom.parts.join("") +
  `<text x="88" y="${top.y0 + 34}" font-size="10.5" fill="${THEME.mute}">${peaks}</text>`;

const key = legend(
  [
    ...names.map((n, i) => ({ name: `${n} · p99`, colour: SERIES[i] })),
    { name: "p50 (thin)", colour: THEME.mute },
  ],
  bottom.x0 + 26,
  bottom.y1 + 24,
);

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title: "Cell dispatch costs 15% of peak throughput, not a multiple",
      subtitle:
        "Stateless Worker path vs a request routed through a durable cell, same generator, same host",
      note: 1,
      version: version ?? "celld 0.2",
      fleet: `single host · ${data.host.cores} cores · ${data.host.platform}`,
      generator: `closed loop, ${data.stepMs / 1000}s per step, verified 200s only`,
      date: data.collected.slice(0, 10),
      config: `CELLD_WORKERS=8`,
    },
    body,
    key,
  ),
);
console.error(`wrote ${output}`);
