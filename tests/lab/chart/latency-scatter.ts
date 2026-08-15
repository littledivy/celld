// Per-request ack latency against wall-clock time, one dot per sampled
// request, coloured by target node. The picture a fault experiment wants
// from this figure: the steady-state band (a few milliseconds), the
// outage (no dots — a refused request has no ack latency), and the
// recovery shoulder after a node returns. A log y-axis keeps the 3 ms
// floor and the multi-second tail in one readable frame.
//
// The PLOTTING is @observablehq/plot rendered headlessly (linkedom
// supplies the document) — axes, scales, grid, and marks are not ours to
// reinvent. This file only prepares data and wraps the emitted SVG in
// the house frame: title, legend, and the conditions block that makes a
// figure reproducible. Dense runs are SAMPLED (every Nth request, kept
// under ~24k dots) and the stride is declared in the conditions.
import * as Plot from "npm:@observablehq/plot@0.6.16";
import { frame, plotDocument, SERIES, THEME } from "./frame.ts";

interface LatencyRun {
  title: string;
  subtitle: string;
  collected: string;
  window_s: number;
  /** [t_rel_s, latency_ms, series index] per acknowledged request. */
  points: [number, number, number][];
  series_names: string[];
  events: { at_s: number; label: string }[];
  conditions: [string, string][];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: latency-scatter.ts <run.json> <out.svg> [version]");
  Deno.exit(2);
}
const d: LatencyRun = JSON.parse(await Deno.readTextFile(input));

const MAX_DOTS = 36_000;
const stride = Math.max(1, Math.ceil(d.points.length / MAX_DOTS));
const sampled = d.points
  .filter((_, i) => i % stride === 0)
  .map(([t, ms, s]) => ({ t, ms, node: d.series_names[s] }));

// Event labels stagger across three rows above the plot; Plot.text takes
// the row as a per-datum dy so collision-free labelling stays data prep,
// not geometry code.
// dy is a constant channel in Plot, not data-driven — so staggering is
// three text marks, one per label row.
const ROW_H = 14;
const sortedEvents = [...d.events].sort((a, b) => a.at_s - b.at_s);
const eventRows = [0, 1, 2].map((row) => ({
  dy: -8 - (2 - row) * ROW_H,
  events: sortedEvents.filter((_, i) => i % 3 === row),
}));

// One lane per node (small multiples), not one shared band: 24k dots in
// a single frame collapse into a smear where colour cannot separate the
// series. In its own lane each node's stream is sparse enough to show
// texture, and the killed node's outage is an unmistakable hole rather
// than a subtle colour absence.
const WIDTH = 1080;
const PLOT_H = 640;
const chart = Plot.plot({
  document: plotDocument(),
  width: WIDTH,
  height: PLOT_H,
  marginTop: 8 + 3 * ROW_H,
  marginBottom: 42,
  marginLeft: 64,
  marginRight: 44,
  style: { background: "transparent", fontFamily: THEME.font, fontSize: "11px" },
  x: { label: "seconds since the driver started", domain: [0, Math.ceil(d.window_s)] },
  y: { type: "log", label: "ack latency (ms, log)", grid: true },
  fy: { domain: d.series_names, label: null, axis: null },
  color: { domain: d.series_names, range: SERIES },
  marks: [
    Plot.dot(sampled, { x: "t", y: "ms", fy: "node", fill: "node", r: 1.4, fillOpacity: 0.5 }),
    // The lane label, inside the lane where nobody can miss it: the
    // node's name in its own colour, top-left of each facet.
    Plot.text(
      d.series_names.map((node) => ({ node })),
      {
        fy: "node",
        text: (e: { node: string }) => e.node,
        fill: "node",
        frameAnchor: "top-left",
        dx: 8,
        dy: 6,
        fontSize: 15,
        fontWeight: 700,
      },
    ),
    Plot.ruleX(sortedEvents, { x: "at_s", stroke: THEME.warn, strokeWidth: 1 }),
    ...eventRows.map((row) =>
      Plot.text(row.events, {
        x: "at_s",
        fy: () => d.series_names[0],
        frameAnchor: "top",
        dy: row.dy,
        text: "label",
        fill: THEME.warn,
        fontSize: 11,
      })
    ),
  ],
});
const conditions: [string, string][] = [
  ...d.conditions,
  ["sampling", stride === 1 ? "every request" : `every ${stride}th request in arrival order`],
];
await Deno.writeTextFile(
  output,
  frame(chart as unknown as { outerHTML: string }, WIDTH, PLOT_H, {
    title: d.title,
    subtitle: d.subtitle,
    version: version ?? "dev",
    date: d.collected,
    conditions,
  }),
);
console.error(
  `${output}: ${d.points.length} requests, ${sampled.length} plotted (stride ${stride})`,
);
