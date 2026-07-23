// The Cells marketing page, authored in React and rendered to static HTML at
// build time (prerender.ts). No client-side React — the only shipped script is
// src/enhance.js (theme toggle + copy button), pure progressive enhancement.
import type { CSSProperties, ReactNode } from "react";

const GITHUB = "https://github.com/denoland/cells";

function Section(
  { num, title, last, children }:
    { num: string; title: string; last?: boolean; children: ReactNode },
) {
  return (
    <section className={last ? "last" : undefined} id={undefined}>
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

// ---- hero data ----------------------------------------------------------
const readout: { v: ReactNode; k: string }[] = [
  { v: <>~9×</>, k: "cheaper than Durable Objects · resident agents" },
  { v: <>0 <small>lost writes</small></>, k: "across 205 M simulated failures" },
  { v: <>2 <small>commands</small></>, k: "to add a node · no join, no quorum" },
  { v: <>MIT</>, k: "open source · self-host everything" },
];

const flow = [
  {
    n: "A", h: "One binary, one bucket",
    p: <>Run <span className="mono">celld</span> on any machine and point it at an
      S3-compatible bucket — S3, R2, GCS, Tigris, MinIO. That's the whole install.
      Data and ownership both live there.</>,
  },
  {
    n: "B", h: "There is no join",
    p: <>The second machine is the same two commands. No seed list, no quorum — the
      bucket is the rendezvous, the membership list, and the routing table, all at
      once.</>,
  },
  {
    n: "C", h: "Hibernate & wake",
    p: <>Idle cells evict to the bucket and cost only bytes. They wake on a request or
      an alarm in milliseconds, exactly once, wherever there's capacity — one writer
      per ID, guaranteed.</>,
  },
];

const exhibits = [
  {
    rot: "-2.5deg", tag: "Exhibit A", img: "/evidence/orangecloud.webp",
    href: "https://orangecloud.report/products/durable-objects/",
    alt: "The Orange Cloud Report — Durable Objects review, scored 2 out of 10",
    src: "orangecloud.report", note: "Durable Objects · 2/10",
  },
  {
    rot: "2deg", tag: "Exhibit B", img: "/evidence/cf-status.webp",
    href: "https://new.cloudflarestatus.com/incidents/kdnfshk5vs51",
    alt: "Cloudflare status page — Durable Objects Increased Errors, Major Impact",
    src: "cloudflarestatus.com", note: "“Increased Errors” · 7 products",
  },
];

const receipts = [
  {
    n: "PLACEMENT", h: "No shared machine to lose",
    p: <>The review's core complaint: a Durable Object lives on one machine, so bad
      hardware takes a whole set offline — “simply gone until placement recovers,” with
      nothing to act on. A cell's identity isn't fused to a machine. Ownership is a lease
      in your bucket, granted by compare-and-swap; lose a node and another acquires the
      lease and restores the cell from the bucket in seconds. Recovery is your fleet
      reading your storage — no vendor placement to wait on.</>,
  },
  {
    n: "BLAST RADIUS", h: "Nothing shared to take you down",
    p: <>That outage degraded seven Cloudflare products at once — AI Search, D1, Workflows,
      Containers among them — because they all sit on the same multi-tenant DO layer. Your
      fleet shares no such layer with anyone. Single tenant, your bucket, your nodes: the
      vendor's bad day, or another customer's, can't become yours.</>,
  },
  {
    n: "LEGIBILITY", h: "A failure you can read",
    p: <>The status page said “identified,” then repeated “we are continuing to see service
      recovery” for 98 minutes and never published a cause. When a cell misbehaves the
      evidence is on your disk: the ownership record, the SQLite and LTX files, the node's
      logs. You answer “what happened to my cell” with sqlite3 and grep — not by refreshing
      a page that declines to say.</>,
  },
];

const cost: [string, string, string, ReactNode][] = [
  ["100 always-on agents", "~$15", "~$410", <span className="c-pass">27×</span>],
  ["1,000 resident agents", "~$45", "~$4,100", <span className="c-pass">~9×</span>],
  ["800 agents across 4 regions", "~$127", "~$1,100–3,300",
    <span className="c-pass">9–26×</span>],
  ["10,000 lightly-used, hibernating cells", "~$6", "~$1",
    <span className="cond">DO wins</span>],
];

const reliability: [string, ReactNode, string][] = [
  ["Recovery from a dead node",
    <span className="typ c-pass">Another node re-acquires from your bucket</span>,
    "gone until placement recovers"],
  ["Blast radius", <span className="typ c-pass">Your bucket + your nodes</span>,
    "7 products, 2 continents (2026)"],
  ["When it breaks", <span className="typ c-pass">Readable files on disk</span>,
    "a status page, no root cause"],
  ["Control-plane outage", <span className="typ c-pass">Running cells unaffected</span>,
    "their control plane down = your outage"],
  ["Correctness evidence", <span className="typ c-pass">205 M simulated steps, public</span>,
    "closed"],
  ["Production maturity", <span className="cond">new</span>, "five years in production"],
];

const cards = [
  { n: "DEPLOY", h: "Ship from wrangler", p: <>Point <span className="mono">wrangler deploy</span> at
      your fleet. Deploy history, canary-by-population, and one-click rollback across
      every node.</> },
  { n: "OBSERVE", h: "See the whole fleet", p: <>Which cells are hot, which alarms are due,
      which node holds which lease, where a version is lagging — read live from your
      bucket, held nowhere else.</> },
  { n: "SAFE", h: "Can't take you down", p: <>The control plane is off the reliability path.
      If it's unreachable you can't <i>deploy</i> — that's the entire blast radius. Every
      running cell keeps serving.</> },
  { n: "OPEN", h: "Or do it by hand", p: <>Every managed action has a documented manual form:
      a bundle copied to the bucket plus one conditional write. Convenience, never a
      gate.</> },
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
    price: <>Free<small> to start</small></>,
    label: "A generous free tier, then a fraction of a cent per cell under management. " +
      "You keep the bulk of what you save vs Durable Objects.",
    items: [
      <>Deploy from wrangler: history, canary, one-click rollback</>,
      <>Live fleet console over your own bucket</>,
      <>Off the reliability path — can't take your fleet down</>,
      <>Flat, published, self-serve — checkout is a button, not a call</>,
      <>Cancel and fall back to the open manual path anytime</>,
    ],
    cta: <a className="btn primary"
      href="mailto:hello@cells.dev?subject=Cells%20Cloud%20early%20access">Get early access</a>,
  },
];

const spec: [ReactNode, string, string, "meas" | "pred"][] = [
  ["RAM per resident cell", "1.24", "MB", "meas"],
  ["Resident cells per 8 GB box", "2,700", "cells", "meas"],
  ["Committed-write loss, any scenario", "0", "rows", "meas"],
  [<>Data lost on hard kill (≤ 1 MB/s writes)</>, "0", "s", "meas"],
  [<>Restore a cell (8 KB–62 MB)</>, "~1.0", "s", "meas"],
  ["Wake from hibernation", "~5", "ms", "pred"],
  ["Failover (lease TTL + restore)", "~32", "s", "pred"],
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
            <span className="trail" aria-hidden="true" />
            <span className="mark hero" aria-hidden="true" />
            <h1 className="partno mono">CELLS<span className="dot">.</span></h1>
          </div>
          <p className="function">The actor model developers love — running on{" "}
            <b>machines you own</b>.</p>
          <p className="sub">Give any object an address and a private SQLite database. It
            hibernates when idle, wakes on a request or an alarm, and its state lives in{" "}
            <b>your</b> bucket in an open format you can read with your own tools. One
            binary, one bucket. No consensus protocol, no vendor, no surprise bill.</p>

          <div className="install">
            <code id="cmd">
              <span className="p">$</span> curl <span className="a">-fsSL</span>{" "}
              cells.dev/install.sh <span className="p">|</span> sh{"\n"}
              <span className="p">$</span> celld up <span className="a">--bucket</span>{" "}
              s3://my-bucket
            </code>
            <Copy />
          </div>

          <div className="cta-row">
            <a className="btn primary" href="#pricing">Get started</a>
            <a className="btn" href={GITHUB}><span className="mono">★</span> Star on GitHub</a>
            <a className="btn" href="#cost">See the cost story</a>
          </div>

          <div className="readout">
            {readout.map((r, i) => (
              <div className="cell" key={i}>
                <div className="v tnum">{r.v}</div>
                <div className="k">{r.k}</div>
              </div>
            ))}
          </div>
        </div>
      </header>

      <Section num="01" title="Why Cells">
        <p className="lead mb24">Cloudflare Durable Objects proved the model, and developers
          like it. What it lacks is anywhere else to run. Cells is the <b>same programming
          model</b>, on your own machines, with state in a bucket you control — so you own
          the uptime, the bill, and the data.</p>
        <div className="gap">
          <div>
            <h4 className="them-h4">On someone else's platform</h4>
            <p className="quote" style={{ marginBottom: 9 }}>Restarted 1–2× a day, whenever
              the vendor ships.</p>
            <p>A 2026 outage took seven products offline across two continents with no public
              root cause. You're billed by the second an object stays resident — including the
              seconds it spends waiting on a model API. And you can't take your state with
              you.</p>
          </div>
          <div>
            <h4 className="us-h4">On Cells</h4>
            <p className="quote" style={{ marginBottom: 9 }}>The blast radius stops at your
              account.</p>
            <p>The failure domain stops at your bucket and your nodes — nothing shared sits in
              the data path. When something breaks it's a process on your box plus readable
              files in your bucket, not a status page. You pay for a machine; keeping a cell
              resident is free.</p>
          </div>
        </div>
      </Section>

      <section id="receipts">
        <div className="wrap">
          <div className="shead"><span className="snum">02</span>
            <h2 className="stitle">On someone else's cloud</h2></div>
          <p className="lead mb8">The <b>Orange Cloud Report</b> — an independent review of the
            orange cloud, Cloudflare — scores Durable Objects <b>2 out of 10</b>: “technically
            impressive, operationally terrifying.” Weeks earlier, seven of its products failed
            together for 98 minutes with no root cause ever published. Cells is the{" "}
            <b>green cloud</b>: the same model, on hardware you own. Pull the file.</p>

          <div className="dossier">
            <span className="folder-tab">Case file · Cloudflare Durable Objects</span>
            <div className="exhibits">
              {exhibits.map((e) => (
                <a className="exhibit" key={e.tag} href={e.href} target="_blank"
                  rel="noreferrer" style={{ "--rot": e.rot } as CSSProperties}>
                  <span className="pin">{e.tag}</span>
                  <img src={e.img} alt={e.alt} loading="lazy" width={900} height={715} />
                  <span className="ex-cap">
                    <span>{e.src} · {e.note}</span>
                    <span className="ext">↗ open source</span>
                  </span>
                </a>
              ))}
            </div>
          </div>

          <p className="lead mb24" style={{ marginTop: 32 }}><b>Why the Green Cloud doesn't fail
            this way.</b></p>
          <div className="cards">
            {receipts.map((c) => (
              <div className="card" key={c.n}>
                <div className="n mono">{c.n}</div>
                <h4>{c.h}</h4>
                <p>{c.p}</p>
              </div>
            ))}
          </div>
          <div className="note">We won't promise zero incidents — nobody honest can. We promise
            the two things this one lacked: a blast radius that stops at your account, and a
            failure you can inspect. Both are checked by a simulation harness we publish, not
            asserted on a status page.</div>
        </div>
      </section>

      <Section num="03" title="How it works">
        <p className="lead mb24">The bucket is the coordinator. There's no membership protocol,
          no failure detector, no consensus — ownership is just a record, arbitrated by a
          compare-and-swap on object storage.</p>
        <div className="flow">
          {flow.map((s) => (
            <div className="step" key={s.n}>
              <div className="n mono">{s.n}</div>
              <h4>{s.h}</h4>
              <p>{s.p}</p>
            </div>
          ))}
        </div>
      </Section>

      <section id="cost">
        <div className="wrap">
          <div className="shead"><span className="snum">04</span>
            <h2 className="stitle">The cost story</h2></div>
          <p className="lead">Durable Objects bill 128 MB × wall-clock for every second an
            object is resident — <b>including every second it spends blocked on a model
            API.</b> A long-lived agent is resident almost all the time, so that meter runs
            constantly. Self-hosting has no duration meter at all: you buy a box, and residency
            is free.</p>
          <div className="tscroll" style={{ marginTop: 24 }}>
            <table className="tnum">
              <caption>Infrastructure cost per month — worked examples</caption>
              <thead>
                <tr><th>Workload</th><th>Cells, self-hosted</th><th>Durable Objects</th>
                  <th>You save</th></tr>
              </thead>
              <tbody>
                {cost.map(([w, c, d, s], i) => (
                  <tr key={i}>
                    <td className="param">{w}</td>
                    <td className="num typ">{c}</td>
                    <td className="num">{d}</td>
                    <td className="num">{s}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div className="note"><b>Where Durable Objects is cheaper, we say so.</b> A light,
            cleanly-hibernating fleet fits DO's free tier — you can't beat free with a VPS.
            The gap opens the moment cells stay <i>resident</i>: long-lived connections,
            in-memory context, an agent looping on a model. That's the workload Cells is built
            for, and the one DO prices worst.</div>
        </div>
      </section>

      <Section num="05" title="Reliability you can see">
        <p className="lead mb22">Nobody should claim a new system beats a five-year-old one on
          raw maturity. But reliability isn't one number — and on the axes that are{" "}
          <i>structural</i> rather than a matter of hours logged, self-hosting wins by
          construction.</p>
        <div className="tscroll">
          <table>
            <thead><tr><th>&nbsp;</th><th>Cells</th><th>Durable Objects</th></tr></thead>
            <tbody>
              {reliability.map(([axis, ours, theirs], i) => (
                <tr key={i}>
                  <td className="param">{axis}</td>
                  <td>{ours}</td>
                  <td className="cond">{theirs}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Section>

      <Section num="06" title="Open engine, easy operations">
        <p className="lead mb24">The engine is MIT and runs your whole fleet on its own —
          serving, coordinating, and firing its own alarms with nothing else running. Your
          state is SQLite in a bucket on your account, readable with{" "}
          <span className="mono">sqlite3</span> or DuckDB while the fleet is live. You're never
          locked in. The hosted control plane is there to make the operating <i>pleasant</i>.</p>
        <div className="cards two">
          {cards.map((c) => (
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
          <div className="shead"><span className="snum">07</span>
            <h2 className="stitle">Pricing</h2></div>
          <p className="lead mb8">The engine is free forever. The hosted control plane is priced
            on the one number you actually count — <b>cells under management</b> — so a density
            win lowers your infra bill without raising ours, and an idle fleet stays cheap.</p>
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
          <div className="note"><b>Pre-launch.</b> The engine is in design and validation; the
            hosted control plane is onboarding early users. Pricing is per cell under management
            with a free tier — final numbers land at general availability, and the open
            self-hosted path is always the $0 floor.</div>
        </div>
      </section>

      <Section num="08" title="Bring your existing objects">
        <p className="lead">Your <span className="mono">wrangler.jsonc</span> already describes
          it. Point <span className="mono">CF_API_BASE_URL</span> at your own endpoint and{" "}
          <span className="mono">wrangler deploy</span> ships a Durable Object to your fleet
          instead of Cloudflare's — an env var and a binding, not a rewrite. Existing objects
          migrate lazily, on first touch, from inside your own account.</p>
        <div className="install mt26">
          <code id="cmd2">
            <span className="p">$</span> CF_API_BASE_URL=<span className="a">https://cells.dev</span>{" "}
            wrangler deploy
          </code>
          <Copy />
        </div>
      </Section>

      <Section num="09" title="For the engineers — the spec sheet" last>
        <p className="lead">The measured and predicted numbers, including the misses. Every
          value is either <span className="tag meas">MEAS</span> measured on a 2 vCPU / 8 GB
          box, or <span className="tag pred">PRED</span> predicted with the tolerance we'll
          hold it to. A nameplate you can check is worth more than a number you can't.</p>
        <div className="legend">
          <span><span className="tag meas">MEAS</span> measured</span>
          <span><span className="tag pred">PRED</span> predicted, tolerance stated</span>
        </div>
        <div className="tscroll" style={{ marginTop: 22 }}>
          <table className="tnum">
            <caption>Density, durability & latency</caption>
            <thead>
              <tr><th>Parameter</th><th>Typ</th><th>Unit</th><th>Status</th></tr>
            </thead>
            <tbody>
              {spec.map(([param, typ, unit, tag], i) => (
                <tr key={i}>
                  <td className="param">{param}</td>
                  <td className="num typ">{typ}</td>
                  <td className="cond">{unit}</td>
                  <td><span className={`tag ${tag}`}>{tag.toUpperCase()}</span></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <div className="note"><b>Consistency, stated exactly.</b> Exactly-once <b>state</b>;
          at-least-once <b>side effects</b> during a fence window bounded by the lease TTL.
          Verified across 205,000,000 adversarial scheduling steps — reordering, message loss,
          partitions, clock steps — with zero split-brains and zero lost commits. We intend to
          publish the spec sheet, misses and all.</div>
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
