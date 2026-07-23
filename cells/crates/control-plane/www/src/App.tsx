// The Cells marketing page, authored in React and rendered to static HTML at
// build time (prerender.ts). No client-side React — the only shipped script is
// src/enhance.js (theme toggle + copy button), pure progressive enhancement.
//
// Structure follows the pitch: cheaper, more reliable, no lock-in — the hero
// strip and the first three sections.
import type { ReactNode } from "react";

const GITHUB = "https://github.com/denoland/cells";

function Section(
  { num, title, last, children }:
    { num: string; title: string; last?: boolean; children: ReactNode },
) {
  return (
    <section className={last ? "last" : undefined}>
      <div className="wrap">
        <div className="shead">
          <span className="snum">{num}</span>
          <h2 className="stitle">{title}</h2>
        </div>
        {children}
      </div>
    </section>
  );
}

function Copy() {
  return <button className="copy mono" type="button" data-done="0">COPY</button>;
}

// Datasheet functional-block diagram: two celld nodes coordinating only through
// one shared bucket (no node-to-node link, no consensus). Static SVG, themed.
function BlockDiagram() {
  return (
    <div className="sch">
      <div className="sch-cap">Fig. 2 · The bucket is the coordinator</div>
      <div className="dscroll">
        <svg viewBox="0 0 920 260" role="img"
          aria-label="Functional block diagram: two celld nodes each hold live cells and coordinate only through one shared S3 bucket that holds ownership, state and leases. No node-to-node link and no consensus; a request or alarm wakes a cell.">
          <defs>
            <marker id="ah" markerWidth="9" markerHeight="9" refX="6.5" refY="3" orient="auto">
              <path className="ah-f" d="M0,0 L6.5,3 L0,6 Z" />
            </marker>
            <marker id="ahg" markerWidth="9" markerHeight="9" refX="6.5" refY="3" orient="auto">
              <path className="ah-g" d="M0,0 L6.5,3 L0,6 Z" />
            </marker>
          </defs>
          <rect className="sch-box" x="44" y="76" width="200" height="124" rx="6" />
          <text className="sch-lbl" x="60" y="100">celld — node A</text>
          <rect className="sch-cell" x="60" y="118" width="22" height="22" rx="3" />
          <rect className="sch-cell" x="92" y="118" width="22" height="22" rx="3" />
          <rect className="sch-cell idle" x="124" y="118" width="22" height="22" rx="3" />
          <text className="sch-sub" x="60" y="176">live cells + SQLite</text>

          <rect className="sch-box" x="676" y="76" width="200" height="124" rx="6" />
          <text className="sch-lbl" x="692" y="100">celld — node B</text>
          <rect className="sch-cell" x="692" y="118" width="22" height="22" rx="3" />
          <rect className="sch-cell idle" x="724" y="118" width="22" height="22" rx="3" />
          <rect className="sch-cell idle" x="756" y="118" width="22" height="22" rx="3" />
          <text className="sch-sub" x="692" y="176">live cells + SQLite</text>

          <rect className="sch-bucket" x="390" y="56" width="140" height="164" rx="8" />
          <text className="sch-lbl" x="460" y="84" textAnchor="middle">S3 BUCKET</text>
          <text className="sch-sub" x="460" y="110" textAnchor="middle">ownership · CAS</text>
          <text className="sch-sub" x="460" y="130" textAnchor="middle">state · LTX</text>
          <text className="sch-sub" x="460" y="150" textAnchor="middle">leases + wakes</text>
          <rect className="sch-cell idle" x="449" y="168" width="22" height="22" rx="3" />
          <text className="sch-sub" x="460" y="208" textAnchor="middle">hibernated</text>

          <line className="sch-wire" x1="244" y1="138" x2="386" y2="138"
            markerStart="url(#ah)" markerEnd="url(#ah)" />
          <text className="sch-wlbl" x="315" y="130" textAnchor="middle">CAS · LTX</text>
          <line className="sch-wire" x1="676" y1="138" x2="534" y2="138"
            markerStart="url(#ah)" markerEnd="url(#ah)" />
          <text className="sch-wlbl" x="605" y="130" textAnchor="middle">CAS · LTX</text>

          <line className="sch-wire hot" x1="144" y1="32" x2="144" y2="74" markerEnd="url(#ahg)" />
          <text className="sch-wlbl" x="144" y="24" textAnchor="middle">request / alarm</text>
        </svg>
      </div>
    </div>
  );
}

