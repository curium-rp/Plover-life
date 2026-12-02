// @ts-check
// Microsoft Office-style unsaved-changes dialog (`Save` / `Don't save` / `Cancel`)
// and active-view leave guard shared by Dictionaries, Advanced editor, app.js
// navigation, and theory switching.

import { el, esc } from "./dom.js";
import { icon } from "./icons.js";

/**
 * @typedef {{
 *   hasUnsaved: () => boolean,
 *   description: () => string,
 *   save: () => Promise<boolean>,
 *   discard: () => void,
 * }} LeaveGuard
 */

/** @type {LeaveGuard | null} */
let activeGuard = null;
let dialogOpen = false;

/**
 * Shows a modal confirmation dialog for unsaved edits.
 * @param {{ title?: string, detail?: string }} [options]
 * @returns {Promise<"save" | "discard" | "cancel">}
 */
export function askUnsaved({ title = "Unsaved changes", detail = "Do you want to save your changes before leaving?" } = {}) {
  if (dialogOpen) return Promise.resolve("cancel");
  dialogOpen = true;
  const previous = /** @type {HTMLElement | null} */ (document.activeElement);
  return new Promise((resolve) => {
    const node = el(`
      <div class="ext-ask unsaved-dialog" role="presentation">
        <div class="ext-ask__card unsaved-dialog__card" role="alertdialog" aria-modal="true" aria-labelledby="unsaved-title" aria-describedby="unsaved-body" tabindex="-1">
          <div class="ext-ask__icon unsaved-dialog__icon" aria-hidden="true">${icon("edit", { size: 22 })}</div>
          <h2 id="unsaved-title">${esc(title)}</h2>
          <p id="unsaved-body">${esc(detail)}</p>
          <div class="ext-ask__actions unsaved-dialog__actions">
            <button type="button" class="btn btn--ghost" data-answer="cancel">Cancel</button>
            <button type="button" class="btn" data-answer="discard">Don't save</button>
            <button type="button" class="btn btn--primary" data-answer="save">${icon("check", { size: 15 })}<span>Save</span></button>
          </div>
        </div>
      </div>`);

    /** @param {"save" | "discard" | "cancel"} answer */
    const finish = (answer) => {
      dialogOpen = false;
      window.removeEventListener("keydown", onKey, true);
      node.remove();
      if (answer === "cancel" && previous?.isConnected) previous.focus();
      resolve(answer);
    };

    /** @param {KeyboardEvent} event */
    const onKey = (event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        finish("cancel");
      }
    };

    node.addEventListener("click", (event) => {
      if (event.target === node) return finish("cancel");
      const btn = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-answer]"));
      const answer = btn?.dataset.answer;
      if (answer === "save" || answer === "discard" || answer === "cancel") finish(answer);
    });

    window.addEventListener("keydown", onKey, true);
    document.body.append(node);
    /** @type {HTMLElement | null} */ (node.querySelector(".unsaved-dialog__card"))?.focus();
  });
}

/**
 * Registers (or clears with `null`) the active view's unsaved-changes guard.
 * @param {LeaveGuard | null} guard
 */
export function setLeaveGuard(guard) {
  activeGuard = guard;
}

/**
 * Checks whether leaving the current view is allowed, prompting if there are
 * unsaved edits. Returns `true` if navigation/switch may proceed.
 * @returns {Promise<boolean>}
 */
export async function confirmLeave() {
  if (!activeGuard || !activeGuard.hasUnsaved()) return true;
  if (dialogOpen) return false;
  const guard = activeGuard;
  const answer = await askUnsaved({ detail: guard.description() });
  if (answer === "save") return Boolean(await guard.save());
  if (answer === "discard") {
    guard.discard();
    return true;
  }
  return false;
}
