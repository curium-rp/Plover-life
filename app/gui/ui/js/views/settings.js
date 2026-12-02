// @ts-check
// Settings: categories on the left, controls on the right. Every change saves
// immediately (no OK/Cancel/Apply); a "Saved" note confirms it, and each
// category can be reset with Undo.

import * as store from "../core/state.js";
import { esc, el, isMac, isLinux, keysLabel, shortcutLabel } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { toast } from "../core/toast.js";
import { splitView, backButton } from "../core/split.js";
import { ACCENTS } from "../shell/appearance.js";
import { RAIL_ITEMS, railOrder, railShortcut, tapeWindowShortcut } from "../shell/rail.js";
import { mountKeymapEditor } from "../keymap/editor.js";
import { inTauri } from "../core/tauri.js";
import * as input from "../core/input.js";
import * as actions from "../core/actions.js";
import { mountPanel as mountExtensions, PAIR_BUTTON } from "./extensions.js";
import { KEYS, KEY_NAMES, SIZES, FONTS, applyText, bankHex, drawKeys } from "../tape/keys.js";

/**
 * @typedef {{ value: string, label: string }} Option
 * @typedef {{ key: string, label: string, help?: string, type: "select" | "number" | "switch" | "segmented" | "text" | "swatches" | "hotkey" | "path",
 *   options?: Option[], optionsFn?: (value: any) => Option[], min?: number, max?: number, step?: number, unit?: string,
 *   when?: (values: Record<string, any>) => boolean }} Field
 * @typedef {{ title: string, fields: Field[], note?: string, notice?: () => string, footnote?: string, custom?: "keymap" | "tape" | "rail", live?: "machine", muted?: boolean }} Section
 * @typedef {{ id: keyof typeof store.SETTINGS_DEFAULTS, label: string, icon: string, sections: Section[], panel?: "extensions" }} Category
 */

