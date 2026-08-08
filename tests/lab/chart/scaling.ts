// Isolate scaling as bars, one per CELLD_MAX_STATELESS_ISOLATES setting,
// with the speedup over one isolate on top and the measured server CPU
// busy % underneath. The busy row is what lets the title say why the curve
// bends: when the knee arrives with the machine pinned, the ceiling is the
// cores and not the runtime, and the title only claims it then.
//
// Deliberately plain otherwise: an earlier version drew a linear-ideal
// outline behind every bar and the numbers stopped being the first thing
// read.
import { chrome, document, FRAME, Plot, SERIES, THEME } from "./svg.ts";

interface FleetSample {
  isolates: number;
  rps: number;
  p50: number;
  serverBusyPct: number;
}

interface Scaling {
  collected: string;
  generator: string;
  concurrency: number;
  iterations: number;
  durationMs: number;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  samples: FleetSample[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: scaling.ts <scaling.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Scaling = JSON.parse(await Deno.readTextFile(input));

const ordered = [...data.samples].sort((a, b) => a.isolates - b.isolates);
const base = ordered[0].rps;
const peak = Math.max(...ordered.map((s) => s.rps));

// The knee, derived rather than asserted: the last step whose marginal gain
// is still at least half an isolate's worth and whose total is still 80% of
// linear-ideal — the second clause keeps a noisy uptick at the tail from
// claiming the whole plateau scaled. Everything past the knee bought less,
// so "scales through N" is a claim the data can defend.
let knee = ordered[0];
for (let i = 1; i < ordered.length; i++) {
  const gain = (ordered[i].rps - ordered[i - 1].rps) /
    (ordered[i].isolates - ordered[i - 1].isolates);
  if (gain >= base / 2 && ordered[i].rps >= 0.8 * base * ordered[i].isolates) {
    knee = ordered[i];
  }
}
const mult = (knee.rps / base).toFixed(1);
const ceiling = knee.serverBusyPct >= 90
  ? `then the ${data.host.cores} cores run out`
  : "then gains stop before the cores do";
const title = `Throughput scales ${mult}x through ${knee.isolates} isolates, ${ceiling}`;

const W = FRAME.width;
const H = 690;
const plot = new Plot(
  { width: W, height: H, pad: { top: 92, right: 40, bottom: 214, left: 92 } },
  { label: "", min: 0, max: ordered.length },
  {
    label: "achieved rps",
    min: 0,
    // 7% of headroom above the tallest bar, so its multiplier label sits
    // inside the frame instead of straddling the top edge.
    max: Math.ceil((peak * 1.07) / 10_000) * 10_000,
    format: (v) => `${(v / 1000).toFixed(0)}k`,
  },
);
// Categorical x: labels sit under each slot, so drop the numeric ticks.
plot.xa.ticks = [];

const slot = (plot.x1 - plot.x0) / ordered.length;
const barW = slot * 0.56;

const body: string[] = [chrome(plot)];
ordered.forEach((s, i) => {
  const cx = plot.x0 + slot * (i + 0.5);
  const y = plot.py(s.rps);
  body.push(
    `<rect x="${(cx - barW / 2).toFixed(1)}" y="${y.toFixed(1)}" ` +
      `width="${barW.toFixed(1)}" height="${(plot.y0 - y).toFixed(1)}" ` +
      `fill="${SERIES[0]}"/>`,
    `<text x="${cx.toFixed(1)}" y="${(y - 8).toFixed(1)}" ` +
      `text-anchor="middle" font-size="11" font-weight="600" ` +
      `fill="${THEME.ink}">${(s.rps / base).toFixed(1)}x</text>`,
    `<text x="${cx.toFixed(1)}" y="${(plot.y0 + 19).toFixed(1)}" ` +
      `text-anchor="middle" font-size="12" fill="${THEME.ink}">` +
      `${s.isolates}</text>`,
    `<text x="${cx.toFixed(1)}" y="${(plot.y0 + 36).toFixed(1)}" ` +
      `text-anchor="middle" font-size="10" fill="${THEME.mute}">` +
      `${s.serverBusyPct}%</text>`,
  );
});
body.push(
  `<text x="${plot.x0 - 9}" y="${plot.y0 + 36}" text-anchor="end" ` +
    `font-size="10" fill="${THEME.mute}">cpu busy</text>`,
  `<text x="${((plot.x0 + plot.x1) / 2).toFixed(1)}" y="${plot.y0 + 58}" ` +
    `text-anchor="middle" font-size="12" fill="${THEME.ink}">` +
    `isolates (CELLD_MAX_STATELESS_ISOLATES), ` +
    `measured server CPU busy beneath</text>`,
);

// EPYC-Genoa is the Zen 4 core; the qemu model name does not say so.
const cpu = data.host.cpu.replace(/ Processor$/, "")
  .replace("EPYC-Genoa", "EPYC-Genoa (Zen 4)");

await Deno.writeTextFile(
  output,
  document({ width: W, height: H, pad: FRAME.pad }, {
    title,
    subtitle: `Every request runs a ${
      data.iterations.toLocaleString("en-US")
    }-iteration integer mix in JS; one bar per isolate-ceiling setting`,
    version: version ?? "celld 0.2",
    date: data.collected.slice(0, 10),
    conditions: [
      [
        "host",
        `celld on one ${cpu} node: ${data.host.cores} vCPU @ ` +
        `${data.host.ghz.toFixed(1)} GHz, ${data.host.memGb} GB`,
      ],
      [
        "generator",
        `${data.generator} on a second ${data.host.cores}-core node — ` +
        `no public hop in the path`,
      ],
      [
        "request",
        `an HTTP GET; the JS handler runs a ${
          data.iterations.toLocaleString("en-US")
        }-iteration integer mix and returns a small JSON body`,
      ],
      [
        "sampling",
        `each bar is one ${data.durationMs / 1000} s run; every response ` +
        `was a 200 with the expected body`,
      ],
      [
        "celld",
        "release build; CELLD_WORKERS=16 worker threads held fixed across " +
        "the sweep, so the isolate ceiling is the only knob that moves",
      ],
    ],
  }, body.join("")),
);
console.error(`wrote ${output}`);
