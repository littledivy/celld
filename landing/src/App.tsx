// The Cells marketing page, authored in React and rendered to static HTML at
// build time (prerender.ts). No client-side React — the only shipped script is
// src/enhance.js (copy button + chart tooltip), pure progressive enhancement.
//
// Structure follows the pitch: the hero datasheet (cheaper), how it works,
// reliability, and the open standalone path.
import type { ReactNode } from "react";

const DOCS = "/docs";
const CONTROL = "/control";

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
    </div>
  );
}

// A deliberately cheerful reminder that the complete engine costs nothing.
const burst = (n: number, outer: number, inner: number) =>
  Array.from({ length: n * 2 }, (_, i) => {
    const angle = i / (n * 2) * Math.PI * 2 - Math.PI / 2;
    const radius = i % 2 ? inner : outer;
    return `${
      (50 + radius * Math.cos(angle)).toFixed(1)
    },${(50 + radius * Math.sin(angle)).toFixed(1)}`;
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
      {/* Traffic lands directly on the fleet; state flows to the bucket below. */}
      <line
        className="sch-wire hot"
        x1="102"
        y1="4"
        x2="102"
        y2="84"
        markerEnd="url(#ahg-p)"
      />
      <line
        className="sch-wire hot"
        x1="318"
        y1="86"
        x2="318"
        y2="6"
        markerEnd="url(#ahg-p)"
      />
      <text className="sch-wlbl" x="116" y="20">requests</text>
      <text className="sch-wlbl" x="250" y="20">responses</text>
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
  // open and LTX restore); G0.1 dispatch floor.
  wakeMs: 1.28,
  dispatchUs: 0.14,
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
  controlPlanePerCellMo: 0.01, // $10 per 1,000 resident cell-months, prorated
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
const managedFee = (n: number) =>
  DOc(n) > CEc(n) ? n * SPEC.controlPlanePerCellMo : 0;
const CEm = (n: number) => boxCost(n) + managedFee(n); // published Cells total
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
  for (let boundary = cellsPerBox; boundary < 100_000; boundary += cellsPerBox) {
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
const cellsInvFor = (n: number, controlPlane = 0) => {
  const nodes = nodeCount(n);
  const boxLabel = `${
    commas(nodes)
  } × ${SPEC.boxRamGB} GB node`;
  return ([
    [boxLabel, nodes * SPEC.boxUSD],
    ["S3 state storage", n * SPEC.cellStateMB / 1024 * SPEC.s3StorageGBmo],
    ["S3 lease writes", nodes * leasePerNodeUSD],
    ["S3 alarm coordination", wakerFleetUSD + nodes * wakerPerNodeUSD],
    ...(controlPlane > 0
      ? [["optional control plane", controlPlane] as [string, number]]
      : []),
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
          aria-label="Log–log plot of monthly cost versus resident fleet size, one cell to 100,000, for Durable Objects and Cells with the managed control plane included. Cells adds whole 8 GB nodes in 1,000-resident-cell steps. Durable Objects is cheaper for a handful of resident cells on its free tier; past that Cells is far cheaper and the gap widens with scale."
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
              data-inv={cellsInvFor(n, managedFee(n))}
            >
              <title>
                {`${commas(n)} resident Cells — ${
                  money(CEm(n))
                }/mo`}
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
          GB nodes (DigitalOcean us-east list), capped at{" "}
          {commas(cellsPerBox)} resident cells each; capacity is added in steps. The plotted total includes the managed
          control plane at $10 per 1,000 resident cell-months, prorated, once
          base Cells becomes cheaper than DO.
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
  <>No account or hosted control plane required</>,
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
        <span className="mono">--no-control-plane</span>; no celld.dev account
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
  managed?: boolean;
}[] = [
  {
    badge: "Open source",
    name: "Engine",
    price: <>$0<small> / forever</small></>,
    label: "The complete runtime, self-hosted on your machines.",
    items: [
      <>The <span className="mono">celld</span> engine, MIT licensed</>,
      <>Unlimited nodes and cells</>,
      <>Serving, ownership, hibernation, alarms, and WebSockets</>,
      <>SQLite + LTX state in your own S3-compatible bucket</>,
      <>No celld.dev account or hosted dependency</>,
    ],
    cta: <a className="btn" href={DOCS}>Read the docs →</a>,
  },
  {
    badge: "Optional managed",
    name: "Control Plane",
    price: <>$10<small> / 1,000 resident cells / mo</small></>,
    priceAlt: <>prorated · starts past the modeled cost crossover</>,
    label:
      "Keep celld on your machines. Add the operational conveniences without putting celld.dev on the serving or ownership path.",
    items: [
      <>Browser enrollment and Wrangler deployment history</>,
      <>Fleet visibility and credential rotation</>,
      <>Managed bucket or bring your own storage</>,
      <>Your machines and traffic; bucket leases stay authoritative</>,
      <>Remove it at any time; the engine keeps running</>,
    ],
    cta: (
      <a className="btn primary" href={CONTROL}>
        Use the managed control plane
      </a>
    ),
    managed: true,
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
      ["Dispatch floor, Rust→V8→Rust", String(SPEC.dispatchUs), "µs"],
      ["Wake a hibernated cell", String(SPEC.wakeMs), "ms"],
    ],
  },
  {
    // §4 fencing harness: one-writer holds at 500-way (5,500 attempts, 0
    // violations); RPO 0 to 1,387 rows/s; restore 62 MB / 11 LTX objs in 1.35s.
    g: "Durability under fault injection",
    rows: [
      ["Writers per cell, guaranteed", "1", ""],
      ["Committed writes lost, hard kill", "0", "rows"],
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
          {/* the only chrome above the nameplate: sign-in for the optional
              managed control plane. /control serves the signed-out page. */}
          <nav className="topnav">
            <a className="btn topnav-login" href={CONTROL}>Log in</a>
          </nav>
          <div className="hero-head">
            <div className="brand-row">
              <span className="mark hero" aria-hidden="true" />
              <h1 className="partno mono">CELLS</h1>
            </div>
            <h2 className="tagline">
              self-hosted, decentralized, MIT licensed <b>Durable Objects</b>
            </h2>
          </div>
          <div className="hero-claims">
            <div className="hero-copy">
              <ul className="points">
                {points.map((p, i) => <li key={i}>{p}</li>)}
              </ul>
              <a className="hero-docs" href={DOCS}>Read the docs →</a>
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
            <span className="a">--no-control-plane</span>{" "}
            --bucket s3://YOUR-BUCKET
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
            The engine is free and complete. Add the managed control plane only
            if you want celld.dev to handle the operational plumbing.
          </p>
          <div className="tiers">
            {tiers.map((tier) => (
              <div
                className={tier.managed ? "tier hi" : "tier"}
                key={tier.name}
              >
                {tier.managed ? null : <Sticker />}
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
          <div className="note">
            Managed control plane billing is $0 until the modeled Cells /
            Durable Objects cost crossover, then $0.01 per resident cell-month.
            Standalone <span className="mono">celld</span> remains the complete
            $0 path.
          </div>
        </div>
      </section>

      <footer>
        <div className="wrap">
          <span className="mono">CELLS · open source · MIT</span>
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