/** @type {Category[]} */
const CATEGORIES = [
  {
    id: "engine", label: "Engine", icon: "bolt",
    sections: [
      { title: "Output", fields: [
        { key: "spacePlacement", label: "Space placement", help: "Where the space goes between words.", type: "segmented",
          options: [{ value: "before", label: "Before word" }, { value: "after", label: "After word" }] },
        { key: "undoLevels", label: "Undo levels", help: "How many strokes * can take back.", type: "number", min: 1, max: 1000, step: 10 },
        { key: "startAttached", label: "Start attached", help: "No space before the first word.", type: "switch" },
        { key: "startCapitalized", label: "Start capitalized", help: "Capitalize the first word.", type: "switch" },
      ] },
      { title: "Chords", fields: [
        { key: "holdLayer", label: "MO (Hold layer)", help: "Hold a command starter to move and edit, like a momentary layer on a keyboard.", type: "switch" },
        { key: "holdRepeatDelay", label: "Repeat delay", help: "How long to hold a key before it starts repeating.", type: "number", min: 0, max: 2000, step: 25, unit: "ms", when: (v) => v.holdLayer },
      ], notice: () => (store.get().settings.machine.protocol === "gemini-pr"
        ? "Gemini PR does not support this feature — limited by the protocol, which sends keys only on release." : ""),
      footnote: "Hold a left-hand starter (<code>STPH</code>, <code>STPH*</code>, <code>#TPH</code>) and tap right-hand keys: each tap sends its command as the right hand lifts. "
        + "Hold a right-hand key past the repeat delay to repeat it until it lifts; rolling to another key keeps the pace. "
        + "Lifting the starter leaves the layer and sends nothing. Words are never cut short, and only safe keys repeat (arrows, Backspace, Delete, undo)." },
    ],
  },
  {
    id: "input", label: "Input & keymap", icon: "keyboard",
    sections: [
      { title: "Steno keymap", fields: [], custom: "keymap",
        note: "Each theory has its own keymap. The board is the one for the machine you use." },
    ],
  },
  {
    id: "machine", label: "Machine", icon: "machine",
    sections: [
      { title: "Connection", fields: [
        { key: "protocol", label: "Protocol", type: "select",
          options: [{ value: "plover-hid", label: "Plover HID" }, { value: "gemini-pr", label: "Gemini PR (serial)" }, { value: "keyboard", label: "Keyboard" }] },
        { key: "port", label: "Serial port", type: "select", when: (v) => v.protocol === "gemini-pr", optionsFn: portOptions },
        { key: "baud", label: "Baud rate", type: "select", when: (v) => v.protocol === "gemini-pr",
          options: ["9600", "19200", "38400", "57600", "115200"].map((b) => ({ value: b, label: b })) },
        { key: "arpeggiate", label: "Arpeggiate", help: "Press keys one at a time, then Space to send the stroke.", type: "switch", when: (v) => v.protocol === "keyboard" },
      ], live: "machine" },
    ],
  },
  {
    id: "appearance", label: "Appearance", icon: "edit",
    sections: [
      { title: "Theme", fields: [
        { key: "theme", label: "Theme", type: "segmented", options: [{ value: "dark", label: "Dark" }, { value: "light", label: "Light" }, { value: "system", label: "System" }] },
        { key: "accent", label: "Accent color", type: "swatches", options: Object.entries(ACCENTS).map(([value, a]) => ({ value, label: a.label })) },
      ] },
      { title: "Size", fields: [
        { key: "scale", label: "Interface size", type: "segmented", options: ["90", "100", "110", "125"].map((v) => ({ value: v, label: `${v}%` })) },
        { key: "compact", label: "Compact mode", help: "Tighter spacing to fit more on screen.", type: "switch" },
      ] },
      { title: "Rail", fields: [], custom: "rail",
        note: "Drag an icon to move it. Ctrl+1 to Ctrl+9 open the screens in this order." },
    ],
  },
  {
    id: "startup", label: "Startup", icon: "power",
    sections: [
      { title: "When Plover-life starts", fields: [
        { key: "launchAtLogin", label: "Launch at OS startup", help: "Start Plover-life automatically when you sign in.", type: "switch" },
        { key: "engineOnLaunch", label: "Turn engine on", type: "switch" },
        { key: "startupBehavior", label: "On startup", help: "Open the window, or start quietly in the tray.", type: "select",
          options: [
            { value: "open_gui", label: "Open GUI" },
            { value: "tray_gui", label: "Tray with GUI" },
            { value: "tray_headless", label: "Tray headless (no WebView until opened)" },
          ] },
        { key: "landing", label: "Open to", type: "select",
          options: [{ value: "home", label: "Home" }, { value: "tape", label: "Paper Tape" }, { value: "last", label: "Last used view" }] },
      ] },
      { title: "App & Tray", fields: [
        { key: "appMode", label: "App mode", help: "Headless closes the WebView when hidden to tray and reopens it on demand to save RAM.", type: "segmented",
          options: [{ value: "gui", label: "GUI" }, { value: "headless", label: "Headless" }] },
        { key: "closeAction", label: "Close button", help: "What happens when you close the main window.", type: "segmented",
          options: [{ value: "ask", label: "Ask" }, { value: "tray", label: "Hide to tray" }, { value: "quit", label: "Quit" }] },
        { key: "trayClick", label: "Tray icon click",
          help: isLinux
            ? "On Linux, clicking the tray icon opens its menu (use Show there)."
            : "How clicking the tray icon opens Plover-life. Right-click opens the menu.",
          type: "segmented",
          options: [{ value: "double", label: "Double-click" }, { value: "single", label: "Single-click" }] },
      ] },
      { title: "Console", muted: true, note: "Applies only to the terminal console (plover-life console), not the desktop window.", fields: [
        { key: "consoleExit", label: "Console exit", help: "What happens when leaving plover-life console (:q or ZZ).", type: "segmented",
          options: [{ value: "ask", label: "Ask" }, { value: "tray", label: "Go to tray" }, { value: "quit", label: "Quit" }] },
      ] },
    ],
  },
  {
    id: "shortcuts", label: "Shortcuts", icon: "bolt",
    sections: [
      { title: "Global hotkeys", note: "These work even when Plover-life is in the background.", fields: [
        { key: "toggleEngine", label: "Turn engine on/off", type: "hotkey" },
        { key: "quickSearch", label: "Search", type: "hotkey" },
        { key: "quickAdd", label: "Add entry", type: "hotkey" },
      ] },
    ],
  },
  {
    id: "tape", label: "Paper tape", icon: "tape",
    sections: [
      { title: "Columns", fields: [
        { key: "showOutput", label: "Show output", help: "What each stroke wrote, beside its keys. When off, point at a line to see it.", type: "switch" },
      ] },
      { title: "Text", fields: [
        { key: "textSize", label: "Text size", help: "Ctrl+= and Ctrl+- in the tape change it too.", type: "select",
          options: SIZES.map((v) => ({ value: v, label: `${v}%` })) },
        { key: "font", label: "Font", help: "Fixed-width fonts only, so the keys stay in columns.", type: "select",
          options: Object.entries(FONTS).map(([value, f]) => ({ value, label: f.label })) },
      ] },
      { title: "Keys", fields: [
        { key: "colors", label: "Key colours", type: "segmented",
          options: [{ value: "off", label: "Off" }, { value: "bank", label: "By bank" }, { value: "custom", label: "Custom" }] },
        { key: "gaps", label: "Gaps between banks", help: "A space after #, before the vowels and after them.", type: "switch" },
        { key: "idleKeys", label: "Unpressed keys", type: "segmented",
          options: [{ value: "blank", label: "Blank" }, { value: "faint", label: "Faint" }] },
      ], custom: "tape" },
    ],
  },
  {
    id: "logging", label: "Additional", icon: "settings",
    sections: [
      { title: "Dictionary editor", note: "Extra preferences outside the core steno engine.", fields: [
        { key: "editorAutoSave", label: "Auto-save dictionary edits",
          help: "Save outline and translation edits automatically when you leave a field. Off by default: use Save or Ctrl+S.",
          type: "switch" },
        { key: "editorRequireBoth", label: "Require both stroke and translation to save",
          help: "Refuse to save an entry if either its stroke or translation is empty.",
          type: "switch" },
      ] },
    ],
  },
  // The same screen as Extensions on the rail. Its state lives in the control center, not here.
  { id: /** @type {any} */ ("extensions"), label: "Extensions", icon: "plug", sections: [], panel: "extensions" },
];

