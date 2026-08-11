// The fault timeline. The gap is the claim, so it is drawn rather than
// summarised: served requests per second as a line, failures as bars beneath
// it, every fault annotated on the plot, and each node's measured off-window
// shaded behind the data — so "the node was gone for 40 seconds and clients
// noticed for 2" is read straight off the image.
//
// Claims the renderer refuses to hardcode: the off-window comes from the
// per-second health probes, and the "dials to a killed port" split comes
// from failedByNode. Both are computed from the data or absent.
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Fault {
  collected: string;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  cells: number;
  threads?: number;
  rate?: number | null;
  concurrency: number | null;
  timeoutMs: number;
  durationMs: number;
  lb: string | null;
  bodyChecks?: number;
  driverBusyMax?: number | null;
  lbBusyMax?: number | null;
  faults: { victim: string; atSecond: number; kind: "pkill" | "reboot" | "restart" | "preserve" }[];
  nodes: string[];
  buckets: {
    second: number;
    ok: number;
    failed: number;
    byNode: Record<string, number>;
    failedByNode: Record<string, number>;
    down: string[];
    failedCells?: string[];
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
    max: maxOk >= 10_000
      ? Math.ceil((maxOk * 1.05) / 10_000) * 10_000
      : Math.ceil(maxOk / 100) * 100,
    format: (v) => maxOk >= 10_000 ? `${v / 1000}k` : String(v),
  },
);

const body: string[] = [];

// Off-bands truly under everything, axes included, so the chrome reads over
// them. A band closes only after two consecutive healthy probes — haproxy's
// own `rise 2` — because one isolated 200 while the node boots is not "up"
// in any operational sense, and rendering it as one splits a reboot window
// into two phantom bands.
const offBands: { node: string; from: number; to: number }[] = [];
for (const node of d.nodes) {
  let from = -1;
  let up = 0;
  for (const x of b) {
    const down = x.down?.includes(node);
    if (down) {
      if (from < 0) from = x.second;
      up = 0;
    } else if (from >= 0) {
      up++;
      if (up >= 2) {
        offBands.push({ node, from, to: x.second - (up - 1) });
        from = -1;
        up = 0;
      }
    }
  }
  if (from >= 0) offBands.push({ node, from, to: span + 1 });
}
// The paper-coloured halo keeps labels legible where a fault line or a band
// edge crosses them.
const halo = `stroke="${THEME.paper}" stroke-width="4" paint-order="stroke"`;
for (const band of offBands) {
  const a = plot.px(band.from);
  const w = plot.px(band.to) - a;
  body.push(
    `<rect x="${a.toFixed(1)}" y="${plot.y1}" width="${w.toFixed(1)}" ` +
      `height="${plot.y0 - plot.y1}" fill="${THEME.band}"/>`,
  );
}
body.push(chrome(plot));
/** The victim's off duration after its fault, read from the health bands. */
const offAfter = (victim: string, at: number): number | null => {
  const band = offBands.find((x) => x.node === victim && x.from >= at - 2);
  return band ? band.to - band.from : null;
};

// Failures as bars from the axis, so the served line sits on top.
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

// One vertical line per fault; faults close together share a label, because
// two labels a few pixels apart are one smudge.
const faults = [...d.faults].sort((a, x) => a.atSecond - x.atSecond);
const word = (k: string) =>
  k === "pkill"
    ? "SIGKILL"
    : k === "restart"
    ? "RESTART"
    : k === "preserve"
    ? "PRESERVE"
    : "REBOOT";
const clusters: { label: string; victims: string[]; at: number[] }[] = [];
for (const f of faults) {
  const last = clusters[clusters.length - 1];
  if (last && f.atSecond - last.at[0] <= span / 25 && last.label === word(f.kind)) {
    last.victims.push(f.victim);
    last.at.push(f.atSecond);
  } else {
    clusters.push({ label: word(f.kind), victims: [f.victim], at: [f.atSecond] });
  }
}
for (const c of clusters) {
  for (const at of c.at) {
    const px = plot.px(at).toFixed(2);
    plot.parts.push(
      `<line x1="${px}" y1="${plot.y1}" x2="${px}" y2="${plot.y0}" ` +
        `stroke="${THEME.warn}" stroke-width="1"/>`,
    );
  }
  const offs = c.victims.map((v, i) => offAfter(v, c.at[i]));
  const label = `${c.label} ${c.victims.join(", ")}` +
    (offs.every((o) => o !== null) ? `, off ${offs.map((o) => `${o}s`).join(", ")}` : "");
  const mid = plot.px(c.at.reduce((a, v) => a + v, 0) / c.at.length);
  plot.parts.push(
    `<text x="${mid.toFixed(2)}" y="${plot.y1 - 6}" text-anchor="middle" ` +
      `font-size="11" fill="${THEME.warn}">${label}</text>`,
  );
}
body.push(plot.parts.join(""));

