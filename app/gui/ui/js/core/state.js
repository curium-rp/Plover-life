// @ts-check
// App state. Views read with `get()` and write with `update()`; every write
// notifies subscribers with the list of top-level keys that changed. What is
// saved lives in SQLite (settings-store.js maps it); the rest is this session.

import * as saved from "./settings-store.js";

/**
 * @typedef {{ id: string, name: string, description: string, keys: string[],
 *   implicitHyphen: string[], numberKey: string, rules: { id: string, pattern: string,
 *   replace: string, enabled: boolean }[], suffixFolding: boolean }} Theory
 */

/** @returns {Theory[]} */
function defaultTheories() {
  const keys = ["#", "S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-", "*", "-E", "-U", "-F", "-R", "-P", "-B", "-L", "-G", "-T", "-S", "-D", "-Z"];
  return [
    {
      id: "lapwing", name: "Lapwing", description: "Lapwing theory with its own rules and dictionaries.",
      keys, implicitHyphen: ["A-", "O-", "*", "-E", "-U"], numberKey: "#",
      rules: [
        { id: "r1", pattern: "^(.*[aeiou])y \\^ s$", replace: "\\1ys", enabled: true },
        { id: "r2", pattern: "^(.+)e \\^ ing$", replace: "\\1ing", enabled: true },
        { id: "r3", pattern: "^(.+[^aeiou])y \\^ ed$", replace: "\\1ied", enabled: true },
      ],
      suffixFolding: true,
    },
    {
      id: "plover", name: "Plover", description: "Default English steno theory.",
      keys, implicitHyphen: ["A-", "O-", "5-", "0-", "-E", "-U", "*"], numberKey: "#",
      rules: [
        { id: "r1", pattern: "^(.+)e \\^ ing$", replace: "\\1ing", enabled: true },
        { id: "r2", pattern: "^(.+[^aeiou])y \\^ s$", replace: "\\1ies", enabled: true },
      ],
      suffixFolding: true,
    },
  ];
}

// For the browser preview. In the app the defaults from Rust replace these.
export const SETTINGS_DEFAULTS = Object.freeze({
  engine: {
    spacePlacement: "before",
    undoLevels: 100,
    startAttached: false,
    startCapitalized: false,
    holdLayer: true,
    holdRepeatDelay: typeof navigator !== "undefined" && /Win/i.test(navigator.platform) ? 400 : 225,
  },
  input: { physicalLayout: "qwerty-us" },
  machine: { protocol: "plover-hid", port: "", baud: "9600", arpeggiate: false },
  appearance: { theme: "dark", accent: "blue", scale: "100", compact: false,
    railOrder: ["home", "tape", "search", "dictionaries", "words", "history", "theories", "-", "extensions"] },
  startup: {
    launchAtLogin: false,
    engineOnLaunch: true,
    startupBehavior: "open_gui",
    landing: "home",
    appMode: "gui",
    closeAction: "ask",
    trayClick: "double",
    consoleExit: "ask",
  },
  shortcuts: { toggleEngine: "Ctrl+Alt+P", quickSearch: "Ctrl+Alt+F", quickAdd: "Ctrl+Alt+A" },
  tape: { showOutput: false, colors: "bank", gaps: false, idleKeys: "blank", textSize: "115", font: "default", keyColors: /** @type {Record<string, string>} */ ({}) },
  logging: { enabled: false, path: "%APPDATA%/Plover-life/strokes.log", retention: "30", editorAutoSave: false, editorRequireBoth: true },
});

/** Keymap profile per theory. Lapwing's upper S sends # instead of a number bar. */
export const KEYMAP_DEFAULTS = Object.freeze({
  plover: { hasNumberBar: true, hideLeftStar: true, hideRightStar: false, idleLabels: "dim", keyMap: {} },
  lapwing: { hasNumberBar: false, hideLeftStar: true, hideRightStar: false, idleLabels: "dim", keyMap: { leftSUpper: "#" } },
});

function clone(/** @type {any} */ value) {
  return JSON.parse(JSON.stringify(value));
}

function defaults() {
  return {
    view: "home",
    engineOn: true,
    pinned: false,
    machineStatus: /** @type {"connected" | "connecting" | "disconnected"} */ ("connected"),
    /** Live machine details from the Rust side (js/core/input.js). */
    machineInfo: { detail: "", error: "", devices: /** @type {string[]} */ ([]) },
    /** Live translator details from the Rust side (js/core/engine.js). */
    engineInfo: {
      state: /** @type {"idle" | "loading" | "ready" | "failed"} */ ("idle"), entries: 0,
      dictionaries: /** @type {string[]} */ ([]), problems: /** @type {string[]} */ ([]), error: "", loadMs: 0, revision: 0,
    },
    theory: "lapwing",
    theories: defaultTheories(),
    shortcuts: ["add-entry", "paper-tape", "search", "reload", "keymap"],
    split: /** @type {Record<string, number>} */ ({}),
    /** Search screen: Rust's simple search, or the reverse lookup (js/search/). */
    searchMode: /** @type {"normal" | "advanced"} */ ("normal"),
    /** Normal search `Aa`: only exact, case-sensitive matches. */
    searchExactCase: false,
    settings: clone(SETTINGS_DEFAULTS),
    keymaps: /** @type {Record<"plover" | "lapwing", { hasNumberBar: boolean, hideLeftStar: boolean, hideRightStar: boolean, idleLabels: "show" | "dim" | "hide", keyMap: Record<string, string> }>} */ (clone(KEYMAP_DEFAULTS)),
  };
}

/** @typedef {ReturnType<typeof defaults>} State */

const boot = await saved.loadSaved();
if (boot) {
  // Reset and the keymap editor's defaults read these two objects.
  saved.apply({ settings: SETTINGS_DEFAULTS, keymaps: KEYMAP_DEFAULTS }, boot.defaults);
}

/** @type {State} */
let state = defaults();
if (boot) saved.apply(state, boot.values);

/** @type {Set<(changed: string[]) => void>} */
const listeners = new Set();

/** @returns {State} */
export function get() {
  return state;
}

/**
 * Apply a change. `fn` mutates a draft copy of the keys it touches.
 * @param {(draft: State) => void} fn
 */
export function update(fn) {
  const before = state;
  const draft = clone(state);
  fn(draft);
  const changed = Object.keys(draft).filter(
    (key) => JSON.stringify(/** @type {any} */ (draft)[key]) !== JSON.stringify(/** @type {any} */ (before)[key]),
  );
  if (changed.length === 0) return;
  state = draft;
  saved.saveChanges(before, draft);
  for (const listener of listeners) listener(changed);
}

/**
 * Follows settings the console changed. They are saved already, so nothing
 * is saved back.
 * @param {saved.Zones} zones
 */
export function follow(zones) {
  const before = state;
  const draft = clone(state);
  saved.apply(draft, zones);
  const changed = Object.keys(draft).filter(
    (key) => JSON.stringify(/** @type {any} */ (draft)[key]) !== JSON.stringify(/** @type {any} */ (before)[key]),
  );
  if (changed.length === 0) return;
  state = draft;
  for (const listener of listeners) listener(changed);
}

/**
 * @param {(changed: string[]) => void} listener
 * @returns {() => void} unsubscribe
 */
export function subscribe(listener) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** @returns {Theory} */
export function activeTheory() {
  return state.theories.find((t) => t.id === state.theory) ?? state.theories[0];
}
