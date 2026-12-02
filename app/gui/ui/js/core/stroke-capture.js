// @ts-check
// Raw strokes in outline fields (search-engine.md §7.2): while an outline
// field has the focus and steno output is on, each stroke is written into
// the field as steno (STKPW/…) instead of being translated or firing a
// shortcut (`input_hold` "strokes"). Leaving the field, or the window,
// puts output back. A `*` stroke takes the last stroke back out; with the
// whole field selected, the next stroke replaces it. A one-stroke field
// (`data-stroke`, the module tables) is always replaced.

import * as store from "./state.js";
import { invoke, inTauri } from "./tauri.js";

/** @param {"strokes" | "normal"} mode */
const hold = (mode) => invoke("input_hold", { mode }).catch(() => null);

/**
 * Captures strokes into the fields under `root` that match `selector`.
 * @param {HTMLElement} root
 * @param {string} selector
 * @returns {() => void} stops it
 */
export function captureStrokes(root, selector) {
  /** @type {HTMLInputElement | null} */
  let field = null;
  let holding = false;

  /** @param {Event} event */
  const onStroke = (event) => {
    const outline = /** @type {CustomEvent} */ (event).detail?.outline;
    // The field went away without losing the focus first.
    if (!field?.isConnected) return stop();
    if (!outline) return;
    const value = field.value.trim();
    const all = value && (field.dataset.stroke !== undefined || (field.selectionStart === 0 && field.selectionEnd === field.value.length));
    const next = outline === "*" && value && !all ? value.split("/").slice(0, -1).join("/") : !value || all ? outline : `${value}/${outline}`;
    field.value = next;
    field.setSelectionRange(next.length, next.length);
    field.dispatchEvent(new Event("input", { bubbles: true }));
  };

  /** @param {HTMLInputElement} target */
  const start = (target) => {
    if (!inTauri || !store.get().engineOn || target.readOnly) return;
    field?.classList.remove("is-capturing");
    field = target;
    field.classList.add("is-capturing");
    if (holding) return;
    holding = true;
    window.addEventListener("steno-input-stroke", onStroke);
    hold("strokes");
  };

  const stop = () => {
    field?.classList.remove("is-capturing");
    field = null;
    if (!holding) return;
    holding = false;
    window.removeEventListener("steno-input-stroke", onStroke);
    hold("normal");
  };

  /** @param {FocusEvent} event */
  const onIn = (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    if (target.matches?.(selector)) start(/** @type {HTMLInputElement} */ (target));
  };
  /** @param {FocusEvent} event */
  const onOut = (event) => {
    if (event.target !== field) return;
    const next = /** @type {HTMLElement | null} */ (event.relatedTarget);
    // Straight into another outline field: still capturing.
    if (next && root.contains(next) && next.matches?.(selector)) return;
    stop();
  };
  // Leaving the window (another app, the tray) puts output back; coming
  // back to the same field captures again.
  const onBlur = () => stop();
  const onFocus = () => {
    const active = /** @type {HTMLElement | null} */ (document.activeElement);
    if (active && root.contains(active) && active.matches?.(selector)) start(/** @type {HTMLInputElement} */ (active));
  };
  root.addEventListener("focusin", onIn);
  root.addEventListener("focusout", onOut);
  window.addEventListener("blur", onBlur);
  window.addEventListener("focus", onFocus);
  return () => {
    root.removeEventListener("focusin", onIn);
    root.removeEventListener("focusout", onOut);
    window.removeEventListener("blur", onBlur);
    window.removeEventListener("focus", onFocus);
    stop();
  };
}
