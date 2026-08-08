// Isolate scaling as two stacked bar panels over the same 1..16 sweep: a
// compute-bound request on top, hello world beneath. One bar per
// CELLD_MAX_STATELESS_ISOLATES setting, its speedup over one isolate on
// top, and the measured server CPU busy % underneath. The busy rows are
// what let the captions say why each curve bends: compute bends when the
// machine pins, and hello world bends while cores are still idle — which
// is the interesting part.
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
  generatorBusyPct: number;
}

interface Workload {
  name: string;
  iterations?: number;
  samples: FleetSample[];
}

interface Scaling {
  collected: string;
  generator: string;
  concurrency: number;
  iterations: number;
  durationMs: number;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  workloads: Workload[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: scaling.ts <scaling.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Scaling = JSON.parse(await Deno.readTextFile(input));

const byIsolates = (w: Workload) => [...w.samples].sort((a, b) => a.isolates - b.isolates);
const cpu = byIsolates(data.workloads.find((w) => w.name === "cpu")!);
const noop = byIsolates(data.workloads.find((w) => w.name === "noop")!);

// The knee, derived rather than asserted: the last step whose marginal gain
// is still at least half an isolate's worth and whose total is still 80% of
// linear-ideal — the second clause keeps a noisy uptick at the tail from
// claiming the whole plateau scaled. Everything past the knee bought less,
// so "scales through N" is a claim the data can defend.
function kneeOf(samples: FleetSample[]): FleetSample {
  const base = samples[0].rps;
  let knee = samples[0];
  for (let i = 1; i < samples.length; i++) {
    const gain = (samples[i].rps - samples[i - 1].rps) /
      (samples[i].isolates - samples[i - 1].isolates);
    if (
      gain >= base / 2 && samples[i].rps >= 0.8 * base * samples[i].isolates
    ) {
      knee = samples[i];
    }
  }
  return knee;
}

const kneeA = kneeOf(cpu);
const multA = (kneeA.rps / cpu[0].rps).toFixed(1);
const peakB = noop.reduce((a, b) => (b.rps > a.rps ? b : a), noop[0]);
const peakBk = Math.round(peakB.rps / 1000);
const title = `Compute scales ${multA}x to ${kneeA.isolates} isolates; ` +
  `hello world tops out at ${peakBk}k rps`;

const W = FRAME.width;
const H = 1150;
const panels: [FleetSample[], number, number, string][] = [
  [
    cpu,
    92,
    452,
    `compute mix — ${multA}x at ${kneeA.isolates} isolates, ` +
    (kneeA.serverBusyPct >= 90
      ? `then the ${data.host.cores} cores run out`
      : "then gains stop before the cores do"),
  ],
  [
    noop,
    522,
    882,
    `hello world — peaks at ${peakBk}k rps with the server at ` +
    `${peakB.serverBusyPct}% busy`,
  ],
];

const body: string[] = [];
for (const [samples, top, bottom, caption] of panels) {
  const peak = Math.max(...samples.map((s) => s.rps));
  const plot = new Plot(
    { width: W, height: H, pad: { top, right: 40, bottom: H - bottom, left: 92 } },
    { label: "", min: 0, max: samples.length },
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
  const slot = (plot.x1 - plot.x0) / samples.length;
  const barW = slot * 0.56;
  const base = samples[0].rps;

  body.push(chrome(plot, true));
  samples.forEach((s, i) => {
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
    // Above the frame, not inside it, so a tall bar's label can never
    // collide with it.
    `<text x="${plot.x0}" y="${plot.y1 - 8}" font-size="12" ` +
      `font-weight="600" fill="${THEME.ink}">${caption}</text>`,
  );
}
body.push(
  `<text x="${(92 + (W - 40 - 92) / 2).toFixed(1)}" y="${882 + 58}" ` +
    `text-anchor="middle" font-size="12" fill="${THEME.ink}">` +
    `isolates (CELLD_MAX_STATELESS_ISOLATES), ` +
    `measured server CPU busy beneath</text>`,
);

// EPYC-Genoa is the Zen 4 core; the qemu model name does not say so.
const cpuName = data.host.cpu.replace(/ Processor$/, "")
  .replace("EPYC-Genoa", "EPYC-Genoa (Zen 4)");
const genMax = Math.max(
  ...data.workloads.flatMap((w) => w.samples.map((s) => s.generatorBusyPct)),
);

await Deno.writeTextFile(
  output,
  document({ width: W, height: H, pad: FRAME.pad }, {
    title,
    subtitle: "The same 1..16 sweep run twice; one bar per isolate-ceiling " +
      "setting, its speedup over one isolate on top",
    version: version ?? "celld 0.2",
    date: data.collected.slice(0, 10),
    conditions: [
      [
        "host",
        `celld on one ${cpuName} node: ${data.host.cores} vCPU @ ` +
        `${data.host.ghz.toFixed(1)} GHz, ${data.host.memGb} GB`,
      ],
      [
        "generator",
        `${data.generator} on a second ${data.host.cores}-core node — no ` +
        `public hop in the path, and it never passed ${genMax}% busy`,
      ],
      [
        "top",
        `an HTTP GET; the JS handler runs a ${
          data.iterations.toLocaleString("en-US")
        }-iteration integer mix and returns a small JSON body`,
      ],
      [
        "bottom",
        "the same GET with a handler that does no work and returns the " +
        "same JSON body",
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
