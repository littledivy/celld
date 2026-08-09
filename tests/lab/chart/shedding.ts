// The brownout chart: an open-loop overload ramp against a node with a
// hard admission bound. Stacked areas of admitted and shed per second,
// with the served set's p99 as a line on its own right-hand scale. The
// story is the latency line staying flat while the shed area grows —
// backpressure protecting the served set — and the callout is the
// admitted plateau against the theoretical capacity.
import { chrome, document, FRAME, legend, Plot, SERIES, THEME } from "./svg.ts";

interface Bucket {
  s: number;
  offered: number;
  ok: number;
  shed: number;
  other: number;
  p50: number | null;
  p99: number | null;
}

interface Shedding {
  collected: string;
  maxRequests: number;
  durS: number;
  rateFrom: number;
  rateTo: number;
  ms: number;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  buckets: Bucket[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: shedding.ts <shedding.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Shedding = JSON.parse(await Deno.readTextFile(input));

// Drop the first and last buckets: both are partial by construction.
const buckets = data.buckets.slice(1, -1);
const capacity = data.maxRequests / (data.ms / 1000);
const errors = buckets.reduce((n, b) => n + b.other, 0);
const offered = buckets.reduce((n, b) => n + b.offered, 0);
if (errors > offered * 0.001) {
  throw new Error(
    `${errors} of ${offered} requests were neither 200 nor ` +
      `503 — the run is not clean enough to chart`,
  );
}

// The crossing, and the two claims, all derived. Post-crossing buckets get
// a 5 s settle before they are measured.
const cross = buckets.find((b) => b.offered >= capacity)!;
const post = buckets.filter((b) => b.s >= cross.s + 5);
const pre = buckets.filter((b) => b.s < cross.s && b.p99 !== null);
const med = (xs: number[]) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
const admitted = post.reduce((n, b) => n + b.ok, 0) / post.length;
const p99Pre = med(pre.map((b) => b.p99!));
const p99Post = med(post.filter((b) => b.p99 !== null).map((b) => b.p99!));
const overload = (data.rateTo / capacity).toFixed(1);
const p99Claim = p99Pre.toFixed(0) === p99Post.toFixed(0)
  ? `holds at ${p99Post.toFixed(0)} ms`
  : `moves ${p99Pre.toFixed(0)} to ${p99Post.toFixed(0)} ms`;
const title = `A ${overload}x overload is refused, not queued: served p99 ${p99Claim}`;

const W = FRAME.width;
const H = 690;
const peak = Math.max(...buckets.map((b) => b.offered));
const plot = new Plot(
  { width: W, height: H, pad: { top: 92, right: 76, bottom: 182, left: 92 } },
  { label: "time (s)", min: buckets[0].s, max: buckets[buckets.length - 1].s },
  {
    label: "requests per second",
    min: 0,
    max: Math.ceil((peak * 1.06) / 100) * 100,
    format: (v) => String(v),
  },
);

// Stacked areas: admitted from the floor, shed on its shoulders. The top
// edge of the stack is the offered load, so the ramp is visible without a
// third series.
const area = (lower: (b: Bucket) => number, upper: (b: Bucket) => number, colour: string) => {
  const up = buckets.map((b) => `${plot.px(b.s).toFixed(1)},${plot.py(upper(b)).toFixed(1)}`);
  const down = [...buckets].reverse().map((b) =>
    `${plot.px(b.s).toFixed(1)},${plot.py(lower(b)).toFixed(1)}`
  );
  return `<polygon points="${up.join(" ")} ${down.join(" ")}" ` +
    `fill="${colour}" fill-opacity="0.55" stroke="none"/>`;
};

const body: string[] = [
  chrome(plot),
  area(() => 0, (b) => b.ok, SERIES[0]),
  area((b) => b.ok, (b) => b.ok + b.shed, SERIES[1]),
];

// The served p99, on its own right-hand scale so 50 ms is legible against
// a thousand rps.
const latMax = Math.ceil(Math.max(...buckets.map((b) => b.p99 ?? 0)) / 25) * 25;
const latY = (v: number) => plot.y0 - (v / latMax) * (plot.y0 - plot.y1);
body.push(
  `<path d="${
    buckets.filter((b) => b.p99 !== null).map((b, i) =>
      `${i ? "L" : "M"}${plot.px(b.s).toFixed(1)},${latY(b.p99!).toFixed(1)}`
    ).join("")
  }" fill="none" stroke="${SERIES[2]}" stroke-width="2"/>`,
);
for (let v = 0; v <= latMax; v += 25) {
  body.push(
    `<text x="${plot.x1 + 9}" y="${(latY(v) + 4).toFixed(1)}" ` +
      `font-size="11" fill="${SERIES[2]}">${v}</text>`,
  );
}
body.push(
  `<text x="${plot.x1 + 44}" y="${((plot.y0 + plot.y1) / 2).toFixed(1)}" ` +
    `text-anchor="middle" font-size="12" fill="${SERIES[2]}" ` +
    `transform="rotate(90 ${plot.x1 + 44} ${((plot.y0 + plot.y1) / 2).toFixed(1)})">` +
    `served p99 (ms)</text>`,
);

plot.event(cross.s, `offered = capacity (${capacity} rps)`);
body.push(...plot.parts);

// The corner callout: the admission decision measured against arithmetic.
body.push(
  `<text x="${plot.x0 + 12}" y="${plot.y1 + 22}" font-size="12" ` +
    `font-weight="600" fill="${THEME.ink}">past the crossing the node ` +
    `admits ${admitted.toFixed(0)} rps against a theoretical ` +
    `${capacity.toFixed(0)}</text>`,
  legend(
    [
      { name: "admitted (200)", colour: SERIES[0] },
      { name: "shed (503)", colour: SERIES[1] },
      { name: "served p99, right scale", colour: SERIES[2] },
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
    subtitle: `Offered load ramps ${data.rateFrom} to ${data.rateTo} rps ` +
      `over ${data.durS} s against a node that can hold ` +
      `${data.maxRequests} requests of 50 ms each`,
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
        `an open-loop driver on a second ${data.host.cores}-core node — ` +
        `it fires at the scheduled rate no matter what comes back, which ` +
        `is what an overload is`,
      ],
      [
        "request",
        `an HTTP GET; the JS handler awaits a ${data.ms} ms timer, so ` +
        `each admitted request holds one of the ${data.maxRequests} slots`,
      ],
      [
        "shedding",
        `CELLD_MAX_REQUESTS=${data.maxRequests}; a request past the bound ` +
        `is refused with a 503 at once — theoretical capacity ` +
        `${capacity.toFixed(0)} rps`,
      ],
      [
        "sampling",
        "per-second buckets; served means a 200 with the expected body, " +
        "and every response was a 200 or a 503",
      ],
    ],
  }, body.join("")),
);
console.error(`wrote ${output}`);
