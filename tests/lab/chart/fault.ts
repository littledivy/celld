// The kill timeline. The gap is the claim, so it is drawn rather than
// summarised: served requests per second as a line, failures as bars beneath
// it, and every SIGKILL annotated on the plot so the image survives being
// screenshotted away from its caption.
//
// The one claim the renderer refuses to hardcode is "the survivors kept
// serving": it is computed from failedByNode — a failure dialled at a killed
// node's port is the driver hitting a corpse, a failure dialled anywhere
// else is the fleet actually degrading — and the split is printed.
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Fault {
  collected: string;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  cells: number;
  concurrency: number;
  timeoutMs: number;
  durationMs: number;
  kills: { victim: string; atSecond: number }[];
  nodes: string[];
  buckets: {
    second: number;
    ok: number;
    failed: number;
    byNode: Record<string, number>;
    failedByNode: Record<string, number>;
  }[];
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
const span = b[b.length - 1].second;
// End the axis on a labelled minute so the frame does not stop ragged one
// second short of a tick.
const xmax = span >= 300 ? Math.ceil(span / 60) * 60 : span;
const minutes = Math.round(span / 60);

const W = FRAME.width;
const H = 690;
const plot = new Plot(
  { width: W, height: H, pad: { top: 96, right: 40, bottom: 214, left: 92 } },
  {
    label: "seconds",
    min: 0,
    max: xmax,
    ticks: span >= 300 ? Array.from({ length: xmax / 60 + 1 }, (_, i) => i * 60) : undefined,
  },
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

// One vertical line per kill; kills close together share a label, because
// two labels a few pixels apart are one smudge.
const kills = [...d.kills].sort((a, x) => a.atSecond - x.atSecond);
const clusters: { victims: string[]; at: number[] }[] = [];
for (const k of kills) {
  const last = clusters[clusters.length - 1];
  if (last && k.atSecond - last.at[0] <= span / 25) {
    last.victims.push(k.victim);
    last.at.push(k.atSecond);
  } else clusters.push({ victims: [k.victim], at: [k.atSecond] });
}
for (const c of clusters) {
  for (const at of c.at) {
    const px = plot.px(at).toFixed(2);
    plot.parts.push(
      `<line x1="${px}" y1="${plot.y1}" x2="${px}" y2="${plot.y0}" ` +
        `stroke="${THEME.warn}" stroke-width="1"/>`,
    );
  }
  const mid = plot.px(c.at.reduce((a, v) => a + v, 0) / c.at.length);
  plot.parts.push(
    `<text x="${mid.toFixed(2)}" y="${plot.y1 - 6}" text-anchor="middle" ` +
      `font-size="11" fill="${THEME.warn}">SIGKILL ${c.victims.join(", ")}</text>`,
  );
}
body.push(plot.parts.join(""));

const failed = b.reduce((a, x) => a + x.failed, 0);
const ok = b.reduce((a, x) => a + x.ok, 0);
const victims = new Set(kills.map((k) => k.victim));
const deadDial = b.reduce(
  (a, x) =>
    a +
    Object.entries(x.failedByNode)
      .filter(([n]) => victims.has(n))
      .reduce((s, [, v]) => s + v, 0),
  0,
);
const degraded = b.filter((x) => x.failed > 0).length;
const pct = ((failed / (ok + failed)) * 100).toFixed(2);
// The paper-coloured halo keeps the stat block legible where a kill line
// crosses it.
const halo = `stroke="${THEME.paper}" stroke-width="4" paint-order="stroke"`;
body.push(
  `<text x="${plot.x1 - 26}" y="${plot.y1 + 30}" text-anchor="end" font-size="15" ` +
    `font-weight="600" fill="${THEME.ink}" ${halo}>${degraded}s degraded of ` +
    `${b.length}s · ${pct}% of requests lost</text>`,
  `<text x="${plot.x1 - 26}" y="${plot.y1 + 48}" text-anchor="end" font-size="11" ` +
    `fill="${THEME.mute}" ${halo}>${failed.toLocaleString("en-US")} failed of ` +
    `${(ok + failed).toLocaleString("en-US")}: ${
      deadDial.toLocaleString("en-US")
    } were dials to a killed port, ` +
    `${(failed - deadDial).toLocaleString("en-US")} went through survivors</text>`,
);

const key = legend(
  [
    { name: "served (200 OK)", colour: SERIES[0] },
    { name: "failed", colour: THEME.warn },
  ],
  plot.x0 + 26,
  plot.y1 + 24,
);

const title = kills.length === 1
  ? `Killing 1 of ${d.nodes.length} nodes costs ${degraded} seconds, not the fleet`
  : `${kills.length} SIGKILLs in ${minutes} minutes: ${pct}% of requests lost, ` +
    `${degraded}s degraded`;
const schedule = kills
  .map((k) => `${k.victim} at t=${k.atSecond}s`)
  .join(", ");
const cpuName = d.host.cpu.replace(/ Processor$/, "");
const steady = Math.round(
  b.filter((x) => !x.failed).reduce((a, x) => a + x.ok, 0) /
    Math.max(1, b.filter((x) => !x.failed).length),
);

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title,
      subtitle: "SIGKILL with no warning and no drain; systemd restarts each node",
      version: version ?? "celld 0.2",
      date: d.collected.slice(0, 10),
      conditions: [
        [
          "fleet",
          `${d.nodes.length} nodes, each ${d.host.cores} vCPU ${cpuName} @ ` +
          `${d.host.ghz.toFixed(1)} GHz, ${d.host.memGb} GB; one region, private overlay`,
        ],
        [
          "request",
          `GET /w/<name>, a read on one named cell, spread across ` +
          `${d.cells.toLocaleString("en-US")} cells; the owner answers`,
        ],
        [
          "load",
          `closed loop, ${d.concurrency / d.nodes.length} connections per node, ` +
          `${d.timeoutMs / 1000} s timeout — a ~${steady} rps probe, not a capacity test`,
        ],
        ["fault", `pkill -9 celld on ${schedule}; systemd restarts each`],
      ],
    },
    body.join(""),
    key,
  ),
);
console.error(`wrote ${output}`);
