// The Cells marketing page, authored in React and rendered to static HTML at
// build time (prerender.ts). No client-side React — the only shipped script is
// src/enhance.js (copy button + chart tooltip), pure progressive enhancement.
//
// Structure follows the pitch: the hero datasheet (cheaper), how it works,
// reliability, and the open standalone path.
import type { ReactNode } from "react";

const DOCS = "/docs";
const GITHUB = "https://github.com/denoland/celld";

function Section(
  { id, title, children }: { id?: string; title: string; children: ReactNode },
) {
  return (
    <section id={id}>
      <div className="wrap">
        <div className="shead">
          <h2 className="stitle">{title}</h2>
        </div>
        {children}
      </div>
    </section>
  );
}

function GithubMark() {
  return (
    <svg
      className="btn-mark"
      viewBox="0 0 16 16"
      width="16"
      height="16"
      aria-hidden="true"
    >
      <path
        fill="currentColor"
        d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0016 8c0-4.42-3.58-8-8-8z"
      />
    </svg>
  );
}

function Copy() {
  return (
    <button className="copy mono" type="button" data-done="0">
      COPY
    </button>
  );
}

function QuickStart() {
  return (
    <div className="quickstart">
      <div className="quickstart-kicker mono">INSTALL CELLD</div>
      <div className="install">
        <code>
          <span className="p">$</span> curl <span className="a">-fsSL</span>
          {" "}
          celld.dev/install.sh <span className="p">|</span> sh
        </code>
        <Copy />
      </div>
      <div className="install-or mono">or pull the container</div>
      <div className="install">
        <code>
          <span className="p">$</span> docker pull{" "}
          <span className="a">ghcr.io/denoland/celld</span>
        </code>
        <Copy />
      </div>
    </div>
  );
}

// A deliberately cheerful reminder that the complete engine costs nothing.
const burst = (n: number, outer: number, inner: number) =>
  Array.from({ length: n * 2 }, (_, i) => {
    const angle = i / (n * 2) * Math.PI * 2 - Math.PI / 2;
    const radius = i % 2 ? inner : outer;
    return `${(50 + radius * Math.cos(angle)).toFixed(1)},${
      (50 + radius * Math.sin(angle)).toFixed(1)
    }`;
  }).join(" ");

function Sticker() {
  return (
    <svg className="sticker" viewBox="0 0 100 100" aria-label="You're welcome">
      <polygon points={burst(22, 50, 42)} />
      <text x="50" y="46">YOU'RE</text>
      <text x="50" y="60">WELCOME</text>
    </svg>
  );
}

// Boundary schematic. Everything on the data path — nodes dense with cells,
// the bucket, request and response — sits inside one solid boundary marked
// YOURS. Hand-laid twice, landscape and portrait, swapped by CSS at 640px so
// phones get a readable drawing instead of a scaled-down or sideways-scrolling
// one.
const SCH_ALT =
  "Schematic. A boundary labelled 'your infrastructure' contains a stack of " +
  "celld nodes, each dense with hundreds of live cells, and your S3 bucket, " +
  "which records who owns each cell and holds cell state as SQLite plus tens " +
  "of thousands of hibernated cells. Requests and responses enter and leave " +
  "only through this boundary.";

// Cell-grid pitch. Grid origins stay multiples of 8 so the shared <pattern>
// tiles align with each grid's edge.
const CELL = 8;

// One pitch for both grids — a hibernated cell is the same cell, just hollow.
// The bucket holds more of them because it is wider and taller, not because
// they are drawn smaller.
function Grid({ v, x, y, cols, rows, idle }: {
  v: string;
  x: number;
  y: number;
  cols: number;
  rows: number;
  idle?: boolean;
}) {
  const pad = idle ? 1 : 0; // room for the hollow cell's stroke
  return (
    <rect
      fill={`url(#${idle ? "hib" : "live"}-${v})`}
      x={x}
      y={y}
      width={cols * CELL - 2.5 + pad}
      height={rows * CELL - 2.5 + pad}
    />
  );
}

function SchDefs({ v }: { v: string }) {
  return (
    <defs>
      {
        /* auto-start-reverse so a two-way wire gets a head at each end
          rather than a head and a forward-pointing barb */
      }
      <marker
        id={`ah-${v}`}
        markerWidth="9"
        markerHeight="9"
        refX="6.5"
        refY="3"
        orient="auto-start-reverse"
      >
        <path className="ah-f" d="M0,0 L6.5,3 L0,6 Z" />
      </marker>
      <marker
        id={`ahg-${v}`}
        markerWidth="9"
        markerHeight="9"
        refX="6.5"
        refY="3"
        orient="auto"
      >
        <path className="ah-g" d="M0,0 L6.5,3 L0,6 Z" />
      </marker>
      <pattern
        id={`live-${v}`}
        width={CELL}
        height={CELL}
        patternUnits="userSpaceOnUse"
      >
        <rect className="sch-dot" width="5.5" height="5.5" rx="1.2" />
      </pattern>
      <pattern
        id={`hib-${v}`}
        width={CELL}
        height={CELL}
        patternUnits="userSpaceOnUse"
      >
        <rect
          className="sch-dot idle"
          x=".4"
          y=".4"
          width="5.5"
          height="5.5"
          rx="1.2"
        />
      </pattern>
    </defs>
  );
}

// The nodes are one card with more cards stacked behind it: the fleet is
// however many you run, so every wire in the drawing lands on the stack
// rather than singling one node out.
function SchNodes({ v, x, y, w, cols, rows, dx, dy }: {
  v: string;
  x: number;
  y: number;
  w: number;
  cols: number;
  rows: number;
  dx: number;
  dy: number;
}) {
  const gx = x + 20, gy = y + 40; // gx, gy multiples of 8
  const h = rows * CELL + 64;
  return (
    <g>
      {[2, 1].map((i) => (
        <rect
          key={i}
          className={`sch-box b${i}`}
          x={x + dx * i}
          y={y + dy * i}
          width={w}
          height={h}
          rx="6"
        />
      ))}
      <rect className="sch-box" x={x} y={y} width={w} height={h} rx="6" />
      <text className="sch-lbl" x={gx} y={y + 24}>celld — node</text>
      <Grid v={v} x={gx} y={gy} cols={cols} rows={rows} />
      <text className="sch-sub" x={gx} y={gy + rows * CELL + 14}>
        each cell is one sqlite database
      </text>
    </g>
  );
}

