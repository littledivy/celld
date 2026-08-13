// The forced-pressure run: what the node gives back, and what it holds.
//
// Two panels on one clock. The top panel carries the two memory numbers and
// the watermark that decides recovery; the bottom carries what the node is
// doing about it — cells given back, and cold activations queued behind the
// admission gate the shed holds shut.
//
// The figure exists to show two things at once, and it should not be cropped
// to show only the first. The gap between the two memory lines stays small
// across the whole walk down and is never the thing deciding the outcome, so
// the number the gate reads is the memory the cells really hold. And the node
// still does not
// recover, because the queue holds it above its own resume line. That is a
// separate fault (#50), and drawing it here is cheaper than arguing about it.
//
// The ceiling is forced to 4,000 MB. At the default ceiling this fleet never
// sheds at all, so a chart of the default is a flat line and proves nothing
// about the walk down.
import { chrome, document, esc, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

/** The fourth series colour, for the queue behind the admission gate. */
const QUEUE = SERIES[3];

interface Sample {
  at: string;
  cells: number;
  restoring: number;
  rss_mb: number;
  in_use_mb: number;
  shedding: string | null;
}
interface Data {
  collected: string;
  fleet: { nodes: number; instance: string; memory_mb: number; activations: number };
  ceiling: { forced_high_mb: number; forced_resume_mb: number };
  forced_shed: {
    load_stopped_at: string;
    restarted_at: string;
    samples: Sample[];
    after_restart: { cells: number; rss_mb: number; in_use_mb: number };
  };
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: shed-recover.ts <pressure-gate.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Data = JSON.parse(await Deno.readTextFile(input));
const run = data.forced_shed;

/** "HH:MM:SSZ" to seconds. The run does not cross midnight. */
const secs = (at: string) => {
  const [h, m, s] = at.replace("Z", "").split(":").map(Number);
  return h * 3600 + m * 60 + s;
};
const t0 = secs(run.samples[0].at);
const minutes = (at: string) => (secs(at) - t0) / 60;
const points = run.samples.map((s) => ({ ...s, t: minutes(s.at) }));
const stopped = minutes(run.load_stopped_at);
const xmax = Math.ceil(points[points.length - 1].t / 5) * 5;

const W = FRAME.width;
const H = 820;
const xAxis = {
  label: "minutes",
  min: 0,
  max: xmax,
  ticks: Array.from({ length: xmax / 5 + 1 }, (_, i) => i * 5),
};

const memory = new Plot(
  { width: W, height: H, pad: { top: 172, right: 40, bottom: 470, left: 92 } },
  xAxis,
  {
    // The axis starts at 3,000 MB, not zero. The whole question is where the
    // two lines sit against a resume line at 3,200 MB, and a zero baseline
    // compresses that into six pixels. The floor is labelled so the crop is
    // visible rather than implied.
    label: "megabytes (axis starts at 3,000)",
    min: 3000,
    max: 4400,
    ticks: [3000, 3200, 3400, 3600, 3800, 4000, 4200, 4400],
    format: (v) => String(v),
  },
);
const work = new Plot(
  { width: W, height: H, pad: { top: 404, right: 40, bottom: 196, left: 92 } },
  xAxis,
  {
    label: "count",
    min: 0,
    max: 16000,
    ticks: [0, 4000, 8000, 12000, 16000],
    format: (v) => `${v / 1000}k`,
  },
);

const body: string[] = [];

// The window with no load at all. Everything right of it is the fleet holding
// a state nothing is driving.
for (const p of [memory, work]) {
  const a = p.px(stopped);
  body.push(
    `<rect x="${a.toFixed(1)}" y="${p.y1}" width="${(p.x1 - a).toFixed(1)}" ` +
      `height="${p.y0 - p.y1}" fill="${THEME.band}"/>`,
  );
}
body.push(chrome(memory, true));
body.push(chrome(work));

// The watermark that decides whether the node ever admits a cell again.
for (
  const line of [
    {
      v: data.ceiling.forced_high_mb,
      label: `ceiling ${data.ceiling.forced_high_mb} MB`,
      right: true,
    },
    {
      v: data.ceiling.forced_resume_mb,
      label: `resume ${data.ceiling.forced_resume_mb} MB`,
      right: false,
    },
  ]
) {
  const y = memory.py(line.v).toFixed(1);
  const x = line.right ? memory.x1 - 8 : memory.x0 + 8;
  body.push(
    `<line x1="${memory.x0}" y1="${y}" x2="${memory.x1}" y2="${y}" stroke="${THEME.mute}" ` +
      `stroke-width="1" stroke-dasharray="5 4"/>` +
      `<text x="${x}" y="${Number(y) - 6}"${line.right ? ` text-anchor="end"` : ""} ` +
      `font-size="10.5" fill="${THEME.mute}">${esc(line.label)}</text>`,
  );
}

memory.line(points.map((p) => [p.t, p.rss_mb]), THEME.warn, 2);
memory.line(points.map((p) => [p.t, p.in_use_mb]), THEME.accent, 2);
memory.dots(points.map((p) => [p.t, p.rss_mb]), THEME.warn, 1.8, 0.85);
memory.dots(points.map((p) => [p.t, p.in_use_mb]), THEME.accent, 1.8, 0.85);
body.push(memory.parts.join(""));

work.line(points.map((p) => [p.t, p.cells]), THEME.good, 2);
work.line(points.map((p) => [p.t, p.restoring]), QUEUE, 2, "5 3");
work.dots(points.map((p) => [p.t, p.cells]), THEME.good, 1.8, 0.85);
work.dots(points.map((p) => [p.t, p.restoring]), QUEUE, 1.8, 0.85);
body.push(work.parts.join(""));

// The event that matters: after this, nothing is asking the fleet for anything.
for (const p of [memory, work]) {
  const x = p.px(stopped).toFixed(1);
  body.push(
    `<line x1="${x}" y1="${p.y1}" x2="${x}" y2="${p.y0}" stroke="${THEME.ink}" ` +
      `stroke-width="1" stroke-dasharray="3 3"/>`,
  );
}
body.push(
  `<text x="${(memory.px(stopped) + 7).toFixed(1)}" y="${memory.y1 + 16}" font-size="10.5" ` +
    `font-weight="600" fill="${THEME.ink}">all load stops</text>`,
);

// The gap between the two memory lines is the claim of the change, so both
// ends of it are measured on the plot and neither is written by hand. A first
// version pasted the low end in as a literal beside the final value, which
// rendered a range whose upper end was not the maximum.
const last = points[points.length - 1];
const gaps = points.map((p) => p.rss_mb - p.in_use_mb);
const gapLow = Math.min(...gaps);
const gapHigh = Math.max(...gaps);
const gapMb = last.rss_mb - last.in_use_mb;
// Above the upper line: the space between the two lines is 6 px, so a label
// placed between them lands on top of one of them.
const gy = memory.py(last.rss_mb) - 30;
body.push(
  `<text x="${(memory.px(last.t) - 10).toFixed(1)}" y="${gy.toFixed(1)}" ` +
    `text-anchor="end" font-size="10.5" font-weight="600" fill="${THEME.ink}">` +
    `gap ${gapLow} to ${gapHigh} MB, ${gapMb} at the end</text>` +
    `<text x="${(memory.px(last.t) - 10).toFixed(1)}" y="${(gy + 13).toFixed(1)}" ` +
    `text-anchor="end" font-size="10" fill="${THEME.mute}">the allocator is not the fault here</text>`,
);

// What the bottom panel is really showing, stated rather than implied.
body.push(
  `<text x="${work.px(xmax) - 8}" y="${work.py(6600).toFixed(1)}" text-anchor="end" ` +
    `font-size="10.5" fill="${THEME.ink}">5,944 activations queued, and never drained</text>`,
);
body.push(
  `<text x="${work.px(xmax) - 8}" y="${work.py(1400).toFixed(1)}" text-anchor="end" ` +
    `font-size="10.5" fill="${THEME.ink}">144 cells held</text>`,
);

const svg = document(
  { width: W, height: H, pad: { top: 172, right: 40, bottom: 196, left: 92 } },
  {
    title: "The node gives back 98% of its cells and still cannot reopen",
    subtitle: `The memory gap never passes ${gapHigh} MB, so the gate reads the truth. The queue ` +
      "holds the node above its own resume line (#50).",
    version: version ?? "celld 0.2.0",
    date: data.collected,
    conditions: [
      [
        "fleet",
        `${data.fleet.nodes}x ${data.fleet.instance} (2 vCPU / ${data.fleet.memory_mb} MB), one node drawn`,
      ],
      ["workload", "chatroom, 50,000 rooms, 100,000 WebSocket clients"],
      [
        "config",
        `CELLD_ACTIVATIONS=${data.fleet.activations}, CELLD_MAX_RSS_MB=${data.ceiling.forced_high_mb} to force pressure`,
      ],
      [
        "restart",
        `${run.after_restart.rss_mb} MB resident, ${run.after_restart.cells} cells`,
      ],
    ],
  },
  body.join(""),
  legend(
    [
      { name: "resident set size", colour: THEME.warn },
      { name: "memory the cells hold", colour: THEME.accent },
      { name: "resident cells", colour: THEME.good },
      { name: "cold activations queued", colour: QUEUE, dash: true },
    ],
    92,
    92,
  ),
);
await Deno.writeTextFile(output, svg);
console.log(`wrote ${output}`);
