// @ts-check
// Home: engine and machine status at a glance, plus user-pinned shortcuts.

import * as store from "../core/state.js";
import { inTauri } from "../core/tauri.js";
import { getLastStroke } from "../core/input.js";
import { getLastTranslation } from "../core/engine.js";
import * as actions from "../core/actions.js";
import { esc, shortcutLabel } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { openMenu } from "../core/popover.js";
import { toast } from "../core/toast.js";

const PROTOCOLS = [
  { id: "plover-hid", label: "Plover HID" },
  { id: "gemini-pr", label: "Gemini PR" },
  { id: "keyboard", label: "Keyboard" },
];

/**
 * @param {HTMLElement} root
 * @returns {() => void}
 */
export function mount(root) {
  let customizing = false;

  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">Home</h1>
      <div class="view-head__actions">
        <button type="button" class="btn" data-action="open-file" title="Open a dictionary or theory file" aria-label="Open file">${icon("folder", { size: 16 })}<span>Open file…</span></button>
      </div>
    </header>
    <div class="view-body">
      <div class="home-grid">
        <section class="card card--engine" aria-labelledby="engine-title">
          <h2 id="engine-title" class="eyebrow">Engine</h2>
          <button type="button" class="engine-toggle" data-action="engine" role="switch" aria-checked="false" aria-labelledby="engine-title">
            <span class="engine-toggle__track" aria-hidden="true"><span class="engine-toggle__thumb">${icon("power", { size: 12 })}</span></span>
            <strong class="engine-toggle__state" aria-hidden="true"></strong>
          </button>
        </section>
        <section class="card card--machine" aria-labelledby="machine-title">
          <h2 id="machine-title" class="eyebrow">Machine</h2>
          <div class="machine-line">
            <label class="sr-only" for="home-machine">Machine protocol</label>
            <div class="select-wrap">
              <select id="home-machine" class="select">${PROTOCOLS.map((p) => `<option value="${p.id}">${p.label}</option>`).join("")}</select>
              ${icon("chevronDown", { size: 14, className: "select-wrap__chev" })}
            </div>
            <span class="machine-status"></span>
            <button type="button" class="btn btn--ghost btn--sm" data-action="reconnect">${icon("refresh", { size: 14 })}<span>Reconnect</span></button>
          </div>
          <p class="machine-detail" hidden></p>
        </section>
      </div>
      <div class="home-strip">
        <p class="last-stroke" aria-live="polite">Last stroke: <code class="last-stroke__outline">none yet</code><span class="last-stroke__wrote"></span></p>
        <p class="engine-detail" hidden></p>
      </div>

      <section class="section" aria-labelledby="shortcuts-title">
        <div class="section__head">
          <h2 id="shortcuts-title" class="eyebrow">Quick shortcuts</h2>
          <button type="button" class="btn btn--ghost btn--sm" data-action="customize" aria-pressed="false"></button>
        </div>
        <div class="tiles" role="list"></div>
      </section>
    </div>`;

  const engineBtn = /** @type {HTMLElement} */ (root.querySelector(".engine-toggle"));
  const machineSelect = /** @type {HTMLSelectElement} */ (root.querySelector("#home-machine"));
  const machineStatus = /** @type {HTMLElement} */ (root.querySelector(".machine-status"));
  const reconnectBtn = /** @type {HTMLButtonElement} */ (root.querySelector("[data-action='reconnect']"));
  const machineDetail = /** @type {HTMLElement} */ (root.querySelector(".machine-detail"));
  const engineDetail = /** @type {HTMLElement} */ (root.querySelector(".engine-detail"));
  const strokeOut = /** @type {HTMLElement} */ (root.querySelector(".last-stroke__outline"));
  const wroteOut = /** @type {HTMLElement} */ (root.querySelector(".last-stroke__wrote"));
  /** @param {{ id: number, outline: string } | null} stroke */
  const showStroke = (stroke) => {
    if (!stroke) return;
    strokeOut.textContent = stroke.outline;
    // The translation arrives just after; until then show only the stroke.
    const t = getLastTranslation();
    wroteOut.textContent = t && t.id === stroke.id ? wrote(t) : "";
  };
  showStroke(getLastStroke());
  const onStroke = (/** @type {Event} */ e) => showStroke(/** @type {CustomEvent} */ (e).detail);
  const onTranslated = (/** @type {Event} */ e) => {
    const t = /** @type {CustomEvent} */ (e).detail;
    if (t) { strokeOut.textContent = t.outline; wroteOut.textContent = wrote(t); }
  };
  window.addEventListener("steno-input-stroke", onStroke);
  window.addEventListener("steno-engine-translated", onTranslated);
  const tiles = /** @type {HTMLElement} */ (root.querySelector(".tiles"));
  const customizeBtn = /** @type {HTMLElement} */ (root.querySelector("[data-action='customize']"));

  const renderStatus = () => {
    const s = store.get();
    engineBtn.setAttribute("aria-checked", String(s.engineOn));
    engineBtn.classList.toggle("is-on", s.engineOn);
    /** @type {HTMLElement} */ (engineBtn.querySelector("strong")).textContent = s.engineOn ? "On" : "Off";
    engineBtn.title = s.engineOn ? "On: strokes are typed into other apps" : "Off: strokes are ignored. Click to resume";
    const e = s.engineInfo;
    const theoryName = store.activeTheory().name;
    engineDetail.hidden = e.state === "idle";
    engineDetail.classList.toggle("is-error", e.state === "failed");
    engineDetail.textContent = {
      idle: "",
      loading: `Loading ${theoryName} dictionaries…`,
      ready: `${theoryName}: ${count(e.dictionaries.length, "dictionary", "dictionaries")}, ${e.entries.toLocaleString()} entries`
        + (e.problems.length ? `. ${count(e.problems.length, "file", "files")} skipped or partly read.` : ""),
      failed: e.error,
    }[e.state];
    engineDetail.title = e.problems.join("\n");
    machineSelect.value = s.settings.machine.protocol;
    const text = { connected: "Connected", connecting: "Connecting…", disconnected: "Disconnected" }[s.machineStatus];
    machineStatus.innerHTML = `<span class="dot dot--${s.machineStatus}" aria-hidden="true"></span>${text}`;
    reconnectBtn.disabled = s.machineStatus === "connecting";
    const info = s.machineInfo;
    machineDetail.textContent = info.error || info.detail;
    machineDetail.hidden = !(info.error || info.detail);
    machineDetail.classList.toggle("is-error", Boolean(info.error));
  };

  const renderTiles = () => {
    const pinned = store.get().shortcuts;
    customizeBtn.innerHTML = customizing ? `${icon("check", { size: 14 })}<span>Done</span>` : `${icon("edit", { size: 14 })}<span>Customize</span>`;
    customizeBtn.setAttribute("aria-pressed", String(customizing));
    tiles.classList.toggle("is-customizing", customizing);

    const html = pinned.filter((id) => id in actions.SHORTCUT_ACTIONS).map((id) => {
      const a = actions.SHORTCUT_ACTIONS[id];
      return `
        <div class="tile-wrap" role="listitem">
          <button type="button" class="tile" data-run="${esc(id)}" ${customizing ? 'tabindex="-1" aria-hidden="true"' : ""}>
            <span class="tile__icon">${icon(a.icon, { size: 20 })}</span>
            <span class="tile__label">${esc(a.label)}</span>
            ${a.hint ? `<kbd class="tile__hint">${esc(shortcutLabel(a.hint))}</kbd>` : ""}
          </button>
          ${customizing ? `<button type="button" class="tile__remove" data-remove="${esc(id)}" aria-label="Remove ${esc(a.label)}">${icon("close", { size: 12 })}</button>` : ""}
        </div>`;
    }).join("");

    const available = Object.keys(actions.SHORTCUT_ACTIONS).filter((id) => !pinned.includes(id));
    const addTile = customizing && available.length
      ? `<div class="tile-wrap" role="listitem"><button type="button" class="tile tile--add" data-action="add-tile" aria-haspopup="menu" aria-expanded="false">
          <span class="tile__icon">${icon("plus", { size: 20 })}</span><span class="tile__label">Add shortcut</span></button></div>`
      : "";
    const empty = !pinned.length && !customizing
      ? `<div class="empty empty--inline"><p>No shortcuts pinned.</p><button type="button" class="btn btn--sm" data-action="customize-empty">${icon("plus", { size: 14 })}<span>Add shortcuts</span></button></div>`
      : "";
    tiles.innerHTML = html + addTile + empty;
  };

  /** @param {string} id */
  const removeTile = (id) => {
    const before = store.get().shortcuts;
    store.update((s) => { s.shortcuts = s.shortcuts.filter((x) => x !== id); });
    renderTiles();
    toast(`Removed “${actions.SHORTCUT_ACTIONS[id].label}”`, {
      action: { label: "Undo", run: () => { store.update((s) => { s.shortcuts = before; }); renderTiles(); } },
    });
    /** @type {HTMLElement | null} */ (tiles.querySelector(".tile__remove, .tile--add"))?.focus();
  };

  /** @param {MouseEvent} event */
  const onClick = (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    const actionEl = /** @type {HTMLElement | null} */ (target.closest("[data-action]"));
    const run = /** @type {HTMLElement | null} */ (target.closest("[data-run]"));
    const remove = /** @type {HTMLElement | null} */ (target.closest("[data-remove]"));
    if (remove?.dataset.remove) return removeTile(remove.dataset.remove);
    if (run?.dataset.run && !customizing) return actions.SHORTCUT_ACTIONS[run.dataset.run].run(run);
    switch (actionEl?.dataset.action) {
      case "engine": actions.toggleEngine(); break;
      case "reconnect": actions.reconnectMachine(); break;
      case "open-file": actions.openFile(); break;
      case "customize":
      case "customize-empty":
        customizing = !customizing;
        renderTiles();
        if (actionEl.dataset.action === "customize-empty") customizeBtn.focus();
        break;
      case "add-tile": {
        const pinned = store.get().shortcuts;
        const items = Object.entries(actions.SHORTCUT_ACTIONS)
          .filter(([id]) => !pinned.includes(id))
          .map(([id, a]) => ({
            label: a.label, icon: a.icon,
            run: () => {
              store.update((s) => { s.shortcuts.push(id); });
              renderTiles();
              /** @type {HTMLElement | null} */ (tiles.querySelector(".tile--add"))?.focus();
            },
          }));
        openMenu(actionEl, items, { placement: "bottom-start", label: "Add shortcut" });
        break;
      }
    }
  };
  // `root` is the canvas every view shares, so this must come off on leave.
  root.addEventListener("click", onClick);

  machineSelect.addEventListener("change", () => {
    store.update((s) => { s.settings.machine.protocol = machineSelect.value; });
    // In the app, input.js restarts the machine when the setting changes.
    if (!inTauri) actions.reconnectMachine();
  });

  renderStatus();
  renderTiles();
  const unsubscribe = store.subscribe((changed) => {
    if (changed.some((k) => ["engineOn", "engineInfo", "theory", "machineStatus", "machineInfo", "settings"].includes(k))) renderStatus();
  });
  return () => {
    root.removeEventListener("click", onClick);
    unsubscribe();
    window.removeEventListener("steno-input-stroke", onStroke);
    window.removeEventListener("steno-engine-translated", onTranslated);
  };
}


/** @param {number} n @param {string} one @param {string} many */
function count(n, one, many) {
  return `${n.toLocaleString()} ${n === 1 ? one : many}`;
}

/**
 * What a stroke wrote, for the Last stroke line: ' → " cat"', " → ⌫4",
 * " → cat (output off)".
 * @param {import("../core/engine.js").Translated} t
 */
function wrote(t) {
  if (t.error) return ` → not typed: ${t.error}`;
  // Output off: translated (a resume stroke still works) but not typed.
  if (!t.running) return t.english ? ` → ${t.english} (output off)` : " (output off)";
  const parts = t.output.map((o) => {
    switch (o.type) {
      case "text": return JSON.stringify(o.text);
      case "backspace": return `⌫${o.count}`;
      case "combo": return `keys ${o.combo}`;
      default: return "";
    }
  }).filter(Boolean);
  if (!parts.length) return t.english ? ` → ${t.english}` : "";
  return ` → ${parts.join(" ")}`;
}
