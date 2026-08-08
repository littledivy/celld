// The kill timeline. The gap is the claim, so it is drawn rather than
// summarised: served requests per second as a line, failures as bars beneath
// it, and the SIGKILL annotated on the plot so the image survives being
// screenshotted away from its caption.
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Fault {
  collected: string;
  victim: string;
  killedAtSecond: number;
  nodes: string[];
  buckets: { second: number; ok: number; failed: number }[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: fault.ts <fault.json> <out.svg> [version]");
  Deno.exit(2);
}
const d: Fault = JSON.parse(await Deno.readTextFile(input));
// Drop the final partial second, which is short and reads as a false dip.
const b = d.buckets.slice(0, -1);
const maxOk = Math.max(...b.map((x) => x.ok));

const W = FRAME.width;
const H = 690;
const plot = new Plot(
  { width: W, height: H, pad: { top: 96, right: 40, bottom: 214, left: 92 } },
  { label: "seconds", min: 0, max: Math.max(...b.map((x) => x.second)) },
  {
    label: "requests per second",
    min: 0,
    max: Math.ceil(maxOk / 100) * 100,
    format: (v) => String(v),
  },
);

const body: string[] = [chrome(plot)];
// Failures first, as bars from the axis, so the served line sits on top.
for (const x of b) {
  if (!x.failed) continue;
  const y = plot.py(x.failed);
  const w = Math.max(2, (plot.x1 - plot.x0) / b.length - 1);
  body.push(
    `<rect x="${(plot.px(x.second) - w / 2).toFixed(1)}" y="${y.toFixed(1)}" ` +
      `width="${w.toFixed(1)}" height="${(plot.y0 - y).toFixed(1)}" fill="${THEME.warn}"/>`,
  );
}
plot.line(b.map((x) => [x.second, x.ok]), SERIES[0], 2);
plot.event(d.killedAtSecond, `SIGKILL ${d.victim}`, THEME.warn);
body.push(plot.parts.join(""));

const failed = b.reduce((a, x) => a + x.failed, 0);
const ok = b.reduce((a, x) => a + x.ok, 0);
const window = b.filter((x) => x.failed > 0);
const span = window.length ? window[window.length - 1].second - window[0].second + 1 : 0;
body.push(
  `<text x="${plot.x1 - 26}" y="${plot.y1 + 30}" text-anchor="end" font-size="15" ` +
    `font-weight="600" fill="${THEME.ink}">${span}s degraded · ` +
    `${((failed / (ok + failed)) * 100).toFixed(1)}% of requests lost</text>`,
  `<text x="${plot.x1 - 26}" y="${plot.y1 + 48}" text-anchor="end" font-size="11" ` +
    `fill="${THEME.mute}">${failed.toLocaleString("en-US")} failed of ` +
    `${(ok + failed).toLocaleString("en-US")}; steady state restored by ` +
    `t=${window.length ? window[window.length - 1].second + 1 : 0}s</text>`,
);

const key = legend(
  [
    { name: "served (200 OK)", colour: SERIES[0] },
    { name: "failed", colour: THEME.warn },
  ],
  plot.x0 + 26,
  plot.y1 + 24,
);

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title: `Killing 1 of ${d.nodes.length} nodes costs ${span} seconds, not the fleet`,
      subtitle:
        "SIGKILL with no warning and no drain; the survivors keep serving while ownership moves",
      version: version ?? "celld 0.2",
      date: d.collected.slice(0, 10),
      conditions: [
        ["fleet", `${d.nodes.length} Vultr nodes, 4 cores each, one region, private overlay`],
        ["load", "one connection pool per node so a dead node cannot stall the others"],
        ["request", "GET / addressing a cell by name, spread across 5,000 cells"],
        ["fault", `pkill -9 celld on ${d.victim} at t=${d.killedAtSecond}s; systemd restarts it`],
      ],
    },
    body.join(""),
    key,
  ),
);
console.error(`wrote ${output}`);
