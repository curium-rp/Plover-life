// @ts-check
// Peek: hold the mouse on a dictionary (or press Space on it) and its entries
// show in a panel over the page, without leaving it; on a stroke, that entry
// as it is now. The panel stays while the mouse is on it, and is pinned by
// its pin button, by clicking in it, or when opened from the keyboard.
// Escape or a click outside closes it. Read-only: Open goes to the entries.

import * as dictionaries from "../core/dictionaries.js";
import * as actions from "../core/actions.js";
import { esc, el } from "../core/dom.js";
import { icon } from "../core/icons.js";

const OPEN_DELAY_MS = 400;
const CLOSE_DELAY_MS = 250;
const FILTER_DELAY_MS = 150;
const ROWS = 60;

/**
 * @typedef {{ file: string, key?: string }} Target
 * @param {{ theory: () => string, nameOf: (file: string) => string, baseOf: (file: string, key: string) => string | null }} options
 */
export function peeker(options) {
  /** @type {HTMLElement | null} */
  let panel = null;
  /** @type {HTMLElement | null} */
  let anchor = null;
  let pinned = false;
  let openTimer = 0;
  let closeTimer = 0;
  let filterTimer = 0;
  let asked = 0;

  const clearTimers = () => { clearTimeout(openTimer); clearTimeout(closeTimer); };

  /** @param {HTMLElement} from @param {Target} target */
  function hover(from, target) {
    clearTimeout(closeTimer);
    if (panel && anchor === from) return;
    clearTimeout(openTimer);
    // Another peek already open (and not pinned): follow the mouse at once.
    const wait = panel && !pinned ? 80 : OPEN_DELAY_MS;
    if (pinned) return;
    openTimer = window.setTimeout(() => open(from, target, false), wait);
  }

  function leave() {
    clearTimeout(openTimer);
    if (!panel || pinned) return;
    closeTimer = window.setTimeout(close, CLOSE_DELAY_MS);
  }

  /** @param {HTMLElement} from @param {Target} target @param {boolean} pin */
  function open(from, target, pin) {
    close();
    anchor = from;
    pinned = pin;
    const entry = target.key !== undefined;
    panel = el(`
      <div class="peek${entry ? " peek--entry" : ""}" role="dialog" aria-label="${esc(entry ? `${target.key} in ${options.nameOf(target.file)}` : options.nameOf(target.file))}">
        <div class="peek__head">
          ${entry ? `<span class="chip steno">${esc(target.key)}</span><span class="pane__meta truncate">${esc(options.nameOf(target.file))}</span>`
            : `<strong class="truncate">${esc(options.nameOf(target.file))}</strong><span class="pane__meta" data-count></span>`}
          <span class="peek__tools">
            <button type="button" class="btn btn--icon btn--sm" data-peek-pin aria-pressed="${pin}" title="Keep it open">${icon("pin", { size: 14 })}</button>
            <button type="button" class="btn btn--sm" data-peek-open title="Open the entries">${icon("book", { size: 14 })}<span>Open</span></button>
            <button type="button" class="btn btn--icon btn--sm" data-peek-close title="Close (Esc)">${icon("close", { size: 14 })}</button>
          </span>
        </div>
        ${entry ? "" : `<div class="search-field peek__filter">${icon("search", { size: 14 })}<input type="search" class="input" placeholder="Filter strokes or words" aria-label="Filter" /></div>`}
        <div class="peek__body"><p class="pane__meta">Loading…</p></div>
      </div>`);
    document.body.append(panel);
    place();
    panel.addEventListener("pointerenter", () => clearTimeout(closeTimer));
    panel.addEventListener("pointerleave", leave);
    // Working in it (the filter, a scroll) keeps it open; the pin button toggles.
    panel.addEventListener("pointerdown", (event) => { if (!(/** @type {HTMLElement} */ (event.target).closest("[data-peek-pin]"))) setPinned(true); });
    panel.addEventListener("click", (event) => {
      const t = /** @type {HTMLElement} */ (event.target);
      if (t.closest("[data-peek-close]")) return close();
      if (t.closest("[data-peek-pin]")) return setPinned(!pinned);
      if (t.closest("[data-peek-open]")) {
        close();
        actions.navigate("dictionaries", entry ? { file: target.file, find: target.key ?? "" } : { file: target.file });
      }
    });
    const input = /** @type {HTMLInputElement | null} */ (panel.querySelector("input"));
    input?.addEventListener("input", () => {
      clearTimeout(filterTimer);
      filterTimer = window.setTimeout(() => fill(target, input.value.trim()), FILTER_DELAY_MS);
    });
    if (pin) (input ?? /** @type {HTMLElement} */ (panel.querySelector("[data-peek-close]"))).focus();
    fill(target, "");
  }

  /** @param {boolean} on */
  function setPinned(on) {
    pinned = on;
    panel?.querySelector("[data-peek-pin]")?.setAttribute("aria-pressed", String(on));
  }

  /** Beside the anchor, over the page, inside the window. */
  function place() {
    if (!panel || !anchor) return;
    const a = anchor.getBoundingClientRect();
    const p = panel.getBoundingClientRect();
    const gap = 8;
    let left = a.right + gap;
    if (left + p.width > innerWidth - gap) left = Math.max(gap, a.left - p.width - gap);
    const top = Math.min(Math.max(gap, a.top - 12), innerHeight - p.height - gap);
    panel.style.left = `${left}px`;
    panel.style.top = `${Math.max(gap, top)}px`;
  }

  /** @param {Target} target @param {string} query */
  async function fill(target, query) {
    const mine = ++asked;
    const body = () => /** @type {HTMLElement | null} */ (panel?.querySelector(".peek__body") ?? null);
    try {
      const page = await dictionaries.entries(options.theory(), target.file, target.key ?? query, 0, target.key ? 20 : ROWS);
      const host = body();
      if (mine !== asked || !host || !panel) return;
      if (target.key !== undefined) {
        const row = page.rows.find((r) => r.key === target.key);
        const base = options.baseOf(target.file, target.key);
        host.innerHTML = `
          <dl class="peek__facts">
            <dt>Now</dt><dd>${row ? `${esc(row.translation)}${row.status ? ` <span class="entry-mark entry-mark--${esc(row.status)}">${row.status === "added" ? "added" : "edited"}</span>` : ""}` : `<span class="pane__meta">Not in this dictionary</span>`}</dd>
            <dt>In the file</dt><dd>${base === null ? `<span class="pane__meta">Not in the file</span>` : esc(base)}</dd>
            ${row?.shadowedBy ? `<dt>Strokes write</dt><dd>${esc(row.shadowedBy)} wins: a higher dictionary has this stroke</dd>` : ""}
          </dl>`;
      } else {
        const count = panel.querySelector("[data-count]");
        if (count) count.textContent = query ? `${page.matched} of ${page.total}` : `${page.total} entries`;
        host.innerHTML = page.rows.length ? `
          <table class="peek__table"><tbody>${page.rows.map((r) => `
            <tr${r.shadowedBy ? ` class="is-shadowed" title="${esc(r.shadowedBy)} wins: a higher dictionary has this stroke"` : ""}>
              <td><span class="steno">${esc(r.key)}</span></td>
              <td class="truncate">${esc(r.label || r.translation)}</td>
              <td>${r.status ? `<span class="entry-mark entry-mark--${esc(r.status)}">${r.status === "added" ? "added" : "edited"}</span>` : ""}</td>
            </tr>`).join("")}</tbody></table>
          ${page.matched > page.rows.length ? `<p class="pane__meta">The first ${page.rows.length} of ${page.matched}. Filter, or Open, for the rest.</p>` : ""}`
          : `<p class="pane__meta">${query ? "Nothing matches." : "No entries."}</p>`;
      }
      place();
    } catch (error) {
      const host = body();
      if (host && mine === asked) host.innerHTML = `<p class="pane__meta">${esc(error)}</p>`;
    }
  }

  function close() {
    clearTimers();
    clearTimeout(filterTimer);
    asked++;
    const back = pinned && panel?.contains(document.activeElement) ? anchor : null;
    panel?.remove();
    panel = null;
    anchor = null;
    pinned = false;
    back?.focus();
  }

  /** @param {KeyboardEvent} event */
  const onKey = (event) => { if (event.key === "Escape" && panel) { event.stopPropagation(); close(); } };
  /** @param {PointerEvent} event */
  const onDown = (event) => {
    const t = /** @type {Node} */ (event.target);
    if (panel && !panel.contains(t) && !anchor?.contains(t)) close();
  };
  document.addEventListener("keydown", onKey, true);
  document.addEventListener("pointerdown", onDown, true);
  window.addEventListener("resize", place);

  return {
    hover,
    leave,
    open,
    close,
    destroy() {
      close();
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("resize", place);
    },
  };
}
