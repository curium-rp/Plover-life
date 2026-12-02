// @ts-check
// The two recorders (search-engine.md §7.2), as popovers beside the cell
// they fill:
//  - the Steno Stroke Recorder takes the outline from the active machine,
//    with typing paused meanwhile (`input_hold` "strokes");
//  - the Key Combo Recorder takes a key combo from the keyboard, with a
//    keyboard machine paused meanwhile (`input_hold` "keys") so no chord fires.
// Both resolve to what was recorded, or null when closed without it.

import { el, esc } from "./dom.js";
import { icon } from "./icons.js";
import { openPopover } from "./popover.js";
import { invoke, inTauri } from "./tauri.js";
import { comboOf, isAttached, parseShortcut, QUICK_KEYS, setAttached, shortcutHtml, shortcutText } from "./keycaps.js";

/** @param {"strokes" | "keys" | "normal"} mode */
const hold = (mode) => (inTauri ? invoke("input_hold", { mode }).catch(() => null) : Promise.resolve(null));

/**
 * Records a key combo for a shortcut entry. `translation` is the entry now
 * (its spacing and repeat count are kept), "" for a new one. `bare`: only
 * the keys, `{#...}`, for a table whose module adds its own spacing and
 * repeats (Emily's symbols).
 * @param {HTMLElement} anchor
 * @param {string} translation
 * @param {{ bare?: boolean }} [options]
 * @returns {Promise<string | null>}
 */
export function recordShortcut(anchor, translation, { bare = false } = {}) {
  /** @type {import("./keycaps.js").Shortcut} */
  let shortcut = parseShortcut(translation) ?? { combo: "", repeat: 1, before: true, after: false, glueEach: true };
  const backdrop = el(`<div class="recorder-backdrop" aria-hidden="true"></div>`);
  const panel = el(`
    <div class="recorder recorder--shortcut" aria-label="Record a shortcut">
      <div class="recorder__head">
        <div class="recorder__title">
          <span class="recorder__badge" aria-hidden="true">${icon("keyboard", { size: 18 })}</span>
          <div>
            <h3>Record shortcut</h3>
            <p class="recorder__hint">Press any key combination on your keyboard (e.g. Ctrl+Shift+T)</p>
          </div>
        </div>
        <button type="button" class="icon-btn icon-btn--sm" data-cancel aria-label="Close" title="Close (Esc)">${icon("close", { size: 15 })}</button>
      </div>
      <div class="recorder__stage">
        <div class="recorder__stage-bar">
          <span class="recorder__status"><span class="recorder__dot" aria-hidden="true"></span><span>Listening for keys…</span></span>
          <button type="button" class="btn btn--ghost btn--sm recorder__clear" data-clear hidden>Clear</button>
        </div>
        <div class="recorder__caps" tabindex="0" role="textbox" aria-label="Keys: press a combination" aria-live="polite"></div>
      </div>
      <div class="recorder__section">
        <span class="recorder__label">System &amp; special keys</span>
        <div class="recorder__quick" aria-label="Keys the system takes first">${QUICK_KEYS.map(([label, combo]) =>
          `<button type="button" class="chip" data-combo="${esc(combo)}">${esc(label)}</button>`).join("")}</div>
      </div>
      <div class="recorder__options"${bare ? " hidden" : ""}>
        <label class="recorder__check"><input type="checkbox" class="check" data-attached /> <span>No space around it</span></label>
        <label class="recorder__repeat">Repeat <input type="number" class="input input--sm" min="1" max="20" step="1" data-repeat /></label>
      </div>
      <div class="recorder__raw-bar" data-raw-bar hidden>
        <span class="recorder__label">Output</span>
        <code data-raw></code>
      </div>
      <div class="recorder__actions">
        <button type="button" class="btn btn--ghost" data-cancel>Cancel</button>
        <button type="button" class="btn btn--primary" data-save>${icon("check", { size: 15 })}<span>Use these keys</span></button>
      </div>
    </div>`);
  const stage = /** @type {HTMLElement} */ (panel.querySelector(".recorder__stage"));
  const caps = /** @type {HTMLElement} */ (panel.querySelector(".recorder__caps"));
  const clearBtn = /** @type {HTMLButtonElement} */ (panel.querySelector("[data-clear]"));
  const attached = /** @type {HTMLInputElement} */ (panel.querySelector("[data-attached]"));
  const repeat = /** @type {HTMLInputElement} */ (panel.querySelector("[data-repeat]"));
  const rawBar = /** @type {HTMLElement} */ (panel.querySelector("[data-raw-bar]"));
  const raw = /** @type {HTMLElement} */ (panel.querySelector("[data-raw]"));
  const save = /** @type {HTMLButtonElement} */ (panel.querySelector("[data-save]"));
  const drawCaps = () => {
    const has = Boolean(shortcut.combo);
    stage.classList.toggle("has-keys", has);
    caps.innerHTML = has ? shortcutHtml(shortcut) : `<span class="recorder__waiting">Press keys on your keyboard…</span>`;
    clearBtn.hidden = !has;
    rawBar.hidden = !has;
    raw.textContent = has ? text() : "";
  };
  const text = () => (bare ? `{#${shortcut.combo}}` : shortcutText(shortcut));
  const draw = () => {
    drawCaps();
    attached.checked = isAttached(shortcut);
    repeat.value = String(shortcut.repeat);
    save.disabled = !shortcut.combo;
  };

  return new Promise((resolve) => {
    let result = /** @type {string | null} */ (null);
    const onKey = (/** @type {KeyboardEvent} */ event) => {
      if (document.activeElement !== caps) return;
      // Plain Tab moves on and Escape closes; both are quick keys instead.
      if (!event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && (event.key === "Tab" || event.key === "Escape")) return;
      event.preventDefault();
      event.stopPropagation();
      const combo = comboOf(event);
      if (combo) {
        shortcut = { ...shortcut, combo };
        draw();
      }
    };
    document.addEventListener("keydown", onKey, true);
    panel.addEventListener("click", (event) => {
      const target = /** @type {HTMLElement} */ (event.target);
      const quick = /** @type {HTMLElement | null} */ (target.closest("[data-combo]"));
      if (quick) {
        shortcut = { ...shortcut, combo: quick.dataset.combo ?? "" };
        draw();
        caps.focus();
      } else if (target.closest("[data-clear]")) {
        shortcut = { ...shortcut, combo: "", repeat: 1 };
        draw();
        caps.focus();
      } else if (target.closest("[data-save]") && shortcut.combo) {
        result = text();
        close();
      } else if (target.closest("[data-cancel]")) {
        close();
      }
    });
    attached.addEventListener("change", () => { shortcut = setAttached(shortcut, attached.checked); draw(); });
    repeat.addEventListener("input", () => {
      const n = Math.round(Number(repeat.value));
      // Repeated keys stay glued only when the entry has no space around it.
      if (n >= 1 && n <= 20) shortcut = { ...shortcut, repeat: n, glueEach: isAttached(shortcut) && (shortcut.glueEach || n > 1) };
      drawCaps();
    });
    hold("keys");
    // Another window has the keyboard meanwhile: a keyboard machine works
    // there, and is paused again on coming back.
    const onBlur = () => hold("normal");
    const onFocus = () => hold("keys");
    window.addEventListener("blur", onBlur);
    window.addEventListener("focus", onFocus);
    draw();
    document.body.append(backdrop);
    const close = openPopover(anchor, panel, {
      placement: "bottom-start",
      label: "Record a shortcut",
      onClose: () => {
        backdrop.remove();
        document.removeEventListener("keydown", onKey, true);
        window.removeEventListener("blur", onBlur);
        window.removeEventListener("focus", onFocus);
        hold("normal");
        resolve(result);
      },
    });
    backdrop.addEventListener("click", () => close());
    caps.focus();
  });
}