// ---- data ---------------------------------------------------------------
// Datasheet cost plot: monthly $ vs RESIDENT fleet size, both log, one cell to
// 100k. Idle cells hibernate for ~nothing, so the only axis that matters is how
// many are resident at once — two lines, no residency knob. DO bills each
// resident cell 128 MB × wall-clock (~$4.15/mo) with a small free tier; Cells
// pays for boxes (~1 per cellsPerBox) plus the control-plane fee. Left of the
// crossover DO's free tier is cheaper (we say so); past it Cells pulls away.
// Cells square: X spans 5 decades, Y spans 6, so W:H = 5:6.
const CH = { L: 74, T: 16, W: 380, H: 456, VBW: 496, VBH: 522 };
const clx = (n: number) => CH.L + Math.log10(n) / 5 * CH.W; //  1 .. 100k resident cells
const cly = (c: number) => CH.T + CH.H * (1 - Math.log10(c) / 6); // $1 .. $1M
const DECADES: [number, string][] = [[1, "1"], [10, "10"], [100, "100"], [1000, "1k"],
  [10000, "10k"], [100000, "100k"]];
const YDEC: [number, string][] = [[1, "$1"], [10, "$10"], [100, "$100"], [1000, "$1k"],
  [10000, "$10k"], [100000, "$100k"], [1000000, "$1M"]];
const xminor: number[] = [];
for (const e of [0, 1, 2, 3, 4]) for (let m = 2; m <= 9; m++) xminor.push(m * 10 ** e);
const yminor: number[] = [];
for (const e of [0, 1, 2, 3, 4, 5]) for (let m = 2; m <= 9; m++) yminor.push(m * 10 ** e);

// ── Single source of truth ──────────────────────────────────────────────
// State what we've measured (or will soon); derive the rest. Flip a number here
// and the chart, spec table, pricing and copy all move together.
const SPEC = {
  rssMB: 4, //          MEASURED ~4 MB RSS per active cell (ry, 2026-07, still optimising)
  boxRamGB: 8, //       reference node
  usableFrac: 0.75, //  usable RAM after OS + celld base
  boxUSD: 8, //         $/mo, 8 GB Hetzner-class box
  doPerCellMo: 4.15, // DO duration billing at 100% residency ($/cell-mo, their tariff)
  doFreeCellMo: 1.2, // DO free tier ≈ 1.2 always-resident cell-months (400k GB-s)
  cpPer1k: 2, //        control plane: $ per 1,000 cells / mo
  cpFreeCells: 1000, // free tier
  dispatchUs: 0.14, restoreS: 1.0, casMs: 6, waMs: 5, failoverS: 32,
};
const cellsPerBox = Math.floor(SPEC.boxRamGB * 1024 * SPEC.usableFrac / SPEC.rssMB);
const ramPerCellUSD = SPEC.boxUSD / cellsPerBox;
// n = resident cells — the only ones you pay for (idle cells hibernate ~free).
const DOc = (n: number) => Math.max(1, (n - SPEC.doFreeCellMo) * SPEC.doPerCellMo);
const CEc = (n: number) =>
  Math.max(SPEC.boxUSD, n * ramPerCellUSD) +
  Math.max(0, n - SPEC.cpFreeCells) / 1000 * SPEC.cpPer1k + n * 0.0003;
const poly = (pts: [number, number][]) =>
  pts.map(([n, c]) => `${clx(n).toFixed(1)},${cly(c).toFixed(1)}`).join(" ");
const commas = (x: number) => Math.round(x).toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
const money = (x: number) => "$" + commas(x);
const cellsPerBoxLabel = commas(Math.round(cellsPerBox / 100) * 100);
const sampleLine = (f: (n: number) => number): [number, number][] => {
  const pts: [number, number][] = [];
  for (let i = 0; i <= 50; i++) { const n = 10 ** (i / 50 * 5); pts.push([n, f(n)]); }
  return pts;
};
const DOTS = [10, 100, 1000, 10000, 100000];
// smallest resident count where Cells beats DO; left of it DO's free tier wins.
let crossN = 1;
for (let n = 1; n <= 1e5; n *= 1.02) { if (DOc(n) >= CEc(n)) { crossN = n; break; } }