function SchBucket({ v, x, y, w, cols, rows }: {
  v: string;
  x: number;
  y: number;
  w: number;
  cols: number;
  rows: number;
}) {
  const cx = x + w / 2;
  const gx = x + 20, gy = y + 88; // both must land on multiples of 8, or the
  //                                 pattern slices the outer row of cells
  return (
    <g>
      <rect
        className="sch-bucket"
        x={x}
        y={y}
        width={w}
        height={rows * CELL + 118}
        rx="8"
      />
      <text className="sch-lbl" x={cx} y={y + 28} textAnchor="middle">
        YOUR S3 BUCKET
      </text>
      <text className="sch-sub" x={cx} y={y + 52} textAnchor="middle">
        who owns each cell
      </text>
      <text className="sch-sub" x={cx} y={y + 70} textAnchor="middle">
        cell state · SQLite
      </text>
      <Grid v={v} x={gx} y={gy} cols={cols} rows={rows} idle />
      <text
        className="sch-sub"
        x={cx}
        y={gy + rows * CELL + 16}
        textAnchor="middle"
      >
        10,000s of hibernated cells
      </text>
    </g>
  );
}

function SchLandscape() {
  return (
    <svg
      className="sch-l"
      viewBox="0 0 880 358"
      role="img"
      aria-label={SCH_ALT}
    >
      <SchDefs v="l" />
      <rect
        className="sch-yours"
        x="14"
        y="46"
        width="852"
        height="296"
        rx="10"
      />
      <text className="sch-lbl" x="30" y="72">YOUR INFRASTRUCTURE</text>
      <line
        className="sch-wire hot"
        x1="594"
        y1="6"
        x2="594"
        y2="158"
        markerEnd="url(#ahg-l)"
      />
      <line
        className="sch-wire hot"
        x1="706"
        y1="160"
        x2="706"
        y2="8"
        markerEnd="url(#ahg-l)"
      />
      <text className="sch-wlbl" x="606" y="26">requests</text>
      <text className="sch-wlbl" x="718" y="26">responses</text>
      <SchBucket v="l" x={70} y={112} w={280} cols={30} rows={10} />
      {
        /* the stack recedes down-left, leaving the top edge clear for traffic
          and request/response lines */
      }
      <SchNodes
        v="l"
        x={538}
        y={160}
        w={252}
        cols={27}
        rows={5}
        dx={-11}
        dy={11}
      />
      <line
        className="sch-wire"
        x1="350"
        y1="212"
        x2="516"
        y2="212"
        markerStart="url(#ah-l)"
        markerEnd="url(#ah-l)"
      />
      <text className="sch-wlbl" x="433" y="202" textAnchor="middle">
        Litestream
      </text>
    </svg>
  );
}

function SchPortrait() {
  return (
    <svg
      className="sch-p"
      viewBox="0 0 420 330"
      role="img"
      aria-label={SCH_ALT}
    >
      <SchDefs v="p" />
      <rect
        className="sch-yours"
        x="10"
        y="34"
        width="400"
        height="288"
        rx="10"
      />
      <text className="sch-lbl" x="24" y="58">
        YOUR INFRASTRUCTURE
      </text>
      {
        /* Traffic lands directly on the fleet; state flows to the bucket
          below. Both wires sit in the right half so neither crosses the
          left-aligned boundary label. */
      }
      <line
        className="sch-wire hot"
        x1="230"
        y1="26"
        x2="230"
        y2="84"
        markerEnd="url(#ahg-p)"
      />
      <line
        className="sch-wire hot"
        x1="340"
        y1="86"
        x2="340"
        y2="32"
        markerEnd="url(#ahg-p)"
      />
      <text className="sch-wlbl" x="230" y="14" textAnchor="middle">
        requests
      </text>
      <text className="sch-wlbl" x="340" y="14" textAnchor="middle">
        responses
      </text>
      {/* A short stack reads as a fleet without introducing another flow. */}
      <SchNodes
        v="p"
        x={30}
        y={86}
        w={360}
        cols={40}
        rows={3}
        dx={8}
        dy={8}
      />
      <line
        className="sch-wire"
        x1="210"
        y1="180"
        x2="210"
        y2="204"
        markerStart="url(#ah-p)"
        markerEnd="url(#ah-p)"
      />
      <text className="sch-wlbl" x="222" y="196">
        Litestream
      </text>
      <rect
        className="sch-bucket"
        x="30"
        y="208"
        width="360"
        height="102"
        rx="8"
      />
      <text className="sch-lbl" x="210" y="232" textAnchor="middle">
        YOUR S3 BUCKET
      </text>
      <text className="sch-sub" x="210" y="252" textAnchor="middle">
        ownership lease · SQLite + LTX
      </text>
      <Grid v="p" x={50} y={264} cols={40} rows={3} idle />
      <text className="sch-sub" x="210" y="304" textAnchor="middle">
        10,000s of hibernated cells
      </text>
    </svg>
  );
}

function BlockDiagram() {
  return (
    <div className="sch">
      <div className="dscroll">
        <SchLandscape />
        <SchPortrait />
      </div>
    </div>
  );
}

// ---- data ---------------------------------------------------------------
// Datasheet cost plot: monthly $ vs RESIDENT fleet size, both log, one cell to
// 100k. Idle cells hibernate for ~nothing — including alarm-bearing ones,
// which hibernate behind durable wake entries and cost the fleet one O(due)
// LIST per waker tick plus a lease GET per node (wiki/alarms.md) — so the
// only axis that matters is how many are resident at once. DO bills each
// resident cell 128 MB × wall-clock (~$4.15/mo) with a small free tier; Cells
// pays for boxes (~1 per cellsPerBox) plus bucket coordination. Left of the
// crossover DO's free tier is cheaper (we say so); past it Cells pulls away.
// X spans 5 decades, Y spans 6; the plot is drawn slightly wide of square so the
// hero's two columns end up near the same height.
const CH = { L: 66, T: 14, W: 420, H: 398, VBW: 500, VBH: 450 };
// 0.1 .. 100k resident cells (6 decades); the left decade holds the
// paid-plan floor and its "free plan fits here" data point
const clx = (n: number) => CH.L + (Math.log10(n) + 1) / 6 * CH.W;
const cly = (c: number) => CH.T + CH.H * (1 - Math.log10(c) / 6); // $1 .. $1M
const DECADES: [number, string][] = [
  [0.1, "0.1"],
  [1, "1"],
  [10, "10"],
  [100, "100"],
  [1000, "1k"],
  [10000, "10k"],
  [100000, "100k"],
];
const YDEC: [number, string][] = [
  [1, "$1"],
  [10, "$10"],
  [100, "$100"],
  [1000, "$1k"],
  [10000, "$10k"],
  [100000, "$100k"],
  [1000000, "$1M"],
];
const xminor: number[] = [];
for (const e of [-1, 0, 1, 2, 3, 4]) {
  for (let m = 2; m <= 9; m++) xminor.push(m * 10 ** e);
}
const yminor: number[] = [];
for (const e of [0, 1, 2, 3, 4, 5]) {
  for (let m = 2; m <= 9; m++) yminor.push(m * 10 ** e);
}

