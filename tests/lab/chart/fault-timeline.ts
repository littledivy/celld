// The fault-experiment timeline: acknowledged writes per second against
// wall-clock time, with the fault's events marked where they happened and
// each outage window shaded. One figure shape for every ledger
// experiment — a kill, a fence, an eviction, a wipe — because the claim
// is always the same sentence: the ack stream stops exactly where the
// protocol says it must, and everything acknowledged before that instant
// survives.
//
// The plotting is @observablehq/plot rendered headlessly; this file
// prepares buckets and hands the marks over. Buckets widen with the
// window (~120 buckets in clean 1/2/5/10 s steps) so a long soak reads
// as a rate, not as noise; dots, not a line, because a connecting stroke
// fabricates intermediate rates down the fault cliffs.
import * as Plot from "npm:@observablehq/plot@0.6.16";
import { frame, plotDocument, SERIES, THEME } from "./frame.ts";

interface Timeline {
  experiment: string;
  title: string;
  subtitle: string;
  collected: string;
  window_s: number;
  acks_rel_s: number[];
  events: { at_s: number; label: string }[];
  bands: { a_s: number; b_s: number; label: string }[];
  conditions: [string, string][];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: fault-timeline.ts <timeline.json> <out.svg> [version]");
  Deno.exit(2);
}
const d: Timeline = JSON.parse(await Deno.readTextFile(input));

const end = Math.ceil(d.window_s);
const bucketS = [1, 2, 5, 10].find((b) => end / b <= 130) ?? 15;
const buckets = new Map<number, number>();
for (const t of d.acks_rel_s) {
  const b = Math.floor(t / bucketS);
  buckets.set(b, (buckets.get(b) ?? 0) + 1);
}
const series: { t: number; rate: number }[] = [];
for (let s = 0; s * bucketS <= end; s++) {
  series.push({ t: (s + 0.5) * bucketS, rate: (buckets.get(s) ?? 0) / bucketS });
}

// dy is a constant channel in Plot, not data-driven — so staggering is
// three text marks, one per label row.
const ROW_H = 14;
const sortedEvents = [...d.events].sort((a, b) => a.at_s - b.at_s);
const eventRows = [0, 1, 2].map((row) => ({
  dy: -8 - (2 - row) * ROW_H,
  events: sortedEvents.filter((_, i) => i % 3 === row),
}));

const WIDTH = 1080;
const PLOT_H = 500;
const chart = Plot.plot({
  document: plotDocument(),
  width: WIDTH,
  height: PLOT_H,
  marginTop: 8 + 3 * ROW_H,
  marginBottom: 42,
  marginLeft: 64,
  style: { background: "transparent", fontFamily: THEME.font, fontSize: "11px" },
  x: { label: "seconds since the driver started", domain: [0, end] },
  y: {
    label: `acknowledged writes per second (${bucketS} s buckets)`,
    grid: true,
    domain: [0, Math.ceil(Math.max(...series.map((p) => p.rate)) * 1.15)],
  },
  marks: [
    Plot.rect(d.bands, { x1: "a_s", x2: "b_s", fill: "#8a8a8a", fillOpacity: 0.08 }),
    Plot.text(d.bands, {
      x: (b: { a_s: number; b_s: number }) => (b.a_s + b.b_s) / 2,
      frameAnchor: "middle",
      text: "label",
      fill: THEME.mute,
      fontSize: 11,
    }),
    Plot.dot(series, { x: "t", y: "rate", fill: SERIES[0], r: 2.6 }),
    Plot.ruleX(sortedEvents, { x: "at_s", stroke: THEME.warn, strokeWidth: 1 }),
    ...eventRows.map((row) =>
      Plot.text(row.events, {
        x: "at_s",
        frameAnchor: "top",
        dy: row.dy,
        text: "label",
        fill: THEME.warn,
        fontSize: 11,
      })
    ),
  ],
});

await Deno.writeTextFile(
  output,
  frame(chart as unknown as { outerHTML: string }, WIDTH, PLOT_H, {
    title: d.title,
    subtitle: d.subtitle,
    version: version ?? "dev",
    date: d.collected,
    conditions: d.conditions,
  }),
);
const peak = Math.max(...series.map((p) => p.rate));
console.error(
  `${output}: ${d.acks_rel_s.length} acks, peak ${peak.toFixed(1)}/s, ${bucketS}s buckets`,
);
