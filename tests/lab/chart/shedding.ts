// The brownout chart: an open-loop overload ramp against a node with a
// hard admission bound.
//
// Top panel: admitted and shed as stacked per-window rates, with the
// served set's p99 as a line on its own right-hand scale — the flat line
// while the shed area grows is the claim. Bottom panel: the same run as
// cumulative counts, generated = served + shed, so the generator's own
// ledger reconciles against the server's responses and a vanished request
// would be visible as a gap between the curves.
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
  windowS: number;
  host: { cpu: string; ghz: number; cores: number; memGb: number };
  buckets: Bucket[];
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: shedding.ts <shedding.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Shedding = JSON.parse(await Deno.readTextFile(input));

const win = data.windowS;
// Drop the last window: it is partial by construction.
const buckets = data.buckets.slice(0, -1);
const capacity = data.maxRequests / (data.ms / 1000);
const totals = {
  offered: buckets.reduce((n, b) => n + b.offered, 0),
  ok: buckets.reduce((n, b) => n + b.ok, 0),
  shed: buckets.reduce((n, b) => n + b.shed, 0),
  other: buckets.reduce((n, b) => n + b.other, 0),
};
if (totals.other > totals.offered * 0.001) {
  throw new Error(
    `${totals.other} of ${totals.offered} requests were ` +
      `neither 200 nor 503 — the run is not clean enough to chart`,
  );
}

// The crossing, and every printed claim, derived from the windows. Post-
// crossing windows get one window of settle before they are measured.
const mid = (b: Bucket) => b.s + win / 2;
const rate = (n: number) => n / win;
const cross = buckets.find((b) => rate(b.offered) >= capacity)!;
const post = buckets.filter((b) => b.s >= cross.s + win);
const pre = buckets.filter((b) => b.s < cross.s && b.p99 !== null);
const med = (xs: number[]) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
const admitted = rate(post.reduce((n, b) => n + b.ok, 0) / post.length);
const p99Pre = med(pre.map((b) => b.p99!));
const p99Post = med(post.filter((b) => b.p99 !== null).map((b) => b.p99!));
const overload = (data.rateTo / capacity).toFixed(1);
const p99Claim = p99Pre.toFixed(0) === p99Post.toFixed(0)
  ? `holds at ${p99Post.toFixed(0)} ms`
  : `moves ${p99Pre.toFixed(0)} to ${p99Post.toFixed(0)} ms`;
const title = `A ${overload}x overload is refused, not queued: served p99 ${p99Claim}`;

const W = FRAME.width;
const H = 1080;

// ---- top panel: rates ----
const peak = Math.max(...buckets.map((b) => rate(b.offered)));
const rates = new Plot(
  { width: W, height: H, pad: { top: 92, right: 76, bottom: H - 500, left: 92 } },
  { label: "", min: buckets[0].s, max: buckets[buckets.length - 1].s + win },
  {
    label: "requests per second",
    min: 0,
    max: Math.ceil((peak * 1.06) / 100) * 100,
    format: (v) => String(v),
  },
);

const area = (lower: (b: Bucket) => number, upper: (b: Bucket) => number, colour: string) => {
  const up = buckets.map((b) =>
    `${rates.px(mid(b)).toFixed(1)},${rates.py(rate(upper(b))).toFixed(1)}`
  );
  const down = [...buckets].reverse().map((b) =>
    `${rates.px(mid(b)).toFixed(1)},${rates.py(rate(lower(b))).toFixed(1)}`
  );
  return `<polygon points="${up.join(" ")} ${down.join(" ")}" ` +
    `fill="${colour}" fill-opacity="0.55" stroke="none"/>`;
};

const body: string[] = [
  chrome(rates, true),
  area(() => 0, (b) => b.ok, SERIES[0]),
  area((b) => b.ok, (b) => b.ok + b.shed, SERIES[1]),
];

