// Progressive enhancement only. The page is fully static HTML; this adds a
// theme toggle and copy-to-clipboard. Nothing here renders content.
const root = document.documentElement;
const mq = matchMedia("(prefers-color-scheme: dark)");
const cur = () => root.getAttribute("data-theme") || (mq.matches ? "dark" : "light");

document.getElementById("tt")?.addEventListener("click", () => {
  root.setAttribute("data-theme", cur() === "dark" ? "light" : "dark");
});

for (const btn of document.querySelectorAll(".copy")) {
  btn.addEventListener("click", () => {
    const code = btn.previousElementSibling;
    const text = code.innerText.replace(/^\s*\$\s?/gm, "").trim();
    navigator.clipboard?.writeText(text);
    btn.textContent = "COPIED";
    btn.dataset.done = "1";
    setTimeout(() => { btn.textContent = "COPY"; btn.dataset.done = "0"; }, 1600);
  });
}

// Click a data point on the cost chart to see its breakdown. The SVG already
// carries the numbers as <title> (native hover tooltip, no JS); this renders a
// nicer card positioned over the dot.
const chart = document.querySelector(".dchart");
if (chart) {
  const tip = document.createElement("div");
  tip.className = "dtip";
  tip.hidden = true;
  chart.appendChild(tip);
  const hide = () => { tip.hidden = true; };
  chart.addEventListener("click", (e) => {
    const dot = e.target.closest?.("[data-fleet]");
    if (!dot) return hide();
    const d = dot.dataset;
    tip.innerHTML =
      `<div class="h">${d.fleet} cells · ${d.res} resident</div>` +
      `<div class="r">Durable Objects <b>${d.do}/mo</b></div>` +
      `<div class="r">Cells <b>${d.cells}/mo</b></div>` +
      `<div class="save">${d.ratio} cheaper</div>`;
    const cr = dot.getBoundingClientRect();
    const pr = chart.getBoundingClientRect();
    tip.style.left = `${cr.left - pr.left + cr.width / 2}px`;
    tip.style.top = `${cr.top - pr.top}px`;
    tip.hidden = false;
  });
  addEventListener("scroll", hide, { passive: true });
}
