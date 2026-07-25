// Progressive enhancement only. The page is fully static HTML; this adds
// copy-to-clipboard and the chart tooltip. Nothing here renders content.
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
    const isCells = dot.classList.contains("dot-cells");
    const inv = (d.inv || "").split(";").filter(Boolean).map((row) => {
      const [label, value] = row.split("|");
      return `<div class="i"><span>${label}</span><b>${value}</b></div>`;
    }).join("");
    tip.innerHTML =
      `<div class="h">${d.fleet} resident cells</div>` +
      `<div class="r">Durable Objects <b>${d.do}/mo</b></div>` +
      `<div class="r">Cells <b>${d.cells}/mo</b></div>` +
      (d.cellscp && d.cellscp !== d.cells
        ? `<div class="r">+ control plane <b>${d.cellscp}/mo</b></div>`
        : "") +
      (inv
        ? `<div class="inv">${d.side || (isCells ? "cells" : "durable objects")} breakdown${inv}</div>`
        : "") +
      `<div class="save">${d.save || `${d.ratio} cheaper`}</div>`;
    const cr = dot.getBoundingClientRect();
    const pr = chart.getBoundingClientRect();
    tip.style.transform = "";
    tip.style.left = `${cr.left - pr.left + cr.width / 2}px`;
    tip.style.top = `${cr.top - pr.top}px`;
    tip.hidden = false;
    // clamp inside the chart card: .dchart is overflow:hidden, so anything
    // past its edges is simply cut off (the upper-right dots were clipped)
    const tr = tip.getBoundingClientRect();
    let dx = 0;
    if (tr.right > pr.right - 8) dx = pr.right - 8 - tr.right;
    if (tr.left + dx < pr.left + 8) dx = pr.left + 8 - tr.left;
    if (dx) tip.style.left = `${cr.left - pr.left + cr.width / 2 + dx}px`;
    if (tr.top < pr.top + 8) {
      // no room above: flip below the dot
      tip.style.top = `${cr.bottom - pr.top}px`;
      tip.style.transform = "translate(-50%, 12px)";
    }
  });
  addEventListener("scroll", hide, { passive: true });
}
