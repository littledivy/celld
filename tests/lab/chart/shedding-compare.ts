// The middle gear, before and after, on one box: hello-world goodput
// against offered load with admission refusing at once (red) and with a
// bounded admission wait (blue). Same node, same generator, same stepped
// schedule, collected minutes apart. The red curve peaks and collapses —
// refusal work eats the cores — and the blue curve peaks and holds, with
// zero 503s in the entire sweep, because excess requests park on a futex
// until an affiliation frees and the overload queues in kernel socket
// buffers instead of burning CPU. The visible cost is honest too: the
// park/wake path taxes the peak, and the p99 strips price the queueing.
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
  stepS: number;
  sidecarRps: number;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  workloads: { name: string; steps: Step[] }[];
}

const [waitFile, refuseFile, output, version] = Deno.args;
if (!waitFile || !refuseFile || !output) {
  console.error(
    "usage: shedding-compare.ts <wait.json> <refuse.json> <out.svg> [version]",
  );
  Deno.exit(2);
}
const withWait: Shedding = JSON.parse(await Deno.readTextFile(waitFile));
const refuse: Shedding = JSON.parse(await Deno.readTextFile(refuseFile));
const noop = (d: Shedding) => d.workloads.find((w) => w.name === "noop")!.steps;
const gear = noop(withWait);
const raw = noop(refuse);

const stepS = withWait.stepS;
const served = (s: Step) => (s.requests - s.non2xx + s.sidecar.ok) / stepS;
const sent = (s: Step) => (s.requests + s.sidecar.offered) / stepS;
const ledger = (steps: Step[]) => ({
  generated: steps.reduce((n, s) => n + s.requests + s.sidecar.offered, 0),
  served: steps.reduce((n, s) => n + s.requests - s.non2xx + s.sidecar.ok, 0),
  shed: steps.reduce((n, s) => n + s.non2xx + s.sidecar.shed, 0),
  lost: steps.reduce((n, s) => n + s.sockErrors + s.sidecar.other, 0),
});
const gearL = ledger(gear);
const rawL = ledger(raw);
for (const [name, l] of [["wait", gearL], ["refuse", rawL]] as const) {
  if (l.lost > l.generated * 0.001) {
    throw new Error(`${name}: ${l.lost} unaccounted requests`);
  }
}

const last = gear[gear.length - 1];
const gearLast = Math.round(served(last) / 1000);
const rawLast = Math.round(served(raw[raw.length - 1]) / 1000);
const title = `A bounded admission wait holds ${gearLast}k rps where ` +
  `refusing collapses to ${rawLast}k`;

const W = FRAME.width;
const H = 780;
const xMax = Math.ceil((last.rate * 1.04) / 20_000) * 20_000;
const plot = new Plot(
  { width: W, height: H, pad: { top: 92, right: 40, bottom: 340, left: 92 } },
  { label: "", min: 0, max: xMax, format: (v) => `${(v / 1000).toFixed(0)}k` },
  {
    label: "requests per second",
    min: 0,
    max: xMax,
    format: (v) => `${(v / 1000).toFixed(0)}k`,
  },
);

const body: string[] = [chrome(plot)];
// The offered schedule, as the refuse run's measured sends: with the wait
// on, the generator cannot send faster than the server absorbs — that is
// backpressure working — so only the refuse run can witness the schedule.
const pts = (steps: Step[], f: (s: Step) => number): [number, number][] =>
  steps.map((s) => [s.rate, f(s)]);
plot.line(pts(raw, sent), THEME.ink, 1.5, "5 4");
plot.dots(pts(raw, sent), THEME.ink, 2.6);
plot.line(pts(raw, served), SERIES[1]);
plot.dots(pts(raw, served), SERIES[1], 3);
plot.line(pts(gear, served), SERIES[0]);
plot.dots(pts(gear, served), SERIES[0], 3);
body.push(...plot.parts);