// ── Single source of truth ──────────────────────────────────────────────
// State what we've measured (or will soon); derive the rest. Flip a number here
// and the chart, spec table, pricing and copy all move together.
const SPEC = {
  rssMB: 4, //          MEASURED per active cell: 3.7 MB settled, 4.2 MB at a
  //                    replication peak, linear to 1,000 cells
  //                    (wiki/p0/REMEASURE-2026-07-29.md, ry 2026-07-29)
  boxRamGB: 8, //       reference node (spec-sheet density basis)
  residentCellsPerNode: 1000, // the largest fleet the density slope was actually
  //                         MEASURED at (linear to 1,000; ~4 GB of 8 used).
  //                         Same trivial-idle-cell condition the rest of the
  //                         model assumes. ~1,620 is the extrapolated ceiling
  //                         and is deliberately not monetized: the remainder is
  //                         churn, activation, file cache, and CPU headroom.
  boxUSD: 48, //        $/mo, DigitalOcean basic 4 vCPU / 8 GB, us-east on-demand
  //                    list (2026-07; Vultr $40, Lightsail $44, GCP e2 $49 —
  //                    same ballpark). The chart adds whole nodes in steps; it
  //                    does not pretend capacity is divisible.
  // DO's published tariff, entered as-is (raw/do-docs platform__pricing.md):
  // Workers Free: $0, duration capped at 13k GB-s/day ≈ 1.2 always-resident
  // cells; Workers Paid: $5/mo including 400k GB-s/mo ≈ 1.2 cells, then
  // $12.50/M GB-s ≈ $4.15 per resident cell-month.
  doPerCellMo: 4.15, //  marginal duration price at 128 MB × wall-clock
  doFreeCellMo: 1.2, //  free-plan cap AND paid-plan included, both ≈ 1.2
  doPlanUSD: 5, //       Workers Paid subscription
  // MEASURED, p0/RUNTIME-PERF.md 2026-07-23 — hello worker, bombardier -c20 -d12s,
  // single cell / single JS thread, all 2xx.
  rps: 90357,
  p50ms: 0.21,
  p99ms: 0.5,
  // MEASURED, p0/RESULTS.md — G0.6 wake (isolate+context+script, excludes SQLite
  // open and LTX restore).
  wakeMs: 1.28,
  binaryMB: 21, //      single static celld binary
  restoreS: 1.0,
  casMs: 6,
  failoverS: 32,
  // S3 Standard list, us-east-1 (wiki/idle-economics.md). Storage + the per-node
  // lease renewal are the only bucket costs that scale with the fleet; per-write
  // request cost is workload-driven and deliberately not modelled here.
  s3StorageGBmo: 0.023, // $/GB-mo
  s3PutPer1k: 0.005, //   $/1,000 PUT (class A; LIST prices the same)
  s3GetPer1k: 0.0004, //  $/1,000 GET
  cellStateMB: 5, //      assumed avg SQLite+LTX per resident cell in the bucket
  leaseSecs: 30, //       per-node lease renewal cadence (1 conditional PUT each)
  wakerTickSecs: 60, //   alarm waker cadence: 1 O(due) LIST/fleet + 1 GET/node
};
const cellsPerBox = SPEC.residentCellsPerNode;
const nodeCount = (n: number) => Math.max(1, Math.ceil(n / cellsPerBox));

// Per-node lease: one conditional PUT every leaseSecs (wiki: ≈ $0.43/node-mo).
const SEC_MO = 2_592_000; // 30-day month, seconds
const leasePerNodeUSD = SEC_MO / SPEC.leaseSecs / 1000 * SPEC.s3PutPer1k;
// Alarm waker (wiki/alarms.md): one O(due) LIST per fleet per tick, plus one
// waker-lease GET per node per tick. Fleet-constant + per-node pennies.
const wakerFleetUSD = SEC_MO / SPEC.wakerTickSecs / 1000 * SPEC.s3PutPer1k;
const wakerPerNodeUSD = SEC_MO / SPEC.wakerTickSecs / 1000 * SPEC.s3GetPer1k;
// n = resident cells — the only ones you pay for (idle cells hibernate ~free).
// DO, on the paid plan: the $5/mo subscription plus marginal duration beyond
// the ~1.2 resident cells it includes. (The free plan covers ~1 resident
// cell at $0 — stated in the caption; a log axis cannot draw zero.)
const DOc = (n: number) =>
  SPEC.doPlanUSD + Math.max(0, n - SPEC.doFreeCellMo) * SPEC.doPerCellMo;
// Cells self-hosted: whole 8 GB nodes (≥1, 1,000 residents each) + the S3 costs
// that scale with the fleet — bucket storage, the per-node lease, and the
// alarm-waker coordination (fleet-flat LIST + per-node GET). This is the base
// cost before application traffic; workload can require more compute and bucket
// operations.
const boxCost = (n: number) =>
  nodeCount(n) *
    (SPEC.boxUSD + leasePerNodeUSD + wakerPerNodeUSD) +
  wakerFleetUSD +
  n * SPEC.cellStateMB / 1024 * SPEC.s3StorageGBmo;
const CEc = (n: number) => boxCost(n); // Cells base infrastructure
const CEm = CEc; // published Cells total
const poly = (pts: [number, number][]) =>
  pts.map(([n, c]) => `${clx(n).toFixed(1)},${cly(c).toFixed(1)}`).join(" ");
const commas = (x: number) =>
  Math.round(x).toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
const money = (x: number) => "$" + commas(x);
// inventory rows need cents: the waker is real but small, and hiding it as $0
// would defeat the point of itemizing it
const moneyFine = (x: number) =>
  x >= 100 ? money(x) : "$" + (x >= 10 ? x.toFixed(1) : x.toFixed(2));
