// Resident cells against RSS. The slope is the whole chart: what one more
// live cell costs. A fitted line is drawn through the measured points so any
// curvature — the point where cost per cell stops being constant — shows as
// the points leaving the line.
import { chrome, document, esc, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Density {
  collected: string;
  step: number;
  samples: { cells: number; rssBytes: number; created: number }[];
  perCellBytes: number;
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: density.ts <density.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Density = JSON.parse(await Deno.readTextFile(input));
const pts = data.samples;
const maxCells = Math.max(...pts.map((p) => p.cells));
const maxMb = Math.max(...pts.map((p) => p.rssBytes)) / 1e6;

const W = FRAME.width;
const H = 690;
const plot = new Plot(
  { width: W, height: H, pad: { top: 96, right: 40, bottom: 214, left: 92 } },
  { label: "resident cells", min: 0, max: maxCells },
  {
    label: "process RSS (MB)",
    min: 0,
    max: Math.ceil(maxMb / 200) * 200,
    format: (v) => String(Math.round(v)),
  },
);

const body: string[] = [chrome(plot)];

// The fit, drawn from the baseline through the per-cell slope. Anchoring on
// the zero-cell sample keeps the runtime's own fixed cost out of the slope.
const base = pts[0].rssBytes;
body.push(
  "",
);
plot.line(
  [[0, base / 1e6], [maxCells, (base + data.perCellBytes * maxCells) / 1e6]],
  THEME.mute,
  1,
);
plot.line(pts.map((p) => [p.cells, p.rssBytes / 1e6]), SERIES[0], 2);
plot.dots(pts.map((p) => [p.cells, p.rssBytes / 1e6]), SERIES[0], 3);
body.push(plot.parts.join(""));

const perCellKb = data.perCellBytes / 1024;
body.push(
  `<text x="${plot.x0 + 26}" y="${plot.y1 + 30}" font-size="15" font-weight="600" ` +
    `fill="${THEME.ink}">${perCellKb.toFixed(0)} KB per resident cell</text>`,
  `<text x="${plot.x0 + 26}" y="${plot.y1 + 50}" font-size="11" fill="${THEME.mute}">` +
    `${(base / 1e6).toFixed(0)} MB with no cells resident; ` +
    `${maxCells.toLocaleString("en-US")} cells in ` +
    `${(pts.at(-1)!.rssBytes / 1e6 / 1024).toFixed(2)} GB</text>`,
);

const key = legend(
  [
    { name: "measured RSS", colour: SERIES[0] },
    { name: "constant cost per cell", colour: THEME.mute },
  ],
  plot.x0 + 26,
  plot.y1 + 76,
);

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title: `A resident cell costs ${perCellKb.toFixed(0)} KB, and the cost stays flat`,
      subtitle:
        "Marginal cost settles near 275 KB from ~1,500 cells; the first batch is dearer as isolates amortise",
      version: version ?? "celld 0.2",
      date: data.collected.slice(0, 10),
      conditions: [
        [
          "host",
          "one 4-core Vultr node; cells created over loopback, so this is memory, not throughput",
        ],
        ["request", "GET /c/noop through env.CELL.getByName(id).fetch(), one request per new cell"],
        [
          "measure",
          `RSS read from /proc/<pid>/status, sampled 3 s after each batch of ${data.step}`,
        ],
        ["celld", "release build, 32 cells per isolate, idle eviction disabled for the run"],
      ],
    },
    body.join(""),
    key,
  ),
);
console.error(`wrote ${output}`);
