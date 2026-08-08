// Cold-start latency as a CDF. Engineers read CDFs natively, and the tail is
// where the truth is — a mean would hide the 11 ms p99 behind a 3 ms p50.
import { chrome, document, FRAME, Plot, SERIES, THEME } from "./svg.ts";

interface Cold {
  collected: string;
  totalUs: number[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: coldstart.ts <coldstart.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Cold = JSON.parse(await Deno.readTextFile(input));
const ms = data.totalUs.map((u) => u / 1000).sort((a, b) => a - b);
const at = (q: number) => ms[Math.floor(q * (ms.length - 1))];

const W = FRAME.width;
const H = 690;
const plot = new Plot(
  { width: W, height: H, pad: { top: 96, right: 40, bottom: 200, left: 92 } },
  {
    label: "cold start (ms, log)",
    scale: "log" as const,
    min: Math.floor(ms[0]),
    max: Math.ceil(ms.at(-1)! * 1.2),
    ticks: [2, 3, 4, 5, 7, 10, 15, 20].filter(
      (t) => t >= Math.floor(ms[0]) && t <= Math.ceil(ms.at(-1)! * 1.2),
    ),
    format: (v) => String(v),
  },
  { label: "percentile", min: 0, max: 100, format: (v) => String(v) },
);

const body: string[] = [chrome(plot)];
// Every sample, not a summary: the curve is the raw distribution.
plot.line(ms.map((v, i) => [v, ((i + 1) / ms.length) * 100]), SERIES[0], 2);
// Staggered: p50 and p90 sit close together on a log axis and their labels
// would otherwise print on top of each other.
[0.5, 0.9, 0.99].forEach((q, i) => {
  const x = plot.px(at(q)).toFixed(2);
  const y = plot.y1 - 6 - (i % 2) * 15;
  plot.parts.push(
    `<line x1="${x}" y1="${plot.y1}" x2="${x}" y2="${plot.y0}" stroke="${THEME.mute}" ` +
      `stroke-width="1"/>` +
      `<text x="${x}" y="${y}" text-anchor="middle" font-size="11" fill="${THEME.mute}">` +
      `p${q * 100} ${at(q).toFixed(1)}ms</text>`,
  );
});
body.push(plot.parts.join(""));
body.push(
  `<text x="${plot.x1 - 26}" y="${plot.y0 - 40}" text-anchor="end" font-size="15" ` +
    `font-weight="600" fill="${THEME.ink}">p50 ${at(0.5).toFixed(1)} ms · ` +
    `p99 ${at(0.99).toFixed(1)} ms</text>`,
  `<text x="${plot.x1 - 26}" y="${plot.y0 - 22}" text-anchor="end" font-size="11" ` +
    `fill="${THEME.mute}">${ms.length.toLocaleString("en-US")} cold starts · ` +
    `fastest ${ms[0].toFixed(1)} ms · slowest ${ms.at(-1)!.toFixed(1)} ms</text>`,
);

await Deno.writeTextFile(
  output,
  document({ width: W, height: H, pad: FRAME.pad }, {
    title: `A cell cold-starts in ${at(0.5).toFixed(1)} ms, and ${
      at(0.99).toFixed(0)
    } ms at the tail`,
    subtitle:
      "Every sample plotted, not a summary — the distance between p50 and p99 is the part worth arguing about",
    version: version ?? "celld 0.2",
    date: data.collected.slice(0, 10),
    conditions: [
      ["host", "one 4-core Vultr node, requests over loopback"],
      ["measure", "celld's own cell_isolate_startup_timing event, total_us, one per fresh cell"],
      ["request", "GET /c/noop addressing a cell that does not exist yet, 1,200 distinct cells"],
      ["celld", "release build, idle eviction disabled so no cell is created twice"],
    ],
  }, body.join("")),
);
console.error(`wrote ${output}`);