// The served p99, on its own right-hand scale so 50 ms is legible against
// a thousand rps.
const latMax = Math.ceil(Math.max(...buckets.map((b) => b.p99 ?? 0)) / 25) * 25;
const latY = (v: number) => rates.y0 - (v / latMax) * (rates.y0 - rates.y1);
body.push(
  `<path d="${
    buckets.filter((b) => b.p99 !== null).map((b, i) =>
      `${i ? "L" : "M"}${rates.px(mid(b)).toFixed(1)},${latY(b.p99!).toFixed(1)}`
    ).join("")
  }" fill="none" stroke="${SERIES[2]}" stroke-width="2"/>`,
);
for (let v = 0; v <= latMax; v += 25) {
  body.push(
    `<text x="${rates.x1 + 9}" y="${(latY(v) + 4).toFixed(1)}" ` +
      `font-size="11" fill="${SERIES[2]}">${v}</text>`,
  );
}
body.push(
  `<text x="${rates.x1 + 44}" y="${((rates.y0 + rates.y1) / 2).toFixed(1)}" ` +
    `text-anchor="middle" font-size="12" fill="${SERIES[2]}" ` +
    `transform="rotate(90 ${rates.x1 + 44} ${((rates.y0 + rates.y1) / 2).toFixed(1)})">` +
    `served p99 (ms)</text>`,
);
rates.event(cross.s, `offered = capacity (${capacity} rps)`);
body.push(
  ...rates.parts,
  `<text x="${rates.x0 + 12}" y="${rates.y1 + 22}" font-size="12" ` +
    `font-weight="600" fill="${THEME.ink}">past the crossing the node ` +
    `admits ${admitted.toFixed(0)} rps against a theoretical ` +
    `${capacity.toFixed(0)}</text>`,
  legend(
    [
      { name: "admitted (200)", colour: SERIES[0] },
      { name: "shed (503)", colour: SERIES[1] },
      { name: "served p99, right scale", colour: SERIES[2] },
    ],
    rates.x0 + 12,
    rates.y1 + 44,
  ),
);

// ---- bottom panel: the ledger ----
const cum = new Plot(
  { width: W, height: H, pad: { top: 572, right: 76, bottom: H - 900, left: 92 } },
  {
    label: "time (s)",
    min: buckets[0].s,
    max: buckets[buckets.length - 1].s + win,
  },
  {
    label: "requests, cumulative",
    min: 0,
    max: Math.ceil((totals.offered * 1.06) / 50_000) * 50_000,
    format: (v) => `${(v / 1000).toFixed(0)}k`,
  },
);
const series = (pick: (b: Bucket) => number): [number, number][] => {
  let run = 0;
  return buckets.map((b) => [b.s + win, run += pick(b)]);
};
body.push(chrome(cum));
cum.line([[buckets[0].s, 0], ...series((b) => b.offered)], THEME.ink, 2, "5 4");
cum.line([[buckets[0].s, 0], ...series((b) => b.ok)], SERIES[0]);
cum.line([[buckets[0].s, 0], ...series((b) => b.shed)], SERIES[1]);
body.push(
  ...cum.parts,
  `<text x="${cum.x0 + 12}" y="${cum.y1 + 22}" font-size="12" ` +
    `font-weight="600" fill="${THEME.ink}">` +
    `${totals.offered.toLocaleString("en-US")} generated = ` +
    `${totals.ok.toLocaleString("en-US")} served + ` +
    `${totals.shed.toLocaleString("en-US")} shed, ` +
    `${totals.other} unaccounted for</text>`,
  legend(
    [
      { name: "generated by the driver", colour: THEME.ink, dash: true },
      { name: "served (200)", colour: SERIES[0] },
      { name: "shed (503) — the gap between the two above", colour: SERIES[1] },
    ],
    cum.x0 + 12,
    cum.y1 + 44,
  ),
);

const cpuName = data.host.cpu.replace(/ Processor$/, "")
  .replace("EPYC-Genoa", "EPYC-Genoa (Zen 4)");

await Deno.writeTextFile(
  output,
  document({ width: W, height: H, pad: FRAME.pad }, {
    title,
    subtitle: `Offered load ramps ${data.rateFrom} to ${data.rateTo} rps ` +
      `over ${data.durS / 60} minutes against a node that can hold ` +
      `${data.maxRequests} requests of ${data.ms} ms each`,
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
        `counts in ${win} s windows, thousands of requests per point; ` +
        `served means a 200 with the expected body`,
      ],
    ],
  }, body.join("")),
);
console.error(`wrote ${output}`);
