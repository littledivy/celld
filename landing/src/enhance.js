// Progressive enhancement only. The page is fully static HTML; this adds
// copy-to-clipboard and the chart tooltip. Nothing here renders content.
for (const btn of document.querySelectorAll(".copy")) {
  btn.addEventListener("click", () => {
    const code = btn.previousElementSibling;
    const text = code.innerText.replace(/^\s*\$\s?/gm, "").trim();
    navigator.clipboard?.writeText(text);
    btn.textContent = "COPIED";
    btn.dataset.done = "1";
    setTimeout(() => {
      btn.textContent = "COPY";
      btn.dataset.done = "0";
    }, 1600);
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
  document.body.appendChild(tip);
  const hide = () => {
    tip.hidden = true;
  };
  // phones: the tooltip becomes a bottom sheet — a floating tip lands under
  // the finger that tapped it
  const sheet = matchMedia("(max-width: 640px)");
  chart.addEventListener("click", (e) => {
    let dot = e.target.closest?.("[data-fleet]");
    if (!dot) {
      // fat touch targets: a miss within 24px snaps to the nearest dot
      let best = 24 * 24;
      for (const c of chart.querySelectorAll("[data-fleet]")) {
        const r = c.getBoundingClientRect();
        const dx = e.clientX - (r.left + r.width / 2);
        const dy = e.clientY - (r.top + r.height / 2);
        if (dx * dx + dy * dy < best) {
          best = dx * dx + dy * dy;
          dot = c;
        }
      }
    }
    if (!dot) return hide();
    const d = dot.dataset;
    const isCells = dot.classList.contains("dot-cells");
    const inv = (d.inv || "").split(";").filter(Boolean).map((row) => {
      const [label, value] = row.split("|");
      return `<div class="i"><span>${label}</span><b>${value}</b></div>`;
    }).join("");
    tip.innerHTML = `<div class="h">${d.fleet} resident cells</div>` +
      `<div class="r">Durable Objects <b>${d.do}/mo</b></div>` +
      `<div class="r">${
        d.side ? "Cells + optional managed control plane" : "Cells"
      } <b>${d.cells}/mo</b></div>` +
      (d.managed && d.managed !== d.cells
        ? `<div class="r">Cells + optional managed control plane <b>${d.managed}/mo</b></div>`
        : "") +
      (inv
        ? `<div class="inv">${
          d.side || (isCells ? "cells" : "durable objects")
        } breakdown${inv}</div>`
        : "") +
      `<div class="save">${d.save || `${d.ratio} cheaper`}</div>`;
    if (sheet.matches) {
      tip.classList.add("sheet");
      tip.style.left = tip.style.top = tip.style.transform = "";
      tip.hidden = false;
      return;
    }
    tip.classList.remove("sheet");
    // position:fixed = viewport coordinates, clamped to the viewport —
    // free to extend past the chart card, which is overflow:hidden
    const cr = dot.getBoundingClientRect();
    tip.style.transform = "";
    tip.style.left = `${cr.left + cr.width / 2}px`;
    tip.style.top = `${cr.top}px`;
    tip.hidden = false;
    const tr = tip.getBoundingClientRect();
    let dx = 0;
    if (tr.right > innerWidth - 8) dx = innerWidth - 8 - tr.right;
    if (tr.left + dx < 8) dx = 8 - tr.left;
    if (dx) tip.style.left = `${cr.left + cr.width / 2 + dx}px`;
    if (tr.top < 8) {
      // no room above: flip below the dot
      tip.style.top = `${cr.bottom}px`;
      tip.style.transform = "translate(-50%, 12px)";
    }
  });
  addEventListener("scroll", hide, { passive: true });
  addEventListener("resize", hide, { passive: true });
  // a tap anywhere outside the chart dismisses the sheet/tip
  document.addEventListener("click", (e) => {
    if (!chart.contains(e.target)) hide();
  });
}
