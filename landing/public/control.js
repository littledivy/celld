"use strict";

function copyBySelection(value) {
  const textarea = document.createElement("textarea");
  textarea.value = value;
  textarea.setAttribute("readonly", "");
  textarea.style.position = "fixed";
  textarea.style.opacity = "0";
  document.body.appendChild(textarea);
  textarea.focus();
  textarea.select();
  let copied = false;
  try {
    copied = document.execCommand("copy");
  } catch {
    copied = false;
  } finally {
    textarea.remove();
  }
  return copied;
}

function showCopyResult(button, label) {
  const originalLabel = button.textContent;
  button.textContent = label;
  setTimeout(() => {
    button.textContent = originalLabel;
  }, 1500);
}

document.addEventListener("click", (event) => {
  if (!(event.target instanceof Element)) return;
  const button = event.target.closest("[data-copy-target]");
  if (!(button instanceof HTMLButtonElement)) return;
  const targetId = button.dataset.copyTarget;
  const target = targetId ? document.getElementById(targetId) : null;
  const value = target?.textContent;
  if (!value) return;
  if (copyBySelection(value)) {
    showCopyResult(button, "Copied");
    return;
  }
  if (!navigator.clipboard) {
    showCopyResult(button, "Copy failed");
    return;
  }
  navigator.clipboard.writeText(value).then(
    () => showCopyResult(button, "Copied"),
    () => showCopyResult(button, "Copy failed"),
  );
});

// Destructive forms carry no `confirmation` field until the user answers the modal;
// without JavaScript the post arrives unconfirmed and the server rejects it.
document.addEventListener("submit", (event) => {
  const form = event.target;
  if (!(form instanceof HTMLFormElement)) return;
  const body = form.dataset.confirm;
  if (!body || form.dataset.confirmed) return;
  const dialog = document.getElementById("confirm-dialog");
  if (!(dialog instanceof HTMLDialogElement)) return;
  event.preventDefault();
  dialog.querySelector("#confirm-title").textContent = form.dataset.confirmTitle;
  dialog.querySelector("#confirm-body").textContent = body;
  dialog.querySelector("#confirm-ok").textContent = form.dataset.confirmAction;
  dialog.returnValue = "cancel";
  dialog.addEventListener("close", () => {
    if (dialog.returnValue !== "confirm") return;
    const confirmation = document.createElement("input");
    confirmation.type = "hidden";
    confirmation.name = "confirmation";
    confirmation.value = form.dataset.confirmValue;
    form.appendChild(confirmation);
    if (form.hasAttribute("data-async")) {
      submitAsync(form);
      return;
    }
    form.dataset.confirmed = "1";
    form.requestSubmit();
  }, { once: true });
  dialog.showModal();
});

// Rows that only disappear on success post in the background instead of
// navigating. The handler redirects on success, so an opaque redirect is the
// success signal; anything readable is an error the server chose to render.
async function submitAsync(form) {
  const row = form.closest("tr");
  const note = row?.nextElementSibling?.classList.contains("cred-note")
    ? row.nextElementSibling
    : null;
  const button = form.querySelector("button");
  button.disabled = true;
  button.classList.add("is-submitting");
  row?.setAttribute("aria-busy", "true");
  let failure = null;
  try {
    const response = await fetch(form.action, {
      method: "POST",
      body: new FormData(form),
      redirect: "manual",
      credentials: "same-origin",
    });
    if (response.type !== "opaqueredirect" && !response.ok) {
      failure = await response.text().catch(() => "") || "Request failed.";
    }
  } catch {
    failure = "Could not reach the control plane.";
  }
  if (failure) {
    button.disabled = false;
    button.classList.remove("is-submitting");
    row?.removeAttribute("aria-busy");
    form.querySelector("[name=confirmation]")?.remove();
    showRowError(row, failure);
    return;
  }
  const table = row?.closest("table");
  for (const element of [row, note]) element?.classList.add("leaving");
  setTimeout(() => {
    for (const element of [row, note]) element?.remove();
    if (table && !table.querySelector("tbody tr")) {
      const empty = document.createElement("p");
      empty.className = "empty";
      empty.textContent = "No enrolled installations.";
      table.closest(".cred-table")?.replaceWith(empty);
    }
  }, 200);
}

// Views marked live re-fetch themselves and swap in the server's own markup, so
// a node that enrolls elsewhere appears without a reload. Held back while the
// tab is hidden, a dialog is open, or a request is in flight, so a refresh never
// lands on top of something the operator is doing.
const LIVE_INTERVAL_MS = 5000;

function startLiveRefresh() {
  const live = document.querySelector("main[data-live]");
  if (!live) return;
  setInterval(async () => {
    if (document.visibilityState !== "visible") return;
    if (document.getElementById("confirm-dialog")?.open) return;
    if (document.querySelector(".is-submitting")) return;
    let markup;
    try {
      const response = await fetch(location.href, { credentials: "same-origin" });
      if (!response.ok) return;
      markup = await response.text();
    } catch {
      return;
    }
    const fresh = new DOMParser().parseFromString(markup, "text/html")
      .querySelector("main[data-live]");
    // A signed-out or redirected response has no live view; leave the page be.
    if (fresh && fresh.innerHTML !== live.innerHTML) live.innerHTML = fresh.innerHTML;
  }, LIVE_INTERVAL_MS);
}

startLiveRefresh();

function showRowError(row, message) {
  if (!row) return;
  const existing = row.nextElementSibling;
  if (existing?.classList.contains("cred-error")) existing.remove();
  const cell = document.createElement("td");
  cell.colSpan = row.children.length;
  cell.className = "bad";
  cell.textContent = message.slice(0, 300);
  const error = document.createElement("tr");
  error.className = "cred-note cred-error";
  error.appendChild(cell);
  row.after(error);
}

document.addEventListener("submit", (event) => {
  const form = event.target;
  if (!(form instanceof HTMLFormElement) || !form.matches("[data-enrollment-form]")) return;
  const button = form.querySelector('button[type="submit"]');
  if (!(button instanceof HTMLButtonElement)) return;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  button.classList.add("is-submitting");
  button.textContent = "Enrolling";
});
