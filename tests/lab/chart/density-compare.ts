// The v0.2.0 memory story: resident cells against RSS for the thread-per-cell
// v0.1.0 engine and the shared-isolate v0.2.0 engine, measured the same hour
// on the same node with the same fixture and collector. Two slopes on one
// plot — what deleting a thousand threads looks like.
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Density {
  collected: string;
  step: number;
  samples: { cells: number; rssBytes: number; created: number }[];
  perCellBytes: number;
}

const [beforePath, afterPath, output, version] = Deno.args;
if (!beforePath || !afterPath || !output) {
  console.error(
    "usage: density-compare.ts <before.json> <after.json> <out.svg> [version]",
  );
  Deno.exit(2);
}
const before: Density = JSON.parse(await Deno.readTextFile(beforePath));
const after: Density = JSON.parse(await Deno.readTextFile(afterPath));

const maxCells = Math.max(
  ...before.samples.map((p) => p.cells),
  ...after.samples.map((p) => p.cells),
);
const maxMb = Math.max(
  ...before.samples.map((p) => p.rssBytes),
  ...after.samples.map((p) => p.rssBytes),
) / 1e6;

const W = FRAME.width;
const H = 690;
const plot = new Plot(
  { width: W, height: H, pad: { top: 96, right: 40, bottom: 214, left: 92 } },
  { label: "resident cells", min: 0, max: maxCells },
  {
    label: "process RSS (MB)",
    min: 0,
    max: Math.ceil(maxMb / 500) * 500,
    format: (v) => String(Math.round(v)),
  },
);

const body: string[] = [chrome(plot)];
const mb = (p: { cells: number; rssBytes: number }): [number, number] => [
  p.cells,
  p.rssBytes / 1e6,
];

plot.line(before.samples.map(mb), SERIES[1], 2);
plot.dots(before.samples.map(mb), SERIES[1], 3);
plot.line(after.samples.map(mb), SERIES[0], 2);
plot.dots(after.samples.map(mb), SERIES[0], 3);
body.push(plot.parts.join(""));

const beforeKb = before.perCellBytes / 1024;
const afterKb = after.perCellBytes / 1024;
const ratio = before.perCellBytes / after.perCellBytes;
body.push(
  `<text x="${plot.x0 + 26}" y="${plot.y1 + 30}" font-size="15" font-weight="600" ` +
    `fill="${THEME.ink}">${(beforeKb / 1024).toFixed(1)} MB → ` +
    `${afterKb.toFixed(0)} KB per resident cell (${ratio.toFixed(1)}×)</text>`,
  `<text x="${plot.x0 + 26}" y="${plot.y1 + 50}" font-size="11" fill="${THEME.mute}">` +
    `empty-node baseline ${(before.samples[0].rssBytes / 1e6).toFixed(0)} MB → ` +
    `${(after.samples[0].rssBytes / 1e6).toFixed(0)} MB; v0.1.0 stops at ` +
    `${Math.max(...before.samples.map((p) => p.cells)).toLocaleString("en-US")} cells ` +
    `because each resident cell held a thread and an isolate</text>`,
);

const key = legend(
  [
    { name: "v0.1.0 — thread per cell", colour: SERIES[1] },
    { name: "v0.2.0 — shared isolates via v8::Locker", colour: SERIES[0] },
  ],
  plot.x0 + 26,
  plot.y1 + 76,
);

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title: `A resident cell costs ${afterKb.toFixed(0)} KB in v0.2.0, down from ` +
        `${(beforeKb / 1024).toFixed(1)} MB`,
      subtitle:
        "Hibernating cells no longer hold a thread and an isolate; 32 cells share each isolate",
      version: version ?? "celld 0.2",
      date: after.collected.slice(0, 10),
      conditions: [
        [
          "host",
          "one Vultr voc-c-4c-8gb (EPYC, dedicated 4 vCPU); cells created over loopback — memory, not throughput",
        ],
        [
          "request",
          "GET /<cell-name>, one request per new cell; each cell opens its SQLite database",
        ],
        [
          "measure",
          `RSS from /proc/<pid>/status, sampled 3 s after each batch of ${after.step}; both series same node, same hour`,
        ],
        [
          "celld",
          "v0.1.0 at 0885fe90 vs v0.2.0 candidate 807b886d, same env: 128 workers, idle eviction pushed past the run",
        ],
      ],
    },
    body.join(""),
    key,
  ),
);
console.error(`wrote ${output}`);
