// @ts-check
// Master-detail split view shared by Dictionaries, Theories and Settings.
//
// Wide window (>= 700px): list and detail side by side, with a divider that can
// be dragged, nudged with arrow keys, or double-clicked to reset.
// Narrow window (< 700px): one pane at a time. Choosing an item drills into the
// detail; the detail header shows "Back" to return to the list.

import * as store from "./state.js";

export const NARROW_QUERY = "(max-width: 699px)";

/**
 * @param {{ id: string, list: HTMLElement, detail: HTMLElement, listLabel: string,
 *   defaultWidth?: number, min?: number, max?: number }} options
 */
export function splitView(options) {
  const min = options.min ?? 180;
  const max = options.max ?? 440;
  const fallback = options.defaultWidth ?? 260;

  const root = document.createElement("div");
  root.className = "split";
  root.dataset.pane = "list";

  const list = options.list;
  list.classList.add("split__list");
  list.setAttribute("aria-label", options.listLabel);

  const divider = document.createElement("div");
  divider.className = "split__divider";
  divider.tabIndex = 0;
  divider.setAttribute("role", "separator");
  divider.setAttribute("aria-orientation", "vertical");
  divider.setAttribute("aria-label", `Resize ${options.listLabel}`);
  divider.setAttribute("aria-valuemin", String(min));
  divider.setAttribute("aria-valuemax", String(max));
  divider.title = "Drag to resize · double-click to reset";

  const detail = options.detail;
  detail.classList.add("split__detail");

  root.append(list, divider, detail);

  const clamp = (/** @type {number} */ w) => Math.round(Math.max(min, Math.min(max, w)));
  let width = clamp(store.get().split[options.id] ?? fallback);
  const apply = () => {
    root.style.setProperty("--split-list", `${width}px`);
    divider.setAttribute("aria-valuenow", String(width));
  };
  const save = () => store.update((s) => { s.split[options.id] = width; });
  apply();

  divider.addEventListener("pointerdown", (event) => {
    event.preventDefault();
    divider.setPointerCapture(event.pointerId);
    const startX = event.clientX;
    const startWidth = width;
    root.classList.add("is-resizing");
    const onMove = (/** @type {PointerEvent} */ e) => {
      width = clamp(startWidth + e.clientX - startX);
      apply();
    };
    const onUp = () => {
      root.classList.remove("is-resizing");
      divider.removeEventListener("pointermove", onMove);
      divider.removeEventListener("pointerup", onUp);
      divider.removeEventListener("pointercancel", onUp);
      save();
    };
    divider.addEventListener("pointermove", onMove);
    divider.addEventListener("pointerup", onUp);
    divider.addEventListener("pointercancel", onUp);
  });
  divider.addEventListener("dblclick", () => {
    width = clamp(fallback);
    apply();
    save();
  });
  divider.addEventListener("keydown", (event) => {
    const step = event.shiftKey ? 48 : 16;
    const delta = { ArrowLeft: -step, ArrowRight: step }[event.key];
    if (event.key === "Home") width = min;
    else if (event.key === "End") width = max;
    else if (delta) width = clamp(width + delta);
    else return;
    event.preventDefault();
    apply();
    save();
  });

  return {
    root,
    /** Show the detail pane (only changes anything in the narrow layout). */
    showDetail() {
      root.dataset.pane = "detail";
      if (matchMedia(NARROW_QUERY).matches) {
        /** @type {HTMLElement | null} */ (detail.querySelector(".split__back"))?.focus();
      }
    },
    showList() {
      root.dataset.pane = "list";
      /** @type {HTMLElement | null} */ (list.querySelector("[aria-current='true'], [aria-selected='true']"))?.focus();
    },
  };
}

/**
 * The Back button every detail header carries. Hidden by CSS in the wide layout.
 * @param {string} label
 */
export function backButton(label) {
  return `<button type="button" class="btn btn--ghost btn--sm split__back" data-action="back">
    <svg class="icon" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg>
    <span>${label}</span></button>`;
}
