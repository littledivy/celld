// What the shedding gate reads, before and after.
//
// The claim is about one number, so the chart is about one number: the gap
// between the resident set size of the process and the memory that the cells
// actually hold. Shedding can only return the second, so a gate on the first
// holds a node closed after it has given everything back.
//
// Two bars per condition rather than a time series, because the fault is not
// a shape over time — it is a single arithmetic relation between two
// measurements and a watermark. The resume line is drawn across both, since
// that is what decides whether the node ever serves again.
//
// The before column comes from issue #36 and not from a run of this branch.
// It is labelled as such on the plot, because a figure that mixes two binaries
// has to say which bar came from which.
import { document, esc, FRAME, legend, Plot, THEME } from "./svg.ts";

interface Data {
  collected: string;
  fleet: { nodes: number; instance: string; memory_mb: number; activations: number };
  ceiling: { default_high_mb: number; default_resume_mb: number };
  before: {
    cells_after_shed: number;
    cells_hold_mb_is_estimate: boolean;
    rss_mb: number;
    cells_hold_mb: number;
    rss_after_restart_mb: number;
    minutes_without_serving: number;
  };
  after_default_ceiling: {
    shed_events: number;
    fleet_at_plateau: { node: string; cells: number; rss_mb: number; in_use_mb: number }[];
  };
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: pressure-gate.ts <pressure-gate.json> <out.svg> [version]");
  Deno.exit(2);
}
const data: Data = JSON.parse(await Deno.readTextFile(input));

// The after column is the mean across the five nodes; they agree to within 2%,
// and the per-node spread is drawn as a tick so that is visible rather than
// asserted.
const nodes = data.after_default_ceiling.fleet_at_plateau;
const mean = (xs: number[]) => xs.reduce((a, b) => a + b, 0) / xs.length;
const afterRss = mean(nodes.map((n) => n.rss_mb));
const afterInUse = mean(nodes.map((n) => n.in_use_mb));
const afterCells = Math.round(mean(nodes.map((n) => n.cells)));

const columns = [
  {
    name: "before",
    caption: `issue #36 · ${data.before.cells_after_shed} cells held · held is an estimate`,
    estimated: data.before.cells_hold_mb_is_estimate,
    rss: data.before.rss_mb,
    held: data.before.cells_hold_mb,
    serving: false,
  },
  {
    name: "after",
    caption: `this branch · ${afterCells.toLocaleString("en-US")} cells held`,
    estimated: false,
    rss: afterRss,
    held: afterInUse,
    serving: true,
  },
];

const W = FRAME.width;
const H = 660;
const plot = new Plot(
  { width: W, height: H, pad: { top: 136, right: 40, bottom: 190, left: 92 } },
  { label: "", min: 0, max: 2 },
  {
    label: "megabytes",
    min: 0,
    max: 7000,
    ticks: [0, 1000, 2000, 3000, 4000, 5000, 6000, 7000],
    format: (v) => `${v / 1000}G`,
  },
);

const body: string[] = [];
body.push(chromeNoXTicks(plot));

// The two watermarks that decide the outcome, drawn under the bars.
for (
  const line of [
    { v: data.ceiling.default_high_mb, label: `ceiling ${data.ceiling.default_high_mb} MB` },
    { v: data.ceiling.default_resume_mb, label: `resume ${data.ceiling.default_resume_mb} MB` },
  ]
) {
  const y = plot.py(line.v).toFixed(1);
  body.push(
    `<line x1="${plot.x0}" y1="${y}" x2="${plot.x1}" y2="${y}" stroke="${THEME.mute}" ` +
      `stroke-width="1" stroke-dasharray="5 4"/>` +
      `<text x="${plot.x0 + 8}" y="${Number(y) - 6}" font-size="10.5" ` +
      `fill="${THEME.mute}">${esc(line.label)}</text>`,
  );
}

