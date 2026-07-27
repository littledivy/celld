// The Cells marketing page, authored in React and rendered to static HTML at
// build time (prerender.ts). No client-side React — the only shipped script is
// src/enhance.js (copy button + chart tooltip), pure progressive enhancement.
//
// Structure follows the pitch: the hero datasheet (cheaper), how it works,
// more reliable, no lock-in, pricing.
import type { ReactNode } from "react";

const DOCS = "/docs";
const LOGIN = "/auth/google?return_to=%2Fcontrol";

function Section(
  { id, title, children }: { id?: string; title: string; children: ReactNode },
) {
  return (
    <section id={id}>
      <div className="wrap">
        <div className="shead"><h2 className="stitle">{title}</h2></div>
        {children}
      </div>
    </section>
  );
}

function Copy() {
  return <button className="copy mono" type="button" data-done="0">COPY</button>;
}

function QuickStart() {
  return (
    <div className="quickstart">
      <div className="quickstart-kicker mono">TWO-PROCESS LOCAL DEMO</div>
      <div className="install">
        <code>
          <span className="p">$</span> curl <span className="a">-fsSL</span>{" "}
          celld.dev/install.sh <span className="p">|</span> sh
        </code>
        <Copy />
      </div>
      <div className="quickstart-nodes">
        <div className="terminal">
          <span className="mono">TERMINAL 1</span>
          <code><span>$</span> celld</code>
        </div>
        <div className="terminal">
          <span className="mono">TERMINAL 2</span>
          <code><span>$</span> celld</code>
        </div>
      </div>
      <p>On one machine, approve one browser link and both processes share the
        installation. A second machine requires its own approval.</p>
      <a className="quickstart-link" href={DOCS}>Read the quickstart →</a>
    </div>
  );
}

