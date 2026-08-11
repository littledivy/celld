// Mobile layout regression gate for the landing page (ry, 2026-07-25:
// "whenever i do full bleed i feel like it bitrots over time"). Builds the
// real page, renders it in headless Chrome at iPhone width, and asserts the
// layout invariants that hand-testing established. A CSS refactor that
// reintroduces horizontal scrolling fails here instead of shipping.
//
// Browser-side probes are strings, not closures: Deno type-checks this file
// against its own lib, which has no DOM globals.
import assert from "node:assert/strict";
import puppeteer from "npm:puppeteer-core@23";

// 390 = common iPhone; 320 = the narrowest phone still in circulation, where
// labels and price lines break first.
const WIDTHS = [390, 320];
const root = decodeURIComponent(new URL("../..", import.meta.url).pathname);

function chromePath(): string {
  const candidates = [
    Deno.env.get("CHROME_BIN"),
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium-browser",
    "/usr/bin/chromium",
  ].filter(Boolean) as string[];
  for (const path of candidates) {
    try {
      if (Deno.statSync(path).isFile) return path;
    } catch {
      // keep looking
    }
  }
  throw new Error(
    "no Chrome found for the mobile layout gate; set CHROME_BIN",
  );
}

Deno.test("landing page holds its mobile layout at phone widths", async () => {
  const build = await new Deno.Command("deno", {
    args: ["task", "build"],
    cwd: `${root}landing`,
    stdout: "null",
    stderr: "piped",
  }).output();
  assert.equal(build.success, true, new TextDecoder().decode(build.stderr));

  const dist = `${root}landing/dist/client`;
  const server = Deno.serve({ hostname: "127.0.0.1", port: 0 }, async (req) => {
    let path = decodeURIComponent(new URL(req.url).pathname);
    if (path === "/" || path === "") path = "/index.html";
    try {
      const body = await Deno.readFile(`${dist}${path}`);
      const type = path.endsWith(".html")
        ? "text/html"
        : path.endsWith(".js")
        ? "text/javascript"
        : path.endsWith(".css")
        ? "text/css"
        : path.endsWith(".svg")
        ? "image/svg+xml"
        : "application/octet-stream";
      return new Response(body, { headers: { "content-type": type } });
    } catch {
      return new Response("not found", { status: 404 });
    }
  });
  const origin = `http://127.0.0.1:${(server.addr as Deno.NetAddr).port}`;

  const browser = await puppeteer.launch({
    executablePath: chromePath(),
    headless: true,
    args: ["--no-sandbox", "--disable-dev-shm-usage"],
  });
  try {
    const page = await browser.newPage();
    for (const WIDTH of WIDTHS) {
      await page.setViewport({ width: WIDTH, height: 844 });
      await page.goto(origin, { waitUntil: "networkidle0" });

      // 1. Nothing forces the page wider than the phone.
      const docWidth = await page.evaluate(
        "document.documentElement.scrollWidth",
      ) as number;
      assert.ok(
        docWidth <= WIDTH,
        `page is ${docWidth}px wide at a ${WIDTH}px viewport`,
      );

      // 2. No real horizontal scroll containers, and nothing protruding past
      //    the viewport edges. (Raw scrollWidth comparisons would false-flag
      //    the full-bleed cards' negative margins.)
      const bad = await page.evaluate(`
      [...document.querySelectorAll("*")].flatMap((el) => {
        const name = el.tagName + "." + [...el.classList].join(".");
        const out = [];
        const ox = getComputedStyle(el).overflowX;
        if ((ox === "auto" || ox === "scroll") &&
            el.scrollWidth > el.clientWidth + 4) {
          out.push(name + " scrolls " + (el.scrollWidth - el.clientWidth) + "px");
        }
        const r = el.getBoundingClientRect();
        if (r.width > 0 && (r.left < -1 || r.right > innerWidth + 1)) {
          out.push(name + " protrudes [" + r.left + ", " + r.right + "]");
        }
        return out;
      }).slice(0, 8)
    `) as string[];
      assert.deepEqual(
        bad,
        [],
        `mobile layout violations at ${WIDTH}px: ${bad.join("; ")}`,
      );

      // 3. The cost chart renders inside the viewport…
      const chartWidth = await page.evaluate(`
      document.querySelector(".dchart svg").getBoundingClientRect().width
    `) as number;
      assert.ok(chartWidth <= WIDTH, `chart svg is ${chartWidth}px wide`);
      const hasNodeStep = await page.evaluate(`
      (() => {
        const points = document.querySelector(".c-cells")
          .getAttribute("points")
          .trim()
          .split(/\\s+/)
          .map((pair) => pair.split(",").map(Number));
        return points.some((point, index) => {
          if (index === 0) return false;
          const previous = points[index - 1];
          return Math.abs(point[0] - previous[0]) < 0.05 &&
            Math.abs(point[1] - previous[1]) > 1;
        });
      })()
    `) as boolean;
      assert.ok(
        hasNodeStep,
        "Cells cost line smooths over whole-node capacity jumps",
      );

      // 4. …and its card is full-bleed (the gutters are reclaimed on phones).
      for (const selector of [".dchart", ".sch", ".dossier"]) {
        const card = await page.evaluate(`
        (() => {
          const el = document.querySelector(${JSON.stringify(selector)});
          el.scrollIntoView();
          const r = el.getBoundingClientRect();
          return { left: r.left, right: r.right };
        })()
      `) as { left: number; right: number };
        assert.ok(
          card.left <= 1 && card.right >= WIDTH - 1,
          `${selector} is not full-bleed: [${card.left}, ${card.right}]`,
        );
      }

      // 5. Tapping the worst-placed dot yields a tooltip fully inside the
      //    viewport (the clamping that regressed twice while hand-built).
      const tip = await page.evaluate(`
      (() => {
        document.querySelector(".dchart").scrollIntoView();
        const dots = [...document.querySelectorAll(".dot-cells")];
        const top = dots[dots.length - 1];
        top.dispatchEvent(new MouseEvent("click", { bubbles: true }));
        const el = document.querySelector(".dtip");
        const r = el.getBoundingClientRect();
        return {
          hidden: el.hidden,
          left: r.left,
          right: r.right,
          top: r.top,
          text: el.textContent,
        };
      })()
    `) as {
        hidden: boolean;
        left: number;
        right: number;
        top: number;
        text: string;
      };
      assert.equal(tip.hidden, false, "tooltip did not open");
      assert.ok(
        tip.left >= 0 && tip.right <= WIDTH && tip.top >= 0,
        `tooltip escapes the viewport: [${tip.left}, ${tip.right}, ${tip.top}]`,
      );
      for (
        const line of [
          "S3 state storage",
          "S3 lease writes",
          "S3 alarm coordination",
          // 100,000 cells at the SPEC's 2,500 residents per node.
          "40 × 8 GB node",
        ]
      ) {
        assert.ok(
          tip.text.includes(line),
          `self-hosted tooltip is missing ${line}`,
        );
      }
    }
  } finally {
    await browser.close();
    await server.shutdown();
  }
});