const cellsPerBoxLabel = commas(Math.round(cellsPerBox / 100) * 100);
const sampleLine = (f: (n: number) => number): [number, number][] => {
  const pts: [number, number][] = [];
  for (let i = 0; i <= 100; i++) {
    const n = 10 ** (i / 100 * 6 - 1);
    pts.push([n, f(n)]);
  }
  return pts;
};
// Preserve every whole-node jump. Logarithmic samples alone would round the
// 1,000-cell boundaries into a misleading smooth diagonal.
const sampleNodeSteps = (f: (n: number) => number): [number, number][] => {
  const pts = sampleLine(f);
  for (
    let boundary = cellsPerBox;
    boundary < 100_000;
    boundary += cellsPerBox
  ) {
    pts.push([boundary, f(boundary)]);
    const after = boundary * (1 + 1e-6);
    pts.push([after, f(after)]);
  }
  return pts.sort((a, b) => a[0] - b[0]);
};
// On-screen angle (deg) of a cost line at n, from two nearby points — so a curve
// label can be rotated to sit along the line it names.
const slopeDeg = (f: (n: number) => number, n: number) => {
  const a = n / 1.25, b = n * 1.25;
  return Math.atan2(cly(f(b)) - cly(f(a)), clx(b) - clx(a)) * 180 / Math.PI;
};
const DOTS = [10, 100, 1000, 10000, 100000];
// At 10 the two lines are crossing, so a Cells dot there overlaps the DO one.
const DOTS_CELLS = DOTS.filter((n) => n !== 10);
// smallest resident count where Cells beats DO; left of it DO's free tier wins.
let crossN = 0.1;
for (let n = 0.1; n <= 1e5; n *= 1.02) {
  if (DOc(n) >= CEm(n)) {
    crossN = n;
    break;
  }
}
// the same terms boxCost() sums, itemized — rows add up to the plotted total
const cellsInvFor = (n: number) => {
  const nodes = nodeCount(n);
  const boxLabel = `${commas(nodes)} × ${SPEC.boxRamGB} GB node`;
  return ([
    [boxLabel, nodes * SPEC.boxUSD],
    ["S3 state storage", n * SPEC.cellStateMB / 1024 * SPEC.s3StorageGBmo],
    ["S3 lease writes", nodes * leasePerNodeUSD],
    ["S3 alarm coordination", wakerFleetUSD + nodes * wakerPerNodeUSD],
  ] as [string, number][])
    .sort((a, b) => b[1] - a[1])
    .map(([label, usd]) => `${label}|${moneyFine(usd)}`).join(";");
};

function CostChart() {
  return (
    <div className="dchart">
      <div className="dchart-cap">Monthly cost vs resident fleet size</div>
      <div className="dscroll">
        <svg
          viewBox={`0 0 ${CH.VBW} ${CH.VBH}`}
          role="img"
          aria-label="Log–log plot of monthly cost versus resident fleet size, one cell to 100,000, for Durable Objects and self-hosted Cells. Cells adds whole 8 GB nodes in 1,000-resident-cell steps. Durable Objects is cheaper for a handful of resident cells on its free tier; past that Cells is far cheaper and the gap widens with scale."
        >
          <defs>
            <clipPath id="plot">
              <rect x={CH.L} y={CH.T} width={CH.W} height={CH.H} />
            </clipPath>
          </defs>
          <rect
            className="reg"
            x={CH.L}
            y={CH.T}
            width={clx(crossN) - CH.L}
            height={CH.H}
          />
          {xminor.map((n) => (
            <line
              key={"xm" + n}
              className="g-min"
              x1={clx(n)}
              y1={CH.T}
              x2={clx(n)}
              y2={CH.T + CH.H}
            />
          ))}
          {yminor.map((c) => (
            <line
              key={"ym" + c}
              className="g-min"
              x1={CH.L}
              y1={cly(c)}
              x2={CH.L + CH.W}
              y2={cly(c)}
            />
          ))}
          {DECADES.map(([n, l]) => (
            <g key={"x" + n}>
              <line
                className="g-maj"
                x1={clx(n)}
                y1={CH.T}
                x2={clx(n)}
                y2={CH.T + CH.H}
              />
              <text
                className="g-txt"
                x={clx(n)}
                y={CH.T + CH.H + 18}
                textAnchor="middle"
              >
                {l}
              </text>
            </g>
          ))}
          {YDEC.map(([c, l]) => (
            <g key={"y" + c}>
              <line
                className="g-maj"
                x1={CH.L}
                y1={cly(c)}
                x2={CH.L + CH.W}
                y2={cly(c)}
              />
              <text
                className="g-txt"
                x={CH.L - 9}
                y={cly(c) + 3.5}
                textAnchor="end"
              >
                {l}
              </text>
            </g>
          ))}
          <rect
            className="g-frame"
            x={CH.L}
            y={CH.T}
            width={CH.W}
            height={CH.H}
          />
          <line
            className="x-line"
            x1={clx(crossN)}
            y1={CH.T}
            x2={clx(crossN)}
            y2={CH.T + CH.H}
          />
          <text className="reg-lbl" x={clx(crossN) + 5} y={CH.T + CH.H - 9}>
            ◄ DO free / cheaper
          </text>
          <polyline
            className="c-do"
            clipPath="url(#plot)"
            points={poly(sampleLine(DOc))}
          />
          <polyline
            className="c-cells"
            clipPath="url(#plot)"
            points={poly(sampleNodeSteps(CEm))}
          />
          {DOTS.map((n) => {
            const doC = DOc(n), cellsC = CEm(n);
            const ratio = Math.round(doC / cellsC) + "×";
            const t = `${commas(n)} resident cells — DO ${
              money(doC)
            }/mo · Cells ${money(cellsC)}/mo`;
            const doInv = ([
              [
                `128 MB × wall-clock × ${commas(n)} − included`,
                Math.max(0, n - SPEC.doFreeCellMo) * SPEC.doPerCellMo,
              ],
              ["Workers Paid plan", SPEC.doPlanUSD],
            ] as [string, number][])
              .sort((a, b) => b[1] - a[1])
              .map(([label, usd]) => `${label}|${moneyFine(usd)}`).join(";");
            return (
              <circle
                key={`do${n}`}
                cx={clx(n)}
                cy={cly(doC)}
                r={4}
                className="dot-do"
                data-fleet={commas(n)}
                data-do={money(doC)}
                data-cells={moneyFine(cellsC)}
                data-ratio={ratio}
                data-inv={doInv}
              >
                <title>{t}</title>
              </circle>
            );
          })}
          {DOTS_CELLS.map((n) => (
            <circle
              key={`cells${n}`}
              cx={clx(n)}
              cy={cly(CEm(n))}
              r={4}
              className="dot-cells"
              data-fleet={commas(n)}
              data-do={money(DOc(n))}
              data-cells={moneyFine(CEm(n))}
              data-ratio={Math.round(DOc(n) / CEm(n)) + "×"}
              data-inv={cellsInvFor(n)}
            >
              <title>
                {`${commas(n)} resident Cells — ${money(CEm(n))}/mo`}
              </title>
            </circle>
          ))}
          {/* where the paid plan's included duration runs out */}
          <circle
            cx={clx(SPEC.doFreeCellMo)}
            cy={cly(SPEC.doPlanUSD)}
            r={4}
            className="dot-do"
            data-fleet={String(SPEC.doFreeCellMo)}
            data-do={moneyFine(SPEC.doPlanUSD)}
            data-cells={moneyFine(CEm(SPEC.doFreeCellMo))}
            data-save="included duration ends — metering starts"
            data-inv={`Workers Paid plan|${
              moneyFine(SPEC.doPlanUSD)
            };128 MB × wall-clock − included|$0.00`}
          >
            <title>
              {`${SPEC.doFreeCellMo} resident cells — DO's included duration runs out`}
            </title>
          </circle>
          {/* the modelling assumption, stated where it matters */}
          <circle
            cx={clx(0.1)}
            cy={cly(DOc(0.1))}
            r={4}
            className="dot-do"
            data-fleet="0.1"
            data-do={moneyFine(DOc(0.1))}
            data-cells={moneyFine(CEm(0.1))}
            data-save="paid plan assumed — the free plan covers this at $0"
            data-inv={`Workers Paid plan|${
              moneyFine(SPEC.doPlanUSD)
            };128 MB × wall-clock − included|$0.00`}
          >
            <title>
              0.1 resident cells — paid plan assumed; the free plan covers this
              at $0
            </title>
          </circle>
          <text
            className="c-lbl-do"
            x={clx(160)}
            y={cly(DOc(160)) - 11}
            textAnchor="middle"
            transform={`rotate(${slopeDeg(DOc, 160)} ${clx(160)} ${
              cly(DOc(160)) - 11
            })`}
          >
            DURABLE OBJECTS
          </text>
          <text
            className="c-lbl-cells"
            x={clx(10000)}
            y={cly(CEm(10000)) - 11}
            textAnchor="middle"
            transform={`rotate(${slopeDeg(CEm, 10000)} ${clx(10000)} ${
              cly(CEm(10000)) - 11
            })`}
          >
            CELLS
          </text>
          <text
            className="g-title"
            x={CH.L + CH.W / 2}
            y={CH.VBH - 6}
            textAnchor="middle"
          >
            RESIDENT CELLS
          </text>
          <text
            className="g-title"
            transform={`translate(15,${CH.T + CH.H / 2}) rotate(-90)`}
            textAnchor="middle"
          >
            MONTHLY COST
          </text>
        </svg>
      </div>
      <ol className="dfoot">
        <li>
          Durable Objects: Workers Paid, $5/mo plus $4.15 per resident
          cell-month; its free plan covers toy scale.
        </li>
        <li>
          Cells: whole {money(SPEC.boxUSD)} / {SPEC.boxRamGB}{" "}
          GB nodes (DigitalOcean us-east list), capped at {commas(cellsPerBox)}
          {" "}
          resident cells each; capacity is added in steps.
        </li>
        <li>
          Base cost before workload: application traffic and writes add compute
          and bucket usage. Click a dot for the modeled bill.
        </li>
      </ol>
    </div>
  );
}