// Toy-packaging starburst for the $0 tier. Alternating outer/inner radius on a
// 100×100 box, so it scales with the sticker.
const burst = (n: number, ro: number, ri: number) =>
  Array.from({ length: n * 2 }, (_, i) => {
    const a = i / (n * 2) * Math.PI * 2 - Math.PI / 2;
    const r = i % 2 ? ri : ro;
    return `${(50 + r * Math.cos(a)).toFixed(1)},${(50 + r * Math.sin(a)).toFixed(1)}`;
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
// YOURS; the managed control plane sits outside in a dashed box, wired only
// to the nodes by a thin management link. Hand-laid twice, landscape and
// portrait, swapped by CSS at 640px so phones get a readable drawing instead
// of a scaled-down or sideways-scrolling one.
const SCH_ALT =
  "Schematic. A boundary labelled 'your infrastructure' contains a stack of " +
  "celld nodes, each dense with hundreds of live cells, and your S3 bucket, " +
  "which records who owns each cell and holds cell state as SQLite plus tens " +
  "of thousands of hibernated cells. Requests and responses enter and leave " +
  "only through this boundary. Outside it, an optional managed control " +
  "plane talks only to the nodes — deploys, enrollment, dashboards — can " +
  "host the bucket, and is never on the data path.";

// Cell-grid pitch. Grid origins stay multiples of 8 so the shared <pattern>
// tiles align with each grid's edge.
const CELL = 8;

// One pitch for both grids — a hibernated cell is the same cell, just hollow.
// The bucket holds more of them because it is wider and taller, not because
// they are drawn smaller.
function Grid({ v, x, y, cols, rows, idle }: {
  v: string; x: number; y: number; cols: number; rows: number; idle?: boolean;
}) {
  const pad = idle ? 1 : 0; // room for the hollow cell's stroke
  return (
    <rect fill={`url(#${idle ? "hib" : "live"}-${v})`} x={x} y={y}
      width={cols * CELL - 2.5 + pad} height={rows * CELL - 2.5 + pad} />
  );
}

function SchDefs({ v }: { v: string }) {
  return (
    <defs>
      {/* auto-start-reverse so a two-way wire gets a head at each end
          rather than a head and a forward-pointing barb */}
      <marker id={`ah-${v}`} markerWidth="9" markerHeight="9" refX="6.5"
        refY="3" orient="auto-start-reverse">
        <path className="ah-f" d="M0,0 L6.5,3 L0,6 Z" />
      </marker>
      <marker id={`ahg-${v}`} markerWidth="9" markerHeight="9" refX="6.5"
        refY="3" orient="auto">
        <path className="ah-g" d="M0,0 L6.5,3 L0,6 Z" />
      </marker>
      <pattern id={`live-${v}`} width={CELL} height={CELL}
        patternUnits="userSpaceOnUse">
        <rect className="sch-dot" width="5.5" height="5.5" rx="1.2" />
      </pattern>
      <pattern id={`hib-${v}`} width={CELL} height={CELL}
        patternUnits="userSpaceOnUse">
        <rect className="sch-dot idle" x=".4" y=".4" width="5.5" height="5.5"
          rx="1.2" />
      </pattern>
    </defs>
  );
}

// The nodes are one card with more cards stacked behind it: the fleet is
// however many you run, so every wire in the drawing lands on the stack
// rather than singling one node out.
function SchNodes({ v, x, y, w, cols, rows, dx, dy }: {
  v: string; x: number; y: number; w: number; cols: number; rows: number;
  dx: number; dy: number;
}) {
  const gx = x + 20, gy = y + 40; // gx, gy multiples of 8
  const h = rows * CELL + 64;
  return (
    <g>
      {[2, 1].map((i) => (
        <rect key={i} className={`sch-box b${i}`} x={x + dx * i} y={y + dy * i}
          width={w} height={h} rx="6" />
      ))}
      <rect className="sch-box" x={x} y={y} width={w} height={h} rx="6" />
      <text className="sch-lbl" x={gx} y={y + 24}>celld — node</text>
      <Grid v={v} x={gx} y={gy} cols={cols} rows={rows} />
      <text className="sch-sub" x={gx} y={gy + rows * CELL + 14}>
        100s of live cells</text>
    </g>
  );
}

function SchBucket({ v, x, y, w, cols, rows }: {
  v: string; x: number; y: number; w: number; cols: number; rows: number;
}) {
  const cx = x + w / 2;
  const gx = x + 20, gy = y + 88; // both must land on multiples of 8, or the
  //                                 pattern slices the outer row of cells
  return (
    <g>
      <rect className="sch-bucket" x={x} y={y} width={w}
        height={rows * CELL + 118} rx="8" />
      <text className="sch-lbl" x={cx} y={y + 28} textAnchor="middle">
        YOUR S3 BUCKET</text>
      <text className="sch-sub" x={cx} y={y + 52} textAnchor="middle">
        who owns each cell</text>
      <text className="sch-sub" x={cx} y={y + 70} textAnchor="middle">
        cell state · SQLite</text>
      <Grid v={v} x={gx} y={gy} cols={cols} rows={rows} idle />
      <text className="sch-sub" x={cx} y={gy + rows * CELL + 16}
        textAnchor="middle">10,000s of hibernated cells</text>
    </g>
  );
}

function SchLandscape() {
  return (
    <svg className="sch-l" viewBox="0 0 880 358" role="img"
      aria-label={SCH_ALT}>
      <SchDefs v="l" />
      <rect className="sch-yours" x="14" y="46" width="600" height="296"
        rx="10" />
      <text className="sch-lbl" x="30" y="72">YOUR INFRASTRUCTURE</text>
      <line className="sch-wire hot" x1="396" y1="6" x2="396" y2="158"
        markerEnd="url(#ahg-l)" />
      <line className="sch-wire hot" x1="508" y1="160" x2="508" y2="8"
        markerEnd="url(#ahg-l)" />
      <text className="sch-wlbl" x="408" y="26">requests</text>
      <text className="sch-wlbl" x="520" y="26">responses</text>
      <SchBucket v="l" x={36} y={112} w={232} cols={24} rows={10} />
      {/* the stack recedes down-left, leaving the top edge clear for traffic
          and the right edge clear for the management link */}
      <SchNodes v="l" x={340} y={160} w={252} cols={27} rows={5}
        dx={-11} dy={11} />
      <line className="sch-wire" x1="268" y1="212" x2="318" y2="212"
        markerStart="url(#ah-l)" markerEnd="url(#ah-l)" />
      <text className="sch-note" x="36" y="330">
        the full data path — request to response — runs here</text>

      <rect className="sch-cp" x="652" y="105" width="214" height="214"
        rx="10" />
      <text className="sch-lbl" x="759" y="133" textAnchor="middle">
        CONTROL PLANE</text>
      <text className="sch-side" x="759" y="153" textAnchor="middle">
        OPTIONAL · MANAGED</text>
      <text className="sch-sub" x="670" y="181">deploys &amp; enrollment</text>
      <text className="sch-sub" x="670" y="201">dashboard &amp; alerts</text>
      <text className="sch-sub" x="670" y="221">automated security updates</text>
      <text className="sch-sub" x="670" y="241">can host your bucket</text>
      <text className="sch-sub" x="759" y="267" textAnchor="middle">
        makes everything easier</text>
      <text className="sch-sub" x="759" y="285" textAnchor="middle">
        at a reasonable cost</text>
      <text className="sch-sub" x="759" y="303" textAnchor="middle">
        never on the data path</text>
      {/* the node dials out to the control plane — nothing dials in, and
          the control plane never touches your storage */}
      <line className="sch-mgmt" x1="592" y1="212" x2="652" y2="212"
        markerEnd="url(#ah-l)" />
    </svg>
  );
}

function SchPortrait() {
  return (
    <svg className="sch-p" viewBox="0 0 420 670" role="img"
      aria-label={SCH_ALT}>
      <SchDefs v="p" />
      <rect className="sch-yours" x="10" y="44" width="400" height="404"
        rx="10" />
      <text className="sch-lbl" x="396" y="61" textAnchor="end">
        YOUR INFRASTRUCTURE</text>
      {/* traffic drops down the clear channel left of the bucket */}
      <line className="sch-wire hot" x1="36" y1="6" x2="36" y2="288"
        markerEnd="url(#ahg-p)" />
      <line className="sch-wire hot" x1="66" y1="290" x2="66" y2="8"
        markerEnd="url(#ahg-p)" />
      <text className="sch-wlbl" x="80" y="24">requests / responses</text>
      <SchBucket v="p" x={100} y={72} w={290} cols={31} rows={8} />
      <line className="sch-wire" x1="245" y1="258" x2="245" y2="292"
        markerStart="url(#ah-p)" markerEnd="url(#ah-p)" />
      {/* stack recedes down-right, clear of the traffic channel */}
      <SchNodes v="p" x={20} y={296} w={360} cols={40} rows={4}
        dx={10} dy={10} />
      <text className="sch-note" x="24" y="432">
        the whole data path runs here</text>

      <rect className="sch-cp" x="40" y="468" width="340" height="190"
        rx="10" />
      <text className="sch-lbl" x="210" y="494" textAnchor="middle">
        CONTROL PLANE</text>
      <text className="sch-side" x="210" y="512" textAnchor="middle">
        OPTIONAL · MANAGED</text>
      <text className="sch-sub" x="58" y="538">deploys &amp; enrollment</text>
      <text className="sch-sub" x="58" y="558">dashboard &amp; alerts</text>
      <text className="sch-sub" x="58" y="578">automated security updates</text>
      <text className="sch-sub" x="58" y="598">can host your bucket</text>
      <text className="sch-sub" x="210" y="624" textAnchor="middle">
        everything easier, at a reasonable cost</text>
      <text className="sch-sub" x="210" y="642" textAnchor="middle">
        never on the data path</text>
      {/* the node dials out — the link is outbound, never inbound */}
      <line className="sch-mgmt" x1="368" y1="418" x2="368" y2="464"
        markerEnd="url(#ah-p)" />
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
const CH = { L: 74, T: 16, W: 390, H: 384, VBW: 506, VBH: 450 };
// 0.1 .. 100k resident cells (6 decades); the left decade holds the
// paid-plan floor and its "free plan fits here" data point
const clx = (n: number) => CH.L + (Math.log10(n) + 1) / 6 * CH.W;
const cly = (c: number) => CH.T + CH.H * (1 - Math.log10(c) / 6); // $1 .. $1M
const DECADES: [number, string][] = [[0.1, "0.1"], [1, "1"], [10, "10"],
  [100, "100"], [1000, "1k"], [10000, "10k"], [100000, "100k"]];
const YDEC: [number, string][] = [[1, "$1"], [10, "$10"], [100, "$100"],
  [1000, "$1k"], [10000, "$10k"], [100000, "$100k"], [1000000, "$1M"]];
const xminor: number[] = [];
for (const e of [-1, 0, 1, 2, 3, 4]) for (let m = 2; m <= 9; m++) xminor.push(m * 10 ** e);
const yminor: number[] = [];
for (const e of [0, 1, 2, 3, 4, 5]) for (let m = 2; m <= 9; m++) yminor.push(m * 10 ** e);

// ── Single source of truth ──────────────────────────────────────────────
// State what we've measured (or will soon); derive the rest. Flip a number here
// and the chart, spec table, pricing and copy all move together.
const SPEC = {
  rssMB: 4, //          MEASURED ~4 MB RSS per active cell (ry, 2026-07, still optimising)
  boxRamGB: 8, //       reference node (spec-sheet density basis)
  usableFrac: 0.75, //  usable RAM after OS + celld base
  boxUSD: 8, //         $/mo, 8 GB Hetzner-class box. Modelled linearly: a
  //                    real fleet would buy bigger machines (cheaper per GB),
  //                    so the straight line is mildly conservative for us
  // DO's published tariff, entered as-is (raw/do-docs platform__pricing.md):
  // Workers Free: $0, duration capped at 13k GB-s/day ≈ 1.2 always-resident
  // cells; Workers Paid: $5/mo including 400k GB-s/mo ≈ 1.2 cells, then
  // $12.50/M GB-s ≈ $4.15 per resident cell-month.
  doPerCellMo: 4.15, //  marginal duration price at 128 MB × wall-clock
  doFreeCellMo: 1.2, //  free-plan cap AND paid-plan included, both ≈ 1.2
  doPlanUSD: 5, //       Workers Paid subscription
  // MEASURED, p0/RUNTIME-PERF.md 2026-07-23 — hello worker, bombardier -c20 -d12s,
  // single cell / single JS thread, all 2xx.
  rps: 90357, p50ms: 0.21, p99ms: 0.5,
  // MEASURED, p0/RESULTS.md — G0.6 wake (isolate+context+script, excludes SQLite
  // open and LTX restore); G0.1 dispatch floor.
  wakeMs: 1.28, dispatchUs: 0.14,
  binaryMB: 21, //      single static celld binary
  restoreS: 1.0, casMs: 6, failoverS: 32,
  // S3 Standard list, us-east-1 (wiki/idle-economics.md). Storage + the per-node
  // lease renewal are the only bucket costs that scale with the fleet; per-write
  // request cost is workload-driven and deliberately not modelled here.
  s3StorageGBmo: 0.023, // $/GB-mo
  s3PutPer1k: 0.005, //   $/1,000 PUT (class A; LIST prices the same)
  s3GetPer1k: 0.0004, //  $/1,000 GET
  cellStateMB: 5, //      assumed avg SQLite+LTX per resident cell in the bucket
  leaseSecs: 30, //       per-node lease renewal cadence (1 conditional PUT each)
  wakerTickSecs: 60, //   alarm waker cadence: 1 O(due) LIST/fleet + 1 GET/node
  cpPer1k: 10, //         control plane: $ per 1,000 resident cells / mo
  cpFreeCells: 1000, //   control-plane free tier
};
const cellsPerBox = Math.floor(SPEC.boxRamGB * 1024 * SPEC.usableFrac / SPEC.rssMB);
const ramPerCellUSD = SPEC.boxUSD / cellsPerBox;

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
// Cells self-hosted: boxes (≥1, linear in RAM) + the S3 costs that scale
// with the fleet — bucket storage, the per-node lease, and the alarm-waker
// coordination (fleet-flat LIST + per-node GET). Per-write request cost is
// workload-driven (wiki/idle-economics.md) and deliberately excluded.
const boxCost = (n: number) =>
  Math.max(SPEC.boxUSD, n * ramPerCellUSD) +
  Math.max(1, n / cellsPerBox) * (leasePerNodeUSD + wakerPerNodeUSD) +
  wakerFleetUSD +
  n * SPEC.cellStateMB / 1024 * SPEC.s3StorageGBmo;
const CEc = (n: number) => boxCost(n); //         Cells, self-hosted
// the managed control plane is a fee on top — never part of the engine cost
const cpFee = (n: number) =>
  Math.max(0, n - SPEC.cpFreeCells) / 1000 * SPEC.cpPer1k;
const CEcp = (n: number) => boxCost(n) + cpFee(n); // Cells + control plane
const poly = (pts: [number, number][]) =>
  pts.map(([n, c]) => `${clx(n).toFixed(1)},${cly(c).toFixed(1)}`).join(" ");
const commas = (x: number) => Math.round(x).toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
const money = (x: number) => "$" + commas(x);
// inventory rows need cents: the waker is real but small, and hiding it as $0
// would defeat the point of itemizing it
const moneyFine = (x: number) =>
  x >= 100 ? money(x) : "$" + (x >= 10 ? x.toFixed(1) : x.toFixed(2));
const cellsPerBoxLabel = commas(Math.round(cellsPerBox / 100) * 100);
const sampleLine = (f: (n: number) => number): [number, number][] => {
  const pts: [number, number][] = [];
  for (let i = 0; i <= 100; i++) { const n = 10 ** (i / 100 * 6 - 1); pts.push([n, f(n)]); }
  return pts;
};
// On-screen angle (deg) of a cost line at n, from two nearby points — so a curve
// label can be rotated to sit along the line it names.
const slopeDeg = (f: (n: number) => number, n: number) => {
  const a = n / 1.25, b = n * 1.25;
  return Math.atan2(cly(f(b)) - cly(f(a)), clx(b) - clx(a)) * 180 / Math.PI;
};
const DOTS = [10, 100, 1000, 10000, 100000];
// smallest resident count where Cells beats DO; left of it DO's free tier wins.
let crossN = 0.1;
for (let n = 0.1; n <= 1e5; n *= 1.02) { if (DOc(n) >= CEc(n)) { crossN = n; break; } }
// the same terms boxCost() sums, itemized — rows add up to the plotted total
const cellsInvFor = (n: number) => {
  const nodes = Math.max(1, n / cellsPerBox);
  const boxLabel =
    `${commas(Math.max(1, Math.ceil(n / cellsPerBox)))} × ${SPEC.boxRamGB} GB box`;
  return ([
    [boxLabel, Math.max(SPEC.boxUSD, n * ramPerCellUSD)],
    ["bucket storage", n * SPEC.cellStateMB / 1024 * SPEC.s3StorageGBmo],
    ["node leases", nodes * leasePerNodeUSD],
    ["alarm waker", wakerFleetUSD + nodes * wakerPerNodeUSD],
  ] as [string, number][])
    .sort((a, b) => b[1] - a[1])
    .map(([label, usd]) => `${label}|${moneyFine(usd)}`).join(";");
};

function CostChart() {
  return (
    <div className="dchart">
      <div className="dchart-cap">Monthly cost vs resident fleet size</div>
      <div className="dscroll">
        <svg viewBox={`0 0 ${CH.VBW} ${CH.VBH}`} role="img"
          aria-label="Log–log plot of monthly cost versus resident fleet size, one cell to 100,000, for Durable Objects and Cells. Durable Objects is cheaper for a handful of resident cells on its free tier; past that Cells is far cheaper and the gap widens with scale.">
          <defs>
            <clipPath id="plot">
              <rect x={CH.L} y={CH.T} width={CH.W} height={CH.H} />
            </clipPath>
          </defs>
          <rect className="reg" x={CH.L} y={CH.T} width={clx(crossN) - CH.L} height={CH.H} />
          {xminor.map((n) => (
            <line key={"xm" + n} className="g-min" x1={clx(n)} y1={CH.T} x2={clx(n)}
              y2={CH.T + CH.H} />
          ))}
          {yminor.map((c) => (
            <line key={"ym" + c} className="g-min" x1={CH.L} y1={cly(c)} x2={CH.L + CH.W}
              y2={cly(c)} />
          ))}
          {DECADES.map(([n, l]) => (
            <g key={"x" + n}>
              <line className="g-maj" x1={clx(n)} y1={CH.T} x2={clx(n)} y2={CH.T + CH.H} />
              <text className="g-txt" x={clx(n)} y={CH.T + CH.H + 18} textAnchor="middle">{l}</text>
            </g>
          ))}
          {YDEC.map(([c, l]) => (
            <g key={"y" + c}>
              <line className="g-maj" x1={CH.L} y1={cly(c)} x2={CH.L + CH.W} y2={cly(c)} />
              <text className="g-txt" x={CH.L - 9} y={cly(c) + 3.5} textAnchor="end">{l}</text>
            </g>
          ))}
          <rect className="g-frame" x={CH.L} y={CH.T} width={CH.W} height={CH.H} />
          <line className="x-line" x1={clx(crossN)} y1={CH.T} x2={clx(crossN)} y2={CH.T + CH.H} />
          <text className="reg-lbl" x={clx(crossN) + 5} y={CH.T + CH.H - 9}>◄ DO free / cheaper</text>
          <polyline className="c-do" clipPath="url(#plot)"
            points={poly(sampleLine(DOc))} />
          <polyline className="c-cells" clipPath="url(#plot)"
            points={poly(sampleLine(CEc))} />
          <polyline className="c-cellscp" clipPath="url(#plot)"
            points={poly(sampleLine(CEcp))} />
          {DOTS.map((n) => {
            const doC = DOc(n), ceC = CEc(n), cpC = CEcp(n);
            const ratio = Math.round(doC / cpC) + "×";
            const t = `${commas(n)} resident cells — DO ${money(doC)}/mo · Cells ${
              money(ceC)}/mo · with control plane ${money(cpC)}/mo`;
            const inv = cellsInvFor(n);
            const doInv = ([
              [`128 MB × wall-clock × ${commas(n)} − included`,
                Math.max(0, n - SPEC.doFreeCellMo) * SPEC.doPerCellMo],
              ["Workers Paid plan", SPEC.doPlanUSD],
            ] as [string, number][])
              .sort((a, b) => b[1] - a[1])
              .map(([label, usd]) => `${label}|${moneyFine(usd)}`).join(";");
            return [
              <circle key={`do${n}`} cx={clx(n)} cy={cly(doC)} r={4} className="dot-do"
                data-fleet={commas(n)} data-do={money(doC)} data-cells={money(ceC)}
                data-ratio={ratio} data-cellscp={money(cpC)}
                data-inv={doInv}><title>{t}</title></circle>,
              // past the control-plane free tier the dashed line carries the
              // dots — the reader should price the managed path, not hunt for
              // the self-hosted delta
              cpFee(n) > 0 ? null : (
                <circle key={`ce${n}`} cx={clx(n)} cy={cly(ceC)} r={4} className="dot-cells"
                  data-fleet={commas(n)} data-do={money(doC)} data-cells={money(ceC)}
                  data-ratio={ratio} data-cellscp={money(cpC)}
                  data-inv={inv}><title>{t}</title></circle>
              ),
            ];
          })}
          {/* break-even: the lines overlap here, so one dot — cells side,
              so the click shows the full cost inventory at the crossover */}
          <circle cx={clx(crossN)} cy={cly(CEc(crossN))} r={4} className="dot-cells"
            data-fleet={`≈${Math.round(crossN)}`} data-do={moneyFine(DOc(crossN))}
            data-cells={moneyFine(CEc(crossN))} data-save="break-even"
            data-inv={cellsInvFor(crossN)}>
            <title>{`break-even ≈${Math.round(crossN)} resident cells — both ${
              moneyFine(CEc(crossN))}/mo`}</title></circle>
          {/* the control-plane line separates past its free 1,000 cells —
              dots where the fee is real */}
          {[10000, 100000].map((n) => (
            <circle key={`cp${n}`} cx={clx(n)} cy={cly(CEcp(n))} r={4}
              className="dot-cells"
              data-fleet={commas(n)} data-do={money(DOc(n))}
              data-cells={money(CEcp(n))}
              data-ratio={Math.round(DOc(n) / CEcp(n)) + "×"}
              data-side="cells + control plane"
              data-inv={([
                ["managed control plane", cpFee(n)],
                ["self-hosted fleet", CEc(n)],
              ] as [string, number][])
                .sort((a, b) => b[1] - a[1])
                .map(([label, usd]) => `${label}|${moneyFine(usd)}`).join(";")}>
              <title>{`${commas(n)} resident cells with the managed control plane — ${
                money(CEcp(n))}/mo`}</title></circle>
          ))}
          {/* where the paid plan's included duration runs out */}
          <circle cx={clx(SPEC.doFreeCellMo)} cy={cly(SPEC.doPlanUSD)}
            r={4} className="dot-do"
            data-fleet={String(SPEC.doFreeCellMo)}
            data-do={moneyFine(SPEC.doPlanUSD)}
            data-cells={moneyFine(CEc(SPEC.doFreeCellMo))}
            data-save="included duration ends — metering starts"
            data-inv={`Workers Paid plan|${moneyFine(SPEC.doPlanUSD)};128 MB × wall-clock − included|$0.00`}>
            <title>{`${SPEC.doFreeCellMo} resident cells — DO's included duration runs out`}</title></circle>
          {/* the self-hosted floor: one box, no matter how small the fleet */}
          <circle cx={clx(0.1)} cy={cly(CEc(0.1))}
            r={4} className="dot-cells"
            data-fleet="0.1"
            data-do={moneyFine(DOc(0.1))}
            data-cells={moneyFine(CEc(0.1))}
            data-save="self-hosted floor: one box minimum"
            data-inv={cellsInvFor(0.1)}>
            <title>0.1 resident cells — the self-hosted floor: one box minimum</title></circle>
          {/* the modelling assumption, stated where it matters */}
          <circle cx={clx(0.1)} cy={cly(DOc(0.1))}
            r={4} className="dot-do"
            data-fleet="0.1"
            data-do={moneyFine(DOc(0.1))}
            data-cells={moneyFine(CEc(0.1))}
            data-save="paid plan assumed — the free plan covers this at $0"
            data-inv={`Workers Paid plan|${moneyFine(SPEC.doPlanUSD)};128 MB × wall-clock − included|$0.00`}>
            <title>0.1 resident cells — paid plan assumed; the free plan covers this at $0</title></circle>
          <text className="c-lbl-do" x={clx(160)} y={cly(DOc(160)) - 11} textAnchor="middle"
            transform={`rotate(${slopeDeg(DOc, 160)} ${clx(160)} ${cly(DOc(160)) - 11})`}>
            DURABLE OBJECTS</text>
          <text className="c-lbl-cells" x={clx(9000)} y={cly(CEc(9000)) + 18} textAnchor="middle"
            transform={`rotate(${slopeDeg(CEc, 9000)} ${clx(9000)} ${cly(CEc(9000)) + 18})`}>
            CELLS</text>
          <text className="g-title" x={CH.L + CH.W / 2} y={CH.VBH - 6} textAnchor="middle">
            RESIDENT CELLS</text>
          <text className="g-title" transform={`translate(15,${CH.T + CH.H / 2}) rotate(-90)`}
            textAnchor="middle">MONTHLY COST</text>
        </svg>
      </div>
      <div className="dlegend">
        <span><i className="do" />Durable Objects</span>
        <span><i className="cells" />Cells (self-hosted)</span>
        <span><i className="cellscp" />+ managed control plane</span>
      </div>
      <p className="dfoot">Two list-price models. DO: the Workers Paid
        plan — $5/mo plus $4.15 per resident cell-month (128 MB ×
        wall-clock); its free plan covers toy scale at $0 (left data point).
        Cells: 8 GB boxes plus bucket coordination — conservative, since
        bigger machines are cheaper per GB; the dashed line adds the managed
        control plane ($10 per 1,000 resident cells/mo past the first
        1,000). Per-write request costs vary by
        workload and aren't shown. Idle cells hibernate to ~bytes; the
        comparison is resident cells, where DO meters and self-hosting
        doesn't. Click any dot for its itemized bill.</p>
    </div>
  );
}

// Hero claims, one line each — the whole pitch, scannable, no paragraph.
const points = [
  <>Exact <b>Workers and Durable Objects API</b> — no app changes</>,
  <>MIT licensed and self-hostable</>,
  <>State in <b>your own S3 bucket</b>, an open format</>,
  <>Orders of magnitude cheaper at scale</>,
  <>Managed setup and operations, with compute still on your machines</>,
];

const exhibits = [
  {
    cls: "a", tag: "Exhibit A", img: "/evidence/orangecloud.webp",
    href: "https://orangecloud.report/products/durable-objects/",
    alt: "The Orange Cloud Report — Durable Objects review, scored 2 out of 10",
    src: "orangecloud.report", note: "Durable Objects · 2/10",
  },
  {
    cls: "b", tag: "Exhibit B", img: "/evidence/cf-status.webp",
    href: "https://new.cloudflarestatus.com/incidents/kdnfshk5vs51",
    alt: "Cloudflare status page — Durable Objects Increased Errors, Major Impact",
    src: "cloudflarestatus.com", note: "“Increased Errors” · 7 products",
  },
];

const receipts = [
  {
    n: "PLACEMENT", h: "No shared machine to lose",
    p: <>A cell's identity isn't fused to a machine — ownership is a lease in your bucket,
      granted by compare-and-swap. Lose a node and another acquires the lease and restores
      the cell in seconds: your fleet reading your storage, not a vendor restoring a
      placement you can't see.</>,
  },
  {
    n: "BLAST RADIUS", h: "Nothing shared to take you down",
    p: <>Your fleet is single-tenant: your bucket, your nodes, no layer shared with other
      customers or products. No common component whose bad day becomes yours — the failure
      domain stops at your account, by construction.</>,
  },
  {
    n: "LEGIBILITY", h: "A failure you can read",
    p: <>When a cell misbehaves the evidence is on your disk — the ownership record, the
      SQLite and LTX files, logs, and per-cell traces to your own collector. You answer
      “what happened to my cell” with sqlite3 and grep, not a status page that declines to
      say.</>,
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
  { n: "OPEN", h: "MIT engine", p: <><span className="mono">celld</span> runs your whole
      fleet on its own — serving, coordinating, firing its own alarms. Nothing proprietary
      sits on the data path.</> },
  { n: "YOURS", h: "Your data, open format", p: <>State is SQLite + LTX in a bucket on your
      account, readable with <span className="mono">sqlite3</span> or DuckDB while the fleet
      runs.</> },
  { n: "COMPATIBLE", h: "Drop-in for Durable Objects", p: <>Same class contract. Point{" "}
      <span className="mono">wrangler deploy</span> at your fleet; existing objects migrate
      lazily, on first touch.</> },
  { n: "ESCAPE", h: "Leave anytime", p: <>Deploy and operate by hand from documented steps —
      a bundle to the bucket plus one conditional write. The control plane is convenience,
      never a gate.</> },
];

const tiers = [
  {
    hi: false, badge: "Open source", name: "Engine",
    price: <>$0<small> / forever</small></>,
    label: "Everything you need to run a production fleet, self-hosted.",
    items: [
      <>The <span className="mono">celld</span> engine, MIT licensed</>,
      <>Unlimited nodes, unlimited cells</>,
      <>Serving, ownership, hibernation & alarms — self-contained</>,
      <>State in your bucket, open format, yours to read</>,
      <>Never touches our systems:{" "}
        <span className="mono">celld --no-control-plane --bucket s3://…</span></>,
      <>Public source release forthcoming; preview binaries are signed</>,
    ],
    cta: <a className="btn" href={DOCS}>Preview docs and status</a>,
  },
  {
    hi: true, badge: "Managed", name: "Control Plane",
    price: <>$10<small> / 1,000 resident {"cells / mo"}</small></>,
    priceAlt: <>+ managed storage: $0.15 / GB·mo · $45 / M writes</>,
    label: "Run celld on your own machines and network. The Control Plane " +
      "removes setup and operational work without becoming part of the serving or " +
      "ownership path. The first 1,000 resident cells are free.",
    items: [
      <>Browser enrollment and Wrangler deployment history</>,
      <>A managed bucket — the first <span className="mono">celld</span> needs
        no storage setup</>,
      <>Any number of <span className="mono">celld</span> processes share one
        machine's enrollment; each machine is approved separately</>,
      <>Live fleet visibility, credential rotation, restores, and team access</>,
      <>Your machines and traffic; bucket leases remain authoritative</>,
      <>Or bring your own bucket — storage at your provider's list price, the
        rest of the control plane unchanged</>,
    ],
    cta: <a className="btn primary" href={LOGIN}>Start free</a>,
  },
];

// Ordered by what explains the product, not by what's easiest to measure:
// density (why it's cheap), then durability (why it's reliable), then scale, and
// only last the hello-world perf numbers — table stakes, not the pitch.
// Each group still names its evidence class so "MEASURED" means it: density
// slope + durability rows are from p0/RESULTS.md + P0C-FENCING.md; the fleet
// extrapolation and hibernation target are predicted. DENSITY: RSS per active
// cell MEASURED ~4 MB (ry, 2026-07) → ~1,500 resident cells / 8 GB box, the
// number the cost chart also uses.
const KEYCHAR: { g: string; rows: [string, string, string][] }[] = [
  {
    g: "Density — measured slope, extrapolated fleet", rows: [
      ["RAM per resident cell", String(SPEC.rssMB), "MB"],
      [`Resident cells / ${SPEC.boxRamGB} GB box`, `~${cellsPerBoxLabel}`, "cells"],
    ],
  },
  {
    // §4 fencing harness: one-writer holds at 500-way (5,500 attempts, 0
    // violations); RPO 0 to 1,387 rows/s; restore 62 MB / 11 LTX objs in 1.35s.
    g: "Measured — durability under fault injection", rows: [
      ["Writers per cell, guaranteed", "1", ""],
      ["Committed writes lost, hard kill", "0", "rows"],
      ["Restore a 62 MB cell from bucket", "1.35", "s"],
    ],
  },
  {
    g: "Predicted — tolerance stated", rows: [
      ["Hibernated cells / node, disk-bound", "~10k", "cells"],
      ["Failover, lease TTL + restore", `~${SPEC.failoverS}`, "s"],
    ],
  },
  {
    g: "Measured — hello-world cell, 2 vCPU / 8 GB", rows: [
      ["Single static binary, no deps", String(SPEC.binaryMB), "MB"],
      ["Throughput, one cell / one JS thread", commas(SPEC.rps), "req/s"],
      ["Request latency, p50", SPEC.p50ms.toFixed(2), "ms"],
      ["Request latency, p99", SPEC.p99ms.toFixed(2), "ms"],
      ["Wake a hibernated cell", String(SPEC.wakeMs), "ms"],
      ["Dispatch floor, Rust→V8→Rust", String(SPEC.dispatchUs), "µs"],
    ],
  },
];

function SpecSheet() {
  return (
    <div className="keychar">
      <div className="keychar-h">Key characteristics</div>
      {KEYCHAR.map((grp) => (
        <div key={grp.g}>
          <div className="kc-group">{grp.g}</div>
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
      <div className="bar">
        <div className="wrap">
          <span className="mono bar-rev">REV 0.1 · <b className="prelim">PRELIMINARY</b></span>
          <span className="mono bar-right">
            <a href={DOCS}>DOCS</a>
            <a href="/control">LOG IN</a>
          </span>
        </div>
      </div>

      <header className="plate">
        <div className="wrap">
          <div className="hero-head">
            <div className="brand-row">
              <span className="mark hero" aria-hidden="true" />
              <h1 className="partno mono">CELLS</h1>
            </div>
            <h2 className="tagline">Self-hosted <b>Durable Objects</b></h2>
          </div>
          <div className="hero-claims">
            <ul className="points">
              {points.map((p, i) => <li key={i}>{p}</li>)}
            </ul>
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
        <p className="lead mb24">The bucket is the coordinator — no membership
          protocol, no failure detector, no consensus. Ownership is a record in
          your bucket, claimed with one atomic write.</p>
        <BlockDiagram />
      </Section>

      <section id="reliable">
        <div className="wrap">
          <div className="dossier casefile">
            <span className="folder-tab">More reliable</span>
            <p className="lead mb8">An independent review of Durable Objects, and the incident
              that followed. Same model — run it yourself and it fails differently.</p>
            <div className="exhibits">
              {exhibits.map((e) => (
                <a className={`exhibit ${e.cls}`} key={e.tag} href={e.href} target="_blank"
                  rel="noreferrer">
                  <span className="pin">{e.tag}</span>
                  <img src={e.img} alt={e.alt} loading="lazy" decoding="async" width={900} height={715} />
                </a>
              ))}
            </div>
            <p className="lead mb24" style={{ marginTop: 32 }}><b>Why Cells doesn't fail this
              way.</b></p>
            <div className="cards">
              {receipts.map((c) => (
                <div className="card" key={c.n}>
                  <div className="n mono">{c.n}</div>
                  <h4>{c.h}</h4>
                  <p>{c.p}</p>
                </div>
              ))}
            </div>
            <div className="note">We won't promise zero incidents. What we promise is
              structural: a blast radius that stops at your account, and a failure you can
              inspect — both checked by a simulation harness we publish, not asserted on a
              status page.</div>
            <div className="note"><b>And to be clear about the tone:</b> we love Cloudflare.
              The Durable Objects model — a single-threaded object with its own storage,
              addressed by name — is one of the best primitives distributed systems has been
              handed in years, and that design is <b>Kenton Varda</b>'s and the{" "}
              <b>Cloudflare Workers</b> team's. Pointing at one bad day isn't hate; Cells is a
              love letter to their idea. We just think a primitive this good deserves to run
              anywhere.</div>
          </div>
        </div>
      </section>

      <Section title="No lock-in">
        <div className="install mb24">
          <code id="cmd2">
            <span className="p">$</span> CLOUDFLARE_API_BASE_URL=
            <span className="a">https://celld.dev/client/v4</span>{" "}
            wrangler deploy
          </code>
          <Copy />
        </div>
        <p className="lead mb8">That's the migration. One env var, and{" "}
          <span className="mono">wrangler deploy</span> ships the app you already have to a
          fleet you already own.</p>
        <p className="lead mb24">The MIT engine runs that fleet alone, and your state is SQLite
          in a bucket <b>on your account</b> — an open format you can read while the fleet
          runs. Nothing here is ours to hold over you: the engine is four pieces of
          infrastructure the industry already runs on, none of them under our control.</p>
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
          <div className="shead"><h2 className="stitle">Pricing</h2></div>
          <p className="lead mb8">The engine is free forever. The Managed Control Plane is
            priced on resident cells — the same axis as the chart above — with the first
            1,000 free and an included development bucket. It never moves your compute or
            changes the runtime API.</p>
          <div className="tiers">
            {tiers.map((t) => (
              <div className={t.hi ? "tier hi" : "tier"} key={t.name}>
                {t.hi ? null : <Sticker />}
                <div className="badge">{t.badge}</div>
                <h3>{t.name}</h3>
                <div className="price">{t.price}</div>
                {"priceAlt" in t
                  ? <div className="price-alt mono">{(t as { priceAlt: ReactNode }).priceAlt}</div>
                  : null}
                <p className="plabel">{t.label}</p>
                <ul>{t.items.map((it, i) => <li key={i}>{it}</li>)}</ul>
                {t.cta}
              </div>
            ))}
          </div>
          <div className="note"><b>Pricing.</b> The Managed Control Plane counts
            resident cells across your fleet; the first 1,000 are free, then
            $10 per 1,000 per month. The open standalone path remains the $0
            floor — leave anytime, nothing changes on your machines.</div>
        </div>
      </section>

      <footer>
        <div className="wrap">
          <span className="mono">CELLS · open source · MIT · Rev 0.1</span>
          <span className="mono"><b className="prelim">PRELIMINARY</b> — figures measured
            2026-07 on 2 vCPU / 8 GB, single tenant</span>
          <span className="mono"><a href={DOCS}>celld.dev/docs</a></span>
        </div>
      </footer>
    </>
  );
}
