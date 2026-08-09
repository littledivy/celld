// The shedding chart at fleet scale: goodput against offered load.
//
// One dot per 20 s step of wrk2's constant-rate offered load, straight
// segments between — served hugs the everything-served diagonal until the
// admission bound, and what happens past it is drawn rather than assumed:
// if refusal work eats into goodput at deep overload, the served curve
// sags and the title says so. Server busy % and the served set's p99
// (from a sidecar that separates 200s from 503s — wrk2's percentiles mix
// them) run as number rows under the axis.
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Sidecar {
  offered: number;
  ok: number;
  shed: number;
  other: number;
  p50: number | null;
  p99: number | null;
}

interface Step {
  rate: number;
  requests: number;
  non2xx: number;
  sockErrors: number;
  serverBusyPct: number;
  sidecar: Sidecar;
}

interface Shedding {
  collected: string;
  maxRequests: number;
  ms: number;
  holdMs: number;
  stepS: number;
  sidecarRps: number;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  steps: Step[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: shedding.ts <shedding.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Shedding = JSON.parse(await Deno.readTextFile(input));

const steps = data.steps;
// The slot hold time comes from the sidecar's light-load p50 — measured
// over keep-alive connections under the first step, not the collector's
// cold curl probes, which pay a TCP handshake per request and overstate
// the hold enough to put the "capacity" line under the measured peak.
const holdMs = steps[0].sidecar.p50!;
const capacity = data.maxRequests / (holdMs / 1000);
const served = (s: Step) => (s.requests - s.non2xx + s.sidecar.ok) / data.stepS;
const shed = (s: Step) => (s.non2xx + s.sidecar.shed) / data.stepS;
const totals = {
  generated: steps.reduce((n, s) => n + s.requests + s.sidecar.offered, 0),
  served: steps.reduce((n, s) => n + s.requests - s.non2xx + s.sidecar.ok, 0),
  shed: steps.reduce((n, s) => n + s.non2xx + s.sidecar.shed, 0),
  lost: steps.reduce((n, s) => n + s.sockErrors + s.sidecar.other, 0),
};
if (totals.lost > totals.generated * 0.001) {
  throw new Error(
    `${totals.lost} of ${totals.generated} requests are ` +
      `unaccounted for — the run is not clean enough to chart`,
  );
}

// Every printed claim, derived. The peak is the best 20 s of goodput; the
// sag is the last step measured against it.
const peakStep = steps.reduce((a, b) => (served(b) > served(a) ? b : a));
const last = steps[steps.length - 1];
const peakK = Math.round(served(peakStep) / 1000);
const sagPct = Math.round((1 - served(last) / served(peakStep)) * 100);
const title = sagPct >= 10
  ? `Goodput peaks at ${peakK}k rps, then refusal work eats ${sagPct}% ` +
    `of it by ${(last.rate / capacity).toFixed(0)}x overload`
  : `Goodput holds at ${peakK}k rps through ` +
    `${(last.rate / capacity).toFixed(1)}x overload`;

const W = FRAME.width;
const H = 730;
const xMax = Math.ceil((last.rate * 1.04) / 20_000) * 20_000;
const plot = new Plot(
  { width: W, height: H, pad: { top: 92, right: 40, bottom: 290, left: 92 } },
  {
    label: "",
    min: 0,
    max: xMax,
    format: (v) => `${(v / 1000).toFixed(0)}k`,
  },
  {
    label: "requests per second",
    min: 0,
    max: xMax,
    format: (v) => `${(v / 1000).toFixed(0)}k`,
  },
);

const body: string[] = [chrome(plot)];
// The generator's own sent count per step — measured, not the nominal
// y = x diagonal: wrk2 can fall short of its scheduled rate, and the
// dashed line should say what actually left the second machine.
const sent = (s: Step) => (s.requests + s.sidecar.offered) / data.stepS;
plot.line(steps.map((s) => [s.rate, sent(s)]), THEME.ink, 1.5, "5 4");
plot.dots(steps.map((s) => [s.rate, sent(s)]), THEME.ink, 2.6);
body.push(
  `<line x1="${plot.x0}" y1="${plot.py(capacity).toFixed(1)}" ` +
    `x2="${plot.x1}" y2="${plot.py(capacity).toFixed(1)}" ` +
    `stroke="${THEME.mute}" stroke-width="1" stroke-dasharray="2 3"/>`,
  `<text x="${plot.x0 + 10}" y="${(plot.py(capacity) - 6).toFixed(1)}" ` +
    `font-size="11" fill="${THEME.mute}">` +
    `${data.maxRequests} slots / ${holdMs.toFixed(1)} ms light-load hold ` +
    `= ${Math.round(capacity / 1000)}k rps</text>`,
);
const pts = (f: (s: Step) => number): [number, number][] => steps.map((s) => [s.rate, f(s)]);
plot.line(pts(served), SERIES[0]);
plot.dots(pts(served), SERIES[0], 3);
plot.line(pts(shed), SERIES[1]);
plot.dots(pts(shed), SERIES[1], 3);
body.push(...plot.parts);

// Busy and served-p99 rows under the axis: the numbers behind the title.
const row = (
  y: number,
  colour: string,
  label: string,
  value: (s: Step) => string,
) => {
  body.push(
    `<text x="${plot.x0 - 9}" y="${y}" text-anchor="end" font-size="10" ` +
      `fill="${colour}">${label}</text>`,
    ...steps.map((s) =>
      `<text x="${plot.px(s.rate).toFixed(1)}" y="${y}" ` +
      `text-anchor="middle" font-size="10" fill="${THEME.mute}">` +
      `${value(s)}</text>`
    ),
  );
};
row(plot.y0 + 36, THEME.ink, "cpu busy", (s) => `${s.serverBusyPct}%`);

// The served set's p99 as a vertically thin bar strip under the main
// plot: one bar per step, its value on top, sharing the x mapping so a
// bar sits under its point.
const sTop = plot.y0 + 56;
const sBot = sTop + 64;
// 30% of headroom, so the tallest bar's value label stays inside the
// strip's frame.
const p99Max = Math.ceil(
  (Math.max(...steps.map((s) => s.sidecar.p99 ?? 0)) * 1.3) / 10,
) * 10;
const py99 = (v: number) => sBot - (v / p99Max) * (sBot - sTop);
body.push(
  `<rect x="${plot.x0}" y="${sTop}" width="${plot.x1 - plot.x0}" ` +
    `height="${sBot - sTop}" fill="none" stroke="${THEME.ink}" ` +
    `stroke-width="1"/>`,
  `<text x="${plot.x0 - 9}" y="${((sTop + sBot) / 2 + 4).toFixed(1)}" ` +
    `text-anchor="end" font-size="10" fill="${SERIES[2]}">p99</text>`,
);
for (const s_ of steps) {
  if (s_.sidecar.p99 === null) continue;
  const x = plot.px(s_.rate);
  const y = py99(s_.sidecar.p99);
  body.push(
    `<rect x="${(x - 9).toFixed(1)}" y="${y.toFixed(1)}" width="18" ` +
      `height="${(sBot - y).toFixed(1)}" fill="${SERIES[2]}" ` +
      `fill-opacity="0.75"/>`,
    `<text x="${x.toFixed(1)}" y="${(y - 4).toFixed(1)}" ` +
      `text-anchor="middle" font-size="9.5" fill="${SERIES[2]}">` +
      `${s_.sidecar.p99.toFixed(0)}</text>`,
  );
}
body.push(
  `<text x="${((plot.x0 + plot.x1) / 2).toFixed(1)}" y="${sBot + 26}" ` +
    `text-anchor="middle" font-size="12" fill="${THEME.ink}">` +
    `offered load (rps), each point one ${data.stepS} s constant-rate ` +
    `step</text>`,
  `<text x="${plot.x0 + 12}" y="${plot.y1 + 22}" font-size="12" ` +
    `font-weight="600" fill="${THEME.ink}">` +
    `${totals.generated.toLocaleString("en-US")} generated = ` +
    `${totals.served.toLocaleString("en-US")} served + ` +
    `${totals.shed.toLocaleString("en-US")} shed, ` +
    `${totals.lost} unaccounted for</text>`,
  legend(
    [
      { name: "served (200 with the expected body)", colour: SERIES[0] },
      { name: "shed (503)", colour: SERIES[1] },
      { name: "requests sent by the generator", colour: THEME.ink, dash: true },
    ],
    plot.x0 + 12,
    plot.y1 + 44,
  ),
);

const cpuName = data.host.cpu.replace(/ Processor$/, "")
  .replace("EPYC-Genoa", "EPYC-Genoa (Zen 4)");

await Deno.writeTextFile(
  output,
  document({ width: W, height: H, pad: FRAME.pad }, {
    title,
    subtitle: `Offered load steps ${steps[0].rate / 1000}k to ` +
      `${last.rate / 1000}k rps against ${data.maxRequests} admission ` +
      `slots of ~${holdMs.toFixed(1)} ms work`,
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
        `wrk2 on a second ${data.host.cores}-core node, constant rate per ` +
        `step over no public hop; a ${data.sidecarRps} rps sidecar ` +
        `separates served latency from refusals`,
      ],
      [
        "request",
        `a stateless HTTP GET (no cell in the path); the JS handler ` +
        `awaits a ${data.ms} ms timer and ` +
        `holds one admission slot for ${holdMs.toFixed(1)} ms measured ` +
        `at light load`,
      ],
      [
        "shedding",
        `CELLD_MAX_REQUESTS=${data.maxRequests}; a request past the bound ` +
        `is refused with a 503 at once, and refusing is itself work`,
      ],
      [
        "sampling",
        `${data.stepS} s per step, hundreds of thousands of requests per ` +
        `point; served means a 200, verified against the sidecar's bodies`,
      ],
    ],
  }, body.join("")),
);
console.error(`wrote ${output}`);
