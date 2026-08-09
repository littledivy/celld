// Isolate scaling as two series on one plot over the same 1..16 sweep: a
// stateless compute-bound request in red, stateless hello world in blue.
// One point per CELLD_MAX_STATELESS_ISOLATES setting, and the measured
// server CPU busy % for both series beneath the axis. The busy rows are
// what let the annotations say why each curve bends: compute bends when
// the machine pins, and where hello world flattens the busy row shows
// what the machine had left.
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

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
  preload?: string | null;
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
const RED = SERIES[1];
const BLUE = SERIES[0];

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
const title = `Stateless compute scales ${multA}x to ${kneeA.isolates} ` +
  `isolates; hello world tops out at ${peakBk}k rps`;

const W = FRAME.width;
const H = 690;
const peak = Math.max(...[...cpu, ...noop].map((s) => s.rps));
const plot = new Plot(
  { width: W, height: H, pad: { top: 92, right: 40, bottom: 198, left: 92 } },
  { label: "", min: 0.5, max: cpu.length + 0.5, ticks: cpu.map((s) => s.isolates) },
  {
    label: "achieved rps",
    min: 0,
    max: Math.ceil((peak * 1.07) / 10_000) * 10_000,
    format: (v) => `${(v / 1000).toFixed(0)}k`,
  },
);

const pts = (samples: FleetSample[]): [number, number][] => samples.map((s) => [s.isolates, s.rps]);
plot.line(pts(noop), BLUE);
plot.dots(pts(noop), BLUE, 3);
plot.line(pts(cpu), RED);
plot.dots(pts(cpu), RED, 3);

const body: string[] = [chrome(plot), ...plot.parts];

// Annotate each curve where its own story turns: the compute knee, and the
// hello-world peak. Both are derived above, never asserted.
// A knee in the right quarter of the plot anchors its label leftward, so
// the text stays inside the frame wherever the knee lands.
const kneeRight = kneeA.isolates > cpu.length * 0.75;
body.push(
  `<text x="${(plot.px(kneeA.isolates) + (kneeRight ? -10 : 8)).toFixed(1)}" ` +
    `y="${(plot.py(kneeA.rps) + 26).toFixed(1)}" font-size="11.5" ` +
    `text-anchor="${kneeRight ? "end" : "start"}" ` +
    `font-weight="600" fill="${RED}">${multA}x at ${kneeA.isolates}, ` +
    `server ${kneeA.serverBusyPct}% busy</text>`,
  `<text x="${plot.px(peakB.isolates).toFixed(1)}" ` +
    `y="${(plot.py(peakB.rps) - 10).toFixed(1)}" text-anchor="middle" ` +
    `font-size="11.5" font-weight="600" fill="${BLUE}">` +
    `${peakBk}k rps, server ${peakB.serverBusyPct}% busy</text>`,
);

// Per-series busy rows under the axis: the numbers that justify the
// annotations, one row per curve in its colour.
const busyRow = (samples: FleetSample[], y: number, colour: string, label: string) => {
  body.push(
    `<text x="${plot.x0 - 9}" y="${y}" text-anchor="end" font-size="10" ` +
      `fill="${colour}">${label}</text>`,
    ...samples.map((s) =>
      `<text x="${plot.px(s.isolates).toFixed(1)}" y="${y}" ` +
      `text-anchor="middle" font-size="10" fill="${THEME.mute}">` +
      `${s.serverBusyPct}</text>`
    ),
  );
};
busyRow(noop, plot.y0 + 34, BLUE, "hello world");
busyRow(cpu, plot.y0 + 48, RED, "compute");
body.push(
  `<text x="${((plot.x0 + plot.x1) / 2).toFixed(1)}" y="${plot.y0 + 70}" ` +
    `text-anchor="middle" font-size="12" fill="${THEME.ink}">` +
    `isolates (CELLD_MAX_STATELESS_ISOLATES), server CPU busy % beneath</text>`,
  legend(
    [
      { name: "stateless, hello world (noop handler)", colour: BLUE },
      { name: "stateless, compute bound (60,000-iteration mix)", colour: RED },
    ],
    plot.x0 + 16,
    plot.y1 + 22,
  ),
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
    subtitle: "The same 1..16 sweep run twice; one point per " +
      "isolate-ceiling setting, server CPU busy % for both runs beneath",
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
        "compute",
        `an HTTP GET; the JS handler runs a ${
          data.iterations.toLocaleString("en-US")
        }-iteration integer mix and returns a small JSON body`,
      ],
      [
        "hello world",
        "an HTTP GET; the JS handler does no work and returns the same " +
        "small JSON body",
      ],
      [
        "sampling",
        `each point is one ${data.durationMs / 1000} s run; every response ` +
        `was a 200 with the expected body`,
      ],
      [
        "celld",
        "release build; CELLD_WORKERS=16 held fixed, so the isolate " +
        "ceiling is the only knob that moves" +
        (data.preload ? `; allocator: ${data.preload} via LD_PRELOAD` : ""),
      ],
    ],
  }, body.join("")),
);
console.error(`wrote ${output}`);