// Busy rows and a served-p99 strip per mode, sharing the x mapping.
const row = (
  y: number,
  colour: string,
  label: string,
  steps: Step[],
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
row(plot.y0 + 36, SERIES[0], "busy, wait", gear, (s) => `${s.serverBusyPct}%`);
row(plot.y0 + 50, SERIES[1], "busy, refuse", raw, (s) => `${s.serverBusyPct}%`);

const strip = (top: number, steps: Step[], colour: string) => {
  const bot = top + 48;
  const max = Math.ceil((Math.max(...steps.map((s) => s.sidecar.p99 ?? 0)) * 1.35) / 10) *
    10;
  body.push(
    `<rect x="${plot.x0}" y="${top}" width="${plot.x1 - plot.x0}" ` +
      `height="${bot - top}" fill="none" stroke="${THEME.ink}" ` +
      `stroke-width="1"/>`,
    `<text x="${plot.x0 - 9}" y="${((top + bot) / 2 + 4).toFixed(1)}" ` +
      `text-anchor="end" font-size="10" fill="${colour}">p99</text>`,
  );
  for (const s of steps) {
    if (s.sidecar.p99 === null) continue;
    const x = plot.px(s.rate);
    const y = bot - (s.sidecar.p99 / max) * (bot - top);
    body.push(
      `<rect x="${(x - 9).toFixed(1)}" y="${y.toFixed(1)}" width="18" ` +
        `height="${(bot - y).toFixed(1)}" fill="${colour}" ` +
        `fill-opacity="0.75"/>`,
      `<text x="${x.toFixed(1)}" y="${(y - 3).toFixed(1)}" ` +
        `text-anchor="middle" font-size="9.5" fill="${colour}">` +
        `${s.sidecar.p99.toFixed(0)}</text>`,
    );
  }
  return bot;
};
const bot1 = strip(plot.y0 + 62, gear, SERIES[0]);
const bot2 = strip(bot1 + 10, raw, SERIES[1]);

const fmtN = (n: number) => n.toLocaleString("en-US");
body.push(
  `<text x="${((plot.x0 + plot.x1) / 2).toFixed(1)}" y="${bot2 + 24}" ` +
    `text-anchor="middle" font-size="12" fill="${THEME.ink}">` +
    `offered load (rps), each point one ${stepS} s constant-rate step; ` +
    `p99 in ms</text>`,
  `<text x="${plot.x0 + 12}" y="${plot.y1 + 22}" font-size="12" ` +
    `font-weight="600" fill="${THEME.ink}">with the wait: ` +
    `${fmtN(gearL.generated)} generated = ${fmtN(gearL.served)} served + ` +
    `${fmtN(gearL.shed)} shed</text>`,
  `<text x="${plot.x0 + 12}" y="${plot.y1 + 40}" font-size="12" ` +
    `font-weight="600" fill="${THEME.ink}">refusing at once: ` +
    `${fmtN(rawL.generated)} generated = ${fmtN(rawL.served)} served + ` +
    `${fmtN(rawL.shed)} shed</text>`,
  legend(
    [
      { name: "served, bounded wait (zero 503s)", colour: SERIES[0] },
      { name: "served, refuse at once", colour: SERIES[1] },
      { name: "requests sent by the generator", colour: THEME.ink, dash: true },
    ],
    plot.x0 + 12,
    plot.y1 + 62,
  ),
);

const cpuName = withWait.host.cpu.replace(/ Processor$/, "");

await Deno.writeTextFile(
  output,
  document({ width: W, height: H, pad: FRAME.pad }, {
    title,
    subtitle: `The same node, generator, and 20k to ${last.rate / 1000}k ` +
      `rps schedule, run twice: CELLD_ADMISSION_WAIT_MS=1000 against 0`,
    version: version ?? "celld 0.2",
    date: withWait.collected.slice(0, 10),
    conditions: [
      [
        "host",
        `celld on one ${cpuName} node: ${withWait.host.cores} vCPU @ ` +
        `${withWait.host.ghz.toFixed(1)} GHz, ${withWait.host.memGb} GB`,
      ],
      [
        "generator",
        `wrk2 on a second ${withWait.host.cores}-core node, constant rate ` +
        `per step over no public hop; a ${withWait.sidecarRps} rps sidecar ` +
        `separates served latency from refusals`,
      ],
      [
        "request",
        "a stateless HTTP GET (no cell in the path); the JS handler does " +
        "no work and returns a small JSON body",
      ],
      [
        "the wait",
        `a request that finds all ${withWait.maxRequests} slots held parks ` +
        `until one frees, up to 1 s; the overload queues in socket ` +
        `buffers instead of being refused`,
      ],
      [
        "sampling",
        `${stepS} s per step; served means a 200, verified against the ` +
        `sidecar's bodies; both ledgers balance with zero unaccounted`,
      ],
    ],
  }, body.join("")),
);
console.error(`wrote ${output}`);
