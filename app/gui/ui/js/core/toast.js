// @ts-check
// Modeless notifications. Destructive actions use a toast with Undo instead of
// an "Are you sure?" dialog, so the user is never interrupted.

import { esc, el } from "./dom.js";
import { icon } from "./icons.js";

/**
 * @param {string} message
 * @param {{ action?: { label: string, run: () => void }, tone?: "info" | "success" | "error", ms?: number }} [options]
 */
export function toast(message, options = {}) {
  const host = document.getElementById("toasts");
  if (!host) return;
  const tone = options.tone ?? "info";
  const node = el(`
    <div class="toast toast--${tone}" role="status">
      <span class="toast__text">${esc(message)}</span>
      ${options.action ? `<button type="button" class="btn btn--ghost btn--sm toast__action">${esc(options.action.label)}</button>` : ""}
      <button type="button" class="icon-btn icon-btn--sm toast__close" aria-label="Dismiss">${icon("close", { size: 14 })}</button>
    </div>`);

  let timer = 0;
  const close = () => {
    window.clearTimeout(timer);
    node.classList.add("is-leaving");
    node.addEventListener("animationend", () => node.remove(), { once: true });
    // Reduced motion has no animation, so remove directly.
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) node.remove();
  };
  const arm = () => {
    window.clearTimeout(timer);
    timer = window.setTimeout(close, options.ms ?? (options.action ? 6000 : 3000));
  };

  node.querySelector(".toast__action")?.addEventListener("click", () => {
    options.action?.run();
    close();
  });
  node.querySelector(".toast__close")?.addEventListener("click", close);
  // Hovering pauses the timer so the Undo button never vanishes under the cursor.
  node.addEventListener("pointerenter", () => window.clearTimeout(timer));
  node.addEventListener("pointerleave", arm);

  host.append(node);
  while (host.children.length > 3) host.firstElementChild?.remove();
  arm();
}

/** An error, shown long enough to read. @param {unknown} error */
export const toastError = (error) => toast(String(error), { tone: "error", ms: 8000 });

/**
 * Copies `text` to the clipboard, then says `message`. The old copy command
 * stands in where the clipboard API is refused.
 * @param {string} text @param {string} message @param {Parameters<typeof toast>[1]} [options] for `message`
 */
export function copyText(text, message, options = {}) {
  const done = () => toast(message, options);
  const fallback = () => {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.cssText = "position:fixed;opacity:0;pointer-events:none";
    document.body.append(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    if (ok) done();
    else toast("Could not copy to the clipboard.", { tone: "error" });
  };
  if (navigator.clipboard?.writeText) navigator.clipboard.writeText(text).then(done, fallback);
  else fallback();
}