/**
 * Records an outline from the machine: each stroke is added until a pause,
 * or until "Use" is pressed.
 * @param {HTMLElement} anchor
 * @returns {Promise<string | null>}
 */
export function recordStroke(anchor) {
  const panel = el(`
    <div class="recorder recorder--steno" aria-label="Record a stroke">
      <p class="recorder__hint">Write the stroke on your machine. Typing is paused meanwhile.</p>
      <div class="recorder__caps steno" aria-live="polite"><span class="recorder__waiting">Waiting for a stroke…</span></div>
      <div class="recorder__actions">
        <button type="button" class="btn btn--ghost btn--sm" data-clear disabled>Clear</button>
        <button type="button" class="btn btn--ghost btn--sm" data-cancel>Cancel</button>
        <button type="button" class="btn btn--primary btn--sm" data-save disabled>Use stroke</button>
      </div>
    </div>`);
  const caps = /** @type {HTMLElement} */ (panel.querySelector(".recorder__caps"));
  const hint = /** @type {HTMLElement} */ (panel.querySelector(".recorder__hint"));
  /** @type {string[]} */
  let strokes = [];
  const draw = () => {
    caps.innerHTML = strokes.length ? esc(strokes.join("/")) : `<span class="recorder__waiting">Waiting for a stroke…</span>`;
    panel.querySelectorAll("[data-save], [data-clear]").forEach((b) => { /** @type {HTMLButtonElement} */ (b).disabled = !strokes.length; });
  };

  return new Promise((resolve) => {
    let result = /** @type {string | null} */ (null);
    let idle = 0;
    // A pause after the last stroke ends the outline.
    const finish = () => { result = strokes.join("/"); close(); };
    const onStroke = (/** @type {Event} */ event) => {
      const outline = /** @type {CustomEvent} */ (event).detail?.outline;
      if (!outline) return;
      strokes.push(outline);
      draw();
      window.clearTimeout(idle);
      idle = window.setTimeout(finish, 1500);
    };
    window.addEventListener("steno-input-stroke", onStroke);
    panel.addEventListener("click", (event) => {
      const target = /** @type {HTMLElement} */ (event.target);
      if (target.closest("[data-save]") && strokes.length) finish();
      else if (target.closest("[data-clear]")) { strokes = []; window.clearTimeout(idle); draw(); }
      else if (target.closest("[data-cancel]")) close();
    });
    hold("strokes").then((status) => {
      const machine = status ? JSON.parse(String(status)).machine : null;
      if (!machine) hint.textContent = "No steno machine is on: type the stroke in the cell instead.";
    });
    // Leaving the window (to the tray, or another app) puts typing back:
    // strokes meant for elsewhere must not vanish into a recorder.
    const onBlur = () => (strokes.length ? finish() : close());
    window.addEventListener("blur", onBlur);
    const close = openPopover(anchor, panel, {
      placement: "bottom-start",
      label: "Record a stroke",
      onClose: () => {
        window.clearTimeout(idle);
        window.removeEventListener("blur", onBlur);
        window.removeEventListener("steno-input-stroke", onStroke);
        hold("normal");
        resolve(result);
      },
    });
  });
}

/** The record buttons' icon. */
export const recordIcon = (/** @type {number} */ size = 14) => icon("record", { size });
