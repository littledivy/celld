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
