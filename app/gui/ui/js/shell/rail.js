// @ts-check
// 48px vertical icon rail. Each icon has a tooltip with its name and shortcut,
// and a 3px accent bar marks the current view. The order is a setting
// (Settings > Appearance > Rail) and Ctrl+1..9 follow it.

import { esc, el, isMac, shortcutLabel } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { openPopover } from "../core/popover.js";
import { inTauri } from "../core/tauri.js";
import { REPO_URL, checkForUpdateManual, getAppVersion, getAvailableUpdate, onUpdateAvailable, openExternal } from "../core/update.js";
import * as store from "../core/state.js";

/** @typedef {{ id: string, label: string, icon: string }} RailItem */

/** Every screen on the rail. Settings always sits at the bottom, on Ctrl+,. @type {RailItem[]} */
export const RAIL_ITEMS = [
  { id: "home", label: "Home", icon: "home" },
  { id: "tape", label: "Paper Tape", icon: "tape" },
  { id: "search", label: "Search", icon: "search" },
  { id: "dictionaries", label: "Dictionaries", icon: "book" },
  { id: "words", label: "Advanced editor", icon: "edit" },
  { id: "history", label: "History", icon: "history" },
  { id: "theories", label: "Theories", icon: "keyboard" },
  { id: "extensions", label: "Extensions", icon: "plug" },
  { id: "settings", label: "Settings", icon: "settings" },
];

/**
 * The saved order, cleaned: each screen once, "-" once (where the bottom
 * group starts), and any screen it lacks (a new one) put right after the
 * one before it in the default order.
 * @param {unknown} [saved]
 * @returns {string[]}
 */
export function railOrder(saved = store.get().settings.appearance.railOrder) {
  const known = [...RAIL_ITEMS.filter((r) => r.id !== "settings").map((r) => r.id), "-"];
  const list = (Array.isArray(saved) ? saved : []).filter((id, i, all) => known.includes(id) && all.indexOf(id) === i);
  const defaults = store.SETTINGS_DEFAULTS.appearance.railOrder;
  defaults.forEach((id, i) => {
    if (list.includes(id)) return;
    const after = defaults.slice(0, i).findLast((d) => list.includes(d));
    list.splice(after === undefined ? list.length : list.indexOf(after) + 1, 0, id);
  });
  return list;
}

/** A screen's shortcut: Ctrl+ its place on the rail (1..9), Ctrl+, for Settings. @param {string} id @param {string[]} [order] */
export function railShortcut(id, order = railOrder()) {
  if (id === "settings") return "Ctrl+,";
  const n = order.filter((x) => x !== "-").indexOf(id) + 1;
  return n >= 1 && n <= 9 ? `Ctrl+${n}` : "";
}

/** The paper tape window's shortcut: Ctrl+Shift+ the tape's number. */
export function tapeWindowShortcut(order = railOrder()) {
  return railShortcut("tape", order).replace("Ctrl+", "Ctrl+Shift+");
}

/**
 * @param {HTMLElement} host
 * @param {(view: string) => void} onSelect
 * @param {(step: number) => void} onStep Back (-1) or Forward (1)
 * @returns {{ setActive: (view: string) => void, setSteps: (back: boolean, forward: boolean) => void }}
 */