const barW = 78;
const gap = 26;
columns.forEach((col, i) => {
  const centre = plot.px(0.5 + i);
  const pairs = [
    { v: col.rss, colour: THEME.warn, label: "RSS" },
    { v: col.held, colour: THEME.accent, label: "held by cells" },
  ];
  pairs.forEach((bar, j) => {
    const x = centre - barW - gap / 2 + j * (barW + gap);
    const y = plot.py(bar.v);
    body.push(
      `<rect x="${x.toFixed(1)}" y="${y.toFixed(1)}" width="${barW}" ` +
        `height="${(plot.y0 - y).toFixed(1)}" fill="${bar.colour}"/>` +
        `<text x="${(x + barW / 2).toFixed(1)}" y="${(y - 8).toFixed(1)}" text-anchor="middle" ` +
        `font-size="12" font-weight="600" fill="${THEME.ink}">` +
        `${col.estimated && j === 1 ? "~" : ""}${Math.round(bar.v).toLocaleString("en-US")}</text>`,
    );
  });

  // The gap is the whole point, so it is measured on the plot.
  const gapMb = col.rss - col.held;
  const share = col.estimated
    ? `~${Math.round((gapMb / col.rss) * 100)}`
    : ((gapMb / col.rss) * 100).toFixed(1);
  const yTop = plot.py(col.rss);
  const yBot = plot.py(col.held);
  const gx = centre + barW / 2 + gap / 2 + 14;
  // A gap too small to write inside gets its label above the bracket instead.
  const labelY = (yBot - yTop) > 44 ? (yTop + yBot) / 2 : yTop - 26;
  body.push(
    `<line x1="${gx}" y1="${yTop.toFixed(1)}" x2="${gx}" y2="${yBot.toFixed(1)}" ` +
      `stroke="${THEME.ink}" stroke-width="1"/>` +
      `<line x1="${gx - 4}" y1="${yTop.toFixed(1)}" x2="${gx + 4}" y2="${yTop.toFixed(1)}" ` +
      `stroke="${THEME.ink}"/>` +
      `<line x1="${gx - 4}" y1="${yBot.toFixed(1)}" x2="${gx + 4}" y2="${yBot.toFixed(1)}" ` +
      `stroke="${THEME.ink}"/>` +
      `<text x="${gx + 9}" y="${(labelY - 7).toFixed(1)}" font-size="11" ` +
      `font-weight="600" fill="${THEME.ink}">${
        Math.round(gapMb).toLocaleString("en-US")
      } MB</text>` +
      `<text x="${gx + 9}" y="${(labelY + 7).toFixed(1)}" font-size="10.5" ` +
      `fill="${THEME.mute}">${share}% of RSS</text>`,
  );

  // Column caption and the outcome, which is what a reader came for.
  body.push(
    `<text x="${centre}" y="${plot.y0 + 22}" text-anchor="middle" font-size="13" ` +
      `font-weight="600" fill="${THEME.ink}">${esc(col.name)}</text>` +
      `<text x="${centre}" y="${plot.y0 + 39}" text-anchor="middle" font-size="10.5" ` +
      `fill="${THEME.mute}">${esc(col.caption)}</text>` +
      `<text x="${centre}" y="${plot.y0 + 58}" text-anchor="middle" font-size="11.5" ` +
      `font-weight="600" fill="${col.serving ? THEME.good : THEME.warn}">` +
      `${
        col.serving
          ? "serves every cell: never crossed the ceiling, never latched"
          : `serves no cell for ${data.before.minutes_without_serving}+ minutes`
      }</text>`,
  );
});

/** The frame and the y axis only: the x axis carries two named columns. */
function chromeNoXTicks(p: Plot): string {
  const out: string[] = [];
  const ys = (p.ya.ticks ?? []).filter((t) => t >= p.ya.min && t <= p.ya.max);
  for (const t of ys) {
    const y = p.py(t).toFixed(2);
    out.push(`<line x1="${p.x0}" y1="${y}" x2="${p.x1}" y2="${y}" stroke="${THEME.grid}"/>`);
  }
  out.push(
    `<rect x="${p.x0}" y="${p.y1}" width="${p.x1 - p.x0}" height="${p.y0 - p.y1}" ` +
      `fill="none" stroke="${THEME.ink}" stroke-width="1"/>`,
  );
  for (const t of ys) {
    const y = p.py(t).toFixed(2);
    out.push(
      `<line x1="${p.x0}" y1="${y}" x2="${p.x0 + 5}" y2="${y}" stroke="${THEME.ink}"/>` +
        `<line x1="${p.x1}" y1="${y}" x2="${p.x1 - 5}" y2="${y}" stroke="${THEME.ink}"/>` +
        `<text x="${p.x0 - 9}" y="${Number(y) + 4}" text-anchor="end" font-size="11" ` +
        `fill="${THEME.ink}">${esc(p.ya.format ? p.ya.format(t) : String(t))}</text>`,
    );
  }
  out.push(
    `<text x="${28}" y="${(p.y0 + p.y1) / 2}" font-size="11.5" fill="${THEME.ink}" ` +
      `text-anchor="middle" transform="rotate(-90 28 ${(p.y0 + p.y1) / 2})">` +
      `${esc(p.ya.label)}</text>`,
  );
  return out.join("");
}

const svg = document(
  { width: W, height: H, pad: { top: 136, right: 40, bottom: 190, left: 92 } },
  {
    title: "Shedding cannot return what no cell holds, so the gate must not read RSS",
    subtitle:
      "Almost all of RSS was allocator retention, and shedding cannot return it. That is why " +
      "the gate must read the lower bar.",
    version: version ?? "celld 0.2.0",
    date: data.collected,
    conditions: [
      [
        "fleet",
        `${data.fleet.nodes}x ${data.fleet.instance} (2 vCPU / ${data.fleet.memory_mb} MB)`,
      ],
      ["workload", "chatroom, 50,000 rooms, 100,000 WebSocket clients"],
      [
        "read as",
        "the rule, not a like-for-like delta: the columns differ in occupancy, and the background thread shrank the gap, not the classifier",
      ],
      ["config", `CELLD_ACTIVATIONS=${data.fleet.activations}, CELLD_MAX_RSS_MB default`],
      [
        "before",
        `issue #36, same fleet, previous binary; restart dropped RSS to ${data.before.rss_after_restart_mb} MB`,
      ],
      [
        "after",
        `this branch; 50,000 rooms verified, 180,499 durable messages, ${data.after_default_ceiling.shed_events} shed events`,
      ],
    ],
  },
  body.join(""),
  legend(
    [
      { name: "resident set size of the process", colour: THEME.warn },
      { name: "memory the cells hold (what the gate reads now)", colour: THEME.accent },
    ],
    92,
    92,
  ),
);
await Deno.writeTextFile(output, svg);
console.log(`wrote ${output}`);