const failed = b.reduce((a, x) => a + x.failed, 0);
const ok = b.reduce((a, x) => a + x.ok, 0);
const degraded = b.filter((x) => x.failed > 0).length;
const offTotal = offBands.reduce((a, x) => a + (x.to - x.from), 0);
const pct = ((failed / (ok + failed)) * 100).toFixed(2);
body.push(
  `<text x="${plot.x1 - 26}" y="${plot.y1 + 30}" text-anchor="end" font-size="15" ` +
    `font-weight="600" fill="${THEME.ink}" ${halo}>${degraded}s with errors of ` +
    `${b.length}s · ${pct}% of requests lost</text>`,
);

const key = legend(
  [
    { name: "served (200 OK)", colour: SERIES[0] },
    { name: "failed", colour: THEME.warn },
  ],
  plot.x0 + 26,
  plot.y1 + 24,
);

const reboots = faults.filter((f) => f.kind === "reboot").length;
const maxOff = Math.max(0, ...offBands.map((x) => x.to - x.from));
const title = faults.length === 0
  ? `Control: ${minutes} minutes under the same load, no faults injected`
  : faults.length === 1 && reboots === 1
  ? `A node rebooted and was off ${maxOff}s; clients saw ${degraded}s of errors`
  : faults.length === 1
  ? `Killing 1 of ${d.nodes.length} nodes costs ${degraded} seconds, not the fleet`
  : reboots === faults.length
  ? `${faults.length} reboots, ${offTotal}s of node downtime, ` +
    `${degraded}s of client errors`
  : `${faults.length} ${reboots ? "faults" : "SIGKILLs"} in ${minutes} minutes: ` +
    `${pct}% of requests lost, ${degraded}s degraded`;
const schedule = faults
  .map((f) =>
    `${
      f.kind === "pkill"
        ? "pkill -9 celld"
        : f.kind === "restart"
        ? "systemctl restart (handoff)"
        : f.kind === "preserve"
        ? "preserve reload"
        : "reboot -f"
    } on ` +
    `${f.victim} at t=${f.atSecond}s`
  )
  .join("; ");
const cpuName = d.host.cpu.replace(/ Processor$/, "");
const steady = Math.round(
  b.filter((x) => !x.failed).reduce((a, x) => a + x.ok, 0) /
    Math.max(1, b.filter((x) => !x.failed).length),
);
const rps = (v: number) => v >= 10_000 ? `${Math.round(v / 1000)}k` : String(v);

const conditions: [string, string][] = [
  [
    "fleet",
    `${d.nodes.length} nodes, each ${d.host.cores} vCPU ${cpuName} @ ` +
    `${d.host.ghz.toFixed(1)} GHz, ${d.host.memGb} GB; one region, private overlay`,
  ],
  [
    "request",
    `an HTTP GET randomly addressed to one of ` +
    `${d.cells.toLocaleString("en-US")} cells; ` +
    (d.lb
      ? `the LB round-robins between nodes, the cell's owner answers`
      : `the dialled node forwards to the cell's owner`),
  ],
  d.rate
    ? [
      "load",
      `open loop, ${rps(d.rate)} rps offered through haproxy on its own node ` +
      `(/health every 500 ms), ${d.threads} driver shards; failures are ` +
      `unabsorbed demand`,
    ]
    : d.lb
    ? [
      "load",
      `closed loop, ${d.concurrency} connections through haproxy on a spare ` +
      `node (/health every 500 ms) — a ~${rps(steady)} rps probe, not a capacity test`,
    ]
    : [
      "load",
      `closed loop, ${(d.concurrency ?? 0) / d.nodes.length} connections per node, ` +
      `${d.timeoutMs / 1000} s timeout — a ~${rps(steady)} rps probe, not a capacity test`,
    ],
];
if (faults.length) {
  conditions.push(
    ["fault", `${schedule}; off-windows measured by 1 s health probes`],
  );
}
// The row that rules the instruments out, present only when the run
// recorded the evidence for it.
if (d.driverBusyMax != null) {
  conditions.push([
    "harness",
    `driver peaked at ${d.driverBusyMax}% busy` +
    (d.lbBusyMax != null ? `, haproxy at ${d.lbBusyMax}%` : "") +
    `; ${(d.bodyChecks ?? 0).toLocaleString("en-US")} sampled bodies verified`,
  ]);
}

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title,
      subtitle: reboots
        ? "No warning; the shaded bands are the measured time each node was gone"
        : "SIGKILL with no warning; systemd restarts each node",
      version: version ?? "celld 0.2",
      date: d.collected.slice(0, 10),
      conditions,
    },
    body.join(""),
    key,
  ),
);
console.error(`wrote ${output}`);