function CostChart() {
  return (
    <div className="dchart">
      <div className="dchart-cap">Fig. 1 · Monthly cost vs resident fleet size</div>
      <div className="dscroll">
        <svg viewBox={`0 0 ${CH.VBW} ${CH.VBH}`} role="img"
          aria-label="Log–log plot of monthly cost versus resident fleet size, one cell to 100,000, for Durable Objects and Cells. Durable Objects is cheaper for a handful of resident cells on its free tier; past that Cells is far cheaper and the gap widens with scale.">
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
          <text className="reg-lbl" x={clx(crossN) + 5} y={CH.T + CH.H - 9}>◄ DO free tier</text>
          <polyline className="c-do" points={poly(sampleLine(DOc))} />
          <polyline className="c-cells" points={poly(sampleLine(CEc))} />
          {DOTS.map((n) => {
            const doC = DOc(n), ceC = CEc(n), ratio = Math.round(doC / ceC) + "×";
            const t = `${commas(n)} resident cells — DO ${money(doC)}/mo, Cells ${money(ceC)}/mo (${ratio} cheaper)`;
            return [
              <circle key={`do${n}`} cx={clx(n)} cy={cly(doC)} r={4} className="dot-do"
                data-fleet={commas(n)} data-do={money(doC)} data-cells={money(ceC)}
                data-ratio={ratio}><title>{t}</title></circle>,
              <circle key={`ce${n}`} cx={clx(n)} cy={cly(ceC)} r={4} className="dot-cells"
                data-fleet={commas(n)} data-do={money(doC)} data-cells={money(ceC)}
                data-ratio={ratio}><title>{t}</title></circle>,
            ];
          })}
          <text className="c-lbl-do" x={clx(200)} y={cly(DOc(200)) - 13} textAnchor="middle">
            DURABLE OBJECTS</text>
          <text className="c-lbl-cells" x={clx(4000)} y={cly(CEc(4000)) - 13} textAnchor="middle">
            CELLS</text>
          <text className="g-title" x={CH.L + CH.W / 2} y={CH.VBH - 6} textAnchor="middle">
            RESIDENT CELLS</text>
          <text className="g-title" transform={`translate(15,${CH.T + CH.H / 2}) rotate(-90)`}
            textAnchor="middle">MONTHLY COST</text>
        </svg>
      </div>
      <div className="dlegend">
        <span><i className="do" />Durable Objects</span>
        <span><i className="cells" />Cells</span>
        <span>cost per resident cell · idle cells hibernate ~free</span>
      </div>
    </div>
  );
}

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
      <>Manual deploy & operate via maintained docs</>,
    ],
    cta: <a className="btn" href={GITHUB}>Get the engine</a>,
  },
  {
    hi: true, badge: "Cells Cloud", name: "Control plane",
    price: <>${SPEC.cpPer1k}<small> / 1,000 cells · mo</small></>,
    label: `First ${commas(SPEC.cpFreeCells)} cells free. Flat, published, self-serve — ` +
      "no sales call.",
    items: [
      <>Deploy from wrangler: history, canary, one-click rollback</>,
      <>Live fleet console over your own bucket</>,
      <>Off the reliability path — can't take your fleet down</>,
      <>Priced per cell under management, not per node or seat</>,
      <>Cancel and fall back to the open manual path anytime</>,
    ],
    cta: <a className="btn primary"
      href="mailto:hello@cells.dev?subject=Cells%20Cloud%20early%20access">Get early access</a>,
  },
];

