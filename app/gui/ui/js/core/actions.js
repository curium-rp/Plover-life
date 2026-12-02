// @ts-check
// App actions shared by the status bar, Home tiles and keyboard shortcuts.

import * as store from "./state.js";
import { toast } from "./toast.js";
import { invoke, inTauri } from "./tauri.js";
import { restartMachine, sendEnabled } from "./input.js";
import { reloadEngine } from "./engine.js";
import { previewStack } from "./dictionaries.js";
import { el, esc } from "./dom.js";
import { icon } from "./icons.js";
import { openPopover } from "./popover.js";
import { confirmLeave } from "./unsaved.js";
import { railShortcut, tapeWindowShortcut } from "../shell/rail.js";

/** @type {(view: string, params?: Record<string, string>) => void} */
let navigator = () => {};

/** Called once by app.js. */
export function setNavigator(/** @type {typeof navigator} */ fn) {
  navigator = fn;
}

/**
 * @param {string} view
 * @param {Record<string, string>} [params]
 */
export function navigate(view, params) {
  navigator(view, params);
}

let paramsSetter = (/** @type {Record<string, string>} */ _params) => {};

/** Called once by app.js. */
export function setParamsSetter(/** @type {typeof paramsSetter} */ fn) {
  paramsSetter = fn;
}

/**
 * What the current view shows now (a dictionary chosen inside it), so Back
 * and Forward return to it. Doesn't add a step.
 * @param {Record<string, string>} params
 */
export function setParams(params) {
  paramsSetter(params);
}

/** The paper tape is its own window (tape.html); the browser preview opens it as a popup. */
export function openTape() {
  if (inTauri) {
    invoke("tape_open").catch((error) => toast(`Could not open the paper tape: ${error}`, { tone: "error" }));
  } else {
    window.open("tape.html", "ploverrs-tape", "popup,width=560,height=360");
  }
}

export function toggleEngine() {
  const on = !store.get().engineOn;
  store.update((s) => { s.engineOn = on; });
  sendEnabled(on);
}

let reconnectTimer = 0;
export function reconnectMachine() {
  if (inTauri) { restartMachine(); return; }
  // Browser preview: no machine, so pretend.
  if (store.get().machineStatus === "connecting") return;
  store.update((s) => { s.machineStatus = "connecting"; });
  window.clearTimeout(reconnectTimer);
  reconnectTimer = window.setTimeout(() => {
    store.update((s) => { s.machineStatus = "connected"; });
  }, 1200);
}

export function togglePin() {
  store.update((s) => { s.pinned = !s.pinned; });
  applyPin();
}

export function applyPin() {
  const on = store.get().pinned;
  invoke("set_always_on_top", { on }).catch((error) => toast(`Could not pin the window: ${error}`, { tone: "error" }));
}

export function reloadDictionaries() {
  // In the app the engine reloads and confirms when it is done.
  if (inTauri) {
    reloadEngine();
    return;
  }
  const enabled = previewStack(store.get().theory).filter((d) => d.enabled).length;
  toast(`Reloaded ${enabled} dictionaries`, { tone: "success" });
}

export function openFile() {
  navigate("dictionaries", { pick: "1" });
}

/**
 * @param {string} id
 */
export async function setTheory(id) {
  const before = store.get().theory;
  if (before === id) return;
  if (!(await confirmLeave())) return;
  store.update((s) => { s.theory = id; });
  const name = store.activeTheory().name;
  toast(`Switched to ${name}`, { action: { label: "Undo", run: () => store.update((s) => { s.theory = before; }) } });
}

/**
 * Quick theory switcher, anchored to a button.
 * @param {HTMLElement} anchor
 * @param {"top-start" | "bottom-start" | "bottom-end"} [placement]
 */
export function openTheorySwitcher(anchor, placement = "top-start") {
  const s = store.get();
  const panel = el(`
    <div class="theory-pop">
      <div class="popover__title">Theory</div>
      <div role="radiogroup" aria-label="Active theory" class="theory-pop__list">
        ${s.theories.map((t) => `
          <button type="button" role="radio" class="theory-pop__item" data-id="${esc(t.id)}" aria-checked="${t.id === s.theory}">
            <span class="radio-dot" aria-hidden="true"></span>
            <span class="theory-pop__text"><strong>${esc(t.name)}</strong><small>${esc(t.description)}</small></span>
          </button>`).join("")}
      </div>
      <div class="popover__foot">
        <button type="button" class="btn btn--ghost btn--sm" data-action="manage">${icon("keyboard", { size: 15 })}<span>Manage theories</span></button>
      </div>
    </div>`);
  const close = openPopover(anchor, panel, { placement, label: "Switch theory" });
  panel.addEventListener("click", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    const item = /** @type {HTMLElement | null} */ (target.closest("[data-id]"));
    if (item?.dataset.id) {
      close();
      setTheory(item.dataset.id);
    }
    if (target.closest("[data-action='manage']")) {
      close();
      navigate("theories");
    }
  });
  panel.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const items = /** @type {HTMLElement[]} */ ([...panel.querySelectorAll("[role='radio']")]);
    const i = items.indexOf(/** @type {HTMLElement} */ (document.activeElement));
    items[(i + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus();
  });
}

/**
 * Catalog of actions a Home tile can run.
 * Hints follow the rail order, so they are read when drawn.
 * @type {Record<string, { label: string, icon: string, hint?: string, run: (anchor: HTMLElement) => void }>}
 */
export const SHORTCUT_ACTIONS = {
  "add-entry": { label: "Add entry", icon: "plus", run: () => navigate("dictionaries", { add: "1" }) },
  "paper-tape": { label: "Paper tape", icon: "tape", get hint() { return tapeWindowShortcut(); }, run: openTape },
  search: { label: "Search", icon: "search", get hint() { return railShortcut("search"); }, run: () => navigate("search") },
  reload: { label: "Reload dictionaries", icon: "refresh", run: () => reloadDictionaries() },
  keymap: { label: "Keymap", icon: "keyboard", run: () => navigate("settings", { category: "input" }) },
  "switch-theory": { label: "Switch theory", icon: "swap", run: (anchor) => openTheorySwitcher(anchor, "bottom-start") },
  "toggle-engine": { label: "Toggle engine", icon: "power", run: () => toggleEngine() },
  "pin-window": { label: "Pin window", icon: "pin", run: () => togglePin() },
  "open-file": { label: "Open file", icon: "folder", run: () => openFile() },
};
