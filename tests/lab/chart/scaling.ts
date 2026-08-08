// Isolate scaling as bars against a linear-ideal ghost.
//
// The ghost is drawn from the single-isolate measurement, so it is this run's
// own claim rather than a round number. Where the solid bar falls short of the
// outline, that is the cost of sharing a host — showing it is the point.
import { type Sample } from "./load.ts";
import { chrome, document, esc, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Scaling {
  collected: string;
  concurrency: number;
  iterations: number;
  durationMs: number;
  host: { platform: string; cores: number };
  samples: Record<string, Sample>;
}

const [input, output, commit] = Deno.args;
if (!input || !output) {
  console.error("usage: scaling.ts <scaling.json> <out.svg> [commit]");
  Deno.exit(2);
}
const data: Scaling = JSON.parse(await Deno.readTextFile(input));

const counts = Object.keys(data.samples).map(Number).sort((a, b) => a - b);
const base = data.samples[String(counts[0])].rps;
const ideal = (n: number) => base * n;
const measured = (n: number) => data.samples[String(n)].rps;
const top = Math.max(...counts.map((n) => Math.max(measured(n), ideal(counts[1]))));

const W = FRAME.width;
const H = 620;
const plot = new Plot(
  { width: W, height: H, pad: { top: 100, right: 40, bottom: 110, left: 92 } },
  {
    label: "isolates the pool may build (CELLD_MAX_STATELESS_ISOLATES)",
    min: 0,
    max: counts.length,
  },
  {
    label: "achieved rps (verified 200s)",
    min: 0,
    max: Math.ceil(top / 10_000) * 10_000,
    format: (v) => `${(v / 1000).toFixed(0)}k`,
  },
);
// Categorical x: ticks sit between slots, so suppress the numeric ones.
plot.xa.ticks = [];

const slot = (plot.x1 - plot.x0) / counts.length;
const barW = slot * 0.42;

const body: string[] = [chrome(plot)];
counts.forEach((n, i) => {
  const cx = plot.x0 + slot * (i + 0.5);
  const yIdeal = plot.py(Math.min(ideal(n), plot.ya.max));
  const yReal = plot.py(measured(n));
  const clipped = ideal(n) > plot.ya.max;
  // Ghost first, so the solid bar reads as contained by it.
  body.push(
    clipped
      // Off the top: a capped marker, because a full outline would read as a
      // bar that was actually measured.
      ? `<line x1="${(cx - barW).toFixed(1)}" y1="${(plot.y1 + 8).toFixed(1)}" ` +
        `x2="${cx.toFixed(1)}" y2="${(plot.y1 + 8).toFixed(1)}" stroke="${THEME.mute}" ` +
        `stroke-width="1" stroke-dasharray="3 3"/>` +
        `<text x="${(cx - barW / 2).toFixed(1)}" y="${(plot.y1 + 22).toFixed(1)}" ` +
        `text-anchor="middle" font-size="9.5" fill="${THEME.mute}">` +
        `ideal ${(ideal(n) / 1000).toFixed(0)}k</text>`
      : `<rect x="${(cx - barW).toFixed(1)}" y="${yIdeal.toFixed(1)}" width="${barW.toFixed(1)}" ` +
        `height="${(plot.y0 - yIdeal).toFixed(1)}" fill="none" stroke="${THEME.mute}" ` +
        `stroke-width="1" stroke-dasharray="3 3"/>`,
  );
  body.push(
    `<rect x="${cx.toFixed(1)}" y="${yReal.toFixed(1)}" width="${barW.toFixed(1)}" ` +
      `height="${(plot.y0 - yReal).toFixed(1)}" fill="${SERIES[0]}"/>`,
  );
  const speedup = measured(n) / base;
  body.push(
    `<text x="${(cx + barW / 2).toFixed(1)}" y="${(yReal - 8).toFixed(1)}" ` +
      `text-anchor="middle" font-size="11.5" font-weight="600" fill="${THEME.ink}">` +
      `${speedup.toFixed(2)}x</text>`,
    `<text x="${cx.toFixed(1)}" y="${(plot.y0 + 18).toFixed(1)}" text-anchor="middle" ` +
      `font-size="12" fill="${THEME.ink}">${n}</text>`,
  );
});

// Where the ideal stops being achievable: the host runs out of cores, and the
// load generator sits on the same host. The rule alone, unlabelled — the
// footer carries the core count and any text here lands on a bar.
const coreLine = counts.findIndex((n) => n >= data.host.cores / 2);
if (coreLine > 0) {
  const x = plot.x0 + slot * coreLine;
  body.push(
    `<line x1="${x.toFixed(1)}" y1="${plot.y1}" x2="${x.toFixed(1)}" y2="${plot.y0}" ` +
      `stroke="${THEME.warn}" stroke-width="1" stroke-dasharray="2 4"/>`,
  );
}

const key = legend(
  [{ name: "measured", colour: SERIES[0] }, {
    name: "linear ideal from 1 isolate",
    colour: THEME.mute,
    dash: true,
  }],
  plot.x0 + 26,
  plot.y1 + 24,
);

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title: "Isolates scale linearly to 4x, then the cores run out",
      subtitle:
        "CPU-bound JS. One isolate admits one thread at a time under v8::Locker, so this is what sharing them buys",
      note: 2,
      commit: commit ?? "working tree",
      fleet: `single host · ${data.host.cores} cores · ${esc(data.host.platform)}`,
      date: data.collected.slice(0, 10),
      config: `c=${data.concurrency} · ${
        data.iterations.toLocaleString("en-US")
      } mix iterations/request`,
    },
    body.join(""),
    key,
  ),
);
console.error(`wrote ${output}`);