// Split by evidence so "MEASURED" means it. Ratings are the guarantees; measured
// rows are from p0/RESULTS.md + P0C-FENCING.md; predicted rows carry tolerances.
// DENSITY: RSS per active cell MEASURED at ~4 MB (ry, 2026-07, still optimising)
// → ~1,500 resident cells / 8 GB box. Desirable and grounded — we sell the target
// product, so this is the number the whole page (incl. the cost chart) uses.
const KEYCHAR: { g: string; rows: [string, string, string][] }[] = [
  {
    g: "Absolute maximum ratings", rows: [
      ["Writers per cell", "1", ""],
      ["Buckets per cell", "1", "region"],
      ["Committed-write loss, any scenario", "0", "rows"],
      ["Data lost on hard kill ≤ 1 MB/s", "0", "s"],
    ],
  },
  {
    g: "Measured — p0 test box", rows: [
      ["RAM per active cell", String(SPEC.rssMB), "MB"],
      ["Dispatch floor, Rust→V8→Rust", String(SPEC.dispatchUs), "µs"],
      ["Restore a cell, 8 KB–62 MB", `~${SPEC.restoreS.toFixed(1)}`, "s"],
      ["Ownership CAS acquire, p50", String(SPEC.casMs), "ms"],
      ["Exactly-one-writer @ 500-way", "holds", ""],
    ],
  },
  {
    g: "Predicted — tolerance stated", rows: [
      [`Resident cells / ${SPEC.boxRamGB} GB box`, `~${cellsPerBoxLabel}`, "cells"],
      ["Wake from hibernation", `~${SPEC.waMs}`, "ms"],
      ["Failover, lease TTL + restore", `~${SPEC.failoverS}`, "s"],
    ],
  },
];