// Hero claims, one line each — the whole pitch, scannable, no paragraph.
const points = [
  <>
    The <b>Workers and Durable Objects model</b> on your machines
  </>,
  <>MIT-licensed Rust engine, shipped as one binary</>,
  <>
    SQLite state in <b>your own S3-compatible bucket</b>
  </>,
  <>No account or hosted service required</>,
  <>Orders of magnitude cheaper at scale</>,
];

const exhibits = [
  {
    cls: "a",
    tag: "Exhibit A",
    img: "/evidence/orangecloud.webp",
    href: "https://orangecloud.report/products/durable-objects/",
    alt: "The Orange Cloud Report — Durable Objects review, scored 2 out of 10",
    src: "orangecloud.report",
    note: "Durable Objects · 2/10",
  },
  {
    cls: "b",
    tag: "Exhibit B",
    img: "/evidence/cf-status.webp",
    href: "https://new.cloudflarestatus.com/incidents/kdnfshk5vs51",
    alt:
      "Cloudflare status page — Durable Objects Increased Errors, Major Impact",
    src: "cloudflarestatus.com",
    note: "“Increased Errors” · 7 products",
  },
];

const receipts = [
  {
    n: "PLACEMENT",
    h: "No shared machine to lose",
    p: (
      <>
        A cell's identity isn't fused to a machine — ownership is a lease in
        your bucket, granted by compare-and-swap. Lose a node and another
        acquires the lease and restores the cell in seconds: your fleet reading
        your storage, not a vendor restoring a placement you can't see.
      </>
    ),
  },
  {
    n: "BLAST RADIUS",
    h: "A failure domain you choose",
    p: (
      <>
        Your fleet still depends on its machines, network, and bucket provider.
        What changes is tenancy: no shared Durable Objects scheduler or
        placement layer can couple your application to another customer's
        workload.
      </>
    ),
  },
  {
    n: "LEGIBILITY",
    h: "A failure you can read",
    p: (
      <>
        When a cell misbehaves the evidence is on your disk — the ownership
        record, the SQLite and LTX files, logs, and per-cell traces to your own
        collector. You answer “what happened to my cell” with sqlite3 and grep,
        not a status page that declines to say.
      </>
    ),
  },
];

