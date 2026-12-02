// @ts-check
// App shell: icon rail, view canvas, status bar. No npm, no build step.
// Each view module exports `mount(container, params)` and returns a cleanup.

import * as store from "./js/core/state.js";
import * as actions from "./js/core/actions.js";
import { closePopover } from "./js/core/popover.js";
import { confirmLeave } from "./js/core/unsaved.js";
import { mountRail, RAIL_ITEMS, railOrder } from "./js/shell/rail.js";
import { mountStatusBar } from "./js/shell/statusbar.js";
import { applyAppearance, firstScreenDrawn } from "./js/shell/appearance.js";
import { startInput } from "./js/core/input.js";
import { startEngine } from "./js/core/engine.js";
import { startControl } from "./js/core/control.js";
import { startExtensions } from "./js/core/extensions.js";
import { checkForUpdateOnStart } from "./js/core/update.js";
import { inTauri, listen } from "./js/core/tauri.js";
import { isMac } from "./js/core/dom.js";
import * as home from "./js/views/home.js";
import * as history from "./js/views/history.js";
import * as dictionaries from "./js/views/dictionaries.js";
import * as words from "./js/views/words.js";
import * as shadows from "./js/views/shadows.js";
import * as theories from "./js/views/theories.js";
import * as settings from "./js/views/settings.js";
import * as search from "./js/views/search.js";
import * as extensions from "./js/views/extensions.js";
import * as tape from "./js/views/tape.js";

/** @type {Record<string, { mount: (root: HTMLElement, params: Record<string, string>) => (() => void) | void }>} */
const VIEWS = {
  home,
  tape,
  search,
  dictionaries,
  words,
  shadows,
  history,
  theories,
  settings,
  extensions,
};

/** Screens off the rail: their title, and the rail item they belong to. */
const OFF_RAIL = /** @type {Record<string, { label: string, under: string }>} */ ({
  shadows: { label: "Hidden outlines", under: "dictionaries" },
});

const canvas = /** @type {HTMLElement} */ (document.getElementById("canvas"));
const rail = mountRail(/** @type {HTMLElement} */ (document.getElementById("rail")), (view) => show(view), (n) => step(n));
mountStatusBar(/** @type {HTMLElement} */ (document.getElementById("statusbar")));
applyAppearance();
// Settings > Startup > Turn engine on decides output on/off at launch.
if (store.get().engineOn !== store.get().settings.startup.engineOnLaunch) {
  store.update((s) => { s.engineOn = s.settings.startup.engineOnLaunch; });
}
startControl([startInput(), startEngine(), startExtensions(), listen("tape:settings", () => show("tape"))]);
checkForUpdateOnStart();
// The saved pin is only a setting until the window is told.
if (inTauri && store.get().pinned) actions.applyPin();
// Plover commands from dictionaries ({PLOVER:LOOKUP}, {PLOVER:CONFIGURE}...).
window.addEventListener("steno-engine-navigate", (e) => show(/** @type {CustomEvent} */ (e).detail));

/** @type {(() => void) | void} */
let cleanup;
let current = "";

// Back and Forward, as in a browser: each screen shown is a step, with what it
// showed (its params, kept current by actions.setParams) and where its panes
// were scrolled. Alt+Left / Alt+Right (Cmd+[ / Cmd+] on a Mac), the mouse's
// side buttons, or the arrows on top of the rail.
/** @type {{ view: string, params: Record<string, string>, scroll?: number[] }[]} */
const trail = [];
let at = -1;
const TRAIL_MAX = 50;
const scrollers = () => /** @type {HTMLElement[]} */ ([...canvas.querySelectorAll(".pane__scroll")]);

/** @param {number} n */
async function step(n) {
  const next = trail[at + n];
  if (!next) return;
  if (!(await confirmLeave())) return;
  if (trail[at]) trail[at].scroll = scrollers().map((e) => e.scrollTop);
  at += n;
  await show(next.view, next.params, true);
  // The panes fill as their data comes: try again as they grow.
  const want = next.scroll ?? [];
  for (const wait of [0, 120, 400]) {
    setTimeout(() => scrollers().forEach((e, i) => { if (want[i]) e.scrollTop = want[i]; }), wait);
  }
}
actions.setParamsSetter((params) => { if (trail[at]) trail[at].params = { ...params }; });

/**
 * @param {string} view
 * @param {Record<string, string>} [params]
 * @param {boolean} [stepping] from Back / Forward: no new step (and already confirmed)
 */
async function show(view, params = {}, stepping = false) {
  if (!(view in VIEWS)) view = "home";
  // Re-selecting the current view with no params keeps its state.
  if (!stepping && view === current && Object.keys(params).length === 0) return;
  if (!stepping && current && !(await confirmLeave())) return;
  if (!stepping) {
    if (trail[at]) trail[at].scroll = scrollers().map((e) => e.scrollTop);
    trail.splice(at + 1, Infinity, { view, params: { ...params } });
    if (trail.length > TRAIL_MAX) trail.shift();
    at = trail.length - 1;
  }
  rail.setSteps(at > 0, at < trail.length - 1);
  closePopover();
  cleanup?.();
  canvas.replaceChildren();
  canvas.dataset.view = view;
  current = view;
  cleanup = VIEWS[view].mount(canvas, params);
  rail.setActive(OFF_RAIL[view]?.under ?? view);
  const label = RAIL_ITEMS.find((r) => r.id === view)?.label ?? OFF_RAIL[view]?.label ?? "Home";
  document.title = `${label} · Plover-life`;
  if (store.get().view !== view) store.update((s) => { s.view = view; });
}
actions.setNavigator(show);

// Back / Forward from the keyboard and the mouse's side buttons.
document.addEventListener("keydown", (event) => {
  const n = isMac
    ? (event.metaKey && !event.altKey && !event.ctrlKey ? { "[": -1, "]": 1 }[event.key] : undefined)
    : (event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey ? { ArrowLeft: -1, ArrowRight: 1 }[event.key] : undefined);
  if (!n) return;
  event.preventDefault();
  step(n);
});
for (const type of ["mousedown", "mouseup"]) {
  document.addEventListener(type, (event) => {
    const n = { 3: -1, 4: 1 }[/** @type {MouseEvent} */ (event).button];
    if (!n) return;
    event.preventDefault(); // not the webview's own page history
    if (type === "mouseup") step(n);
  });
}

// Global shortcuts: Ctrl+1..9 open the rail's screens in its order (Settings >
// Appearance > Rail), Ctrl+, Settings, Ctrl+Shift+ the tape's number the tape window.
document.addEventListener("keydown", (event) => {
  const mod = event.ctrlKey || event.metaKey;
  // The key's place, not its character, so Shift and other layouts don't change it.
  const digit = Number(/^(?:Digit|Numpad)([1-9])$/.exec(event.code)?.[1] ?? 0);
  if (!mod || event.altKey || !digit && event.key !== ",") return;
  const views = railOrder().filter((id) => id !== "-");
  if (event.shiftKey) {
    if (digit !== views.indexOf("tape") + 1) return;
    event.preventDefault();
    actions.openTape();
    return;
  }
  const view = event.key === "," ? "settings" : views[digit - 1];
  if (!view) return;
  event.preventDefault();
  show(view);
  /** @type {HTMLElement | null} */ (canvas.querySelector("h1"))?.focus({ preventScroll: true });
});

const s = store.get();
show(s.settings.startup.landing === "last" ? s.view : s.settings.startup.landing);
firstScreenDrawn();
