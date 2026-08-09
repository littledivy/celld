// The shedding chart at fleet scale: hello-world goodput against offered
// load. One dot per 20 s step of wrk2's constant-rate offered load,
// straight segments between. A noop handler never fills the admission
// slots at rest — 1024 slots of ~1 ms hold is a nominal million rps — so
// the bound binds only when saturation inflates latency enough that
// in-flight requests cross it: it acts as a circuit breaker at the
// machine's own ceiling, converting queueing collapse into fast 503s.
// What happens past the peak is drawn rather than assumed: refusal work
// eats goodput, and the title says by how much.
//
// The collector also sweeps a 5 ms handler whose slots fill at rest, so
// the configured-bound story lives in the same data file; the chart shows
// one workload because two served curves on one plot buried both. The
// served p99 strip comes from a sidecar that separates 200s from 503s —
// wrk2's percentiles mix them, and a refusal is fast, so the mixed
// figure would flatter the server at exactly the loads that matter.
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

interface Workload {
  name: string;
  steps: Step[];
}

interface Shedding {
  collected: string;
  maxRequests: number;
  ms: number;
  stepS: number;
  sidecarRps: number;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  workloads: Workload[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: shedding.ts <shedding.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Shedding = JSON.parse(await Deno.readTextFile(input));

const steps = data.workloads.find((w) => w.name === "noop")!.steps;
const served = (s: Step) => (s.requests - s.non2xx + s.sidecar.ok) / data.stepS;
const shed = (s: Step) => (s.non2xx + s.sidecar.shed) / data.stepS;
const sent = (s: Step) => (s.requests + s.sidecar.offered) / data.stepS;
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

// Every printed claim, derived: the peak is the best 20 s of goodput, and
// the sag is the last step measured against it.
const peakStep = steps.reduce((a, b) => (served(b) > served(a) ? b : a));
const last = steps[steps.length - 1];
const peakK = Math.round(served(peakStep) / 1000);
const sagPct = Math.round((1 - served(last) / served(peakStep)) * 100);
const title = sagPct >= 10
  ? `Hello world peaks at ${peakK}k rps served, then refusal work eats ` +
    `${sagPct}% of it`
  : `Hello world serves ${peakK}k rps and holds it through overload`;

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
// The generator's own sent count per step — measured, not a y = x
// diagonal: wrk2 can fall short of its schedule, and the dashed line
// should say what actually left the second machine.
const line = (f: (s: Step) => number, colour: string, dash?: string) => {
  const pts: [number, number][] = steps.map((s) => [s.rate, f(s)]);
  plot.line(pts, colour, dash ? 1.5 : 2, dash);
  plot.dots(pts, colour, dash ? 2.6 : 3);
};
line(sent, THEME.ink, "5 4");
line(served, SERIES[0]);
line(shed, SERIES[1]);
body.push(...plot.parts);

// Busy row, then the served p99 as a vertically thin bar strip sharing
// the x mapping, so a bar sits under its point.
body.push(
  `<text x="${plot.x0 - 9}" y="${plot.y0 + 36}" text-anchor="end" ` +
    `font-size="10" fill="${THEME.ink}">cpu busy</text>`,
  ...steps.map((s) =>
    `<text x="${plot.px(s.rate).toFixed(1)}" y="${plot.y0 + 36}" ` +
    `text-anchor="middle" font-size="10" fill="${THEME.mute}">` +
    `${s.serverBusyPct}%</text>`
  ),
);
const sTop = plot.y0 + 56;
const sBot = sTop + 64;
// 30% of headroom, so the tallest bar's value label stays framed.
const p99Max = Math.ceil((Math.max(...steps.map((s) => s.sidecar.p99 ?? 0)) * 1.3) / 10) *
  10;
body.push(
  `<rect x="${plot.x0}" y="${sTop}" width="${plot.x1 - plot.x0}" ` +
    `height="${sBot - sTop}" fill="none" stroke="${THEME.ink}" ` +
    `stroke-width="1"/>`,
  `<text x="${plot.x0 - 9}" y="${((sTop + sBot) / 2 + 4).toFixed(1)}" ` +
    `text-anchor="end" font-size="10" fill="${SERIES[2]}">p99</text>`,
);
for (const s of steps) {
  if (s.sidecar.p99 === null) continue;
  const x = plot.px(s.rate);
  const y = sBot - (s.sidecar.p99 / p99Max) * (sBot - sTop);
  body.push(
    `<rect x="${(x - 9).toFixed(1)}" y="${y.toFixed(1)}" width="18" ` +
      `height="${(sBot - y).toFixed(1)}" fill="${SERIES[2]}" ` +
      `fill-opacity="0.75"/>`,
    `<text x="${x.toFixed(1)}" y="${(y - 4).toFixed(1)}" ` +
      `text-anchor="middle" font-size="9.5" fill="${SERIES[2]}">` +
      `${s.sidecar.p99.toFixed(0)}</text>`,
  );
}
body.push(
  `<text x="${((plot.x0 + plot.x1) / 2).toFixed(1)}" y="${sBot + 26}" ` +
    `text-anchor="middle" font-size="12" fill="${THEME.ink}">` +
    `offered load (rps), each point one ${data.stepS} s constant-rate ` +
    `step; p99 in ms</text>`,
  `<text x="${plot.x0 + 12}" y="${plot.y1 + 22}" font-size="12" ` +
    `font-weight="600" fill="${THEME.ink}">` +
    `${totals.generated.toLocaleString("en-US")} generated = ` +
    `${totals.served.toLocaleString("en-US")} served + ` +
    `${totals.shed.toLocaleString("en-US")} shed, ` +
    `${totals.lost} unaccounted for</text>`,
  `<text x="${plot.x0 + 12}" y="${plot.y1 + 40}" font-size="12" ` +
    `fill="${THEME.ink}">peak ${peakK}k rps served at ` +
    `${peakStep.rate / 1000}k offered, ${peakStep.serverBusyPct}% busy</text>`,
  legend(
    [
      { name: "served (200 with the expected body)", colour: SERIES[0] },
      { name: "shed (503)", colour: SERIES[1] },
      { name: "requests sent by the generator", colour: THEME.ink, dash: true },
    ],
    plot.x0 + 12,
    plot.y1 + 62,
  ),
);

const cpuName = data.host.cpu.replace(/ Processor$/, "")
  .replace("EPYC-Genoa", "EPYC-Genoa (Zen 4)");

await Deno.writeTextFile(
  output,
  document({ width: W, height: H, pad: FRAME.pad }, {
    title,
    subtitle: `Offered load steps 20k to ${last.rate / 1000}k rps against ` +
      `a noop handler; CELLD_MAX_REQUESTS=${data.maxRequests} trips only ` +
      `when the machine itself saturates`,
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
        "a stateless HTTP GET (no cell in the path); the JS handler does " +
        "no work and returns a small JSON body",
      ],
      [
        "shedding",
        `${data.maxRequests} slots never fill for a noop at rest; they ` +
        `trip as an in-flight cap when saturation inflates latency — a ` +
        `503 circuit breaker`,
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