// Brand marks for the load-bearing stack. Rust/V8/SQLite are the official
// single-path marks (simple-icons, CC0); Litestream ships only a wordmark,
// so its square glyph is a matching in-house stream mark. All render in
// currentColor so the row reads as one set.
const LOGO_PATHS: Record<string, string> = {
  Rust:
    "M23.8346 11.7033l-1.0073-.6236a13.7268 13.7268 0 00-.0283-.2936l.8656-.8069a.3483.3483 0 00-.1154-.578l-1.1066-.414a8.4958 8.4958 0 00-.087-.2856l.6904-.9587a.3462.3462 0 00-.2257-.5446l-1.1663-.1894a9.3574 9.3574 0 00-.1407-.2622l.49-1.0761a.3437.3437 0 00-.0274-.3361.3486.3486 0 00-.3006-.154l-1.1845.0416a6.7444 6.7444 0 00-.1873-.2268l.2723-1.153a.3472.3472 0 00-.417-.4172l-1.1532.2724a14.0183 14.0183 0 00-.2278-.1873l.0415-1.1845a.3442.3442 0 00-.49-.328l-1.076.491c-.0872-.0476-.1742-.0952-.2623-.1407l-.1903-1.1673A.3483.3483 0 0016.256.955l-.9597.6905a8.4867 8.4867 0 00-.2855-.086l-.414-1.1066a.3483.3483 0 00-.5781-.1154l-.8069.8666a9.2936 9.2936 0 00-.2936-.0284L12.2946.1683a.3462.3462 0 00-.5892 0l-.6236 1.0073a13.7383 13.7383 0 00-.2936.0284L9.9803.3374a.3462.3462 0 00-.578.1154l-.4141 1.1065c-.0962.0274-.1903.0567-.2855.086L7.744.955a.3483.3483 0 00-.5447.2258L7.009 2.348a9.3574 9.3574 0 00-.2622.1407l-1.0762-.491a.3462.3462 0 00-.49.328l.0416 1.1845a7.9826 7.9826 0 00-.2278.1873L3.8413 3.425a.3472.3472 0 00-.4171.4171l.2713 1.1531c-.0628.075-.1255.1509-.1863.2268l-1.1845-.0415a.3462.3462 0 00-.328.49l.491 1.0761a9.167 9.167 0 00-.1407.2622l-1.1662.1894a.3483.3483 0 00-.2258.5446l.6904.9587a13.303 13.303 0 00-.087.2855l-1.1065.414a.3483.3483 0 00-.1155.5781l.8656.807a9.2936 9.2936 0 00-.0283.2935l-1.0073.6236a.3442.3442 0 000 .5892l1.0073.6236c.008.0982.0182.1964.0283.2936l-.8656.8079a.3462.3462 0 00.1155.578l1.1065.4141c.0273.0962.0567.1914.087.2855l-.6904.9587a.3452.3452 0 00.2268.5447l1.1662.1893c.0456.088.0922.1751.1408.2622l-.491 1.0762a.3462.3462 0 00.328.49l1.1834-.0415c.0618.0769.1235.1528.1873.2277l-.2713 1.1541a.3462.3462 0 00.4171.4161l1.153-.2713c.075.0638.151.1255.2279.1863l-.0415 1.1845a.3442.3442 0 00.49.327l1.0761-.49c.087.0486.1741.0951.2622.1407l.1903 1.1662a.3483.3483 0 00.5447.2268l.9587-.6904a9.299 9.299 0 00.2855.087l.414 1.1066a.3452.3452 0 00.5781.1154l.8079-.8656c.0972.0111.1954.0203.2936.0294l.6236 1.0073a.3472.3472 0 00.5892 0l.6236-1.0073c.0982-.0091.1964-.0183.2936-.0294l.8069.8656a.3483.3483 0 00.578-.1154l.4141-1.1066a8.4626 8.4626 0 00.2855-.087l.9587.6904a.3452.3452 0 00.5447-.2268l.1903-1.1662c.088-.0456.1751-.0931.2622-.1407l1.0762.49a.3472.3472 0 00.49-.327l-.0415-1.1845a6.7267 6.7267 0 00.2267-.1863l1.1531.2713a.3472.3472 0 00.4171-.416l-.2713-1.1542c.0628-.0749.1255-.1508.1863-.2278l1.1845.0415a.3442.3442 0 00.328-.49l-.49-1.076c.0475-.0872.0951-.1742.1407-.2623l1.1662-.1893a.3483.3483 0 00.2258-.5447l-.6904-.9587.087-.2855 1.1066-.414a.3462.3462 0 00.1154-.5781l-.8656-.8079c.0101-.0972.0202-.1954.0283-.2936l1.0073-.6236a.3442.3442 0 000-.5892zm-6.7413 8.3551a.7138.7138 0 01.2986-1.396.714.714 0 11-.2997 1.396zm-.3422-2.3142a.649.649 0 00-.7715.5l-.3573 1.6685c-1.1035.501-2.3285.7795-3.6193.7795a8.7368 8.7368 0 01-3.6951-.814l-.3574-1.6684a.648.648 0 00-.7714-.499l-1.473.3158a8.7216 8.7216 0 01-.7613-.898h7.1676c.081 0 .1356-.0141.1356-.088v-2.536c0-.074-.0536-.0881-.1356-.0881h-2.0966v-1.6077h2.2677c.2065 0 1.1065.0587 1.394 1.2088.0901.3533.2875 1.5044.4232 1.8729.1346.413.6833 1.2381 1.2685 1.2381h3.5716a.7492.7492 0 00.1296-.0131 8.7874 8.7874 0 01-.8119.9526zM6.8369 20.024a.714.714 0 11-.2997-1.396.714.714 0 01.2997 1.396zM4.1177 8.9972a.7137.7137 0 11-1.304.5791.7137.7137 0 011.304-.579zm-.8352 1.9813l1.5347-.6824a.65.65 0 00.33-.8585l-.3158-.7147h1.2432v5.6025H3.5669a8.7753 8.7753 0 01-.2834-3.348zm6.7343-.5437V8.7836h2.9601c.153 0 1.0792.1772 1.0792.8697 0 .575-.7107.7815-1.2948.7815zm10.7574 1.4862c0 .2187-.008.4363-.0243.651h-.9c-.09 0-.1265.0586-.1265.1477v.413c0 .973-.5487 1.1846-1.0296 1.2382-.4576.0517-.9648-.1913-1.0275-.4717-.2704-1.5186-.7198-1.8436-1.4305-2.4034.8817-.5599 1.799-1.386 1.799-2.4915 0-1.1936-.819-1.9458-1.3769-2.3153-.7825-.5163-1.6491-.6195-1.883-.6195H5.4682a8.7651 8.7651 0 014.907-2.7699l1.0974 1.151a.648.648 0 00.9182.0213l1.227-1.1743a8.7753 8.7753 0 016.0044 4.2762l-.8403 1.8982a.652.652 0 00.33.8585l1.6178.7188c.0283.2875.0425.577.0425.8717zm-9.3006-9.5993a.7128.7128 0 11.984 1.0316.7137.7137 0 01-.984-1.0316zm8.3389 6.71a.7107.7107 0 01.9395-.3625.7137.7137 0 11-.9405.3635z",
  V8:
    "M6.832 6c0-.161.008-.322.023-.479.019-.207.07-.401.112-.599l-.694-1.377H0l2.182 3.818h1.527l2.097 3.98a6.534 6.534 0 0 1 1.727-2.745A5.123 5.123 0 0 1 6.832 6zM10.365 19.663L12 22.637l1.637-2.975c-.535.138-1.079.234-1.637.234s-1.101-.096-1.635-.233zM17.728 3.545l-.717 1.258c.056.238.112.476.134.726a5.148 5.148 0 0 1-.677 3.07 6.565 6.565 0 0 1 1.727 2.746l2.097-3.981h1.527L24 3.545h-6.272zM17.846 12.007a6 6 0 0 0-2.073-3.31A4.64 4.64 0 0 0 12 1.363 4.635 4.635 0 0 0 7.363 6a4.62 4.62 0 0 0 .865 2.697A5.988 5.988 0 0 0 6 13.363a6.01 6.01 0 0 0 3.814 5.592 6.02 6.02 0 0 0 4.375-.003 6.006 6.006 0 0 0 3.657-6.945zM12 4.227c1.129 0 2.046.917 2.046 2.045a2.046 2.046 0 0 1-4.092 0c0-1.128.918-2.045 2.046-2.045zm0 11.456a2.32 2.32 0 0 1 0-4.637c1.282 0 2.318 1.037 2.318 2.318S13.282 15.683 12 15.683z",
  SQLite:
    "M21.678.521c-1.032-.92-2.28-.55-3.513.544a8.71 8.71 0 0 0-.547.535c-2.109 2.237-4.066 6.38-4.674 9.544.237.48.422 1.093.544 1.561a13.044 13.044 0 0 1 .164.703s-.019-.071-.096-.296l-.05-.146a1.689 1.689 0 0 0-.033-.08c-.138-.32-.518-.995-.686-1.289-.143.423-.27.818-.376 1.176.484.884.778 2.4.778 2.4s-.025-.099-.147-.442c-.107-.303-.644-1.244-.772-1.464-.217.804-.304 1.346-.226 1.478.152.256.296.698.422 1.186.286 1.1.485 2.44.485 2.44l.017.224a22.41 22.41 0 0 0 .056 2.748c.095 1.146.273 2.13.5 2.657l.155-.084c-.334-1.038-.47-2.399-.41-3.967.09-2.398.642-5.29 1.661-8.304 1.723-4.55 4.113-8.201 6.3-9.945-1.993 1.8-4.692 7.63-5.5 9.788-.904 2.416-1.545 4.684-1.931 6.857.666-2.037 2.821-2.912 2.821-2.912s1.057-1.304 2.292-3.166c-.74.169-1.955.458-2.362.629-.6.251-.762.337-.762.337s1.945-1.184 3.613-1.72C21.695 7.9 24.195 2.767 21.678.521m-18.573.543A1.842 1.842 0 0 0 1.27 2.9v16.608a1.84 1.84 0 0 0 1.835 1.834h9.418a22.953 22.953 0 0 1-.052-2.707c-.006-.062-.011-.141-.016-.2a27.01 27.01 0 0 0-.473-2.378c-.121-.47-.275-.898-.369-1.057-.116-.197-.098-.31-.097-.432 0-.12.015-.245.037-.386a9.98 9.98 0 0 1 .234-1.045l.217-.028c-.017-.035-.014-.065-.031-.097l-.041-.381a32.8 32.8 0 0 1 .382-1.194l.2-.019c-.008-.016-.01-.038-.018-.053l-.043-.316c.63-3.28 2.587-7.443 4.8-9.791.066-.069.133-.128.198-.194Z",
};

