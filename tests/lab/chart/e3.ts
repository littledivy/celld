// E3, the flush-dial sweep: Class A operations per second against the
// bundle flush interval, under a fixed fleet-wide write load. The claim
// being tested is the bundle tier's cost model — total PUT rate collapses
// to nodes/interval plus the un-batchable compaction floor writes/256 —
// and the ack latency row in the conditions block is the other half of
// the claim: the dial does not touch the write path.
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Phase {
  flush_ms: number;
  window_s: number;
  acked: number;
  bundle_puts: number;
  compaction_puts: number;
  p50_ms: number;
  p99_ms: number;
}

interface Sweep {
  collected: string;
  nodes: number;
  workers: number;
  phases: Phase[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: e3.ts <e3.json> <out.svg> [version]");
  Deno.exit(2);
}
const d: Sweep = JSON.parse(await Deno.readTextFile(input));

const rate = (p: Phase) => (p.bundle_puts + p.compaction_puts) / p.window_s;
const writeRate = d.phases.reduce((s, p) => s + p.acked / p.window_s, 0) /
  d.phases.length;
const model = (flushS: number) => d.nodes / flushS + writeRate / 256;

const frame = { ...FRAME, height: 700, pad: { ...FRAME.pad, bottom: 172 } };
const p = new Plot(frame, {
  label: "bundle flush interval (s)",
  scale: "log",
  min: 0.2,
  max: 10,
  ticks: [0.2, 0.5, 1, 2, 5, 10],
  format: (v) => (v < 1 ? v.toFixed(1) : String(v)),
}, {
  label: "Class A ops per second, whole fleet",
  scale: "log",
  min: 1,
  max: 1000,
  ticks: [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000],
});

// The posture being replaced: one PUT per transaction, so the write rate
// itself, drawn as the flat reference the sweep is measured against.
p.line([[0.2, writeRate], [10, writeRate]], THEME.warn, 1.5, "6 4");
p.parts.push(
  `<text x="${p.px(0.23).toFixed(2)}" y="${(p.py(writeRate) - 8).toFixed(2)}" ` +
    `font-size="11" fill="${THEME.warn}">per-transaction PUTs = write rate</text>`,
);

// The compaction floor: writes/256, the part no interval can remove.
const floor = writeRate / 256;
p.line([[0.2, floor], [10, floor]], THEME.mute, 1, "2 3");
p.parts.push(
  `<text x="${p.px(0.23).toFixed(2)}" y="${(p.py(floor) + 16).toFixed(2)}" ` +
    `font-size="11" fill="${THEME.mute}">compaction floor = writes/256</text>`,
);

// The model curve, then the measured points on top of it.
const curve: [number, number][] = [];
for (let e = Math.log10(0.2); e <= Math.log10(10) + 1e-9; e += 0.02) {
  const x = 10 ** e;
  curve.push([x, model(x)]);
}
p.line(curve, SERIES[0], 2);
p.dots(
  d.phases.map((ph) => [ph.flush_ms / 1000, rate(ph)]),
  THEME.ink,
  4,
);

const meta = {
  title: "The flush dial sets the Class A rate; the write path never sees it",
  subtitle:
    "4 loaded nodes, fleet-fsync acks, bundled tiering — measured PUT counts over 180 s windows per interval",
  version: version ?? "dev",
  date: d.collected,
  conditions: [
    ["fleet", `${d.nodes} loaded nodes, Vultr lax, VPC overlay, R2 bucket`],
    ["load", `${d.workers} writers, ${Math.round(writeRate)} acked writes/s fleet-wide`],
    [
      "ack latency",
      d.phases.map((ph) => `${ph.flush_ms / 1000}s: p50 ${ph.p50_ms}ms`).join("  ·  "),
    ],
    ["model", "nodes/interval + writes/256 (line); measured totals (dots)"],
    ["baseline", "one PUT per transaction (dashed)"],
  ] as [string, string][],
};

await Deno.writeTextFile(
  output,
  document(
    frame,
    meta,
    chrome(p) + p.parts.join(""),
    legend(
      [
        { name: "model", colour: SERIES[0] },
        { name: "measured", colour: THEME.ink },
      ],
      frame.width - 210,
      330,
    ),
  ),
);
console.log(output);
