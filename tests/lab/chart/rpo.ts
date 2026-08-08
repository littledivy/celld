// The ack ledger. One column per cell: green where the surviving high-water
// sequence is at least what celld acknowledged, red where it is not.
//
// The chart being boring is the point — a single red column would be a lost
// acknowledged write, and there is nowhere for one to hide.
import { document, esc, FRAME, legend, THEME } from "./svg.ts";

interface Rpo {
  collected: string;
  victim: string;
  nodes: string[];
  attempted: number;
  refused: number;
  ackedCells: number;
  lostCells: number;
  survivors: Record<string, { acked: number; found: number }>;
}

const [input, output, version] = Deno.args;
if (!input || !output) {
  console.error("usage: rpo.ts <rpo.json> <out.svg> [version]");
  Deno.exit(2);
}
const d: Rpo = JSON.parse(await Deno.readTextFile(input));
const cells = Object.entries(d.survivors).sort((a, b) =>
  Number(a[0].split("-")[1]) - Number(b[0].split("-")[1])
);

const W = FRAME.width;
const H = 560;
const x0 = 92, x1 = W - 40, top = 150;
const rowH = 46, gap = 26;
const colW = (x1 - x0) / cells.length;

const row = (y: number, label: string, ok: (v: { acked: number; found: number }) => boolean) =>
  `<text x="${x0}" y="${y - 8}" font-size="11" fill="${THEME.mute}">${esc(label)}</text>` +
  cells.map(([, v], i) =>
    `<rect x="${(x0 + i * colW).toFixed(2)}" y="${y}" width="${
      Math.max(colW - 0.5, 0.5).toFixed(2)
    }" ` +
    `height="${rowH}" fill="${ok(v) ? THEME.good : THEME.warn}"/>`
  ).join("") +
  `<rect x="${x0}" y="${y}" width="${x1 - x0}" height="${rowH}" fill="none" ` +
  `stroke="${THEME.ink}" stroke-width="1"/>`;

const body = row(top, `acknowledged by celld (${d.ackedCells} cells)`, () => true) +
  row(top + rowH + gap, "still present after the owner was killed", (v) => v.found >= v.acked) +
  `<text x="${x0}" y="${top + 2 * rowH + gap + 34}" font-size="15" font-weight="600" ` +
  `fill="${THEME.ink}">${d.lostCells} of ${d.ackedCells} acknowledged writes lost</text>` +
  `<text x="${x0}" y="${top + 2 * rowH + gap + 54}" font-size="11" fill="${THEME.mute}">` +
  `${d.attempted.toLocaleString("en-US")} writes attempted; ${d.refused} were refused or timed ` +
  `out and are not counted — celld never acknowledged them</text>`;

await Deno.writeTextFile(
  output,
  document(
    { width: W, height: H, pad: FRAME.pad },
    {
      title: `${d.lostCells} acknowledged writes lost when the owner was killed`,
      subtitle:
        "Every column is a cell. A 200 on a write means the output gate proved the row replicated first",
      version: version ?? "celld 0.2",
      date: d.collected.slice(0, 10),
      conditions: [
        ["fleet", `${d.nodes.length} Vultr nodes, 4 cores each, one region`],
        ["fault", `pkill -9 celld on ${d.victim} mid-write, no warning and no drain`],
        ["counted", "only writes celld answered 200 to; refused and timed-out writes are excluded"],
        ["verify", "each cell re-read through a surviving node after ownership settled"],
      ],
    },
    body,
    legend(
      [
        { name: "acked write survived", colour: THEME.good },
        { name: "acked write lost", colour: THEME.warn },
      ],
      x0,
      top + 2 * rowH + gap + 78,
    ),
  ),
);
console.error(`wrote ${output}`);