function StackLogo({ n }: { n: string }) {
  if (n === "Litestream") {
    // In-house stream mark: three replicating flows into the bucket line.
    return (
      <svg className="stack-logo" viewBox="0 0 24 24" aria-hidden="true">
        <g
          fill="none"
          stroke="currentColor"
          strokeWidth="1.7"
          strokeLinecap="round"
        >
          <path d="M3 6.5c3-2 5 2 8 0s5-2 8 0" />
          <path d="M3 11c3-2 5 2 8 0s5-2 8 0" />
          <path d="M3 15.5c3-2 5 2 8 0s5-2 8 0" />
        </g>
        <rect
          x="4"
          y="19"
          width="16"
          height="2.2"
          rx="1.1"
          fill="currentColor"
        />
      </svg>
    );
  }
  return (
    <svg className="stack-logo" viewBox="0 0 24 24" aria-hidden="true">
      <path fill="currentColor" d={LOGO_PATHS[n]} />
    </svg>
  );
}

// The stack is the lock-in argument: every load-bearing piece is something that
// already outlived us and that someone else maintains.
const stack = [
  { n: "Rust", p: "the engine" },
  { n: "V8", p: "the isolates" },
  { n: "SQLite", p: "per-cell storage" },
  { n: "Litestream", p: "bucket replication" },
];

const lockin = [
  {
    n: "OPEN",
    h: "MIT engine",
    p: (
      <>
        <span className="mono">celld</span>{" "}
        runs your whole fleet on its own — serving, coordinating, firing its own
        alarms. Nothing proprietary sits on the data path.
      </>
    ),
  },
  {
    n: "YOURS",
    h: "Your data, open format",
    p: (
      <>
        State is SQLite + LTX in a bucket on your account, readable with{" "}
        <span className="mono">sqlite3</span> or DuckDB while the fleet runs.
      </>
    ),
  },
  {
    n: "COMPATIBLE",
    h: "Familiar object model",
    p: (
      <>
        The same named, single-threaded object model with per-object storage,
        alarms, WebSockets, and Worker bindings.
      </>
    ),
  },
  {
    n: "ESCAPE",
    h: "No hosted dependency",
    p: (
      <>
        The deployment protocol is a versioned bucket format. Run with{" "}
        <span className="mono">celld --bucket</span>; no celld.dev account
        participates in serving or ownership.
      </>
    ),
  },
];

const tiers: {
  badge: string;
  name: string;
  price: ReactNode;
  priceAlt?: ReactNode;
  label: string;
  items: ReactNode[];
  cta: ReactNode;
}[] = [
  {
    badge: "Open source",
    name: "Engine",
    price: (
      <>
        $0<small>/ forever</small>
      </>
    ),
    label: "The complete runtime, self-hosted on your machines.",
    items: [
      <>
        The <span className="mono">celld</span> engine, MIT licensed
      </>,
      <>Unlimited nodes and cells</>,
      <>Serving, ownership, hibernation, alarms, and WebSockets</>,
      <>SQLite + LTX state in your own S3-compatible bucket</>,
      <>No celld.dev account or hosted dependency</>,
    ],
    cta: <a className="btn" href={DOCS}>Read the docs →</a>,
  },
];

// Ordered by what explains the product, not by what's easiest to measure:
// density (why it's cheap), then durability (why it's reliable), then scale, and
// only last the hello-world perf numbers — table stakes, not the pitch.
// Each group still names its evidence class so "MEASURED" means it: density
// slope + durability rows are from p0/RESULTS.md + P0C-FENCING.md; the fleet
// extrapolation and hibernation target are predicted. DENSITY: RSS per trivial
// active cell is MEASURED 3.7–4.2 MB (ry, 2026-07-29); the public cost model
// caps an 8 GB node at 1,000 residents — the top of the measured range — so the
// extrapolated remainder stays explicit headroom, not sellable capacity.
const KEYCHAR: { g: string; rows: [string, string, string][] }[] = [
  {
    g: "",
    rows: [
      ["RAM per trivial resident cell", String(SPEC.rssMB), "MB"],
      [
        `Modeled resident cells / ${SPEC.boxRamGB} GB node`,
        cellsPerBoxLabel,
        "cells",
      ],
      ["Binary size of celld", String(SPEC.binaryMB), "MB"],
      ["Wake a hibernated cell", String(SPEC.wakeMs), "ms"],
    ],
  },
  {
    // §4 fencing harness: one-writer holds at 500-way (5,500 attempts, 0
    // violations); RPO 0 to 1,387 rows/s; restore 62 MB / 11 LTX objs in 1.35s.
    g: "Durability",
    rows: [
      ["Nodes that can write one cell at once", "1", ""],
      ["Committed rows lost when a node is killed", "0", ""],
      ["Restore a 62 MB cell from bucket", "1.35", "s"],
    ],
  },
  {
    g: "Predicted tolerance",
    rows: [
      ["Hibernated cells / node, disk-bound", "~10k", "cells"],
      ["Failover, lease TTL + restore", `~${SPEC.failoverS}`, "s"],
    ],
  },
  {
    g: "HTTP hello-world benchmark, 2 vCPU / 8 GB",
    rows: [
      ["Throughput, one cell / one JS thread", commas(SPEC.rps), "req/s"],
      ["Request latency, p50", SPEC.p50ms.toFixed(2), "ms"],
      ["Request latency, p99", SPEC.p99ms.toFixed(2), "ms"],
    ],
  },
];