export default function App() {
  return (
    <>
      <div className="bar">
        <div className="wrap">
          <span className="mono bar-brand">
            <span className="mark small" aria-hidden="true" />
            CELLS · SELF-HOSTED DURABLE OBJECTS
          </span>
          <span className="mono bar-right">
            <a href={GITHUB}>GITHUB</a>
            <button className="theme-btn mono" id="tt" type="button"
              aria-label="Toggle colour theme">THEME</button>
          </span>
        </div>
      </div>

      <header className="plate">
        <div className="wrap">
          <p className="eyebrow">Durable Objects, self-hosted</p>
          <div className="brand">
            <span className="mark hero" aria-hidden="true" />
            <h1 className="partno mono">CELLS<span className="dot">.</span></h1>
          </div>
          <div className="hero-grid">
            <div className="hero-left">
              <p className="function">The elegant distributed-systems primitive — running on{" "}
                <b>machines you own</b>.</p>
              <p className="sub">Give any object an address and a private SQLite database. It
                hibernates when idle, wakes on request, and its state lives in <b>your</b>{" "}
                bucket — one binary, one bucket.</p>
              <div className="cta-row">
                <a className="btn primary" href="#pricing">Get started</a>
                <a className="btn" href={GITHUB}><span className="mono">★</span> Star on GitHub</a>
              </div>
              <div className="install">
                <code id="cmd">
                  <span className="p">$</span> curl <span className="a">-fsSL</span>{" "}
                  cells.dev/install.sh <span className="p">|</span> sh{"\n"}
                  <span className="p">$</span> celld up <span className="a">--bucket</span>{" "}
                  s3://my-bucket
                </code>
                <Copy />
              </div>
            </div>
            <div className="hero-right">
              <CostChart />
            </div>
          </div>
        </div>
      </header>

      <section id="cheaper">
        <div className="wrap">
          <div className="shead"><span className="snum">01</span>
            <h2 className="stitle">Cheaper</h2></div>
          <p className="lead">Durable Objects bill 128 MB × wall-clock for every second an
            object is resident — <b>including the seconds your agent sits idle, waiting on an
            LLM to answer.</b> Self-hosting has no duration meter: you buy a box, and residency
            is free. The plot above is that difference, drawn on log paper.</p>

          <div className="note">You pay only for cells that are <b>resident</b> — idle ones
            hibernate to your bucket for ~nothing. One {SPEC.boxRamGB} GB box holds
            ~{cellsPerBoxLabel} of them, so 1,000 resident cells run{" "}
            <b>~{money(CEc(1000))}/mo on Cells</b> vs <b>~{money(DOc(1000))} on Durable
            Objects</b>, which meters every resident cell at 128 MB. The one corner DO wins is a
            handful of always-on cells on its free tier — and we say so.</div>
        </div>
      </section>

      <section id="reliable">
        <div className="wrap">
          <div className="shead"><span className="snum">02</span>
            <h2 className="stitle">More reliable</h2></div>
          <p className="lead mb8">An independent review of Durable Objects, and the incident
            that followed. Same model — run it yourself and it fails differently.</p>

          <div className="dossier">
            <span className="folder-tab">Case file · Cloudflare Durable Objects</span>
            <div className="exhibits">
              {exhibits.map((e) => (
                <a className={`exhibit ${e.cls}`} key={e.tag} href={e.href} target="_blank"
                  rel="noreferrer">
                  <span className="pin">{e.tag}</span>
                  <img src={e.img} alt={e.alt} loading="lazy" width={900} height={715} />
                  <span className="ex-cap">{e.src} · {e.note}</span>
                </a>
              ))}
            </div>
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
        </div>
      </section>

      <Section num="03" title="No lock-in">
        <p className="lead mb24">The MIT engine runs your whole fleet alone, and your state is
          SQLite in a bucket <b>on your account</b> — an open format you can read while the
          fleet runs. Come from Durable Objects with an env var; leave the same way.</p>
        <div className="cards two">
          {lockin.map((c) => (
            <div className="card" key={c.n}>
              <div className="n mono">{c.n}</div>
              <h4>{c.h}</h4>
              <p>{c.p}</p>
            </div>
          ))}
        </div>
        <div className="install mt26">
          <code id="cmd2">
            <span className="p">$</span> CF_API_BASE_URL=<span className="a">https://cells.dev</span>{" "}
            wrangler deploy
          </code>
          <Copy />
        </div>
      </Section>

      <Section num="04" title="How it works">
        <p className="lead mb24">The bucket is the coordinator — no membership protocol, no
          failure detector, no consensus. Ownership is a record, arbitrated by compare-and-swap
          on object storage.</p>
        <div className="flow">
          <div className="step">
            <div className="n mono">A</div>
            <h4>One binary, one bucket</h4>
            <p>Run <span className="mono">celld</span> on any machine, point it at an
              S3-compatible bucket — S3, R2, GCS, Tigris, MinIO. That's the whole install.</p>
          </div>
          <div className="step">
            <div className="n mono">B</div>
            <h4>There is no join</h4>
            <p>The second machine is the same two commands. No seed list, no quorum — the
              bucket is the rendezvous, membership list, and routing table at once.</p>
          </div>
          <div className="step">
            <div className="n mono">C</div>
            <h4>Hibernate & wake</h4>
            <p>Idle cells evict to the bucket and cost only bytes. They wake on request or
              alarm in milliseconds, exactly once — one writer per ID, guaranteed.</p>
          </div>
        </div>
      </Section>

      <section id="pricing">
        <div className="wrap">
          <div className="shead"><span className="snum">05</span>
            <h2 className="stitle">Pricing</h2></div>
          <p className="lead mb8">The engine is free forever. The hosted control plane is priced
            on the one number you actually count — <b>cells under management</b> — so a density
            win lowers your bill, not ours, and an idle fleet stays cheap.</p>
          <div className="tiers">
            {tiers.map((t) => (
              <div className={t.hi ? "tier hi" : "tier"} key={t.name}>
                <div className="badge">{t.badge}</div>
                <h3>{t.name}</h3>
                <div className="price">{t.price}</div>
                <p className="plabel">{t.label}</p>
                <ul>{t.items.map((it, i) => <li key={i}>{it}</li>)}</ul>
                {t.cta}
              </div>
            ))}
          </div>
          <div className="note"><b>Pre-launch.</b> Launch pricing shown; the engine is in design
            and validation, and the open self-hosted path is always the $0 floor.</div>
        </div>
      </section>

      <Section num="06" title="For the engineers — the spec sheet" last>
        <p className="lead">The numbers we'll hold ourselves to — measured on a 2 vCPU / 8 GB
          box, predictions marked and toleranced. A nameplate you can check beats a number you
          can't.</p>
        <div className="keychar">
          <div className="keychar-h">Table 1 · Key characteristics</div>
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
        <div className="note"><b>Consistency, stated exactly.</b> Exactly-once <b>state</b>;
          at-least-once <b>side effects</b> in a fence window bounded by the lease TTL. Verified
          across 205,000,000 adversarial scheduling steps — reordering, message loss,
          partitions, clock steps — with zero split-brains and zero lost commits.</div>
      </Section>

      <footer>
        <div className="wrap">
          <span className="mono">CELLS · open source · MIT</span>
          <span className="mono">Design & validation · figures measured 2026-07 on 2 vCPU /
            8 GB</span>
          <span className="mono"><a href={GITHUB}>github.com/denoland/cells</a></span>
        </div>
      </footer>
    </>
  );
}
