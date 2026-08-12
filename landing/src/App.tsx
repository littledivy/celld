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
    <button className="copy" type="button" data-done="0" aria-label="Copy">
      <svg
        className="ic-copy"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <rect x="9" y="9" width="13" height="13" rx="2" />
        <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
      </svg>
      <svg
        className="ic-done"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2.4"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <path d="M20 6 9 17l-5-5" />
      </svg>
    </button>
  );
}

function QuickStart() {
  return (
    <div className="quickstart">
      {/* the size comes from SPEC so it cannot drift from the spec sheet */}
      <div className="install-lbl">
        Install the {SPEC.binaryMB} MB static executable
      </div>
      <div className="install">
        <code>
          <span className="p">$</span> curl -fsSL{" "}
          <a href="/install.sh">celld.dev/install.sh</a> | sh
        </code>
        <Copy />
      </div>
      <div className="install-lbl">Or run the docker container</div>
      <div className="install">
        <code>
          <span className="p">$</span> docker run{" "}
          <a href="https://github.com/denoland/celld/pkgs/container/celld">
            ghcr.io/denoland/celld
          </a>
        </code>
        <Copy />
      </div>
      {
        /* The north star (wiki/north-star.md) as a thing you can paste: the
          product is meant to be reachable from one sentence, so show the
          sentence rather than describe the property. Two VMs is the run
          wiki/north-star-round-7-friction-log.md actually records. */
      }
      <div className="install-lbl">Or just tell your agent</div>
      <div className="install prompt">
        <code>
          <span className="p">❯</span>{" "}
          create a distributed chat app with vite, use celld.dev and{" "}
          <a href="https://exe.dev">exe.dev</a>, 2 VMs
        </code>
        <Copy />
      </div>
    </div>
  );
}

// Boundary schematic. Everything on the data path — nodes dense with cells,
// the bucket, request and response — sits inside one solid boundary marked
// YOURS. Hand-laid twice, landscape and portrait, swapped by CSS at 640px so
// phones get a readable drawing instead of a scaled-down or sideways-scrolling
// one.
// The two drawings show different things, so they cannot share one
// description: the landscape has three nodes, the portrait has one stacked
// above the bucket.
//
// Neither draws the peer links between nodes. They are real — a request that
// lands on a node that does not own the cell takes one hop to the owner — but
// every node can reach every other, so an honest drawing is a full mesh, and a
// mesh reads as the cluster protocol celld does not have. The bucket is the
// coordinator; the drawing says only that.
const SCH_ALT_COMMON =
  "which records who owns each cell and holds cell state as SQLite plus tens " +
  "of thousands of inactive cells. Traffic enters and leaves only through " +
  "this boundary.";
const SCH_ALT_L =
  "Schematic. A boundary labelled 'your infrastructure' contains three celld " +
  "nodes, each dense with hundreds of live cells, and your S3 bucket, " +
  SCH_ALT_COMMON +
  " Every node exchanges state with the one bucket, and requests and " +
  "responses reach every node.";
const SCH_ALT_P =
  "Schematic. A boundary labelled 'your infrastructure' contains a celld " +
  "node dense with live cells above your S3 bucket, " +
  SCH_ALT_COMMON +
  " The node exchanges state with the bucket, and requests and responses " +
  "reach the node from outside the boundary.";

// The three node cards' top edges. 104 tall each, 60 apart, centred on the
// bucket so the middle node's bucket wire runs dead straight.
const NODE_YS = [183, 347, 511];

// Cell-grid pitch. Grid origins stay multiples of 8 so the shared <pattern>
// tiles align with each grid's edge.
const CELL = 8;

// One pitch for both grids — an inactive cell is the same cell, just hollow.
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
  // The shared cell <pattern> tiles from the SVG origin on the CELL pitch, so
  // the grid's own origin must land on that pitch too — otherwise the first
  // and last columns are sliced mid-cell and the edge looks clipped.
  const ax = Math.round(x / CELL) * CELL;
  const ay = Math.round(y / CELL) * CELL;
  return (
    <rect
      fill={`url(#${idle ? "hib" : "live"}-${v})`}
      x={ax}
      y={ay}
      width={cols * CELL - 2.5 + pad}
      height={rows * CELL - 2.5 + pad}
    />
  );
}