/**
 * @param {HTMLElement} root
 * @param {Record<string, string>} params
 * @param {{ title: string, head: string }} [page] one category as its own screen (Paper Tape on the rail): no category list
 */
export function mount(root, params, page) {
  /** @type {Category} */
  let category = CATEGORIES.find((c) => c.id === params.category) ?? CATEGORIES[0];

  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">${page ? esc(page.title) : "Settings"}</h1>
      <span class="saved" data-saved aria-live="polite"></span>
      ${page?.head ?? ""}
    </header>`;
  const listPane = el(`<section class="pane"><ul class="nav-list nav-list--compact"></ul></section>`);
  const detailPane = el(`<section class="pane pane--detail"></section>`);
  const split = page ? null : splitView({ id: "settings", list: listPane, detail: detailPane, listLabel: "Settings categories", defaultWidth: 200, min: 160, max: 300 });
  const body = el(`<div class="view-body${page ? "" : " view-body--split"}"></div>`);
  body.append(split ? split.root : detailPane);
  root.append(body);

  const values = () => /** @type {Record<string, any>} */ (store.get().settings[category.id]);

  function renderList() {
    /** @type {HTMLElement} */ (listPane.querySelector(".nav-list")).innerHTML = CATEGORIES.map((c) => `
      <li><button type="button" class="nav-item${c.id === category.id ? " is-selected" : ""}" data-cat="${c.id}" aria-current="${c.id === category.id}">
        ${icon(c.icon, { size: 16, className: "nav-item__icon" })}<span class="nav-item__text"><span>${c.label}</span></span>
        ${icon("chevronRight", { size: 14, className: "nav-item__chev" })}
      </button></li>`).join("");
  }

  function renderDetail() {
    if (category.panel) {
      cleanupCustom();
      detailPane.innerHTML = `
        <div class="pane__head pane__head--detail">
          ${page ? "" : backButton("Settings")}
          <h2 class="pane__title">${category.label}</h2>
          <div class="pane__actions">${PAIR_BUTTON}</div>
        </div>
        <div class="pane__scroll settings-form ext"></div>`;
      customCleanup = mountExtensions(detailPane, /** @type {HTMLElement} */ (detailPane.querySelector(".ext")));
      return;
    }
    const v = values();
    const custom = category.sections.some((section) => section.custom === "keymap");
    // Paper tape: a live preview beside the fields when there is room, above them when not.
    const preview = category.sections.some((section) => section.custom === "tape");
    detailPane.innerHTML = `
      <div class="pane__head pane__head--detail">
        ${page ? "" : backButton("Settings")}
        <h2 class="pane__title">${page ? "Display" : category.label}</h2>
        <div class="pane__actions">
          ${custom ? "" : `<button type="button" class="btn btn--ghost btn--sm" data-action="reset" title="Reset ${category.label} to defaults">${icon("undo", { size: 14 })}<span>Reset</span></button>`}
        </div>
      </div>
      <div class="pane__scroll settings-form${custom ? " settings-form--wide" : ""}${preview ? " settings-form--aside" : ""}">
        ${preview ? `<div class="settings-layout"><div class="settings-layout__main">` : ""}
        ${category.sections.map((section) => `
          <section class="settings-section${section.muted ? " settings-section--muted" : ""}">
            <h3 class="eyebrow">${section.title}</h3>
            ${section.note ? `<p class="settings-note">${section.note}</p>` : ""}
            ${section.fields.filter((f) => !f.when || f.when(v)).map((f) => renderField(f, v[f.key])).join("")}
            ${section.live ? `<div class="machine-card" data-live="${section.live}" aria-live="polite"></div>` : ""}
            ${section.custom ? `<div data-custom="${section.custom}"></div>` : ""}
            ${(() => { const msg = section.notice?.(); return msg ? `<div class="notice settings-notice" role="status">${icon("info", { size: 16 })}<div>${esc(msg)}</div></div>` : ""; })()}
            ${section.footnote ? `<p class="settings-note">${section.footnote}</p>` : ""}
          </section>`).join("")}
        ${preview ? `</div><aside class="settings-layout__aside" aria-label="Preview">
          <h3 class="eyebrow">Preview</h3>
          <div class="tape-preview" role="img" aria-label="Preview of the paper tape"></div>
        </aside></div>` : ""}
      </div>`;
    renderLive();
    renderTape();
    renderRail();
    cleanupCustom();
    const keymapHost = /** @type {HTMLElement | null} */ (detailPane.querySelector("[data-custom='keymap']"));
    if (keymapHost) {
      customCleanup = mountKeymapEditor(keymapHost, { profile: params.profile, key: params.key });
      params = { ...params, profile: "", key: "" };
    }
  }

  /** @type {(() => void) | null} */
  let customCleanup = null;
  /** Paper tape: whether the preview sits beside the fields (fitTape). Set before the first render. */
  let tapeSide = /** @type {boolean | null} */ (null);
  function cleanupCustom() {
    customCleanup?.();
    customCleanup = null;
  }

  /**
   * @param {Field} f
   * @param {any} value
   */
  function renderField(f, value) {
    const id = `set-${category.id}-${f.key}`;
    const help = f.help ? `<small id="${id}-help">${esc(f.help)}</small>` : "";
    const described = f.help ? `aria-describedby="${id}-help"` : "";
    const label = (/** @type {boolean} */ isLabel) => isLabel
      ? `<label class="setting__text" for="${id}"><span>${esc(f.label)}</span>${help}</label>`
      : `<div class="setting__text"><span id="${id}-label">${esc(f.label)}</span>${help}</div>`;
    switch (f.type) {
      case "switch":
        return `<div class="setting">${label(true)}<input id="${id}" type="checkbox" role="switch" class="switch" data-key="${f.key}" ${value ? "checked" : ""} ${described} /></div>`;
      case "select":
        return `<div class="setting">${label(true)}<div class="select-wrap"><select id="${id}" class="select" data-key="${f.key}" ${described}>
          ${(f.optionsFn?.(value) ?? f.options ?? []).map((o) => `<option value="${esc(o.value)}" ${o.value === String(value) ? "selected" : ""}>${esc(o.label)}</option>`).join("")}
          </select>${icon("chevronDown", { size: 14, className: "select-wrap__chev" })}</div></div>`;
      case "number":
        return `<div class="setting">${label(true)}<div class="number-field">
          <input id="${id}" type="number" class="input input--num" data-key="${f.key}" value="${esc(value)}" min="${f.min}" max="${f.max}" step="${f.step ?? 1}" ${described} />
          ${f.unit ? `<span class="number-field__unit">${f.unit}</span>` : ""}</div>
          <p class="setting__error" id="${id}-err" hidden></p></div>`;
      case "segmented":
        return `<div class="setting setting--stack">${label(false)}<div class="segmented" role="radiogroup" aria-labelledby="${id}-label">
          ${(f.options ?? []).map((o) => `<button type="button" role="radio" class="segmented__opt" data-key="${f.key}" data-value="${esc(o.value)}"
            aria-checked="${o.value === String(value)}" tabindex="${o.value === String(value) ? 0 : -1}">${esc(o.label)}</button>`).join("")}
          </div></div>`;
      case "swatches":
        return `<div class="setting">${label(false)}<div class="swatches" role="radiogroup" aria-labelledby="${id}-label">
          ${(f.options ?? []).map((o) => `<button type="button" role="radio" class="swatch" style="--swatch:${ACCENTS[o.value].value}" data-key="${f.key}" data-value="${o.value}"
            aria-checked="${o.value === value}" aria-label="${o.label}" title="${o.label}" tabindex="${o.value === value ? 0 : -1}">${icon("check", { size: 12 })}</button>`).join("")}
          </div></div>`;
      case "hotkey":
        return `<div class="setting">${label(false)}<button type="button" class="hotkey" data-key="${f.key}" aria-labelledby="${id}-label ${id}-val">
          <kbd id="${id}-val">${value ? esc(keysLabel(value)) : "Not set"}</kbd></button></div>`;
      case "path":
        return `<div class="setting setting--stack">${label(true)}<div class="path-field">
          <input id="${id}" class="input" data-key="${f.key}" value="${esc(value)}" spellcheck="false" />
          <button type="button" class="btn btn--sm" data-action="browse">Browse…</button></div></div>`;
      default:
        return "";
    }
  }

  let savedTimer = 0;
  const flashSaved = () => {
    const saved = /** @type {HTMLElement} */ (root.querySelector("[data-saved]"));
    saved.innerHTML = `${icon("check", { size: 13 })}Saved`;
    saved.classList.add("is-visible");
    window.clearTimeout(savedTimer);
    savedTimer = window.setTimeout(() => saved.classList.remove("is-visible"), 1600);
  };

  /**
   * @param {string} key
   * @param {any} value
   * @param {boolean} [rerender] re-render when the value shows or hides other fields
   */
  const save = (key, value, rerender = true) => {
    store.update((s) => { /** @type {Record<string, any>} */ (s.settings[category.id])[key] = value; });
    flashSaved();
    if (rerender) {
      const focusKey = /** @type {HTMLElement | null} */ (document.activeElement)?.dataset?.key;
      const focusValue = /** @type {HTMLElement | null} */ (document.activeElement)?.dataset?.value;
      renderDetail();
      const sel = focusValue ? `[data-key="${focusKey}"][data-value="${focusValue}"]` : `[data-key="${focusKey}"]`;
      if (focusKey) /** @type {HTMLElement | null} */ (detailPane.querySelector(sel))?.focus();
    }
  };

  listPane.addEventListener("click", (event) => {
    const item = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-cat]"));
    const next = CATEGORIES.find((c) => c.id === item?.dataset.cat);
    if (!next) return;
    category = next;
    renderList();
    renderDetail();
    split?.showDetail();
  });

  detailPane.addEventListener("change", (event) => {
    const input = /** @type {HTMLInputElement} */ (event.target);
    const key = input.dataset.key;
    if (!key) return;
    if (input.type === "checkbox") return save(key, input.checked);
    if (input.type === "number") {
      const err = /** @type {HTMLElement | null} */ (detailPane.querySelector(`#${input.id}-err`));
      const n = Number(input.value);
      const min = Number(input.min);
      const max = Number(input.max);
      if (input.value === "" || !Number.isFinite(n) || n < min || n > max) {
        input.setAttribute("aria-invalid", "true");
        if (err) { err.hidden = false; err.textContent = `Enter a number from ${min} to ${max}.`; }
        input.setAttribute("aria-errormessage", `${input.id}-err`);
        return;
      }
      input.removeAttribute("aria-invalid");
      if (err) err.hidden = true;
      return save(key, Math.round(n), false);
    }
    save(key, input.value, input instanceof HTMLSelectElement);
  });

  detailPane.addEventListener("click", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    // Extensions handles its own clicks (its Reset key is not this Reset).
    if (category.panel) {
      if (target.closest("[data-action='back']")) split?.showList();
      return;
    }
    const move = /** @type {HTMLElement | null} */ (target.closest("[data-custom='rail'] [data-move]"));
    if (move) return moveRail(/** @type {string} */ (move.closest("li")?.dataset.id), Number(move.dataset.move));
    // The keymap editor handles its own clicks (and may have re-rendered the target away).
    if (target.closest("[data-custom]") || !detailPane.contains(target)) return;
    const opt = /** @type {HTMLElement | null} */ (target.closest("[role='radio'][data-key]"));
    if (opt?.dataset.key) {
      opt.focus();
      return save(opt.dataset.key, opt.dataset.value);
    }
    const hotkey = /** @type {HTMLElement | null} */ (target.closest(".hotkey"));
    if (hotkey) return recordHotkey(hotkey);
    switch (/** @type {HTMLElement | null} */ (target.closest("[data-action]"))?.dataset.action) {
      case "back": split?.showList(); break;
      case "reconnect": actions.reconnectMachine(); break;
      case "rescan": input.refreshPorts().then((list) => toast(list.length ? `Found ${list.length} serial port${list.length === 1 ? "" : "s"}` : "No serial ports found")); break;
      case "browse": toast("The file picker needs the backend. Type a path for now."); break;
      case "reset": {
        const before = JSON.parse(JSON.stringify(values()));
        const id = category.id;
        store.update((s) => { s.settings[id] = JSON.parse(JSON.stringify(store.SETTINGS_DEFAULTS[id])); });
        renderDetail();
        toast(`${category.label} reset to defaults`, {
          action: { label: "Undo", run: () => { store.update((s) => { s.settings[id] = before; }); if (category.id === id) renderDetail(); } },
        });
        break;
      }
    }
  });

  // Arrow keys inside segmented controls and swatches (radio group pattern).
  detailPane.addEventListener("keydown", (event) => {
    const opt = /** @type {HTMLElement} */ (event.target);
    if (opt.closest("[data-custom]")) return;
    if (!opt.matches("[role='radio'][data-key]") || !["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) return;
    event.preventDefault();
    const group = /** @type {HTMLElement[]} */ ([...(opt.parentElement?.children ?? [])]);
    const dir = event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 1;
    const next = group[(group.indexOf(opt) + dir + group.length) % group.length];
    save(/** @type {string} */ (next.dataset.key), next.dataset.value);
  });

  /** @param {HTMLElement} button */
  function recordHotkey(button) {
    const key = /** @type {string} */ (button.dataset.key);
    const kbd = /** @type {HTMLElement} */ (button.querySelector("kbd"));
    const previous = values()[key];
    button.classList.add("is-recording");
    kbd.textContent = "Press keys… (Esc to cancel, Backspace to clear)";
    const stop = () => {
      button.classList.remove("is-recording");
      button.removeEventListener("keydown", onKey, true);
      button.removeEventListener("blur", onBlur);
    };
    const onBlur = () => { stop(); kbd.textContent = previous ? keysLabel(previous) : "Not set"; };
    const onKey = (/** @type {KeyboardEvent} */ e) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") return onBlur();
      if (e.key === "Backspace" || e.key === "Delete") { stop(); save(key, "", false); kbd.textContent = "Not set"; return; }
      if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return;
      const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Meta"].filter(Boolean);
      if (!mods.length) { kbd.textContent = isMac ? "Add Control, Option, Shift or Command" : "Add Ctrl, Alt or Shift"; return; }
      const combo = [...mods, e.key.length === 1 ? e.key.toUpperCase() : e.key].join("+");
      const clash = Object.entries(values()).find(([k, v]) => k !== key && v === combo);
      stop();
      save(key, combo, false);
      kbd.textContent = keysLabel(combo);
      if (clash) toast(`${keysLabel(combo)} was also set for another shortcut. Change one of them.`, { tone: "error" });
    };
    button.addEventListener("keydown", onKey, true);
    button.addEventListener("blur", onBlur);
  }

  /**
   * Settings > Appearance > Rail: the icons in a row to drag, and under More
   * options a list with arrows and the line where the bottom group starts.
   */
  function renderRail() {
    const host = /** @type {HTMLElement | null} */ (detailPane.querySelector("[data-custom='rail']"));
    if (!host) return;
    const open = host.querySelector("details")?.open ?? false;
    const order = railOrder(values().railOrder);
    const item = (/** @type {string} */ id) => /** @type {import("../shell/rail.js").RailItem} */ (RAIL_ITEMS.find((x) => x.id === id));
    const tip = (/** @type {string} */ id) => [railShortcut(id, order), id === "tape" ? `window ${tapeWindowShortcut(order)}` : ""]
      .filter(Boolean).map(shortcutLabel).join(", ");
    const kbd = (/** @type {string} */ keys, title = "") => keys ? `<kbd${title ? ` title="${title}"` : ""}>${esc(shortcutLabel(keys))}</kbd>` : "";
    const arrows = (/** @type {string} */ name, /** @type {number} */ i) => `
      <button type="button" class="icon-btn icon-btn--sm" data-move="-1" aria-label="Move ${esc(name)} up" ${i === 0 ? "disabled" : ""}>${icon("chevronUp", { size: 14 })}</button>
      <button type="button" class="icon-btn icon-btn--sm" data-move="1" aria-label="Move ${esc(name)} down" ${i === order.length - 1 ? "disabled" : ""}>${icon("chevronDown", { size: 14 })}</button>`;
    const grip = `<span class="rail-order__grip" data-grip title="Drag to reorder" aria-hidden="true">${icon("grip", { size: 14 })}</span>`;
    host.innerHTML = `
      <ol class="rail-strip" data-strip aria-label="Rail order">
        ${order.filter((id) => id !== "-").map((id) => `<li class="rail-strip__item" data-id="${id}" title="${esc(item(id).label)} (${esc(tip(id))})">
          ${icon(item(id).icon, { size: 18 })}<small>${railShortcut(id, order).slice(5)}</small></li>`).join("")}
        <li class="rail-strip__item is-fixed" title="Settings (${esc(shortcutLabel("Ctrl+,"))}) stays at the bottom">${icon("settings", { size: 18 })}<small>,</small></li>
      </ol>
      <details class="rail-more"${open ? " open" : ""}>
        <summary>More options</summary>
        <ol class="rail-order" aria-label="Rail order, with the bottom group">
          ${order.map((id, i) => {
            if (id === "-") return `<li class="rail-order__row rail-order__row--divider" data-id="-">${grip}<span class="rail-order__name">Bottom of the rail</span><span></span>${arrows("the bottom line", i)}</li>`;
            return `<li class="rail-order__row" data-id="${id}">${grip}<span class="rail-order__name">${icon(item(id).icon, { size: 16 })}${esc(item(id).label)}</span>
              <span class="rail-order__keys">${kbd(railShortcut(id, order))}${id === "tape" ? kbd(tapeWindowShortcut(order), "Opens the paper tape window") : ""}</span>${arrows(item(id).label, i)}</li>`;
          }).join("")}
          <li class="rail-order__row rail-order__row--fixed"><span></span><span class="rail-order__name">${icon("settings", { size: 16 })}Settings</span>
            <span class="rail-order__keys">${kbd("Ctrl+,")}</span><span></span><span></span></li>
        </ol>
      </details>`;
  }

  /** @param {string[]} order */
  const saveRail = (order) => { save("railOrder", order, false); renderRail(); };

  /** @param {string} id @param {number} by -1 up, 1 down */
  function moveRail(id, by) {
    const order = railOrder(values().railOrder);
    const i = order.indexOf(id);
    if (i < 0 || !order[i + by]) return;
    [order[i], order[i + by]] = [order[i + by], order[i]];
    saveRail(order);
    // Keep focus on the arrow, or the other one at the end of the list.
    const row = detailPane.querySelector(`[data-custom='rail'] [data-id="${id}"]`);
    /** @type {HTMLButtonElement | null} */ (row?.querySelector(`[data-move="${by}"]:not(:disabled)`) ?? row?.querySelector("[data-move]:not(:disabled)") ?? null)?.focus();
  }

  // Drag an icon in the row, or a list row by its grip; the others make room as it passes.
  detailPane.addEventListener("pointerdown", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    const strip = target.closest("[data-custom='rail'] [data-strip]");
    const row = /** @type {HTMLElement | null} */ ((strip ? target.closest("[data-id]") : target.closest("[data-custom='rail'] [data-grip]")?.closest("li")) ?? null);
    const list = row?.parentElement;
    if (!row || !list || event.button !== 0) return;
    event.preventDefault();
    list.setPointerCapture(event.pointerId);
    row.classList.add("is-dragging");
    list.classList.add("is-sorting");
    const fixed = list.querySelector(".is-fixed, .rail-order__row--fixed");
    // In the row: before the first icon on a later line, or on this line past the pointer.
    const before = (/** @type {PointerEvent} */ e, /** @type {DOMRect} */ box) => strip
      ? e.clientY < box.top || (e.clientY < box.bottom && e.clientX < box.left + box.width / 2)
      : e.clientY < box.top + box.height / 2;
    const onMove = (/** @type {PointerEvent} */ e) => {
      const rows = /** @type {HTMLElement[]} */ ([...list.querySelectorAll("[data-id]:not(.is-dragging)")]);
      const next = rows.find((r) => before(e, r.getBoundingClientRect())) ?? fixed;
      if (row.nextElementSibling !== next) list.insertBefore(row, next);
    };
    const onUp = () => {
      list.removeEventListener("pointermove", onMove);
      list.removeEventListener("pointerup", onUp);
      list.removeEventListener("pointercancel", onUp);
      const ids = [...list.querySelectorAll("[data-id]")].map((r) => /** @type {string} */ (/** @type {HTMLElement} */ (r).dataset.id));
      // The row has no bottom line: the top group keeps its size.
      if (strip) ids.splice(railOrder(values().railOrder).indexOf("-"), 0, "-");
      saveRail(ids);
    };
    list.addEventListener("pointermove", onMove);
    list.addEventListener("pointerup", onUp);
    list.addEventListener("pointercancel", onUp);
  });

  renderList();
  renderDetail();
  if (params.category) split?.showDetail();

  /** Settings > Paper tape: under Custom a colour per key, and the preview beside the fields. */
  function renderTape() {
    const host = /** @type {HTMLElement | null} */ (detailPane.querySelector("[data-custom='tape']"));
    if (!host) return;
    const look = store.get().settings.tape;
    const own = look.keyColors;
    host.innerHTML = `
      ${look.colors === "custom" ? `<div class="tape-colors" role="group" aria-label="Colour per key">
        ${KEY_NAMES.map((name, i) => `<label class="tape-color${own[name] ? " is-own" : ""}" title="${esc(name)}${own[name] ? "" : " (bank colour)"}">
          <input type="color" data-tape-key="${esc(name)}" value="${esc(own[name] || bankHex(i))}" aria-label="Colour of ${esc(name)}" /><span aria-hidden="true">${KEYS[i]}</span></label>`).join("")}
        <button type="button" class="btn btn--ghost btn--sm" data-tape-action="bank" ${Object.keys(own).length ? "" : "disabled"}>${icon("undo", { size: 14 })}<span>Bank colours</span></button>
      </div>` : ""}`;
    const preview = /** @type {HTMLElement | null} */ (detailPane.querySelector(".tape-preview"));
    if (!preview) return;
    preview.replaceChildren();
    applyText(preview, look);
    const row = (/** @type {string} */ tape, /** @type {string} */ out, head = false) => {
      const line = document.createElement("div");
      const keys = document.createElement("span");
      drawKeys(keys, tape, look);
      if (head) line.className = "tape-preview__head";
      line.append(keys);
      if (look.showOutput) {
        const text = document.createElement("span");
        text.className = head ? "" : "tape-preview__out";
        text.textContent = `  ${out}`;
        line.append(text);
      }
      return line;
    };
    const tape = (/** @type {number[]} */ on) => [...KEYS].map((k, i) => on.includes(i) ? k : " ").join("");
    preview.append(
      row(KEYS, "Output", true),
      row(tape([3, 8, 19]), "cat"),
      row(tape([6, 7, 8, 9, 16, 18]), "look"),
      row(tape([0, 1, 2, 13, 14]), "1234"),
    );
    fitTape();
  }

  /**
   * The preview sits beside the fields only while its widest line (the keys up
   * to Z, and the output) fits there. When the edge would cut it, it goes back
   * above the fields, and returns once there is room again.
   */
  function fitTape() {
    const layout = /** @type {HTMLElement | null} */ (detailPane.querySelector(".settings-layout"));
    const preview = /** @type {HTMLElement | null} */ (layout?.querySelector(".tape-preview"));
    if (!layout || !preview || !preview.offsetWidth) {
      tapeSide = null;
      return;
    }
    // Measure at the chosen size; a narrow pane shrinks it again below.
    applyText(preview, store.get().settings.tape);
    const css = getComputedStyle(preview);
    const edges = parseFloat(css.paddingLeft) + parseFloat(css.paddingRight) + parseFloat(css.borderLeftWidth) + parseFloat(css.borderRightWidth);
    let widest = 0;
    for (const line of preview.children) {
      let w = 0;
      for (const part of line.children) w += part.getBoundingClientRect().width;
      widest = Math.max(widest, w);
    }
    const need = Math.ceil(widest + edges + 2);
    const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
    // The fields' narrowest column (20rem) and the gap (2.5rem), as in style.css.
    const side = layout.clientWidth >= 22.5 * rem + need;
    layout.style.setProperty("--tape-need", `${need}px`);
    layout.classList.toggle("is-side", side);
    // Too wide even across the whole pane: smaller text, never a sideways scroll.
    const room = layout.clientWidth;
    const shrink = !side && need > room;
    if (shrink) {
      const size = parseFloat(getComputedStyle(preview).fontSize) * (room - edges - 2) / (need - edges - 2);
      preview.style.setProperty("--tape-size", `${Math.max(6, Math.floor(size * 10) / 10)}px`);
    }
    layout.querySelector(".settings-layout__aside .eyebrow")?.replaceChildren(shrink ? "Preview · smaller to fit" : "Preview");
    if (tapeSide !== null && side !== tapeSide) {
      const aside = /** @type {HTMLElement} */ (layout.querySelector(".settings-layout__aside"));
      aside.classList.remove("is-moved");
      void aside.offsetWidth;
      aside.classList.add("is-moved");
    }
    tapeSide = side;
  }
  const tapeResize = new ResizeObserver(() => fitTape());
  tapeResize.observe(detailPane);

  // A key's own colour (Custom), and going back to the bank colours.
  detailPane.addEventListener("change", (event) => {
    const input = /** @type {HTMLInputElement} */ (event.target);
    const name = input.dataset.tapeKey;
    if (!name) return;
    store.update((s) => { s.settings.tape.keyColors = { ...s.settings.tape.keyColors, [name]: input.value }; });
    flashSaved();
    renderTape();
  });
  detailPane.addEventListener("click", (event) => {
    if (!(/** @type {HTMLElement} */ (event.target).closest("[data-tape-action='bank']"))) return;
    const before = store.get().settings.tape.keyColors;
    store.update((s) => { s.settings.tape.keyColors = {}; });
    renderTape();
    toast("Keys back to bank colours", { action: { label: "Undo", run: () => { store.update((s) => { s.settings.tape.keyColors = before; }); renderTape(); } } });
  });
  root.querySelector("[data-action='open-tape']")?.addEventListener("click", () => actions.openTape());
  /** The live machine card under Connection: status, detail, Reconnect. */
  function renderLive() {
    const host = /** @type {HTMLElement | null} */ (detailPane.querySelector("[data-live='machine']"));
    if (!host) return;
    const s = store.get();
    const info = s.machineInfo;
    const text = { connected: "Connected", connecting: "Connecting…", disconnected: "Not connected" }[s.machineStatus];
    const line = info.error || info.detail || (inTauri ? "" : "Preview: no machine is read outside the app.");
    host.innerHTML = `
      <span class="dot dot--${s.machineStatus}" aria-hidden="true"></span>
      <div class="machine-card__text"><strong>${text}</strong>${line ? `<small class="${info.error ? "is-error" : ""}">${esc(line)}</small>` : ""}</div>
      <div class="machine-card__actions">
        ${values().protocol === "gemini-pr" ? `<button type="button" class="btn btn--ghost btn--sm" data-action="rescan">${icon("search", { size: 14 })}<span>Find ports</span></button>` : ""}
        <button type="button" class="btn btn--sm" data-action="reconnect" ${s.machineStatus === "connecting" ? "disabled" : ""}>${icon("refresh", { size: 14 })}<span>Reconnect</span></button>
      </div>`;
  }

  const onPorts = () => { if (category.id === "machine") renderDetail(); };
  window.addEventListener("steno-input-ports", onPorts);
  // The fields would otherwise show, and save back, what the console replaced.
  // The keymap editor follows the store itself, and would lose its place if remounted.
  const onRemote = () => { if (category.id !== "input" && !category.panel) renderDetail(); };
  window.addEventListener("steno-settings-remote", onRemote);
  const unsubscribe = store.subscribe((changed) => {
    if (changed.some((k) => k === "machineStatus" || k === "machineInfo")) renderLive();
  });

  return () => {
    cleanupCustom();
    tapeResize.disconnect();
    unsubscribe();
    window.removeEventListener("steno-input-ports", onPorts);
    window.removeEventListener("steno-settings-remote", onRemote);
  };
}

/**
 * Serial ports for the Gemini PR port select: the ones found, plus the saved
 * one if it is not plugged in now.
 * @param {string} value
 * @returns {Option[]}
 */
function portOptions(value) {
  const found = input.serialPorts().map((p) => ({ value: p.name, label: p.description && p.description !== p.name ? p.description : p.name }));
  if (value && !found.some((o) => o.value === value)) found.unshift({ value, label: `${value} (not found)` });
  if (!value) found.unshift({ value: "", label: found.length ? "Choose a port…" : "No serial ports found" });
  return found;
}