export function mountRail(host, onSelect, onStep) {
  const back = isMac ? "⌘[" : "Alt+←";
  const forward = isMac ? "⌘]" : "Alt+→";
  host.innerHTML = `
    <div class="rail__steps">
      <button type="button" class="rail__btn rail__step" data-step="-1" aria-label="Back" data-tip="Back" data-tip-key="${esc(back)}" disabled>${icon("chevronLeft", { size: 14 })}</button>
      <button type="button" class="rail__btn rail__step" data-step="1" aria-label="Forward" data-tip="Forward" data-tip-key="${esc(forward)}" disabled>${icon("chevronRight", { size: 14 })}</button>
    </div>
    <div class="rail__group" data-group="top"></div>
    <div class="rail__group" data-group="bottom"></div>`;
  const top = /** @type {HTMLElement} */ (host.querySelector("[data-group='top']"));
  const bottom = /** @type {HTMLElement} */ (host.querySelector("[data-group='bottom']"));
  let active = "";
  let drawn = "";

  function draw() {
    const order = railOrder();
    const key = JSON.stringify(order);
    if (key === drawn) return;
    drawn = key;
    const item = (/** @type {string} */ id) => {
      const r = /** @type {RailItem} */ (RAIL_ITEMS.find((x) => x.id === id));
      const keys = railShortcut(id, order);
      const badge = keys ? keys.replace(/^Ctrl\+/, "") : "";
      return `
        <button type="button" class="rail__btn" data-view="${r.id}" aria-label="${esc(r.label)}"
          data-tip="${esc(r.label)}" data-tip-key="${keys ? esc(shortcutLabel(keys)) : ""}">${icon(r.icon, { size: 20 })}${badge ? `<span class="rail__key" aria-hidden="true">${esc(badge)}</span>` : ""}</button>`;
    };
    const split = order.indexOf("-");
    top.innerHTML = order.slice(0, split).map(item).join("");
    bottom.innerHTML = `${order.slice(split + 1).map(item).join("")}${item("settings")}
      <button type="button" class="rail__btn" data-about aria-label="About" aria-haspopup="dialog" aria-expanded="false" data-tip="About">${icon("info", { size: 20 })}</button>`;
    api.setActive(active);
    syncUpdateBadge();
  }
  function syncUpdateBadge() {
    const aboutBtn = /** @type {HTMLElement | null} */ (host.querySelector("[data-about]"));
    if (!aboutBtn) return;
    const upd = getAvailableUpdate();
    aboutBtn.classList.toggle("has-update", Boolean(upd));
    aboutBtn.dataset.tip = upd ? `About · Update v${upd.version}` : "About";
  }
  onUpdateAvailable(() => syncUpdateBadge());
  store.subscribe((changed) => { if (changed.includes("settings")) draw(); });

  host.addEventListener("click", (event) => {
    const step = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-step]"));
    if (step) return onStep(Number(step.dataset.step));
    const button = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest(".rail__btn"));
    if (!button) return;
    if (button.hasAttribute("data-about")) openAbout(button);
    else if (button.dataset.view) onSelect(button.dataset.view);
  });

  // Up/Down move focus along the rail (roving through all buttons).
  host.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const buttons = /** @type {HTMLElement[]} */ ([...host.querySelectorAll(".rail__btn")]);
    const i = buttons.indexOf(/** @type {HTMLElement} */ (document.activeElement));
    if (i < 0) return;
    event.preventDefault();
    buttons[(i + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length].focus();
  });

  // Hold Ctrl (Cmd on macOS) to reveal shortcut badges (1..9, ,) on rail icons.
  /** @type {ReturnType<typeof setTimeout> | null} */
  let hintTimer = null;
  const hideHints = () => {
    if (hintTimer !== null) { clearTimeout(hintTimer); hintTimer = null; }
    host.classList.remove("is-hints");
  };
  window.addEventListener("keydown", (event) => {
    const isMod = event.key === "Control" || (isMac && event.key === "Meta");
    if (isMod) {
      if (event.altKey) return hideHints();
      if (hintTimer === null && !host.classList.contains("is-hints")) {
        hintTimer = setTimeout(() => { hintTimer = null; host.classList.add("is-hints"); }, 160);
      }
      return;
    }
    if (event.key === "Shift") return;
    hideHints();
  });
  window.addEventListener("keyup", (event) => {
    if (event.key === "Control" || event.key === "Meta") hideHints();
  });
  window.addEventListener("blur", hideHints);
  document.addEventListener("visibilitychange", () => { if (document.hidden) hideHints(); });

  const api = {
    /** @param {string} view */
    setActive(view) {
      active = view;
      for (const button of host.querySelectorAll(".rail__btn[data-view]")) {
        const on = /** @type {HTMLElement} */ (button).dataset.view === view;
        button.classList.toggle("is-active", on);
        if (on) button.setAttribute("aria-current", "page");
        else button.removeAttribute("aria-current");
      }
    },
    /** @param {boolean} back @param {boolean} forward */
    setSteps(back, forward) {
      /** @type {HTMLButtonElement} */ (host.querySelector("[data-step='-1']")).disabled = !back;
      /** @type {HTMLButtonElement} */ (host.querySelector("[data-step='1']")).disabled = !forward;
    },
  };
  draw();
  return api;
}

/** @param {HTMLElement} anchor */
function openAbout(anchor) {
  const ver = getAppVersion();
  const upd = getAvailableUpdate();
  const panel = el(`
    <div class="about">
      <div class="about__head">
        <img src="app-icon.png" alt="" width="36" height="36" />
        <div><strong>Plover-life</strong><small>Steno engine in Rust</small></div>
      </div>
      <dl class="about__facts">
        <dt>App version</dt><dd>v${esc(ver)}${upd ? ` <span class="about__new">new v${esc(upd.version)}</span>` : ""}</dd>
        <dt>Engine</dt><dd>Not connected yet</dd>
        <dt>WebView</dt><dd>${esc(navigator.userAgent.match(/Edg\/([\d.]+)/)?.[1] ?? (inTauri ? (isMac ? "WKWebView" : "WebKitGTK") : "Browser preview"))}</dd>
      </dl>
      <div class="about__actions">
        <button type="button" class="btn btn--sm" data-action="repo">${icon("github", { size: 15 })}<span>GitHub repository</span></button>
        <button type="button" class="btn btn--sm" data-action="updates">${icon("refresh", { size: 15 })}<span>Check for updates</span></button>
      </div>
    </div>`);
  openPopover(anchor, panel, { placement: "right-end", label: "About Plover-life" });
  panel.addEventListener("click", (event) => {
    const action = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-action]"))?.dataset.action;
    if (action === "repo") openExternal(REPO_URL);
    if (action === "updates") checkForUpdateManual();
  });
}
