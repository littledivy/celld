// Isolate scaling as bars, with the speedup over one isolate called out.
//
// Deliberately plain: bars and their multipliers, nothing else. An earlier
// version drew a linear-ideal outline behind every bar and a rule where the
// cores run out, and the plot became busy enough that the numbers stopped
// being the first thing read.
import { type Sample } from "./load.ts";
import { chrome, document, esc, FRAME, Plot, SERIES, THEME } from "./svg.ts";

interface Scaling {
  collected: string;
  concurrency: number;
  iterations: number;
  durationMs: number;
  host: { platform: string; cores: number };
  samples: Record<string, Sample>;
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: scaling.ts <scaling.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Scaling = JSON.parse(await Deno.readTextFile(input));

const counts = Object.keys(data.samples).map(Number).sort((a, b) => a - b);
const base = data.samples[String(counts[0])].rps;
const measured = (n: number) => data.samples[String(n)].rps;
const peak = Math.max(...counts.map(measured));

const W = FRAME.width;
const H = 690;
const plot = new Plot(
  { width: W, height: H, pad: { top: 92, right: 40, bottom: 214, left: 92 } },
  { label: "isolates (CELLD_MAX_STATELESS_ISOLATES)", min: 0, max: counts.length },
  {
    label: "achieved rps",
    min: 0,
    max: Math.ceil(peak / 10_000) * 10_000,
    format: (v) => `${(v / 1000).toFixed(0)}k`,
  },
);
// Categorical x: labels sit under each slot, so drop the numeric ticks.
plot.xa.ticks = [];

const slot = (plot.x1 - plot.x0) / counts.length;
const barW = slot * 0.5;

const body: string[] = [chrome(plot)];
counts.forEach((n, i) => {
  const cx = plot.x0 + slot * (i + 0.5);
  const y = plot.py(measured(n));
  body.push(
    `<rect x="${(cx - barW / 2).toFixed(1)}" y="${y.toFixed(1)}" width="${barW.toFixed(1)}" ` +
      `height="${(plot.y0 - y).toFixed(1)}" fill="${SERIES[0]}"/>`,
    `<text x="${cx.toFixed(1)}" y="${(y - 9).toFixed(1)}" text-anchor="middle" ` +
      `font-size="12.5" font-weight="600" fill="${THEME.ink}">` +
      `${(measured(n) / base).toFixed(2)}x</text>`,
    `<text x="${cx.toFixed(1)}" y="${(plot.y0 + 19).toFixed(1)}" text-anchor="middle" ` +
      `font-size="12" fill="${THEME.ink}">${n}</text>`,
  );
});

// Derived, never asserted. The previous headline claimed linear scaling to
// 4x and blamed the plateau on running out of cores; the measured curve is
// sub-linear from the first step and plateaus far below the core count, so
// the claim outlived its data. Stating the shape is the renderer's job.
const ordered = [...data.samples].sort((a, b) => a.isolates - b.isolates);
const baseline = ordered[0];
const best = ordered.reduce((a, b) => (b.rps > a.rps ? b : a), ordered[0]);
const multiple = (best.rps / baseline.rps).toFixed(1);
const scalingTitle =
  `Throughput reaches ${multiple}x at ${best.isolates} isolates, then stops improving`;

await Deno.writeTextFile(
  output,
  document({ width: W, height: H, pad: FRAME.pad }, {
    title: scalingTitle,
    subtitle:
      "Every request runs a 60,000-iteration integer mix, so throughput is bound by JS execution and not by I/O",
    version: version ?? "celld 0.2",
    date: data.collected.slice(0, 10),
    conditions: [
      [
        "host",
        `celld on one ${data.host.cores}-core ${esc(data.host.platform)} node, ` +
        `load generator on a second in the same region, so the plateau is ` +
        `celld's and not the generator competing for cores`,
      ],
      [
        "generator",
        `tests/lab/chart/load.ts, a closed-loop Deno driver (not oha or wrk): ` +
        `${data.concurrency} connections, one request in flight each`,
      ],
      [
        "request",
        `GET /w/cpu runs a ${data.iterations.toLocaleString("en-US")}-iteration integer ` +
        `mix in JS and returns a small JSON object`,
      ],
      [
        "sampling",
        `${data.durationMs / 1000} s per step; only 200s with the expected body are counted`,
      ],
      ["celld", "release build, CELLD_WORKERS=16; multiplier is against one isolate"],
    ],
  }, body.join("")),
);
console.error(`wrote ${output}`);