function SpecSheet() {
  return (
    <div className="keychar">
      <div className="keychar-h">Key characteristics</div>
      {KEYCHAR.map((grp) => (
        <div key={grp.g || "general"}>
          {grp.g && <div className="kc-group">{grp.g}</div>}
          {grp.rows.map(([name, val, unit]) => (
            <div className="kc-row" key={name}>
              <span className="kc-name">{name}</span>
              <span className="kc-val">{val}</span>
              <span className="kc-unit">{unit}</span>
            </div>
          ))}
        </div>
      ))}
    </div>
  );
}

export default function App() {
  return (
    <>
      <header className="plate">
        <div className="wrap">
          <div className="hero-head">
            <div className="brand-row">
              <span className="mark hero" aria-hidden="true" />
              <h1 className="partno mono">celld</h1>
            </div>
            <h2 className="tagline">
              self-hosted <b>Durable Objects</b>
            </h2>
          </div>
          <div className="hero-claims">
            <div className="hero-copy">
              <ul className="points">
                {points.map((p, i) => <li key={i}>{p}</li>)}
              </ul>
              <div className="hero-links">
                <a className="btn primary" href={DOCS}>Read the docs →</a>
                <a className="btn" href={GITHUB}>
                  <GithubMark /> GitHub
                </a>
              </div>
            </div>
            <div className="hero-actions">
              <QuickStart />
            </div>
          </div>
          <div className="hero-grid">
            <div className="hero-left">
              <SpecSheet />
            </div>
            <div className="hero-right">
              <CostChart />
            </div>
          </div>
        </div>
      </header>

      <Section id="how" title="How it works">
        <p className="lead mb24">
          The bucket is the coordinator — no membership protocol, no failure
          detector, no consensus. Ownership is a record in your bucket, claimed
          with one atomic write. Litestream does the durable replication heavy
          lifting, continuously shipping each cell's SQLite state to that
          bucket.
        </p>
        <BlockDiagram />
      </Section>

      <section id="reliable">
        <div className="wrap">
          <div className="dossier casefile">
            <span className="folder-tab">Reliability</span>
            <p className="lead mb8">
              Durable Objects is a strong programming model. Cells keeps that
              model while moving placement, state, and operational evidence into
              infrastructure you choose.
            </p>
            <div className="exhibits">
              {exhibits.map((e) => (
                <a
                  className={`exhibit ${e.cls}`}
                  key={e.tag}
                  href={e.href}
                  target="_blank"
                  rel="noreferrer"
                >
                  <span className="pin">{e.tag}</span>
                  <img
                    src={e.img}
                    alt={e.alt}
                    loading="lazy"
                    decoding="async"
                    width={900}
                    height={715}
                  />
                </a>
              ))}
            </div>
            <p className="lead mb24" style={{ marginTop: 32 }}>
              <b>
                What changes when you run the model yourself.
              </b>
            </p>
            <div className="cards">
              {receipts.map((c) => (
                <div className="card" key={c.n}>
                  <div className="n mono">{c.n}</div>
                  <h4>{c.h}</h4>
                  <p>{c.p}</p>
                </div>
              ))}
            </div>
            <div className="note">
              Self-hosting is not automatically more reliable. It makes the
              failure domain explicit and inspectable: your nodes, your bucket
              provider, and your operational choices. The single-writer and
              failover claims are checked by a simulation harness, not inferred
              from a status page.
            </div>
            <div className="note">
              <b>And to be clear about the tone:</b>{" "}
              we love Cloudflare. The Durable Objects model — a single-threaded
              object with its own storage, addressed by name — is one of the
              best primitives distributed systems has been handed in years, and
              that design is <b>Kenton Varda</b>'s and the{" "}
              <b>Cloudflare Workers</b>{" "}
              team's. Pointing at one bad day isn't hate; Cells is a love letter
              to their idea. We just think a primitive this good deserves to run
              anywhere.
            </div>
          </div>
        </div>
      </section>

      <Section title="Open by construction">
        <div className="install mb24">
          <code id="cmd2">
            <span className="p">$</span> celld{" "}
            <span className="a">--bucket</span> s3://YOUR-BUCKET
          </code>
          <Copy />
        </div>
        <p className="lead mb8">
          That process is the runtime. It talks directly to your bucket,
          coordinates directly with its peers, and serves requests without a
          celld.dev account.
        </p>
        <p className="lead mb24">
          State is SQLite in a bucket{" "}
          <b>on your account</b>, and the deployment is a documented, versioned
          bucket format. The load-bearing pieces are infrastructure the industry
          already runs, none of them under our control.
        </p>
        <div className="stack mb24">
          {stack.map((s) => (
            <div className="stack-item" key={s.n}>
              <StackLogo n={s.n} />
              <span className="stack-n mono">{s.n}</span>
              <span className="stack-p">{s.p}</span>
            </div>
          ))}
        </div>
        <div className="cards two">
          {lockin.map((c) => (
            <div className="card" key={c.n}>
              <div className="n mono">{c.n}</div>
              <h4>{c.h}</h4>
              <p>{c.p}</p>
            </div>
          ))}
        </div>
      </Section>

      <section id="pricing">
        <div className="wrap">
          <div className="shead">
            <h2 className="stitle">Pricing</h2>
          </div>
          <p className="lead mb8">
            The engine is free and complete. You supply the machines and an
            S3-compatible bucket.
          </p>
          <div className="tiers">
            {tiers.map((tier) => (
              <div
                className="tier"
                key={tier.name}
              >
                <Sticker />
                <div className="badge">{tier.badge}</div>
                <h3>{tier.name}</h3>
                <div className="price">{tier.price}</div>
                {tier.priceAlt
                  ? <div className="price-alt mono">{tier.priceAlt}</div>
                  : null}
                <p className="plabel">{tier.label}</p>
                <ul>
                  {tier.items.map((item, i) => <li key={i}>{item}</li>)}
                </ul>
                {tier.cta}
              </div>
            ))}
          </div>
        </div>
      </section>

      <footer>
        <div className="wrap">
          <span className="mono">celld · open source · MIT</span>
          <span className="mono">
            Figures measured 2026-07 on 2 vCPU / 8 GB, single tenant
          </span>
          <span className="mono">
            <a href={DOCS}>celld.dev/docs</a>
          </span>
        </div>
      </footer>
    </>
  );
}
