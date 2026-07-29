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
    form.dataset.confirmed = "1";
    form.requestSubmit();
  }, { once: true });
  dialog.showModal();
});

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