function SchDefs({ v }: { v: string }) {
  return (
    <defs>
      {
        /* The only arrowhead left: the portrait drawing's one-way ingress and
          egress wires. Two-way connections are plain lines — a head at each
          end states a direction the drawing does not mean. */
      }
      <marker
        id={`ahg-${v}`}
        markerWidth="9"
        markerHeight="9"
        refX="6.5"
        refY="3"
        orient="auto-start-reverse"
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

// One node: celld on its own VM, dense with live cells. A fleet is however
// many you run — the deep bucket leaves room to draw three of them rather
// than recede a stack behind one, so every node visibly shares the bucket.
// `sub` is carried by the last card only; three copies of one caption is
// noise, and the drawing already says the cards are alike.
function SchNodes({ v, x, y, w, cols, rows, sub }: {
  v: string;
  x: number;
  y: number;
  w: number;
  cols: number;
  rows: number;
  sub?: boolean;
}) {
  const gx = x + 20, gy = y + 40; // gx, gy multiples of 8
  const h = rows * CELL + 64;
  return (
    <g>
      <rect className="sch-box" x={x} y={y} width={w} height={h} rx="6" />
      <text className="sch-lbl" x={gx} y={y + 24}>celld on its own VM</text>
      <Grid v={v} x={gx} y={gy} cols={cols} rows={rows} />
      {sub && (
        <text className="sch-sub" x={gx} y={gy + rows * CELL + 14}>
          each cell is one sqlite database
        </text>
      )}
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
  const gx = x + 20, gy = y + 64; // both must land on multiples of 8, or the
  //                                 pattern slices the outer row of cells
  return (
    <g>
      <rect
        className="sch-bucket"
        x={x}
        y={y}
        width={w}
        height={rows * CELL + 94}
        rx="8"
      />
      <text className="sch-lbl" x={cx} y={y + 28} textAnchor="middle">
        YOUR S3 BUCKET
      </text>
      <text className="sch-sub" x={cx} y={y + 48} textAnchor="middle">
        SQLite / LTX
      </text>
      <Grid v={v} x={gx} y={gy} cols={cols} rows={rows} idle />
      <text
        className="sch-sub"
        x={cx}
        y={gy + rows * CELL + 16}
        textAnchor="middle"
      >
        10,000s of inactive cells
      </text>
    </g>
  );
}

function SchLandscape() {
  return (
    <svg
      className="sch-l"
      viewBox="0 0 880 760"
      role="img"
      aria-label={SCH_ALT_L}
    >
      <SchDefs v="l" />
      <rect
        className="sch-yours"
        x="14"
        y="46"
        width="852"
        height="696"
        rx="10"
      />
      <text className="sch-lbl" x="30" y="72">YOUR INFRASTRUCTURE</text>
      {
        /* Same 34 columns as a node, twelve times the rows: the bucket runs
          off down the page while a whole node is five rows tall. The
          disproportion is the drawing's only job. */
      }
      <SchBucket v="l" x={70} y={112} w={312} cols={34} rows={60} />
      {
        /* Three nodes, not one card with a stack behind it. Every node holds
          its own live cells and reaches the same bucket, so the fan-out is
          drawn rather than implied. Traffic arrives on all three. */
      }
      {NODE_YS.map((y, i) => (
        <SchNodes
          key={y}
          v="l"
          x={498}
          y={y}
          w={264}
          cols={28}
          rows={5}
          sub={i === NODE_YS.length - 1}
        />
      ))}
      {
        /* Plain lines, edge to edge: these carry traffic both ways, so a head
          at each end states a direction the drawing does not mean. x2 is the
          node's left edge, not short of it. */
      }
      {NODE_YS.map((y) => (
        <line
          key={`b${y}`}
          className="sch-wire"
          x1="382"
          y1={y + 52}
          x2="498"
          y2={y + 52}
        />
      ))}
      <text className="sch-wlbl" x="429" y={NODE_YS[1] + 42} textAnchor="middle">
        LTX
      </text>
      {
        /* One traffic rail down the outside with a spur into each node:
          requests reach any node and its response leaves the same way. Two
          separate rails would have to cross each other to do this. */
      }
      <line
        className="sch-wire hot"
        x1="812"
        y1="6"
        x2="812"
        y2={NODE_YS[2] + 52}
      />
      {NODE_YS.map((y) => (
        <line
          key={`t${y}`}
          className="sch-wire hot"
          x1="812"
          y1={y + 52}
          x2="762"
          y2={y + 52}
        />
      ))}
      <text className="sch-wlbl" x="800" y="26" textAnchor="end">
        requests / responses
      </text>
    </svg>
  );
}

function SchPortrait() {
  return (
    <svg
      className="sch-p"
      viewBox="0 0 420 680"
      role="img"
      aria-label={SCH_ALT_P}
    >
      <SchDefs v="p" />
      <rect
        className="sch-yours"
        x="10"
        y="62"
        width="400"
        height="596"
        rx="10"
      />
      <text className="sch-lbl" x="24" y="86">
        YOUR INFRASTRUCTURE
      </text>
      {
        /* Traffic lands directly on the fleet; state flows to the bucket
          below. Both wires sit in the right half so neither crosses the
          left-aligned boundary label, and each keeps a visible tail
          outside the boundary it crosses. */
      }
      <line
        className="sch-wire hot"
        x1="230"
        y1="30"
        x2="230"
        y2="118"
        markerEnd="url(#ahg-p)"
      />
      <line
        className="sch-wire hot"
        x1="340"
        y1="120"
        x2="340"
        y2="30"
        markerEnd="url(#ahg-p)"
      />
      <text className="sch-wlbl" x="230" y="16" textAnchor="middle">
        requests
      </text>
      <text className="sch-wlbl" x="340" y="16" textAnchor="middle">
        responses
      </text>
      {/* One node at phone width: three cards and a traffic rail need
        horizontal room this drawing does not have, and the bucket's depth
        already carries the point. */}
      <SchNodes
        v="p"
        x={30}
        y={120}
        w={360}
        cols={40}
        rows={3}
        sub
      />
      {/* node bottom edge to bucket top edge, no heads — same as landscape */}
      <line
        className="sch-wire"
        x1="210"
        y1="208"
        x2="210"
        y2="256"
      />
      <text className="sch-wlbl" x="222" y="236">
        LTX
      </text>
      <SchBucket v="p" x={30} y={256} w={360} cols={40} rows={32} />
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
// 100k. Inactive cells cost ~nothing — including alarm-bearing ones, which
// go inactive behind durable wake entries and cost the fleet one O(due)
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
  rssMB: 0.47, //       MEASURED 2026-08-11 on the v0.2.0 candidate (807b886d),
  //                    voc-c-4c EPYC node: 471 KB marginal per resident cell,
  //                    linear to 2,500 cells, each cell's SQLite open. Shared
  //                    isolates via v8::Locker (32 cells/isolate). Same-day
  //                    same-node v0.1.0 control: 3.4 MB/cell, thread-per-cell
  //                    (tests/lab/chart/data/density-v0{1,2}0-*.json,
  //                    wiki/launch/charts/09-density-compare.svg)
  boxRamGB: 8, //       reference node (spec-sheet density basis)
  residentCellsPerNode: 2500, // the largest count the density slope was
  //                         MEASURED at on v0.2.0 (linear to 2,500; ~1.2 GB
  //                         of 8 used), and the 2026-08-11 release-lab fleet
  //                         held 2,200-2,800 residents per node under
  //                         sustained load. The memory-extrapolated ceiling
  //                         is far higher and is deliberately not monetized:
  //                         the remainder is churn, activation, file cache,
  //                         and CPU headroom.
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
  // MEASURED, stateless worker-bench /worker/noop, mac localhost, oha, one JS
  // thread (ry, 2026-08-04, after cutting per-request logging + the core routing
  // hop — commit 05a31c0). ~94k flat across 1/4/8 workers; the old fixed-host
  // bombardier figure was 90,357. Mac loopback-bound at this point; a 2 vCPU /
  // 8 GB node localhost run is the follow-up for the labelled hardware.
  rps: 94000,
  p50ms: 0.2,
  p99ms: 0.3,
  // MEASURED components, local M-series (retired wiki log, 2026-08-03 bytecode-cache
  // entry): cached bootstrap 1.2–1.5 ms + SQLite open ~1.3 ms + hibernation-
  // snapshot restore ~1 ms, zero bucket ops. Whole-path wake, not the old bare
  // isolate 1.28 ms. Fleet vCPUs are slower: activation p50 35.9 ms on vc2.
  wakeMs: 4,
  // MEASURED (ry, 2026-08-04): ~90 ms against a region-local object store —
  // WAL→LTX capture ~1.3 ms plus one R2 PUT. The earlier ~200 ms figure came
  // from a non-region-local bucket (320 ms cross-continent). One round-trip
  // *is* the RPO=0 floor (celld/docs/testing.md).
  durableWriteMs: 90,
  // MEASURED (celld/docs/testing.md): a ten-node 4 vCPU / 8 GB fleet held
  // 20,000 concurrent WebSockets — 2,000/node sustained. A single ewr node
  // held ~2,900, limited by the driver, not the node.
  wsPerNode: 2000,
  // MEASURED 2026-08-04 — x86_64-linux release, stripped, on disk, after
  // the aws-sdk removal and single-crypto-backend consolidation; the
  // gzipped download install.sh fetches is 21.4 MB.
  binaryMB: 58, //      single static celld binary
  casMs: 6,
  // MEASURED (retired wiki log, 2026-08-04 ewr fleet): SIGKILL one of three nodes
  // under load, survivors re-acquired its cells from the bucket, full recovery
  // by ~20 s with all 40 rooms verified identical — zero acked loss. The
  // ten-node halt-two run saw ~11 s at the tail.
  failoverS: 20,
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
// n = resident cells — the only ones you pay for (inactive cells are ~free).
// DO, on the paid plan: the $5/mo subscription plus marginal duration beyond
// the ~1.2 resident cells it includes. (The free plan covers ~1 resident
// cell at $0 — stated in the caption; a log axis cannot draw zero.)
const DOc = (n: number) =>
  SPEC.doPlanUSD + Math.max(0, n - SPEC.doFreeCellMo) * SPEC.doPerCellMo;
// Cells self-hosted: whole 8 GB nodes (≥1, 2,500 residents each) + the S3 costs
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
// whole-node boundaries into a misleading smooth diagonal.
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
// On-screen angle (deg) of a cost line at n, from two points `spread` apart —
// so a curve label can be rotated to sit along the line it names. A staircase
// needs a wide spread: a tight secant at a step boundary measures the riser,
// not the trend the eye follows.
const slopeDeg = (f: (n: number) => number, n: number, spread = 1.25) => {
  const a = n / spread, b = n * spread;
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
// A ratio only reads as a saving where celld is actually cheaper. Left of the
// crossover Durable Objects' free tier wins, and the dot says so rather than
// rounding 0.85 to "1× cheaper" over a higher celld price. One decimal below
// 10×, because 8.5× and 8× are different claims.
const ratioText = (doC: number, cellsC: number) => {
  if (cellsC > doC) return "Durable Objects is cheaper here";
  const r = doC / cellsC;
  return `${r < 10 ? r.toFixed(1) : Math.round(r)}× cheaper`;
};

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
          aria-label="Log–log plot of monthly cost versus resident fleet size, one cell to 100,000, for Durable Objects and self-hosted celld. celld adds whole 8 GB nodes in 2,500-resident-cell steps. Durable Objects is cheaper for a handful of resident cells on its free tier; past that celld is far cheaper and the gap widens with scale."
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
            const t = `${commas(n)} resident cells — DO ${
              money(doC)
            }/mo · celld ${money(cellsC)}/mo`;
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
                data-save={ratioText(doC, cellsC)}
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
              data-save={ratioText(DOc(n), CEm(n))}
              data-inv={cellsInvFor(n)}
            >
              <title>
                {`${commas(n)} resident cells — ${money(CEm(n))}/mo`}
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
            data-head="Under one resident cell"
            data-do={moneyFine(DOc(0.1))}
            data-cells={moneyFine(CEm(0.1))}
            data-save="paid plan assumed — the free plan covers this at $0"
            data-inv={`Workers Paid plan|${
              moneyFine(SPEC.doPlanUSD)
            };128 MB × wall-clock − included|$0.00`}
          >
            <title>
              Under one resident cell — paid plan assumed; the free plan covers
              this at $0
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
            x={clx(25000)}
            y={cly(CEm(25000)) - 13}
            textAnchor="middle"
            transform={`rotate(${slopeDeg(CEm, 25000, 2)} ${clx(25000)} ${
              cly(CEm(25000)) - 13
            })`}
          >
            CELLD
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
          celld: whole {money(SPEC.boxUSD)} / {SPEC.boxRamGB}{" "}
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
  // The boldest claim on the page carries its own evidence: a pointer to
  // the compat matrix that scopes it.
  <>
    Your Workers and Durable Objects code runs unchanged{" "}
    <a className="aside" href={`${DOCS}/cloudflare-compat`}>
      (supported APIs →)
    </a>
  </>,
  "Your data lives in a bucket you own",
  "Orders of magnitude cheaper at scale",
];

// Both screenshots are of live public pages, and each is a link to the page it
// shows. Say so on the exhibit: unattributed evidence in a folder marked
// "evidence" reads as something we made, which is the opposite of the point.
const exhibits = [
  {
    cls: "a",
    img: "/evidence/orangecloud.webp",
    href: "https://orangecloud.report/products/durable-objects/",
    cite: "orangecloud.report · 12 July 2026",
    alt: "The Orange Cloud Report — Durable Objects review, scored 2 out of 10",
  },
  {
    cls: "b",
    img: "/evidence/cf-status.webp",
    href: "https://new.cloudflarestatus.com/incidents/kdnfshk5vs51",
    cite: "cloudflarestatus.com · 16 July 2026",
    alt:
      "Cloudflare status page — Durable Objects Increased Errors, Major Impact",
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
        record, the SQLite and LTX files, and the logs. You answer “what
        happened to my cell” with sqlite3 and grep, not a status page that
        declines to say.
      </>
    ),
  },
];

// The lock-in argument as one equation on a whiteboard: every load-bearing
// piece is open infrastructure someone else already maintains, and the whole
// thing rests on S3. Hand-lettered — the one deliberately playful beat.
const CHALK_PARTS = [
  { n: "V8", c: "c-v8", href: "https://v8.dev" },
  { n: "SQLite", c: "c-sqlite", href: "https://www.sqlite.org" },
  { n: "LTX", c: "c-lite", href: "https://github.com/superfly/ltx" },
];

function Chalkboard() {
  return (
    <div className="chalkboard-wrap">
      <div className="chalkboard">
        <div className="chalk-body">
          <span className="mark chalk-mark" aria-hidden="true" />
          <div className="chalk-eq">
            <span className="c-brand">celld</span>
            <span className="c-op">=</span>
            {CHALK_PARTS.map((p, i) => (
              <span key={p.n} className="chalk-term">
                {i > 0 && <span className="c-op">+</span>}
                <a
                  className="chalk-link"
                  href={p.href}
                  target="_blank"
                  rel="noopener"
                >
                  <span className={p.c}>{p.n}</span>
                </a>
              </span>
            ))}
          </div>
          <div className="chalk-note">
            a stateful distributed system that rests entirely on S3
          </div>
          {/* LTX is the term the code uses and the format celld writes, but
              almost nobody knows it by that name. Name the work it comes
              from, on the one panel that lists what celld is made of. */}
          <div className="chalk-credit">
            LTX is Litestream's replica format, from{" "}
            <a
              className="chalk-link"
              href="https://github.com/benbjohnson/litestream"
              target="_blank"
              rel="noopener"
            >
              Ben Johnson
            </a>
          </div>
          <div className="chalk-cta">
            <a className="btn primary" href={DOCS}>Read the docs →</a>
          </div>
        </div>
      </div>
    </div>
  );
}

// The page ended on the chalkboard with nowhere to find the licence, the
// source, or a release. Link them rather than leave a visitor to guess.
function Footer() {
  return (
    <footer className="foot">
      <div className="wrap foot-inner">
        <span className="mono">celld</span>
        <nav>
          <a href={GITHUB}>Source</a>
          <a href={`${GITHUB}/releases`}>Releases</a>
          <a href={DOCS}>Docs</a>
          <a href={`${DOCS}/security`}>Security</a>
          <a href={`${GITHUB}/blob/main/LICENSE`}>Apache-2.0</a>
        </nav>
        <span className="foot-org">Deno Land Inc.</span>
      </div>
    </footer>
  );
}

// The per-cell month: whole-node price + fleet-scaling bucket costs at the
// published density, same model the chart draws.
const perCellMoUSD = boxCost(SPEC.residentCellsPerNode) /
  SPEC.residentCellsPerNode;

// Ordered by what explains the product: durability (why it's trustworthy),
// speed, then density & cost (why it's cheap), then the compatibility promise.
// Each value carries its provenance where SPEC defines it — "MEASURED" means a
// retired-wiki-log or p0 entry names the run (git show 1100d816:wiki/history/log.md). Durability rows: P0C-FENCING.md
// (one-writer holds at 500-way) and the 2026-08-04 ewr fleet (SIGKILL, zero
// acked loss). Density: RSS MEASURED 471 KB/cell on v0.2.0 (was 3.4 MB
// thread-per-cell, same node and hour), model capped at 2,500 residents per
// 8 GB node so the extrapolated remainder stays headroom, not
// sellable capacity. $/cell-month is MODELED from that density and list
// prices. Hello bench: 2 vCPU / 8 GB, one cell / one JS thread, all 2xx.
const KEYCHAR: {
  g: string;
  rows: [string, string, string, string?][];
}[] = [
  {
    g: "Durability",
    rows: [
      ["Writers per cell (epoch-fenced)", "1", ""],
      ["Acknowledged writes lost on kill", "0", "RPO=0"],
      [
        "Durable write latency (region-local)",
        `~${SPEC.durableWriteMs}`,
        "ms",
      ],
      ["Failover after node loss, 0 lost", `~${SPEC.failoverS}`, "s"],
    ],
  },
  {
    g: "Speed (warm)",
    rows: [
      [
        "Stateless request p50 / p99",
        `${SPEC.p50ms.toFixed(1)} / ${SPEC.p99ms.toFixed(1)}`,
        "ms",
      ],
      [
        "Stateless throughput / worker thread",
        `~${Math.round(SPEC.rps / 1000)}k`,
        "req/s",
      ],
      // Hibernated, not inactive: this wake keeps the cell on its node and
      // does zero bucket work. The inactive-cell activation is deliberately
      // not published beside it -- the only measurements we have span
      // 0.11-2.43 s, track LTX chain depth rather than cell size
      // (history/p0/P0D-PROTOCOL.md), and predate celld-ltx. A single number
      // there would be a number without its conditions.
      ["Wake a hibernated cell", `~${SPEC.wakeMs}`, "ms"],
    ],
  },
  {
    g: "Density & cost",
    rows: [
      ["RAM per resident cell", String(SPEC.rssMB), "MB"],
      [
        `Resident cells / ${SPEC.boxRamGB} GB node`,
        cellsPerBoxLabel,
        "cells",
      ],
      ["Inactive cell cost", "~0", "bucket ops"],
      ["$ / resident cell-month", `~$${perCellMoUSD.toFixed(2)}`, ""],
      // [
      //   `Concurrent WebSockets / ${SPEC.boxRamGB} GB node`,
      //   `~${commas(SPEC.wsPerNode)}`,
      //   "",
      // ],
    ],
  },
  {
    g: "Compatibility",
    rows: [
      ["Supported Workers/DO APIs", "docs →", "", "/docs/cloudflare-compat"],
    ],
  },
];

// docs/testing.md: "A number without its conditions has no value." The table
// obeys its own rule here rather than in a page nobody reaches from the hero.
function SpecConditions() {
  return (
    <ol className="dfoot kc-foot">
      <li>
        Speed and density: one node, trivial cells, an Apple M-series laptop
        over loopback. Fleet vCPUs are slower — activation p50 is 35.9 ms on a
        2 vCPU node.
      </li>
      <li>
        Durability: a 4 vCPU / 8 GB fleet in one region, against a region-local
        bucket. Failover is SIGKILL of a loaded node with every room verified
        after recovery. <a href={`${DOCS}/testing`}>How this is measured →</a>
      </li>
    </ol>
  );
}

function SpecSheet() {
  return (
    <div className="keychar">
      <div className="keychar-h">Key characteristics</div>
      {KEYCHAR.map((grp) => (
        <div key={grp.g || "general"}>
          {grp.g && <div className="kc-group">{grp.g}</div>}
          {grp.rows.map(([name, val, unit, href]) => (
            <div className="kc-row" key={name}>
              <span className="kc-name">{name}</span>
              <span className="kc-val">
                {href ? <a href={href}>{val}</a> : val}
              </span>
              <span className="kc-unit">{unit}</span>
            </div>
          ))}
        </div>
      ))}
      <SpecConditions />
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
              self-hosted, distributed <b>Durable Objects</b>
            </h2>
          </div>
          <div className="hero-claims">
            <div className="hero-copy">
              <ul className="points">
                {points.map((p, i) => <li key={i}>{p}</li>)}
              </ul>
              <div className="hero-links">
                <a className="btn" href={GITHUB}>
                  <GithubMark /> GitHub
                </a>
                <a className="btn primary" href={DOCS}>Read the docs →</a>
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
          with one atomic write. celld's built-in replicator continuously
          ships each cell's SQLite state to that bucket as LTX segments.
        </p>
        <BlockDiagram />
      </Section>

      <section id="reliable">
        <div className="wrap">
          <div className="dossier casefile">
            <span className="folder-tab">Reliability</span>
            <p className="lead mb8">
              Durable Objects is a strong programming model. celld keeps that
              model while moving placement, state, and operational evidence into
              infrastructure you choose.
            </p>
            <div className="exhibits">
              {exhibits.map((e) => (
                <a
                  className={`exhibit ${e.cls}`}
                  key={e.cls}
                  href={e.href}
                  target="_blank"
                  rel="noreferrer"
                >
                  <img
                    src={e.img}
                    alt={e.alt}
                    loading="lazy"
                    decoding="async"
                    width={900}
                    height={715}
                  />
                  <span className="exhibit-cite mono">
                    {e.cite} <span aria-hidden="true">↗</span>
                  </span>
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
              provider, and your operational choices.
            </div>
            <div className="note">
              <b>And to be clear about the tone:</b>{" "}
              we love Cloudflare — this very page is served by a Cloudflare
              Worker. The Durable Objects model — a single-threaded
              object with its own storage, addressed by name — is one of the
              best primitives distributed systems has been handed in years, and
              that design is <b>Kenton Varda</b>'s and the{" "}
              <b>Cloudflare Workers</b>{" "}
              team's. celld is a love letter to their idea; a primitive this
              good deserves to run anywhere.
            </div>
          </div>
        </div>
      </section>

      <section className="constructed">
        <div className="wrap">
          <Chalkboard />
        </div>
      </section>

      <Footer />
    </>
  );
}
